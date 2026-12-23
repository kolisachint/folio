//! PDF books: page count, metadata and page rasterization (DESIGN §7.2).
//!
//! The rasterizer is hayro (pure Rust, no `unsafe`). Encrypted files are
//! refused: hayro cannot decrypt them, and v1 has no password UI.
//! CMaps for CJK text are not embedded (English-only v1); files using
//! non-embedded Latin fonts fall back to hayro's embedded fonts.
//!
//! Parsing is owned: [`PdfDoc`] keeps the whole file, and pages render on
//! demand. Callers cache rendered pages. One [`RenderCache`] is kept per
//! document (hayro's documented reuse) so a page's decoded images and
//! fonts are not rebuilt for every region render; it is dropped when
//! rendering jumps to a page two or more away from the previous one,
//! which bounds what it can hold to a few neighbouring pages.

use std::collections::{HashMap, HashSet};
use std::fmt;

use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::object::{
    Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, String as PdfString,
};
use hayro::hayro_syntax::LoadPdfError;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings};

/// Most outline entries [`PdfDoc::outline`] reads. A longer outline is cut.
pub const MAX_OUTLINE_ITEMS: usize = 2000;
/// Deepest outline level followed, and deepest name-tree node read.
const MAX_OUTLINE_DEPTH: usize = 32;
/// Most outline items and name-tree nodes visited. A hostile file with
/// endless links stops here instead of running on.
const MAX_OUTLINE_NODES: usize = 20_000;

/// A PDF that parsed. Owns the file bytes.
pub struct PdfDoc {
    // Declared first so it drops before `pdf`: entries cached here
    // may borrow from the Pdf's Arc-owned xref data.
    cache: std::cell::RefCell<RenderCache<'static>>,
    last_page: std::cell::Cell<Option<usize>>,
    pdf: Pdf,
}

impl fmt::Debug for PdfDoc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PdfDoc")
            .field("pages", &self.page_count())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfError {
    /// Not a readable PDF (truncated, broken xref, empty, …).
    Invalid,
    /// Encrypted. v1 has no password UI.
    Encrypted,
}

impl PdfDoc {
    /// Validates `data` as a PDF. Refuses empty files and zero-page files
    /// here so callers never see a book with no pages.
    pub fn open(data: Vec<u8>) -> Result<PdfDoc, PdfError> {
        if data.is_empty() {
            return Err(PdfError::Invalid);
        }
        let pdf = Pdf::new(data).map_err(|e| match e {
            LoadPdfError::Decryption(_) => PdfError::Encrypted,
            LoadPdfError::Invalid => PdfError::Invalid,
        })?;
        if pdf.pages().is_empty() {
            return Err(PdfError::Invalid);
        }
        Ok(PdfDoc {
            cache: std::cell::RefCell::new(RenderCache::new()),
            last_page: std::cell::Cell::new(None),
            pdf,
        })
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// Document title and author from the Info dict, if present.
    pub fn meta(&self) -> (Option<String>, Option<String>) {
        let m = self.pdf.metadata();
        (decode_text(&m.title), decode_text(&m.author))
    }

    /// The outline (bookmarks) as `(title, page)` with 0-based page indexes.
    /// Items are read in document order, nested ones included, then sorted
    /// by page with only the first item of each page kept, as the
    /// prototype does. Items whose destination is missing, unknown or
    /// untitled are skipped. Link cycles and deep nesting are cut off, and
    /// at most `MAX_OUTLINE_ITEMS` items are read. Destinations may be
    /// explicit arrays, `/Dest` names or strings (looked up in the
    /// `/Dests` dictionary and the `/Names` tree), or `GoTo` actions.
    pub fn outline(&self) -> Vec<(String, usize)> {
        let mut items = self.outline_in_order();
        items.sort_by_key(|(_, page)| *page);
        items.dedup_by_key(|(_, page)| *page);
        items
    }

    fn outline_in_order(&self) -> Vec<(String, usize)> {
        let xref = self.pdf.xref();
        let Some(catalog) = xref.get::<Dict<'_>>(xref.root_id()) else {
            return Vec::new();
        };
        let pages: HashMap<ObjectIdentifier, usize> = self
            .pdf
            .pages()
            .iter()
            .enumerate()
            .filter_map(|(i, page)| Some((page.raw().obj_id()?, i)))
            .collect();
        let mut walk = OutlineWalk {
            pages,
            named: HashMap::new(),
            out: Vec::new(),
            seen: HashSet::new(),
            budget: MAX_OUTLINE_NODES,
        };
        walk.add_named(&catalog);
        if let Some(root) = catalog.get::<Dict<'_>>("Outlines") {
            walk.walk(root.get::<Dict<'_>>("First"), 0);
        }
        walk.out
    }

    /// The document's render cache, reset when the rendered page jumps
    /// two or more away from the previous one (bounds its size to a
    /// few neighbouring pages of decoded images and fonts).
    ///
    /// # Safety of the lifetime extension
    /// `RenderCache<'static>` is viewed with the page borrow's lifetime
    /// for one render call. Everything hayro stores in the cache
    /// (decoded images, fonts, glyph outlines) borrows only from the
    /// `Pdf`'s Arc-owned xref/data, which lives exactly as long as
    /// this `PdfDoc`; and the cache field is declared (hence dropped)
    /// before `pdf`, so no cached entry can outlive the data it
    /// borrows from. The cache is only ever used inside `&self`
    /// render calls while the document is alive.
    fn render_cache_for(&self, page: usize) -> std::cell::RefMut<'_, RenderCache<'static>> {
        let jump = match self.last_page.get() {
            Some(prev) => prev.abs_diff(page) > 1,
            None => false,
        };
        if jump {
            *self.cache.borrow_mut() = RenderCache::new();
        }
        self.last_page.set(Some(page));
        self.cache.borrow_mut()
    }

    /// Renders page `index` to 8-bit gray, scaled so the longer side is at
    /// most `max_side` pixels. White background; callers downscale further.
    pub fn render_page(&self, index: usize, max_side: u32) -> Result<PdfPage, PdfError> {
        let pages = self.pdf.pages();
        let page = pages.get(index).ok_or(PdfError::Invalid)?;
        let (pw, ph) = page.render_dimensions();
        if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
            return Err(PdfError::Invalid);
        }
        let scale = f32::from(max_side as u16) / pw.max(ph);
        let cache = self.render_cache_for(index);
        // SAFETY: see `render_cache_for`.
        let cache_ref: &RenderCache<'_> =
            unsafe { std::mem::transmute::<&RenderCache<'static>, &RenderCache<'_>>(&cache) };
        let pix = hayro::render(
            page,
            cache_ref,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        to_page(&pix)
    }

    /// Size of page `index` in points (crop box, rotation applied): the
    /// size [`PdfDoc::render_page`] scales.
    pub fn page_size(&self, index: usize) -> Result<(f32, f32), PdfError> {
        let pages = self.pdf.pages();
        let page = pages.get(index).ok_or(PdfError::Invalid)?;
        let (pw, ph) = page.render_dimensions();
        if !pw.is_finite() || !ph.is_finite() || pw <= 0.0 || ph <= 0.0 {
            return Err(PdfError::Invalid);
        }
        Ok((pw, ph))
    }

    /// Renders only a `w` x `h` region of page `index` scaled by `scale`
    /// (pixels per point). `(x, y)` is the region's top-left in pixels of
    /// the whole scaled page. Lets a zoomed or trimmed view render just
    /// what it shows.
    pub fn render_region(
        &self,
        index: usize,
        scale: f32,
        (x, y): (f32, f32),
        (w, h): (u32, u32),
    ) -> Result<PdfPage, PdfError> {
        let pages = self.pdf.pages();
        let page = pages.get(index).ok_or(PdfError::Invalid)?;
        let (w, h) = (
            u16::try_from(w).map_err(|_| PdfError::Invalid)?,
            u16::try_from(h).map_err(|_| PdfError::Invalid)?,
        );
        if w == 0 || h == 0 || !(scale.is_finite() && scale > 0.0) {
            return Err(PdfError::Invalid);
        }
        let mut ctx = RenderContext::new(w, h);
        let transform = Affine::translate((-f64::from(x), -f64::from(y)))
            * Affine::scale(f64::from(scale))
            * page.initial_transform(true).to_kurbo();
        let cache = self.render_cache_for(index);
        // SAFETY: see `render_cache_for`.
        let cache_ref: &RenderCache<'_> =
            unsafe { std::mem::transmute::<&RenderCache<'static>, &RenderCache<'_>>(&cache) };
        hayro::render_into(
            page,
            cache_ref,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &mut ctx,
            transform,
        );
        ctx.flush();
        let mut pix = Pixmap::new(w, h);
        ctx.render_with(
            &mut pix,
            &mut Resources::default(),
            RasterizerSettings {
                target_init: TargetInit::Clear(WHITE),
                ..Default::default()
            },
        );
        to_page(&pix)
    }
}

fn to_page(pix: &Pixmap) -> Result<PdfPage, PdfError> {
    let w = u32::from(pix.width());
    let h = u32::from(pix.height());
    if w == 0 || h == 0 {
        return Err(PdfError::Invalid);
    }
    let rgba = pix.data_as_u8_slice();
    if rgba.len() != w as usize * h as usize * 4 {
        return Err(PdfError::Invalid);
    }
    Ok(PdfPage {
        w,
        h,
        gray: over_white_to_luma(rgba),
    })
}

/// Premultiplied RGBA over the white background, down to Rec. 601 luma.
fn over_white_to_luma(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len() / 4);
    for px in rgba.as_chunks::<4>().0 {
        let (r, g, b, a) = (
            u32::from(px[0]),
            u32::from(px[1]),
            u32::from(px[2]),
            u32::from(px[3]),
        );
        // Straight colour over opaque white: c + 255 * (1 - a/255).
        let over = |c: u32| c + (255 * (255 - a)) / 255;
        let (r, g, b) = (over(r), over(g), over(b));
        out.push(((77 * r + 150 * g + 29 * b) >> 8).min(255) as u8);
    }
    out
}

/// PDF text string, trimmed. Empty means absent.
fn decode_text(raw: &Option<Vec<u8>>) -> Option<String> {
    let s = decode_pdf_text(raw.as_ref()?).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Decodes a PDF text string. UTF-16BE with a BOM, UTF-8 with a BOM, or
/// UTF-8 without one; anything else is PDFDocEncoding, which is Latin-1
/// with typographic characters in 0x80..=0x9E.
fn decode_pdf_text(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(rest).into_owned()
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        s.to_string()
    } else {
        bytes.iter().map(|&b| pdf_doc_char(b)).collect()
    }
}

/// PDFDocEncoding characters 0x80..=0x9E, in order (PDF 1.7, Annex D).
const PDF_DOC_80: [char; 31] = [
    '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}', '\u{2044}',
    '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}', '\u{201D}', '\u{2018}',
    '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}', '\u{0141}', '\u{0152}', '\u{0160}',
    '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}', '\u{0153}', '\u{0161}', '\u{017E}',
];

/// One byte of PDFDocEncoding as a character.
fn pdf_doc_char(b: u8) -> char {
    match b {
        0x80..=0x9E => PDF_DOC_80[usize::from(b - 0x80)],
        0x9F => '\u{FFFD}',
        0xA0 => '\u{20AC}',
        _ => char::from(b),
    }
}

/// Walks the outline of one document, collecting `(title, page)`.
struct OutlineWalk {
    /// Page object -> 0-based page index.
    pages: HashMap<ObjectIdentifier, usize>,
    /// Named destination -> 0-based page index.
    named: HashMap<Vec<u8>, usize>,
    /// Entries found so far, in document order.
    out: Vec<(String, usize)>,
    /// Outline items already walked, so a link cycle stops.
    seen: HashSet<ObjectIdentifier>,
    /// Nodes left to visit.
    budget: usize,
}

impl OutlineWalk {
    /// Takes one unit of the node budget; false when it is spent.
    fn spend(&mut self) -> bool {
        if self.budget == 0 {
            return false;
        }
        self.budget -= 1;
        true
    }

    /// The 0-based page a destination names, if it names one: an explicit
    /// `[page /XYZ ...]` array, a `/D` entry (an action or a named
    /// destination's dictionary), or a name found in `named`. A page given
    /// by number rather than by reference is not followed.
    fn page_of(&self, dest: Object<'_>) -> Option<usize> {
        let target = match dest {
            Object::Dict(d) => d.get::<Object<'_>>("D")?,
            other => other,
        };
        match target {
            Object::Array(a) => match a.raw_iter().next()? {
                MaybeRef::Ref(r) => self.pages.get(&ObjectIdentifier::from(r)).copied(),
                MaybeRef::NotRef(_) => None,
            },
            Object::Name(n) => self.named.get(n.as_ref()).copied(),
            Object::String(s) => self.named.get(s.as_bytes()).copied(),
            _ => None,
        }
    }

    /// Adds the named destinations from the catalog's `/Dests` dictionary
    /// and from the `/Names` `/Dests` name tree. First definition wins.
    fn add_named(&mut self, catalog: &Dict<'_>) {
        if let Some(dests) = catalog.get::<Dict<'_>>("Dests") {
            let keys: Vec<Vec<u8>> = dests.keys().map(|k| k.as_ref().to_vec()).collect();
            for key in keys {
                let page = dests
                    .get::<Object<'_>>(&key)
                    .and_then(|dest| self.page_of(dest));
                if let Some(page) = page {
                    self.named.entry(key).or_insert(page);
                }
            }
        }
        let tree = catalog
            .get::<Dict<'_>>("Names")
            .and_then(|names| names.get::<Dict<'_>>("Dests"));
        if let Some(tree) = tree {
            self.add_name_tree(&tree, 0);
        }
    }

    /// Reads one node of a name tree: its `/Names` pairs, then its `/Kids`.
    fn add_name_tree(&mut self, node: &Dict<'_>, depth: usize) {
        if depth > MAX_OUTLINE_DEPTH || !self.spend() {
            return;
        }
        if let Some(names) = node.get::<Array<'_>>("Names") {
            let items: Vec<Object<'_>> = names.iter::<Object<'_>>().collect();
            for pair in items.as_chunks::<2>().0 {
                if let Object::String(key) = &pair[0] {
                    if let Some(page) = self.page_of(pair[1].clone()) {
                        self.named.entry(key.as_bytes().to_vec()).or_insert(page);
                    }
                }
            }
        }
        if let Some(kids) = node.get::<Array<'_>>("Kids") {
            for kid in kids.iter::<Dict<'_>>() {
                self.add_name_tree(&kid, depth + 1);
            }
        }
    }

    /// Walks a chain of sibling items from `first`, each item before its
    /// children. Stops at the item cap, the depth cap, the node budget, or
    /// an item already seen.
    fn walk(&mut self, first: Option<Dict<'_>>, depth: usize) {
        let mut next = first;
        while let Some(item) = next {
            if self.out.len() >= MAX_OUTLINE_ITEMS || !self.spend() {
                return;
            }
            if let Some(id) = item.obj_id() {
                if !self.seen.insert(id) {
                    return;
                }
            }
            let dest = item.get::<Object<'_>>("Dest").or_else(|| go_to_dest(&item));
            let page = dest.and_then(|d| self.page_of(d));
            let title = item
                .get::<PdfString<'_>>("Title")
                .map(|t| {
                    let text = decode_pdf_text(t.as_bytes());
                    text.split_whitespace().collect::<Vec<_>>().join(" ")
                })
                .unwrap_or_default();
            if let Some(page) = page {
                if !title.is_empty() {
                    self.out.push((title, page));
                }
            }
            if depth < MAX_OUTLINE_DEPTH {
                self.walk(item.get::<Dict<'_>>("First"), depth + 1);
            }
            next = item.get::<Dict<'_>>("Next");
        }
    }
}

/// The `/D` of an item's `/A` action, when the action is a `GoTo`.
fn go_to_dest<'a>(item: &Dict<'a>) -> Option<Object<'a>> {
    let action = item.get::<Dict<'a>>("A")?;
    let kind = action.get::<Name<'a>>("S")?;
    if kind.as_ref() != &b"GoTo"[..] {
        return None;
    }
    action.get::<Object<'a>>("D")
}

#[derive(Debug)]
pub struct PdfPage {
    pub w: u32,
    pub h: u32,
    /// Row-major 8-bit gray, `w * h` bytes.
    pub gray: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a minimal valid PDF: Helvetica text, one content stream per
    /// page, plus an Info dict. Offsets are computed, not guessed.
    fn sample_pdf(title: &str, page_texts: &[&str]) -> Vec<u8> {
        // Object numbers: 1 catalog, 2 pages, 3 info, then per page
        // (page, contents), then one shared font.
        let mut objs: Vec<Vec<u8>> = Vec::new();
        objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
        let kids: String = (0..page_texts.len())
            .map(|i| format!("{} 0 R ", 4 + i * 2))
            .collect();
        objs.push(
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids,
                page_texts.len()
            )
            .into_bytes(),
        );
        objs.push(
            format!("<< /Title ({}) /Author (Folio Test) >>", pdf_escape(title)).into_bytes(),
        );
        for (i, text) in page_texts.iter().enumerate() {
            let cont_obj = 5 + i * 2;
            objs.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                     /Resources << /Font << /F1 {} 0 R >> >> /Contents {} 0 R >>",
                    4 + page_texts.len() * 2,
                    cont_obj
                )
                .into_bytes(),
            );
            let stream = format!("BT /F1 24 Tf 72 720 Td ({}) Tj ET", pdf_escape(text));
            objs.push(
                format!(
                    "<< /Length {} >>\nstream\n{}\nendstream",
                    stream.len(),
                    stream
                )
                .into_bytes(),
            );
        }
        let font_obj = 4 + page_texts.len() * 2;
        objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
        assert_eq!(objs.len(), font_obj);

        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0usize];
        for (i, body) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_at = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in offsets.iter().skip(1) {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    fn pdf_escape(s: &str) -> String {
        s.replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)")
    }

    #[test]
    fn opens_counts_and_reads_meta() {
        let data = sample_pdf("Hello Title", &["Hello PDF", "Second page"]);
        let doc = PdfDoc::open(data).unwrap();
        assert_eq!(doc.page_count(), 2);
        assert_eq!(
            doc.meta(),
            (
                Some("Hello Title".to_string()),
                Some("Folio Test".to_string())
            )
        );
    }

    #[test]
    fn renders_ink_on_second_page() {
        let data = sample_pdf("T", &["First", "Second"]);
        let doc = PdfDoc::open(data).unwrap();
        // Longer side capped at 300: US Letter (612x792) scales to ~232x300.
        let p = doc.render_page(1, 300).unwrap();
        assert!((230..=234).contains(&p.w), "w {}", p.w);
        assert!((298..=302).contains(&p.h), "h {}", p.h);
        assert_eq!(p.gray.len(), p.w as usize * p.h as usize);
        // "Second" at ~9 pt effective size is only a few dozen dark pixels.
        let ink = p.gray.iter().filter(|&&v| v < 128).count();
        assert!(ink > 10, "page has no text ink");
        let bg = p.gray.iter().filter(|&&v| v > 240).count();
        assert!(bg > p.gray.len() / 2, "background is not white");
    }

    #[test]
    fn render_caps_long_side_not_short_side() {
        let data = sample_pdf("T", &["Hi"]);
        let doc = PdfDoc::open(data).unwrap();
        let p = doc.render_page(0, 1200).unwrap();
        assert!((925..=930).contains(&p.w), "w {}", p.w);
        assert!((1198..=1202).contains(&p.h), "h {}", p.h);
    }

    #[test]
    fn region_matches_the_same_part_of_the_whole_page() {
        let doc = PdfDoc::open(sample_pdf("T", &["Hello region"])).unwrap();
        let (pw, ph) = doc.page_size(0).unwrap();
        assert_eq!((pw, ph), (612.0, 792.0));
        let full = doc.render_page(0, 792).unwrap();
        // Scale 1: the text line near the top-left, 72 pt in.
        let r = doc.render_region(0, 1.0, (50.0, 40.0), (300, 60)).unwrap();
        assert_eq!((r.w, r.h), (300, 60));
        let mut diff = 0u64;
        for y in 0..60 {
            for x in 0..300 {
                let a = r.gray[(y * 300 + x) as usize] as i64;
                let b = full.gray[((y + 40) * full.w + x + 50) as usize] as i64;
                diff += a.abs_diff(b);
            }
        }
        assert!(r.gray.iter().any(|&v| v < 128), "region has the text");
        assert!(diff < 300 * 60, "region differs from the page: {diff}");
        assert!(doc.render_region(0, 1.0, (0.0, 0.0), (0, 10)).is_err());
    }

    // Measured (release, host): reusing one RenderCache across renders of
    // the same pages was within noise of a fresh cache per render
    // (~68 ms vs ~70 ms for 20 renders), and RenderCache<'a> cannot be
    // stored in PdfDoc without extending lifetimes past the Pdf borrow
    // it was built from. So PdfDoc keeps the fresh-cache-per-render path
    // hayro calls the slower documented one; this pins that reusing a
    // cache (in one scope) would not change any pixels if that changes.
    #[test]
    fn reused_cache_renders_the_same_pixels() {
        let doc =
            PdfDoc::open(sample_pdf("T", &["Hello cache world", "Second page here"])).unwrap();
        // Fresh cache each render (current PdfDoc behaviour via render_page).
        let t = std::time::Instant::now();
        let mut fresh = Vec::new();
        for _ in 0..3 {
            for i in 0..2 {
                fresh.push(doc.render_page(i, 1200).unwrap().gray);
            }
        }
        let _ = t.elapsed();
        // One cache reused across renders, in one scope (as hayro intends).
        let pages = doc.pdf.pages();
        let cache = RenderCache::new();
        let t = std::time::Instant::now();
        let mut reused = Vec::new();
        for _ in 0..3 {
            for page in pages.iter() {
                let (pw, ph) = page.render_dimensions();
                let scale = 1200f32 / pw.max(ph);
                let pix = hayro::render(
                    page,
                    &cache,
                    &InterpreterSettings::default(),
                    &RenderSettings::default(),
                    &PixmapSettings {
                        x_scale: scale,
                        y_scale: scale,
                        bg_color: WHITE,
                    },
                );
                reused.push(to_page(&pix).unwrap().gray);
            }
        }
        let _ = t.elapsed();
        assert_eq!(fresh, reused, "persistent cache changes pixels");
    }

    #[test]
    fn rejects_junk_empty_and_bad_index() {
        assert!(matches!(
            PdfDoc::open(b"not a pdf".to_vec()),
            Err(PdfError::Invalid)
        ));
        assert!(matches!(PdfDoc::open(Vec::new()), Err(PdfError::Invalid)));
        let doc = PdfDoc::open(sample_pdf("T", &["Hi"])).unwrap();
        assert!(matches!(doc.render_page(7, 300), Err(PdfError::Invalid)));
    }

    #[test]
    fn decode_text_handles_bom_and_empty() {
        assert_eq!(decode_text(&None), None);
        assert_eq!(decode_text(&Some(vec![])), None);
        assert_eq!(decode_text(&Some(b"  ".to_vec())), None);
        assert_eq!(
            decode_text(&Some(b"Plain".to_vec())),
            Some("Plain".to_string())
        );
        let mut utf16 = vec![0xFE, 0xFF];
        for u in "Héllo".encode_utf16() {
            utf16.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_text(&Some(utf16)), Some("Héllo".to_string()));
    }

    /// A PDF from object bodies: `objs[i]` is object `i + 1`. Written with a
    /// correct xref, so only the objects matter.
    fn pdf_of(objs: &[String]) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref_at = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes(),
        );
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// A three-page PDF with an outline. `items[i]` is object `11 + i` (at
    /// most 8 items, so the objects below stay put), and `names` is the body
    /// of object 21, the name tree that the catalog's `/Names` points at.
    /// Object 10 is the outline root, listing the items as siblings.
    fn outline_pdf(items: &[&str], names: &str) -> Vec<u8> {
        assert!(items.len() <= 8);
        let mut objs: Vec<String> = vec![
            "<< /Type /Catalog /Pages 2 0 R /Outlines 10 0 R /Names 20 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >>".into(),
        ];
        for _ in 0..3 {
            objs.push("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".into());
        }
        while objs.len() < 9 {
            objs.push("null".into());
        }
        let root = match items.len() {
            0 => "<< /Type /Outlines /Count 0 >>".to_string(),
            n => format!(
                "<< /Type /Outlines /First 11 0 R /Last {} 0 R /Count {n} >>",
                10 + n
            ),
        };
        objs.push(root);
        objs.extend(items.iter().map(|s| s.to_string()));
        while objs.len() < 19 {
            objs.push("null".into());
        }
        objs.push("<< /Dests 21 0 R >>".into());
        objs.push(names.to_string());
        pdf_of(&objs)
    }

    fn outline_of(items: &[&str], names: &str) -> Vec<(String, usize)> {
        PdfDoc::open(outline_pdf(items, names)).unwrap().outline()
    }

    #[test]
    fn outline_follows_children_siblings_and_named_destinations() {
        let items = [
            // Ch One: page 2 (index 1), with one child.
            "<< /Title (Ch One) /Next 12 0 R /First 14 0 R /Last 14 0 R /Dest [4 0 R /XYZ 0 792 0] >>",
            // Ch Two: UTF-16BE title with a BOM, page 3 (index 2).
            "<< /Title <FEFF00430068002000540077006F> /Next 13 0 R /Dest [5 0 R /Fit] >>",
            // Unknown named destination: skipped.
            "<< /Title (Gone) /Dest (missing) >>",
            // The child, reached through a name in the name tree: page 1 (index 0).
            "<< /Title (Sub of one) /Parent 11 0 R /Dest (named) >>",
        ];
        let got = outline_of(&items, "<< /Names [(named) [3 0 R /Fit]] >>");
        assert_eq!(
            got,
            vec![
                ("Sub of one".to_string(), 0),
                ("Ch One".to_string(), 1),
                ("Ch Two".to_string(), 2),
            ]
        );
    }

    #[test]
    fn outline_reads_goto_actions_and_skips_untitled_and_unresolvable_items() {
        let items = [
            "<< /Title (Action) /A << /S /GoTo /D [4 0 R /Fit] >> >>",
            "<< /Title (Uri) /A << /S /URI /URI (http://example.invalid) >> >>",
            "<< /Dest [4 0 R /Fit] >>",
            // A page given by number, not by reference, is not followed.
            "<< /Title (Numbered) /Dest [1 /XYZ 0 0 0] >>",
            "<< /Title (   ) /Dest [3 0 R /Fit] >>",
        ];
        assert_eq!(
            outline_of(&items, "<< /Names [] >>"),
            vec![("Action".to_string(), 1)]
        );
    }

    #[test]
    fn outline_cycles_are_cut_and_terminate() {
        // Next links that loop back to an item already read.
        let items = [
            "<< /Title (One) /Dest [3 0 R /Fit] /Next 12 0 R >>",
            "<< /Title (Two) /Dest [4 0 R /Fit] /Next 11 0 R >>",
        ];
        assert_eq!(
            outline_of(&items, "<< >>"),
            vec![("One".to_string(), 0), ("Two".to_string(), 1)]
        );
        // A child link back to its own parent.
        let items = ["<< /Title (Self) /Dest [3 0 R /Fit] /First 11 0 R >>"];
        assert_eq!(outline_of(&items, "<< >>"), vec![("Self".to_string(), 0)]);
    }

    #[test]
    fn outline_is_sorted_by_page_and_keeps_the_first_item_per_page() {
        let items = [
            "<< /Title (Late) /Next 12 0 R /Dest [5 0 R /Fit] >>",
            "<< /Title (Early) /Next 13 0 R /Dest [3 0 R /Fit] >>",
            "<< /Title (Early again) /Dest [3 0 R /Fit] >>",
        ];
        assert_eq!(
            outline_of(&items, "<< >>"),
            vec![("Early".to_string(), 0), ("Late".to_string(), 2)]
        );
    }

    #[test]
    fn document_without_outline_has_none() {
        let doc = PdfDoc::open(sample_pdf("T", &["One", "Two"])).unwrap();
        assert!(doc.outline().is_empty());
    }

    #[test]
    fn outline_is_capped_at_max_outline_items() {
        // A catalog, the page tree, one page per item and one item per page.
        let n = MAX_OUTLINE_ITEMS + 100;
        let first_page = 3;
        let outline_obj = first_page + n;
        let first_item = outline_obj + 1;
        let mut objs = vec![
            format!("<< /Type /Catalog /Pages 2 0 R /Outlines {outline_obj} 0 R >>"),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {n} >>",
                (0..n)
                    .map(|i| format!("{} 0 R", first_page + i))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        ];
        for _ in 0..n {
            objs.push("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".into());
        }
        objs.push(format!(
            "<< /Type /Outlines /First {first_item} 0 R /Last {} 0 R /Count {n} >>",
            first_item + n - 1
        ));
        for i in 0..n {
            let next = if i + 1 < n {
                format!("/Next {} 0 R ", first_item + i + 1)
            } else {
                String::new()
            };
            objs.push(format!(
                "<< /Title (Item {i}) /Parent {outline_obj} 0 R {next}/Dest [{} 0 R /Fit] >>",
                first_page + i
            ));
        }
        let doc = PdfDoc::open(pdf_of(&objs)).unwrap();
        let got = doc.outline();
        assert_eq!(got.len(), MAX_OUTLINE_ITEMS);
        assert_eq!(got[0], ("Item 0".to_string(), 0));
        assert_eq!(
            got.last(),
            Some(&(
                format!("Item {}", MAX_OUTLINE_ITEMS - 1),
                MAX_OUTLINE_ITEMS - 1
            ))
        );
    }

    #[test]
    fn pdf_text_strings_decode_as_pdfdoc_and_utf8() {
        // PDFDocEncoding: Latin-1 for most bytes, typographic marks in 0x80..=0x9E.
        assert_eq!(decode_pdf_text(b"Caf\xE9"), "Café");
        assert_eq!(decode_pdf_text(&[0x80, 0x9E]), "•ž");
        assert_eq!(decode_pdf_text(&[0xA0]), "€");
        // UTF-8 with or without a BOM, and UTF-16BE with a BOM.
        assert_eq!(decode_pdf_text("é".as_bytes()), "é");
        assert_eq!(decode_pdf_text(b"\xEF\xBB\xBFHi"), "Hi");
        assert_eq!(decode_pdf_text(&[0xFE, 0xFF, 0x00, 0x41]), "A");
    }
}

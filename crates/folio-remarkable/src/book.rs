//! Opening books (EPUB, Markdown, text, PDF) and decoding their images.
//!
//! The text formats keep the same decode limits as the Kindle opener.
//! PDFs are opened through `folio-pdf` and handed to `pdf_reader`;
//! this module only carries the opened document (see `into_pdf`).
//! Every public fallible entry point is wrapped in `catch_unwind` by
//! the caller-visible helpers here as a last line of defence: a bad
//! file shows a message, never a panic, never a crash.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use folio_doc::{Block, Chapter, Meta};
use folio_layout::{GrayImage, ImageSource};
use folio_parse::{markdown, Epub};

/// Largest text file read whole (10 MiB, as on the Kindle).
pub const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;
/// Largest encoded image read from a Markdown folder.
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Images with more pixels than this are refused before decoding.
const MAX_PIXELS: u64 = 12_000_000;
/// Largest side, and most bytes the decoder may allocate at once.
const MAX_SIDE: u32 = 8000;
const MAX_DECODE_ALLOC: u64 = 48 * 1024 * 1024;
/// Decoded images are shrunk to fit this box (the reMarkable page is
/// 1404 px wide, so the Kindle's 600x800 box would be needlessly small).
const MAX_W: u32 = 1348;
const MAX_H: u32 = 1600;
/// Total fitted-image pixels bytes kept decoded in a `Book`.
pub const IMAGE_CACHE_BYTES: usize = 32 * 1024 * 1024;
/// Cap on remembered entries (loaded images and failures together).
const IMAGE_CACHE_MAX_ENTRIES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Epub,
    Md,
    Txt,
    Pdf,
}

enum Store {
    Epub(Epub<BufReader<File>>),
    Pdf(folio_pdf::Pdf),
    Md {
        chapter: Rc<Chapter>,
        root: PathBuf,
        dir_rel: String,
    },
    Txt {
        chapter: Rc<Chapter>,
    },
}

pub struct Book {
    pub rel: String,
    pub format: Format,
    pub title: String,
    pub author: Option<String>,
    name: String,
    store: Store,
    /// Fitted images by resolved src; `None` = remembered failure.
    /// Front of `img_order` is least recently used.
    img_cache: HashMap<String, Option<GrayImage>>,
    img_order: Vec<String>,
    img_bytes: usize,
    /// Fitted sizes, kept even after pixel eviction.
    img_sizes: HashMap<String, (u32, u32)>,
    decodes: usize,
    chapters_read: usize,
}

impl Book {
    /// Opens `books_dir/rel` (a file, or a folder holding one Markdown
    /// book). Panics from a parser are caught and reported as an error
    /// string instead.
    pub fn open_safe(books_dir: &Path, rel: &str) -> Result<Book, String> {
        match catch_unwind(AssertUnwindSafe(|| Book::open(books_dir, rel))) {
            Ok(r) => r,
            Err(_) => Err(format!("Can't open {rel}: the file is damaged.")),
        }
    }

    fn open(books_dir: &Path, rel: &str) -> Result<Book, String> {
        let path = books_dir.join(rel);
        let name = display_name(rel);
        let meta = fs::metadata(&path).map_err(|e| format!("Can't read {name}: {e}."))?;
        if meta.is_dir() {
            return open_folder(books_dir, rel, &name);
        }
        let ext = extension(rel);
        if meta.len() == 0 && matches!(ext.as_str(), "epub" | "md" | "txt" | "pdf") {
            return Err(format!("Can't open {name}: the file is empty."));
        }
        match ext.as_str() {
            "epub" => open_epub(&path, rel, &name),
            "md" => {
                let dir_rel = parent_rel(rel);
                md_book(books_dir, rel, &path, dir_rel, &name, stem(rel))
            }
            "txt" => open_txt(&path, rel, &name),
            "pdf" => open_pdf(&path, rel, &name),
            _ => Err("Only .epub, .md, .txt and .pdf books.".to_string()),
        }
    }

    pub fn spine_len(&self) -> usize {
        match &self.store {
            Store::Epub(ep) => ep.spine_len(),
            Store::Pdf(p) => p.page_count(),
            Store::Md { .. } | Store::Txt { .. } => 1,
        }
    }

    /// Moves the opened PDF out of the book (for `pdf_reader`).
    /// `None` for the text formats.
    pub fn into_pdf(self) -> Option<folio_pdf::Pdf> {
        match self.store {
            Store::Pdf(p) => Some(p),
            _ => None,
        }
    }

    /// TOC label for spine item `i` (EPUB nav/NCX), when the book has one.
    pub fn chapter_title(&self, i: usize) -> Option<String> {
        match &self.store {
            Store::Epub(ep) => ep.chapter_title(i),
            _ => None,
        }
    }

    /// The table of contents, in document order; empty when there is none.
    pub fn toc(&self) -> Vec<folio_parse::epub::TocItem> {
        match &self.store {
            Store::Epub(ep) => ep.toc(),
            _ => Vec::new(),
        }
    }

    /// Rough length of every chapter, known without reading any.
    pub fn spine_sizes(&self) -> Vec<u64> {
        match &self.store {
            Store::Epub(ep) => ep.spine_sizes(),
            _ => vec![1; self.spine_len()],
        }
    }

    /// How many chapters were read (tests: opening must not read all).
    pub fn chapters_read(&self) -> usize {
        self.chapters_read
    }

    /// Chapter `i`, panic-safe. Markdown/text return their one chapter
    /// for any index (clamped by the caller).
    pub fn chapter_safe(&mut self, i: usize) -> Result<Rc<Chapter>, String> {
        self.chapters_read += 1;
        let name = self.name.clone();
        match catch_unwind(AssertUnwindSafe(|| self.chapter_inner(i))) {
            Ok(r) => r.map_err(|e| format!("Can't read {name}: {e}.")),
            Err(_) => Err(format!("Can't read {name}: the file is damaged.")),
        }
    }

    fn chapter_inner(&mut self, i: usize) -> Result<Rc<Chapter>, String> {
        match &mut self.store {
            Store::Epub(ep) => ep.chapter(i).map(Rc::new).map_err(|e| e.to_string()),
            Store::Md { chapter, .. } | Store::Txt { chapter } => Ok(chapter.clone()),
            Store::Pdf(_) => Err("a PDF book has no text chapters".to_string()),
        }
    }

    /// Image loader for layout. Borrows the book mutably.
    pub fn images(&mut self) -> BookImages<'_> {
        BookImages { book: self }
    }

    /// The book's cover image, the source for `art::store::make`: an EPUB's
    /// named cover at its own size, a PDF's first page (its real shape, wide
    /// or tall) drawn to fit `w` x `h`, else a Markdown book's first large
    /// picture. `None` for text books and for any damaged, encrypted or
    /// failing file (the caller generates a cover).
    pub fn cover_source(&mut self, w: u32, h: u32) -> Option<GrayImage> {
        match &mut self.store {
            Store::Epub(ep) => {
                let src = ep.cover_path()?;
                self.images().load(&src)
            }
            Store::Pdf(pdf) => {
                // First page through folio-pdf, panic-safe: a damaged
                // or encrypted PDF has already failed to open, and a
                // render failure is just "no cover".
                let rendered = catch_unwind(AssertUnwindSafe(|| pdf.small(0, w, h)));
                match rendered {
                    Ok(Ok(img)) if img.w > 0 && img.h > 0 => Some(img),
                    _ => None,
                }
            }
            Store::Md { .. } => {
                let ch = self.chapter_safe(0).ok()?;
                for b in &ch.blocks {
                    if let Block::Image { src, .. } = b {
                        if let Some(img) = self.images().load(src) {
                            if img.w.max(img.h) > 240 {
                                return Some(img);
                            }
                        }
                    }
                }
                None
            }
            Store::Txt { .. } => None,
        }
    }

    /// How many images were actually decoded (cache misses). Tests
    /// use it to prove layout does not re-decode.
    pub fn decode_count(&self) -> usize {
        self.decodes
    }

    /// Remembered fitted size for `src`, if it ever loaded.
    pub fn image_size(&self, src: &str) -> Option<(u32, u32)> {
        self.img_sizes.get(src).copied()
    }

    fn image_cached(&mut self, src: &str) -> Option<Option<GrayImage>> {
        let img = self.img_cache.get(src)?.clone();
        // Refresh recency.
        if let Some(pos) = self.img_order.iter().position(|s| s == src) {
            let key = self.img_order.remove(pos);
            self.img_order.push(key);
        }
        Some(img)
    }

    fn image_store(&mut self, src: &str, img: Option<GrayImage>) {
        if let Some((w, h)) = img.as_ref().map(|g| (g.w, g.h)) {
            self.img_sizes.insert(src.to_string(), (w, h));
        }
        if let Some(old) = self.img_cache.insert(src.to_string(), img.clone()) {
            if let Some(g) = old {
                self.img_bytes -= (g.w as usize) * (g.h as usize);
            }
            self.img_order.retain(|s| s != src);
        }
        if let Some(g) = &img {
            self.img_bytes += (g.w as usize) * (g.h as usize);
        }
        self.img_order.push(src.to_string());
        // Evict least-recently used (never the entry just stored)
        // until inside the byte and entry bounds. Sizes survive.
        while self.img_bytes > IMAGE_CACHE_BYTES || self.img_order.len() > IMAGE_CACHE_MAX_ENTRIES {
            let Some(front) = self.img_order.first().cloned() else {
                break;
            };
            if front == src {
                break;
            }
            self.img_order.remove(0);
            if let Some(Some(g)) = self.img_cache.remove(&front) {
                self.img_bytes -= (g.w as usize) * (g.h as usize);
            }
        }
    }

    fn decode_fresh(&mut self, bytes: &[u8]) -> Option<GrayImage> {
        self.decodes += 1;
        decode(bytes)
    }

    fn image_bytes(&mut self, src: &str) -> Option<Vec<u8>> {
        match &mut self.store {
            Store::Epub(ep) => ep.read_resource(src).ok(),
            Store::Md { root, dir_rel, .. } => {
                let rel = markdown::resolve_image(dir_rel, src)?;
                let path = root.join(rel);
                if fs::metadata(&path).ok()?.len() > MAX_IMAGE_BYTES {
                    return None;
                }
                fs::read(path).ok()
            }
            Store::Txt { .. } | Store::Pdf(_) => None,
        }
    }
}

fn open_pdf(path: &Path, rel: &str, name: &str) -> Result<Book, String> {
    let pdf = folio_pdf::Pdf::open(path).map_err(|e| match e {
        folio_pdf::Error::Password => format!("Can't open {name}: it needs a password."),
        folio_pdf::Error::Empty => format!("Can't open {name}: the file is empty."),
        folio_pdf::Error::TooLarge(_) => format!("Can't open {name}: the file is too large."),
        folio_pdf::Error::Io(e) => format!("Can't read {name}: {e}."),
        folio_pdf::Error::Cancelled => format!("Can't open {name}: stopped."),
        folio_pdf::Error::Damaged(d) => {
            format!("Can't open {name} ({d}): the file is damaged.")
        }
        folio_pdf::Error::InvalidArgument(d) => {
            format!("Can't open {name} ({d}): the file is damaged.")
        }
    })?;
    let title = own_title(pdf.title().map(str::to_string)).unwrap_or_else(|| stem(rel));
    let author = nonempty(pdf.author().map(str::to_string));
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Pdf,
        title,
        author,
        name: name.to_string(),
        store: Store::Pdf(pdf),
        img_cache: HashMap::new(),
        img_order: Vec::new(),
        img_bytes: 0,
        img_sizes: HashMap::new(),
        decodes: 0,
        chapters_read: 0,
    })
}

/// The title a file gives itself, unless it says nothing.
fn own_title(title: Option<String>) -> Option<String> {
    nonempty(title).filter(|t| !junk_title(t))
}

/// A title that is no title: a file name, or what a program writes when
/// nobody gave one. The name of the file says more. A real title that ends
/// like a file name is rare enough to lose.
pub fn junk_title(title: &str) -> bool {
    let t = title.trim();
    let path = t.contains('\\') || t.contains('/') && !t.contains(' ');
    if path || !t.chars().any(char::is_alphanumeric) {
        return true;
    }
    let t = t.to_lowercase();
    if t.starts_with("microsoft ") && t.contains(" - ") {
        return true;
    }
    // "Untitled-1", "Document 2", "(Untitled)".
    let bare = t.trim_matches(|c: char| !c.is_alphabetic());
    if !t.starts_with(|c: char| c.is_numeric())
        && [
            "untitled",
            "untitled document",
            "no title",
            "unnamed",
            "document",
            "doc",
            "presentation",
            "powerpoint presentation",
            "slide",
            "workbook",
            "title",
            "pdf",
            "scan",
            "print",
        ]
        .contains(&bare)
    {
        return true;
    }
    [
        ".epub", ".pdf", ".md", ".txt", ".html", ".htm", ".xhtml", ".mobi", ".azw", ".azw3",
        ".cbz", ".zip", ".doc", ".docx", ".rtf", ".odt", ".pages", ".djvu", ".ppt", ".pptx",
        ".xls", ".xlsx", ".indd", ".qxd", ".qxp", ".pub", ".tex", ".dvi", ".ps", ".cdr", ".ai",
        ".psd", ".jpg", ".jpeg", ".png", ".tif", ".tiff",
    ]
    .iter()
    .any(|ext| t.ends_with(ext))
}

pub struct BookImages<'a> {
    book: &'a mut Book,
}

impl ImageSource for BookImages<'_> {
    fn load(&mut self, src: &str) -> Option<GrayImage> {
        // Whole-chapter pagination and font changes re-ask for the
        // same images; serve the fitted decode (or the remembered
        // failure) instead of decoding again.
        if let Some(cached) = self.book.image_cached(src) {
            return cached;
        }
        let loaded = match self.book.image_bytes(src) {
            Some(bytes) => self.book.decode_fresh(&bytes),
            None => None,
        };
        self.book.image_store(src, loaded.clone());
        loaded
    }
}

fn open_epub(path: &Path, rel: &str, name: &str) -> Result<Book, String> {
    let file = BufReader::new(File::open(path).map_err(|e| format!("Can't read {name}: {e}."))?);
    let epub = Epub::open(file).map_err(|e| match e {
        folio_parse::Error::Drm => "Can't open: this book has DRM.".to_string(),
        folio_parse::Error::Damaged(d) => format!("Can't open {name} ({d}): file is damaged."),
        folio_parse::Error::Io(e) => format!("Can't read {name}: {e}."),
        folio_parse::Error::TooLarge => format!("Can't open {name}: file is too large."),
    })?;
    let meta: Meta = epub.meta();
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Epub,
        title: own_title(meta.title).unwrap_or_else(|| stem(rel)),
        author: nonempty(meta.author),
        name: name.to_string(),
        store: Store::Epub(epub),
        img_cache: HashMap::new(),
        img_order: Vec::new(),
        img_bytes: 0,
        img_sizes: HashMap::new(),
        decodes: 0,
        chapters_read: 0,
    })
}

fn md_book(
    books_dir: &Path,
    rel: &str,
    md_path: &Path,
    dir_rel: String,
    name: &str,
    fallback: String,
) -> Result<Book, String> {
    let bytes = read_capped(md_path, name)?;
    let (text, replaced) = folio_doc::decode_utf8(&bytes);
    let (meta, mut chapter) = markdown::parse(&text);
    for at in &mut chapter.byte_offsets {
        *at = folio_doc::source_offset(&replaced, *at);
    }
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Md,
        title: own_title(meta.title).unwrap_or(fallback),
        author: nonempty(meta.author),
        name: name.to_string(),
        store: Store::Md {
            chapter: Rc::new(chapter),
            root: books_dir.to_path_buf(),
            dir_rel,
        },
        img_cache: HashMap::new(),
        img_order: Vec::new(),
        img_bytes: 0,
        img_sizes: HashMap::new(),
        decodes: 0,
        chapters_read: 0,
    })
}

fn open_txt(path: &Path, rel: &str, name: &str) -> Result<Book, String> {
    let bytes = read_capped(path, name)?;
    let mut chapter = folio_doc::txt::parse(&bytes);
    replace_runes(&mut chapter);
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Txt,
        title: stem(rel),
        author: None,
        name: name.to_string(),
        store: Store::Txt {
            chapter: Rc::new(chapter),
        },
        img_cache: HashMap::new(),
        img_order: Vec::new(),
        img_bytes: 0,
        img_sizes: HashMap::new(),
        decodes: 0,
        chapters_read: 0,
    })
}

/// Runic punctuation, typed as ornaments in some Marathi texts, is in none
/// of our fonts: show dots. One char for one, so positions stay.
fn replace_runes(ch: &mut Chapter) {
    for b in &mut ch.blocks {
        if let folio_doc::Block::Paragraph(runs) | folio_doc::Block::Heading { text: runs, .. } = b
        {
            for r in runs {
                if r.text.contains(|c| ('\u{16a0}'..='\u{16ff}').contains(&c)) {
                    r.text = r
                        .text
                        .chars()
                        .map(|c| match c {
                            '\u{16a0}'..='\u{16ff}' => '•',
                            c => c,
                        })
                        .collect();
                }
            }
        }
    }
}

fn read_capped(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    if fs::metadata(path)
        .map_err(|e| format!("Can't read {name}: {e}."))?
        .len()
        > MAX_TEXT_BYTES
    {
        return Err(format!("Can't open {name}: the file is too large."));
    }
    fs::read(path).map_err(|e| format!("Can't read {name}: {e}."))
}

fn open_folder(books_dir: &Path, rel: &str, name: &str) -> Result<Book, String> {
    if extension(rel) == "epub" {
        return Err(format!(
            "Can't open {name} (unpacked EPUB folders are not supported)."
        ));
    }
    let dir = books_dir.join(rel);
    let md =
        find_md(&dir).ok_or_else(|| format!("Can't open {name}: no .md file in the folder."))?;
    let sub = md
        .parent()
        .and_then(|p| p.strip_prefix(&dir).ok())
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let dir_rel = if sub.is_empty() {
        rel.to_string()
    } else {
        format!("{rel}/{sub}")
    };
    md_book(books_dir, rel, &md, dir_rel, name, name.to_string())
}

fn find_md(dir: &Path) -> Option<PathBuf> {
    if let Some(p) = list_md(dir).into_iter().next() {
        return Some(p);
    }
    for sub in list_dirs(dir) {
        if let Some(p) = list_md(&sub).into_iter().next() {
            return Some(p);
        }
    }
    None
}

fn list_md(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && extension_of(p) == "md")
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

fn list_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

/// Decodes an image, refuses huge ones, shrinks to the page box.
/// Same limits as the Kindle opener (pixels, side, allocation).
fn decode(bytes: &[u8]) -> Option<GrayImage> {
    decode_luma(bytes).map(fit)
}

fn decode_luma(bytes: &[u8]) -> Option<GrayImage> {
    let (w, h) = image_reader(bytes)?.into_dimensions().ok()?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let image = image_reader(bytes)?.decode().ok()?;
    let pixels = match &image {
        // `to_luma8` goes through floating point and a function call for
        // every pixel, which the tablet feels on a cover of 4 megapixels.
        image::DynamicImage::ImageRgb8(rgb) => rgb.as_chunks::<3>().0.iter().map(luma).collect(),
        other => other.to_luma8().into_raw(),
    };
    Some(GrayImage { w, h, pixels })
}

/// Rec. 709 luma, as `to_luma8` rounds it.
fn luma(&[r, g, b]: &[u8; 3]) -> u8 {
    ((13_933 * u32::from(r) + 46_871 * u32::from(g) + 4_732 * u32::from(b) + 32_768) >> 16) as u8
}

fn image_reader(bytes: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    Some(reader)
}

fn fit(src: GrayImage) -> GrayImage {
    if src.w <= MAX_W && src.h <= MAX_H {
        return src;
    }
    let scale = f64::min(
        f64::from(MAX_W) / f64::from(src.w),
        f64::from(MAX_H) / f64::from(src.h),
    );
    let nw = ((f64::from(src.w) * scale).floor() as u32).clamp(1, MAX_W);
    let nh = ((f64::from(src.h) * scale).floor() as u32).clamp(1, MAX_H);
    resample(&src, nw, nh)
}

/// Box-average resample to `dw` x `dh` (both at least 1).
fn resample(src: &GrayImage, dw: u32, dh: u32) -> GrayImage {
    let (dw, dh) = (dw.max(1), dh.max(1));
    // Where the box of each output place begins and ends. Found once a side:
    // the processor has no 64-bit division.
    let boxes = |out: u32, src: u32| -> Vec<(usize, usize)> {
        let edge = |i: u32| u64::from(i) * u64::from(src) / u64::from(out);
        (0..out)
            .map(|i| (edge(i) as usize, edge(i + 1).max(edge(i) + 1) as usize))
            .map(|(a, z)| (a, z.min(src as usize)))
            .collect()
    };
    let (cols, rows) = (boxes(dw, src.w), boxes(dh, src.h));
    let mut out = Vec::with_capacity(dw as usize * dh as usize);
    // MAX_PIXELS white pixels still fit in 32 bits.
    let mut sums = vec![0u32; dw as usize];
    for (y0, y1) in rows {
        sums.fill(0);
        for row in src.pixels.chunks_exact(src.w as usize).take(y1).skip(y0) {
            for (sum, &(x0, x1)) in sums.iter_mut().zip(&cols) {
                *sum += row[x0..x1].iter().map(|p| u32::from(*p)).sum::<u32>();
            }
        }
        for (sum, (x0, x1)) in sums.iter().zip(&cols) {
            let n = ((x1 - x0) * (y1 - y0)) as u32;
            out.push(sum.checked_div(n).unwrap_or(255) as u8);
        }
    }
    GrayImage {
        w: dw,
        h: dh,
        pixels: out,
    }
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn display_name(rel: &str) -> String {
    Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

fn stem(rel: &str) -> String {
    Path::new(rel)
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

fn parent_rel(rel: &str) -> String {
    Path::new(rel)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

fn extension(rel: &str) -> String {
    extension_of(Path::new(rel))
}

fn extension_of(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write(dir: &Path, rel: &str, data: &[u8]) {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, data).unwrap();
    }

    #[test]
    fn colours_become_the_same_grays_as_in_the_image_crate() {
        let mut rgb = image::RgbImage::new(256, 64);
        for (x, y, p) in rgb.enumerate_pixels_mut() {
            *p = image::Rgb([x as u8, (y * 4 + 3) as u8, (x * 7 + y * 31) as u8]);
        }
        let want = image::DynamicImage::ImageRgb8(rgb.clone()).to_luma8();
        for (p, want) in rgb.pixels().zip(want.pixels()) {
            assert!(luma(&p.0).abs_diff(want.0[0]) <= 1, "{p:?} {want:?}");
        }
        assert_eq!((luma(&[0; 3]), luma(&[255; 3])), (0, 255));
    }

    #[test]
    fn a_shrunk_picture_is_the_average_of_its_boxes() {
        let (w, h) = (61u32, 47u32);
        let pixels = (0..w * h).map(|i| (i * 37 % 251) as u8).collect();
        let src = GrayImage { w, h, pixels };
        for (dw, dh) in [(20, 15), (61, 47), (1, 1), (60, 7)] {
            let got = resample(&src, dw, dh);
            for (y, x) in (0..dh).flat_map(|y| (0..dw).map(move |x| (y, x))) {
                let side = |i: u32, of: u32, out: u32| i * of / out..(i + 1) * of / out;
                let mut all = Vec::new();
                for sy in side(y, h, dh) {
                    all.extend(
                        side(x, w, dw).map(|sx| u32::from(src.pixels[(sy * w + sx) as usize])),
                    );
                }
                let want = all.iter().sum::<u32>() / all.len() as u32;
                assert_eq!(u32::from(got.pixels[(y * dw + x) as usize]), want);
            }
        }
    }

    #[test]
    fn a_title_that_says_nothing_gives_way_to_the_file_name() {
        for junk in [
            "",
            " - ",
            "987-tak-tak_6.html",
            "some/path/book.epub",
            "C:\\Users\\me\\sheet",
            "file:///tmp/x",
            "Microsoft Word - Sheet 4.docx",
            "Microsoft PowerPoint - Class 3",
            "untitled",
            "Untitled-1",
            "(Untitled)",
            "Untitled Document 2",
            "Document1",
            "PowerPoint Presentation",
            "worksheet final.docx",
            "Layout 3.INDD",
        ] {
            assert!(junk_title(junk), "{junk:?}");
        }
        for real in [
            "The Real Title",
            "Node.js and the Web",
            "Maths 1/2 and 3/4",
            "1984",
            "ईदगाह",
            "Microsoft: a History",
            "The Untitled Document",
            "Documents of State",
        ] {
            assert!(!junk_title(real), "{real:?}");
        }
        // The open book and the library say the same.
        let d = tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        let pdf = fs::read(&fixture).unwrap();
        let own = b"(Folio PDF fixture)";
        let at = pdf.windows(own.len()).position(|w| w == own).unwrap();
        let mut junk = pdf.clone();
        // The same length, so that no offset moves.
        junk[at..at + own.len()].copy_from_slice(b"(Microsoft - a.doc)");
        write(d.path(), "Tides of June.pdf", &junk);
        write(d.path(), "real.pdf", &pdf);
        let title = |rel: &str| Book::open_safe(d.path(), rel).unwrap().title;
        assert_eq!(title("Tides of June.pdf"), "Tides of June");
        assert_eq!(title("real.pdf"), "Folio PDF fixture");
        write(d.path(), "Notes.md", b"---\ntitle: untitled\n---\n\nHello.");
        assert_eq!(title("Notes.md"), "Notes");
    }

    #[test]
    fn pdf_first_page_is_its_cover_and_junk_has_none() {
        let d = tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        fs::copy(&fixture, d.path().join("doc.pdf")).unwrap();
        let mut b = Book::open_safe(d.path(), "doc.pdf").unwrap();
        let cover = b.cover_source(560, 462).expect("first page as cover");
        assert!(cover.w > 0 && cover.h > 0 && cover.w <= 560 && cover.h <= 462);
        assert_eq!(cover.pixels.len(), (cover.w * cover.h) as usize);
        assert!(cover.pixels.iter().any(|&v| v < 128), "page ink present");
        // Text has no cover; a damaged PDF never gets one, nor panics.
        write(d.path(), "notes.txt", b"Hello there.");
        let mut t = Book::open_safe(d.path(), "notes.txt").unwrap();
        assert!(t.cover_source(560, 462).is_none());
        let mut junk = vec![b"%PDF-1.4 garbage".to_vec(), b"not a pdf".to_vec()];
        for (i, bytes) in junk.drain(..).enumerate() {
            let rel = format!("bad{i}.pdf");
            write(d.path(), &rel, &bytes);
            if let Ok(mut b) = Book::open_safe(d.path(), &rel) {
                assert!(b.cover_source(560, 462).is_none(), "{rel}");
            }
        }
    }

    #[test]
    fn opens_txt_md_and_rejects_junk_without_panicking() {
        let d = tempdir().unwrap();
        write(d.path(), "notes.txt", b"Hello there.\n\nSecond para.");
        let mut b = Book::open_safe(d.path(), "notes.txt").unwrap();
        assert_eq!(b.title, "notes");
        assert_eq!(b.spine_len(), 1);
        assert!(!b.chapter_safe(0).unwrap().blocks.is_empty());

        write(d.path(), "plan.md", b"# My Plan\n\nSome **bold** text.\n");
        let b = Book::open_safe(d.path(), "plan.md").unwrap();
        assert_eq!(b.title, "My Plan");
        assert_eq!(b.format, Format::Md);

        write(d.path(), "bad.epub", b"this is not a zip");
        assert!(Book::open_safe(d.path(), "bad.epub").is_err());

        write(d.path(), "empty.txt", b"");
        assert!(Book::open_safe(d.path(), "empty.txt").is_err());

        write(d.path(), "pic.png", b"\x89PNG garbage");
        assert!(Book::open_safe(d.path(), "pic.png").is_err());

        write(d.path(), "doc.pdf", b"%PDF-1.4 junk");
        let e = Book::open_safe(d.path(), "doc.pdf").err().unwrap();
        assert!(e.contains("damaged"), "{e}");
        // A real PDF opens through folio-pdf with its meta.
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        fs::copy(&src, d.path().join("real.pdf")).unwrap();
        let mut b = Book::open_safe(d.path(), "real.pdf").unwrap();
        assert_eq!(b.format, Format::Pdf);
        assert_eq!(b.title, "Folio PDF fixture");
        assert_eq!(b.author.as_deref(), Some("Folio tests"));
        assert_eq!(b.spine_len(), 3);
        assert!(b.chapter_safe(0).is_err(), "PDFs have no text chapters");

        // Random bytes in every format: an error or a book, never a panic.
        let mut blob = Vec::new();
        let mut seed = 0x1234u32;
        for _ in 0..8192 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            blob.push((seed >> 24) as u8);
        }
        for ext in ["epub", "md", "txt"] {
            write(d.path(), &format!("rand.{ext}"), &blob);
            let _ = Book::open_safe(d.path(), &format!("rand.{ext}"));
        }
    }

    /// A minimal PDF whose trailer carries a Standard (V1/R2)
    /// encryption dict with a user password the empty password does
    /// not match: hayro refuses it at load, before any rendering,
    /// so the content objects need no real encryption.
    fn password_pdf() -> Vec<u8> {
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
            format!(
                "<< /Filter /Standard /V 1 /R 2 /P -3904 /O <{}> /U <{}> >>",
                "00112233445566778899aabbccddeeff".repeat(2),
                "ffeeddccbbaa99887766554433221100".repeat(2)
            )
            .into_bytes(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref_at = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for off in &offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R /Encrypt 4 0 R \
                 /ID [<0123456789abcdeffedcba9876543210><0123456789abcdeffedcba9876543210>] >>\n\
                 startxref\n{xref_at}\n%%EOF\n",
                objs.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn password_pdf_is_refused_with_a_password_message() {
        let d = tempdir().unwrap();
        write(d.path(), "locked.pdf", &password_pdf());
        let e = Book::open_safe(d.path(), "locked.pdf").err().unwrap();
        assert!(e.contains("password"), "{e}");
    }

    #[test]
    fn md_folder_book_and_image() {
        let d = tempdir().unwrap();
        write(d.path(), "Trip/guide.md", b"Some text ![pic](pic.png)\n");
        let mut img = image::GrayImage::new(4, 4);
        for px in img.pixels_mut() {
            *px = image::Luma([37u8]);
        }
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        write(d.path(), "Trip/pic.png", buf.get_ref());
        let mut b = Book::open_safe(d.path(), "Trip").unwrap();
        assert_eq!(b.title, "Trip");
        let loaded = b.images().load("pic.png").expect("image loads");
        assert_eq!((loaded.w, loaded.h), (4, 4));
        assert!(loaded.pixels.iter().all(|&v| v == 37));
    }

    fn png_bytes(w: u32, h: u32, v: u8) -> Vec<u8> {
        let mut img = image::GrayImage::new(w, h);
        for px in img.pixels_mut() {
            *px = image::Luma([v]);
        }
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        buf.into_inner()
    }

    #[test]
    fn images_decode_once_and_failures_are_remembered() {
        let d = tempdir().unwrap();
        write(d.path(), "pic.png", &png_bytes(20, 10, 99));
        write(d.path(), "junk.png", b"not a png");
        write(
            d.path(),
            "book.md",
            b"![a](pic.png) ![b](junk.png) ![c](missing.png)\n",
        );
        let mut b = Book::open_safe(d.path(), "book.md").unwrap();
        let first = b.images().load("pic.png").expect("decodes");
        assert_eq!((first.w, first.h), (20, 10));
        assert_eq!(b.decode_count(), 1);
        // Whole-chapter pagination and font changes ask again:
        // served from cache, no second decode.
        let again = b.images().load("pic.png").expect("cached");
        assert_eq!(again.pixels, first.pixels);
        assert_eq!(b.decode_count(), 1, "no re-decode");
        assert_eq!(b.image_size("pic.png"), Some((20, 10)));
        // Failed decode remembered: asked twice, decoded once.
        assert!(b.images().load("junk.png").is_none());
        assert!(b.images().load("junk.png").is_none());
        assert_eq!(b.decode_count(), 2, "failure not retried");
        assert_eq!(b.image_size("junk.png"), None);
        // Missing bytes likewise remembered without decoding.
        assert!(b.images().load("missing.png").is_none());
        assert!(b.images().load("missing.png").is_none());
        assert_eq!(b.decode_count(), 2);
    }

    #[test]
    fn image_cache_is_bounded_but_remembers_sizes() {
        let d = tempdir().unwrap();
        write(d.path(), "book.txt", b"text");
        let mut b = Book::open_safe(d.path(), "book.txt").unwrap();
        // 20 fitted-max images (1150x1600) cannot all stay in 32 MB.
        for i in 0..20 {
            let g = GrayImage {
                w: MAX_W,
                h: MAX_H,
                pixels: vec![128; (MAX_W * MAX_H) as usize],
            };
            b.image_store(&format!("img{i}.png"), Some(g));
            assert!(b.img_bytes <= IMAGE_CACHE_BYTES, "after img{i}");
        }
        assert_eq!(b.image_size("img0.png"), Some((MAX_W, MAX_H)), "size kept");
        assert!(
            b.image_cached("img0.png").is_none(),
            "oldest pixels evicted"
        );
        assert!(b.image_cached("img19.png").is_some(), "newest kept");
    }

    #[test]
    fn decode_refuses_huge_images() {
        let png = |w: u32, h: u32| {
            let img = image::GrayImage::new(w, h);
            let mut out = Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert!(decode(&png(MAX_SIDE + 1, 1)).is_none());
        assert!(decode(&png(3500, 3500)).is_none(), "over the pixel cap");
        assert!(decode(&png(20, 20)).is_some());
        assert!(decode(b"not an image").is_none());
    }
}

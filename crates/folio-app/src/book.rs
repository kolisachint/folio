//! Opening a book from the books folder (DESIGN §7.7, §7.8, §7.9).
//!
//! Three formats: EPUB (streamed), Markdown and plain text (read once).
//! A folder holds one `.md` file at its root or in one subfolder, with its
//! images next to it. Only text is parsed here; images are decoded on demand.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Cursor};
use std::path::{Path, PathBuf};

use crate::limits::{MAX_IMAGE_BYTES, MAX_PDF_BYTES, MAX_TEXT_BYTES};
use crate::pdf_geom;
use folio_doc::{runs_text, Block, Chapter, Meta, Run};
use folio_hal::Rect;
use folio_layout::{Canvas, GrayImage, ImageSource};
use folio_parse::pdf::{PdfDoc, PdfError};
use folio_parse::{markdown, Epub};

#[cfg(test)]
mod opens {
    use std::cell::Cell;

    thread_local! {
        static OPENS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn bump() {
        OPENS.with(|c| c.set(c.get() + 1));
    }

    pub fn reset() {
        OPENS.with(|c| c.set(0));
    }

    pub fn get() -> usize {
        OPENS.with(|c| c.get())
    }
}

#[cfg(test)]
mod decodes {
    use std::cell::Cell;

    thread_local! {
        static DECODES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn bump() {
        DECODES.with(|c| c.set(c.get() + 1));
    }

    pub(super) fn get() -> usize {
        DECODES.with(|c| c.get())
    }
}

#[cfg(test)]
pub use opens::{get as open_count, reset as reset_open_count};

#[cfg(test)]
mod renders {
    use std::cell::Cell;

    thread_local! {
        static RENDERS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn bump() {
        RENDERS.with(|c| c.set(c.get() + 1));
    }

    pub(super) fn get() -> usize {
        RENDERS.with(|c| c.get())
    }
}

/// Width a PDF page is rastered at for its layout (`pdf:` images in a chapter).
const PDF_LAYOUT_W: u32 = 600;
/// Most pixels in one rasterised PDF page (8-bit gray, so also bytes).
/// Past this the page renders at the largest scale that fits and the view
/// enlarges it. 8.2 MP is an A4 page at 2400 px wide (`PDF_RASTER_MAX_W` in
/// the reader), so such a page is never shrunk; the KT3 has 512 MB.
const PDF_MAX_RASTER_PX: u64 = 8_200_000;
/// Trim the white margins of PDF pages, so the content fills the view
/// (`Book::set_pdf_trim` turns it off; there is no setting for it yet).
const PDF_TRIM: bool = true;
/// Longer side of the low-res render that finds a page's content box.
const PDF_TRIM_SIDE: u32 = 400;
/// A pixel darker than this (after `tone_map`) is ink.
const PDF_TRIM_INK: u8 = 240;
/// A row or column needs this many ink pixels to count, so isolated
/// specks (scan dust) do not hold the margin open.
const PDF_TRIM_MIN_INK: usize = 3;
/// White kept around the content box: this share of the page's longer
/// side, and at least `PDF_TRIM_MIN_PAD` pixels of the low-res render.
const PDF_TRIM_PAD: f32 = 0.015;
const PDF_TRIM_MIN_PAD: f32 = 4.0;
/// Tone curve for rendered PDF pages on 16-level e-ink: out = in^GAMMA.
/// Above 1 it darkens the anti-aliased midtones so thin strokes read as
/// solid black, while pure white stays white and black stays black.
const PDF_GAMMA: f32 = 1.6;
/// Width of the small whole-page copy for the map (`Book::pdf_thumb`), and how
/// many such copies are kept.
pub const PDF_THUMB_W: u32 = 160;
const PDF_THUMB_ENTRIES: usize = 4;
/// Images with more pixels than this are refused before decoding.
const MAX_PIXELS: u64 = 12_000_000;
/// Largest side, and most bytes the decoder may allocate at once.
const MAX_SIDE: u32 = 8000;
const MAX_DECODE_ALLOC: u64 = 48 * 1024 * 1024;
/// Total pixels (bytes) held by the PDF raster cache at once. A full
/// 2400 px-wide A4 raster is 8.2 MB, so the cap holds about two of those,
/// or many smaller ones (a 600 px page is under 0.5 MB). Turning back and
/// zooming back are then cache hits instead of re-renders, while memory
/// stays bounded on the 512 MB Kindle.
const PDF_RASTER_CACHE_BYTES: u64 = 16 * 1024 * 1024;
/// Widest raster the PDF view asks for, in pixels. Zoom 3 in landscape is
/// about 2400 px wide; past this the raster is smaller and the view
/// enlarges it. (The reader's old `PDF_RASTER_MAX_W`.)
const PDF_RASTER_MAX_W: u32 = 2400;
/// A zoomed view renders only its visible region when the whole page is
/// at least this many times the visible area; below it a whole-page
/// raster (reused by pans) is cheaper than a fresh region per pan.
const PDF_REGION_MIN_RATIO: f32 = 2.5;
/// Decoded images are shrunk to fit this box.
const MAX_W: u32 = 600;
const MAX_H: u32 = 800;
/// Most bytes of fitted pictures a book keeps, so a redraw or a turn back
/// does not decode. Six full pages.
const PICTURE_CACHE_BYTES: usize = 3 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Epub,
    Md,
    Txt,
    Pdf,
}

#[derive(Debug)]
pub enum BookError {
    Drm,
    /// Holds the file name, with any detail in brackets after it.
    Damaged(String),
    /// Holds the file name. The file is encrypted; v1 has no password UI.
    Password(String),
    /// Holds the file name. A zero-byte file has nothing to read.
    Empty(String),
    Unsupported,
    Io(io::Error),
}

impl fmt::Display for BookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BookError::Drm => write!(f, "Can't open: this book has DRM."),
            BookError::Damaged(name) => write!(f, "Can't open {name}: file is damaged."),
            BookError::Password(name) => write!(f, "Can't open {name}: it needs a password."),
            BookError::Empty(name) => write!(f, "Can't open {name}: the file is empty."),
            BookError::Unsupported => write!(f, "Only .epub, .md, .txt, .pdf and .zip."),
            BookError::Io(e) => write!(f, "Can't read the file: {e}."),
        }
    }
}

impl std::error::Error for BookError {}

impl From<io::Error> for BookError {
    fn from(e: io::Error) -> Self {
        BookError::Io(e)
    }
}

impl From<folio_parse::Error> for BookError {
    fn from(e: folio_parse::Error) -> Self {
        match e {
            folio_parse::Error::Drm => BookError::Drm,
            folio_parse::Error::Damaged(detail) => BookError::Damaged(detail),
            folio_parse::Error::Io(e) => BookError::Io(e),
            folio_parse::Error::TooLarge => BookError::Damaged("too large".to_string()),
        }
    }
}

/// Puts the file name in front of a damage detail: "x.epub (bad zip)".
fn named(e: BookError, name: &str) -> BookError {
    match e {
        BookError::Damaged(detail) => BookError::Damaged(format!("{name} ({detail})")),
        other => other,
    }
}

/// One cached PDF raster: a whole page (`ox`/`oy` 0) or a region of the
/// page rastered at `width`, whose top-left sits at (`ox`, `oy`) pixels
/// of that whole-page raster.
struct RasterEntry {
    page: usize,
    width: u32,
    ox: u32,
    oy: u32,
    /// True for a whole-page raster (its size is the page's raster size).
    /// A region at offset (0, 0) is not whole, whatever its size.
    whole: bool,
    img: GrayImage,
}

/// A page picture and the screen rect to draw it in (see
/// [`Book::pdf_view_at`]).
pub type PdfView<'a> = (&'a GrayImage, (f32, f32, f32, f32));

/// Pixel geometry of one page rasterised at a width (see
/// `Book::pdf_render_params`).
#[derive(Clone, Copy)]
struct PdfRenderParams {
    scale: f32,
    x0: f32,
    y0: f32,
    bw: f32,
    bh: f32,
}

/// Bytes held by `rasters` (8-bit gray, so bytes are pixels).
fn raster_bytes(rasters: &[RasterEntry]) -> u64 {
    rasters.iter().map(|e| e.img.pixels.len() as u64).sum()
}

/// Raster span covering every visible sample centre in `[u_first, u_last]`
/// (full-raster coordinates): from `floor(u_first - reach)` to
/// `ceil(u_last + reach) + 1` exclusive — the extra pixel is the bilinear
/// neighbour of the last sample — clamped to `[0, limit]`. `reach` is at
/// least half a source pixel (the bilinear span) and half the box-average
/// footprint when shrinking. Rounding the start up or the size to nearest
/// can end the span before the last visible sample, which the draw then
/// paints white; this span cannot.
fn region_span(u_first: f32, u_last: f32, reach: f32, limit: f32) -> (u32, u32) {
    let lo = (u_first - reach).floor().clamp(0.0, (limit - 1.0).max(0.0));
    let hi = ((u_last + reach).ceil() + 1.0).clamp(lo + 1.0, limit);
    (lo as u32, (hi - lo) as u32)
}

/// Prefetch guard: would inserting a `cand`-byte raster force out the
/// newest (front) entry? The front entry is the raster on screen (every
/// draw touches its hit to the front), and `trim_rasters` pops from the
/// back, so the front survives iff front + candidate fits the cap.
/// With today's constants this cannot trigger (a raster is at most
/// `PDF_MAX_RASTER_PX` pixels, and two of those fit under
/// `PDF_RASTER_CACHE_BYTES`); it is kept, cheap, so that raising either
/// constant cannot silently let a prefetch evict the page on screen.
fn prefetch_would_evict_front(store: &Store, cand: u64) -> bool {
    matches!(store, Store::Pdf { rasters, .. } if rasters.first().is_some_and(|e| cand + e.img.pixels.len() as u64 > PDF_RASTER_CACHE_BYTES))
}

/// Drops least-recently-used entries (the vec is newest first) until the
/// cache is within [`PDF_RASTER_CACHE_BYTES`], always keeping the newest.
fn trim_rasters(rasters: &mut Vec<RasterEntry>) {
    while rasters.len() > 1 && raster_bytes(rasters) > PDF_RASTER_CACHE_BYTES {
        rasters.pop();
    }
}

pub struct Book {
    pub rel: String,
    pub format: Format,
    pub title: String,
    pub author: Option<String>,
    /// File name (or folder name), used in error messages.
    name: String,
    /// Size of the text file in bytes; for EPUB, the size of the .epub file.
    size: u64,
    store: Store,
    /// The table of contents, built by the first [`Book::toc`] call.
    toc: Option<Vec<TocEntry>>,
    pictures: Pictures,
}

/// What is known of the book's pictures (not the `pdf:` pages, which have
/// their own cache).
#[derive(Default)]
struct Pictures {
    /// Fitted size of each source looked at; `None` for one that is missing
    /// or failed to decode, which is not tried again.
    sizes: HashMap<String, Option<(u32, u32)>>,
    /// Fitted pictures, newest first, within [`PICTURE_CACHE_BYTES`].
    decoded: Vec<(String, GrayImage)>,
    /// A picture with a size failed to decode, see [`Book::take_misjudged`].
    misjudged: bool,
}

/// Most contents entries a book shows. A longer TOC is cut.
const TOC_MAX: usize = 2000;

/// One entry of a book's table of contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    /// The label as shown (see [`toc_title`]).
    pub title: String,
    /// Where the entry starts: the EPUB spine index, the 0-based PDF page,
    /// or 0 for Markdown.
    pub spine: usize,
    /// EPUB: the `#fragment` inside the spine document, if the link has one.
    pub fragment: Option<String>,
    /// Markdown: the top-level block of the heading.
    pub block: Option<usize>,
}

enum Store {
    Epub(Epub<BufReader<File>>),
    /// `root` is the books folder; `dir_rel` is the .md's folder, relative to it.
    Md {
        chapter: Chapter,
        root: PathBuf,
        dir_rel: String,
    },
    Txt {
        chapter: Chapter,
    },
    Pdf {
        doc: PdfDoc,
        pages: usize,
        /// Content box of each page looked at, as fractions of the page
        /// `[x0, y0, x1, y1]`; `None` for a blank page.
        boxes: HashMap<usize, Option<[f32; 4]>>,
        /// Trim margins (`PDF_TRIM`).
        trim: bool,
        /// Rasterised pages and regions (`pdf_page_at`, regions of it),
        /// newest first, bounded by [`PDF_RASTER_CACHE_BYTES`].
        rasters: Vec<RasterEntry>,
        /// Small whole-page copies for the map (`pdf_thumb`), newest first.
        thumbs: Vec<(usize, GrayImage)>,
    },
}

impl Book {
    /// Opens `books_dir/rel`. `rel` may be a file or a folder (a zip upload).
    pub fn open(books_dir: &Path, rel: &str) -> Result<Book, BookError> {
        #[cfg(test)]
        opens::bump();
        let path = books_dir.join(rel);
        let name = display_name(rel);
        let meta = fs::metadata(&path)?;
        if meta.is_dir() {
            return open_folder(books_dir, rel, &name);
        }
        if meta.len() == 0 && matches!(extension(rel).as_str(), "epub" | "md" | "txt" | "pdf") {
            return Err(BookError::Empty(name));
        }
        match extension(rel).as_str() {
            "epub" => open_epub(&path, rel, &name),
            "md" => {
                let dir_rel = parent_rel(rel);
                md_book(books_dir, rel, &path, dir_rel, &name, stem(rel))
            }
            "txt" => open_txt(&path, rel, &name),
            "pdf" => open_pdf(&path, rel, &name),
            _ => Err(BookError::Unsupported),
        }
    }

    /// Number of chapters: EPUB spine length, PDF page count,
    /// or 1 for Markdown and text.
    pub fn spine_len(&self) -> usize {
        match &self.store {
            Store::Epub(ep) => ep.spine_len(),
            Store::Pdf { pages, .. } => *pages,
            Store::Md { .. } | Store::Txt { .. } => 1,
        }
    }

    /// The TOC label for chapter `i`, when the book has one (EPUB nav or
    /// NCX). Markdown and text have no separate chapter list.
    pub fn chapter_title(&self, i: usize) -> Option<String> {
        match &self.store {
            Store::Epub(ep) => ep.chapter_title(i),
            _ => None,
        }
    }

    /// Returns chapter `i`. Markdown and text have only chapter 0 in
    /// practice; for them every index returns the same cached chapter.
    pub fn chapter(&mut self, i: usize) -> Result<Chapter, BookError> {
        let name = &self.name;
        match &mut self.store {
            Store::Epub(ep) => ep.chapter(i).map_err(|e| named(e.into(), name)),
            Store::Md { chapter, .. } | Store::Txt { chapter } => Ok(chapter.clone()),
            Store::Pdf { pages, .. } => {
                if i >= *pages {
                    return Err(BookError::Damaged(format!("{name} (no page {})", i + 1)));
                }
                Ok(Chapter {
                    blocks: vec![Block::Image {
                        src: format!("pdf:{i}"),
                        alt: format!("Page {}", i + 1),
                    }],
                    byte_offsets: vec![],
                    anchors: vec![],
                })
            }
        }
    }

    /// The table of contents, built on the first call and cached. EPUB:
    /// the nav or NCX entries, or one entry per spine document with a
    /// label when the book has none. PDF: the outline. Markdown: its
    /// level 1 and 2 headings. Text: none.
    pub fn toc(&mut self) -> &[TocEntry] {
        if self.toc.is_none() {
            let mut entries = self.build_toc();
            entries.truncate(TOC_MAX);
            self.toc = Some(entries);
        }
        self.toc.as_deref().unwrap_or(&[])
    }

    fn build_toc(&self) -> Vec<TocEntry> {
        let entry = |title: String, spine, fragment, block| TocEntry {
            title,
            spine,
            fragment,
            block,
        };
        match &self.store {
            Store::Epub(ep) => {
                let items = ep.toc();
                if items.is_empty() {
                    (0..ep.spine_len())
                        .filter_map(|i| {
                            let title = toc_title(&ep.chapter_title(i)?)?;
                            Some(entry(title, i, None, None))
                        })
                        .collect()
                } else {
                    items
                        .into_iter()
                        .filter_map(|item| {
                            let title = toc_title(&item.title)?;
                            Some(entry(title, item.spine, item.fragment, None))
                        })
                        .collect()
                }
            }
            Store::Md { chapter, .. } => chapter
                .blocks
                .iter()
                .enumerate()
                .filter_map(|(i, b)| match b {
                    Block::Heading { level, text } if *level <= 2 => {
                        let title = toc_title(&runs_text(text))?;
                        Some(entry(title, 0, None, Some(i)))
                    }
                    _ => None,
                })
                .collect(),
            Store::Pdf { doc, .. } => doc
                .outline()
                .into_iter()
                .filter_map(|(title, page)| Some(entry(toc_title(&title)?, page, None, None)))
                .collect(),
            Store::Txt { .. } => Vec::new(),
        }
    }

    /// The top-level block of `e` inside its loaded `chapter`: the entry's
    /// own block, else the block of its fragment's anchor, else 0. Clamped
    /// to the chapter's last block.
    pub fn toc_block(chapter: &Chapter, e: &TocEntry) -> usize {
        let block = e
            .block
            .or_else(|| {
                let frag = e.fragment.as_deref()?;
                chapter
                    .anchors
                    .iter()
                    .find(|(id, _)| id == frag)
                    .map(|(_, b)| *b)
            })
            .unwrap_or(0);
        block.min(chapter.blocks.len().saturating_sub(1))
    }

    /// Index into [`Book::toc`] of the last entry at or before `block` of
    /// chapter `chapter_idx`, whose loaded content is `chapter`. Entries in
    /// earlier chapters all count as before; entries in later ones do not.
    /// `None` when the place comes before every entry.
    pub fn toc_index(
        &mut self,
        chapter_idx: usize,
        chapter: &Chapter,
        block: usize,
    ) -> Option<usize> {
        let entries = self.toc();
        // (spine, block, index) of the best entry so far. A later entry
        // at the same place wins, so list order breaks ties.
        let mut best: Option<(usize, usize, usize)> = None;
        for (i, e) in entries.iter().enumerate() {
            let at = match e.spine.cmp(&chapter_idx) {
                Ordering::Less => (e.spine, 0),
                Ordering::Equal => {
                    let b = Self::toc_block(chapter, e);
                    if b > block {
                        continue;
                    }
                    (e.spine, b)
                }
                Ordering::Greater => continue,
            };
            if best.is_none_or(|(s, b, _)| at >= (s, b)) {
                best = Some((at.0, at.1, i));
            }
        }
        best.map(|(_, _, i)| i)
    }

    /// Words of text from `block` (starting `ch` chars into it) to the end
    /// of `chapter`, or up to but not including block `until_block`. The
    /// caller turns this into minutes at its reading speed.
    pub fn words_after(
        chapter: &Chapter,
        block: usize,
        ch: usize,
        until_block: Option<usize>,
    ) -> usize {
        let end = until_block
            .unwrap_or(chapter.blocks.len())
            .min(chapter.blocks.len());
        let mut words = 0;
        let mut pieces = Vec::new();
        for (i, b) in chapter.blocks.iter().enumerate().take(end).skip(block) {
            pieces.clear();
            block_pieces(b, &mut pieces);
            // A block break ends a word; the chars to skip apply to the
            // first block only.
            let mut skip = if i == block { ch } else { 0 };
            let mut in_word = false;
            for piece in &pieces {
                match piece {
                    Some(text) => {
                        let text = skip_chars(text, &mut skip);
                        count_words(text, &mut in_word, &mut words);
                    }
                    None => in_word = false,
                }
            }
        }
        words
    }

    /// The cover image, scaled to cover a `max_w` x `max_h` box. `None`
    /// for formats without one and on any failure.
    fn cover(&mut self, max_w: u32, max_h: u32) -> Option<GrayImage> {
        match &mut self.store {
            Store::Epub(ep) => {
                let path = ep.cover_path()?;
                let bytes = ep.read_resource(&path).ok()?;
                Some(cover_fit(decode_luma(&bytes)?, max_w, max_h))
            }
            Store::Pdf { doc, .. } => pdf_cover(doc, max_w, max_h),
            Store::Md { .. } | Store::Txt { .. } => None,
        }
    }

    pub fn file_size(&self) -> u64 {
        self.size
    }

    /// Image loader for `render`/layout. Borrows the book mutably.
    pub fn images(&mut self) -> BookImages<'_> {
        BookImages { book: self }
    }

    /// True once after a picture that had a size (from its header) failed to
    /// decode: page starts measured with that size do not fit the pages
    /// drawn, so the chapter must be laid out again.
    pub fn take_misjudged(&mut self) -> bool {
        std::mem::take(&mut self.pictures.misjudged)
    }

    /// Footer text (DESIGN §7.7).
    /// EPUB: "Ch {n}/{len} · {pct}%", where pct is by chapter index, not bytes.
    /// Markdown and text: percent of the file read, by byte offset.
    /// PDF: current page over page count.
    pub fn progress_label(&self, spine: u32, byte: u64) -> String {
        match self.format {
            Format::Epub => epub_progress(spine, self.spine_len()),
            Format::Pdf => format!("Pg {}/{}", spine as usize + 1, self.spine_len().max(1)),
            Format::Md | Format::Txt => format!("{}%", percent(byte, self.size)),
        }
    }

    /// Raw bytes for an image source, as written in the book.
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
            Store::Txt { .. } | Store::Pdf { .. } => None,
        }
    }

    /// PDF page `i` rasterised at [`PDF_LAYOUT_W`] pixels wide, for the layout
    /// of a `pdf:` image. `None` for other formats. See [`Book::pdf_page_at`].
    pub fn pdf_image(&mut self, i: usize) -> Option<GrayImage> {
        self.pdf_page_at(i, PDF_LAYOUT_W).cloned()
    }

    /// Turns PDF margin trimming on or off (on by default, `PDF_TRIM`). The
    /// rasters made with the other setting are dropped.
    pub fn set_pdf_trim(&mut self, on: bool) {
        if let Store::Pdf {
            trim,
            rasters,
            thumbs,
            ..
        } = &mut self.store
        {
            if *trim != on {
                *trim = on;
                rasters.clear();
                thumbs.clear();
            }
        }
    }
}

impl Book {
    /// PDF page `i` rasterised so that its trimmed width is `width_px`
    /// pixels, tone-mapped for e-ink and quantised to 16 grays. Past
    /// `PDF_MAX_RASTER_PX` the raster is smaller, and the caller scales it.
    /// Rasters are kept in a bounded cache ([`PDF_RASTER_CACHE_BYTES`]), so
    /// a pan, a redraw, a turn back or a zoom back to a page and width
    /// already shown never renders twice. `None` for other formats, a page
    /// past the end, or a zero width.
    pub fn pdf_page_at(&mut self, i: usize, width_px: u32) -> Option<&GrayImage> {
        let hit = {
            let Store::Pdf { pages, rasters, .. } = &mut self.store else {
                return None;
            };
            if i >= *pages || width_px == 0 {
                return None;
            }
            match rasters
                .iter()
                .position(|e| e.page == i && e.width == width_px && e.whole)
            {
                Some(at) => {
                    let entry = rasters.remove(at);
                    rasters.insert(0, entry);
                    true
                }
                None => false,
            }
        };
        if hit {
            let Store::Pdf { rasters, .. } = &mut self.store else {
                return None;
            };
            return rasters.first().map(|e| &e.img);
        }
        let img = self.render_full_page(i, width_px)?;
        let Store::Pdf { rasters, .. } = &mut self.store else {
            return None;
        };
        Self::insert_raster(rasters, i, width_px, 0, 0, true, img);
        rasters.first().map(|e| &e.img)
    }

    /// Inserts (or replaces) a cached raster at the front, then enforces the
    /// byte cap by dropping the oldest entries.
    fn insert_raster(
        rasters: &mut Vec<RasterEntry>,
        page: usize,
        width: u32,
        ox: u32,
        oy: u32,
        whole: bool,
        img: GrayImage,
    ) {
        rasters.retain(|e| {
            !(e.page == page
                && e.width == width
                && e.ox == ox
                && e.oy == oy
                && e.whole == whole
                && e.img.w == img.w
                && e.img.h == img.h)
        });
        rasters.insert(
            0,
            RasterEntry {
                page,
                width,
                ox,
                oy,
                whole,
                img,
            },
        );
        trim_rasters(rasters);
    }

    /// Renders and tone-maps the whole trimmed page `i` at `width_px`
    /// (before the pixel cap). The caller caches it.
    fn render_full_page(&mut self, i: usize, width_px: u32) -> Option<GrayImage> {
        let p = self.pdf_render_params(i, width_px)?;
        let size = ((p.bw.round() as u32).max(1), (p.bh.round() as u32).max(1));
        self.render_pdf_region(i, &p, 0, 0, size)
    }

    /// Scale and pixel geometry for rastering page `i` at `width_px`: the
    /// trim-box origin (`x0`, `y0`) in pixels of the scaled page (may be
    /// fractional), and the trimmed size in pixels (`bw`, `bh`).
    fn pdf_render_params(&mut self, i: usize, width_px: u32) -> Option<PdfRenderParams> {
        let Store::Pdf {
            doc,
            pages,
            boxes,
            trim,
            ..
        } = &mut self.store
        else {
            return None;
        };
        if i >= *pages || width_px == 0 {
            return None;
        }
        let (b, (pw, ph)) = pdf_box(doc, boxes, i, *pages, *trim)?;
        let (bw, bh) = ((b[2] - b[0]) * pw, (b[3] - b[1]) * ph);
        let scale = pdf_scale_width(bw, bh, width_px, PDF_MAX_RASTER_PX);
        Some(PdfRenderParams {
            scale,
            x0: b[0] * pw * scale,
            y0: b[1] * ph * scale,
            bw: bw * scale,
            bh: bh * scale,
        })
    }

    /// Renders the `(ox, oy)`-offset `size` region of page `i` at the
    /// params' scale, tone-mapped. Offset and size are pixels of the
    /// whole-page raster the params describe.
    fn render_pdf_region(
        &mut self,
        i: usize,
        p: &PdfRenderParams,
        ox: u32,
        oy: u32,
        size: (u32, u32),
    ) -> Option<GrayImage> {
        let Store::Pdf { doc, .. } = &mut self.store else {
            return None;
        };
        #[cfg(test)]
        renders::bump();
        let gray = doc
            .render_region(i, p.scale, (p.x0 + ox as f32, p.y0 + oy as f32), size)
            .ok()?;
        let mut img = GrayImage {
            w: gray.w,
            h: gray.h,
            pixels: gray.gray,
        };
        tone_map(&mut img.pixels);
        Some(img)
    }

    /// Page `i` as the reader draws it at `dest` clipped to `clip`: the
    /// picture and the rect to draw it in. When the whole page is on
    /// screen, or a whole-page raster is already cached, this is
    /// [`Self::pdf_page_at`] at the dest width. When zoomed in so that
    /// only a small part shows, only that region is rasterised (at the
    /// same scale, offset by whole pixels, so the pixels match the
    /// whole-page raster) and cached under its offset. `None` for other
    /// formats, a page past the end, or a zero-sized dest.
    pub fn pdf_view_at(
        &mut self,
        i: usize,
        dest: (f32, f32, f32, f32),
        clip: Rect,
    ) -> Option<PdfView<'_>> {
        self.pdf_view_at_mode(i, dest, clip, false)
    }

    /// Prefetch form of [`Self::pdf_view_at`] for the idle tick before a
    /// likely turn: cache hits are used as usual, but a render is skipped
    /// (returning `false`) when the candidate raster plus the raster on
    /// screen would exceed [`PDF_RASTER_CACHE_BYTES`] together. The
    /// on-screen raster is the cache's front entry and eviction pops
    /// from the back, so with the guard the prefetch can never evict
    /// what is being read; without enough room it simply does not happen.
    pub fn pdf_prefetch_view(&mut self, i: usize, dest: (f32, f32, f32, f32), clip: Rect) -> bool {
        self.pdf_view_at_mode(i, dest, clip, true).is_some()
    }

    fn pdf_view_at_mode(
        &mut self,
        i: usize,
        dest: (f32, f32, f32, f32),
        clip: Rect,
        prefetch: bool,
    ) -> Option<PdfView<'_>> {
        let (dx, dy, dw, dh) = dest;
        if !(dw.is_finite() && dh.is_finite()) || dw < 1.0 || dh < 1.0 {
            return None;
        }
        let width_px = ((dw.round() as i64).clamp(1, PDF_RASTER_MAX_W as i64)) as u32;
        let (dxr, dyr) = (dx.round() as i64, dy.round() as i64);
        let (dwr, dhr) = (dw.round() as i64, dh.round() as i64);
        let params = self.pdf_render_params(i, width_px);
        let full_cand =
            params.map(|p| (p.bw.round().max(1.0) as u64) * (p.bh.round().max(1.0) as u64));
        // When the raster's rounded size is the dest's rounded size, the
        // whole-page draw is a plain copy on the integer grid; return the
        // snapped rect so it stays one (draw copies only on exact size
        // equality), with the same pixels the rounded copy always gave.
        let snap = params.and_then(|p| {
            let (rw, rh) = (p.bw.round().max(1.0), p.bh.round().max(1.0));
            (rw as i64 == dwr && rh as i64 == dhr).then_some((dxr as f32, dyr as f32, rw, rh))
        });
        // A cached whole-page raster serves every pan: use it as before.
        let full_cached = matches!(&self.store, Store::Pdf { rasters, .. } if rasters.iter().any(|e| e.page == i && e.width == width_px && e.whole));
        if full_cached {
            return self
                .pdf_page_at(i, width_px)
                .map(|img| (img, snap.unwrap_or(dest)));
        }
        // Visible part of the (rounded) dest inside the clip, in screen
        // pixels: the same integer placement the one-to-one draw uses.
        let vx0 = (clip.x as i64).max(dxr);
        let vy0 = (clip.y as i64).max(dyr);
        let vx1 = (clip.x as i64 + clip.w as i64).min(dxr + dwr);
        let vy1 = (clip.y as i64 + clip.h as i64).min(dyr + dhr);
        let (vis_w, vis_h) = (vx1 - vx0, vy1 - vy0);
        // The visible part mapped into the whole-page raster at this width
        // (which the pixel cap may have shrunk below the dest size):
        // offset and size in raster pixels, plus the dest rect that draws
        // it with the same sampling phase as the whole raster would get.
        let region = if vis_w > 0 && vis_h > 0 && (vis_w < dwr || vis_h < dhr) {
            let p = params?;
            let page_area = (dwr * dhr).max(1) as f32;
            let vis_area = (vis_w * vis_h).max(1) as f32;
            if page_area <= PDF_REGION_MIN_RATIO * vis_area {
                None
            } else {
                let (rw, rh) = (p.bw.round().max(1.0), p.bh.round().max(1.0));
                if rw as i64 == dwr && rh as i64 == dhr {
                    // One-to-one: whole integers, placed exactly where the
                    // whole raster's copy would put them (a plain copy).
                    let (ox, oy) = ((vx0 - dxr) as u32, (vy0 - dyr) as u32);
                    let (sw, sh) = (vis_w as u32, vis_h as u32);
                    let place = (vx0 as f32, vy0 as f32, sw as f32, sh as f32);
                    Some((p, ox, oy, (sw, sh), place))
                } else {
                    // Shrunk by the pixel cap or fractional dest: span every
                    // visible sample centre (see `region_span`), and place
                    // by exactly the integers rendered, at the same
                    // sampling phase as the whole-raster draw.
                    let (kx, ky) = (rw / dw, rh / dh);
                    let u_first = (vx0 as f32 + 0.5 - dx) * kx;
                    let u_last = (vx1 as f32 - 0.5 - dx) * kx;
                    let v_first = (vy0 as f32 + 0.5 - dy) * ky;
                    let v_last = (vy1 as f32 - 0.5 - dy) * ky;
                    let (ox, sw) = region_span(u_first, u_last, (kx / 2.0).max(0.5), rw);
                    let (oy, sh) = region_span(v_first, v_last, (ky / 2.0).max(0.5), rh);
                    let place = (
                        dx + ox as f32 * dw / rw,
                        dy + oy as f32 * dh / rh,
                        sw as f32 * dw / rw,
                        sh as f32 * dh / rh,
                    );
                    Some((p, ox, oy, (sw, sh), place))
                }
            }
        } else {
            None
        };
        let Some((p, ox, oy, size, place)) = region else {
            if prefetch
                && full_cand.is_some_and(|cand| prefetch_would_evict_front(&self.store, cand))
            {
                return None;
            }
            return self
                .pdf_page_at(i, width_px)
                .map(|img| (img, snap.unwrap_or(dest)));
        };
        // Cached region at this offset? Move it to the front and use it.
        let hit = {
            let Store::Pdf { rasters, .. } = &mut self.store else {
                return None;
            };
            match rasters.iter().position(|e| {
                e.page == i
                    && e.width == width_px
                    && e.ox == ox
                    && e.oy == oy
                    && e.img.w == size.0
                    && e.img.h == size.1
            }) {
                Some(at) => {
                    let entry = rasters.remove(at);
                    rasters.insert(0, entry);
                    true
                }
                None => false,
            }
        };
        if !hit {
            if prefetch && prefetch_would_evict_front(&self.store, size.0 as u64 * size.1 as u64) {
                return None;
            }
            let img = self.render_pdf_region(i, &p, ox, oy, size)?;
            let Store::Pdf { rasters, .. } = &mut self.store else {
                return None;
            };
            Self::insert_raster(rasters, i, width_px, ox, oy, false, img);
        }
        let Store::Pdf { rasters, .. } = &mut self.store else {
            return None;
        };
        let img = rasters.first().map(|e| &e.img)?;
        Some((img, place))
    }

    /// Warms the cached content box of page `p` alone (one low-res
    /// render), so a later [`Self::pdf_page_ratio`] or turn finds the
    /// trim boxes without rendering neighbours on the turn path.
    pub fn pdf_warm_box(&mut self, p: usize) {
        if let Store::Pdf {
            doc,
            pages,
            boxes,
            trim,
            ..
        } = &mut self.store
        {
            if *trim && p < *pages {
                boxes.entry(p).or_insert_with(|| content_box(doc, p));
            }
        }
    }

    /// Test support: is any raster of page `p` cached?
    #[cfg(test)]
    pub(crate) fn pdf_raster_cached(&self, p: usize) -> bool {
        matches!(&self.store, Store::Pdf { rasters, .. } if rasters.iter().any(|e| e.page == p))
    }

    /// Size of page `i` after trimming, in points (1/72 inch), as
    /// `(width, height)`. Nothing is rendered at full size: the trim box is
    /// found from a small render, once per page, and then kept. The shape is
    /// what the reader needs for the page's height. `None` for other formats
    /// or a page past the end.
    pub fn pdf_page_ratio(&mut self, i: usize) -> Option<(f32, f32)> {
        let Store::Pdf {
            doc,
            pages,
            boxes,
            trim,
            ..
        } = &mut self.store
        else {
            return None;
        };
        if i >= *pages {
            return None;
        }
        let (b, (pw, ph)) = pdf_box(doc, boxes, i, *pages, *trim)?;
        Some(((b[2] - b[0]) * pw, (b[3] - b[1]) * ph))
    }

    /// Whole page `i` at [`PDF_THUMB_W`] pixels wide, for the map. Made by
    /// shrinking a cached whole-page render of the page when there is one,
    /// else by rendering it at that width. At high zoom only a region may
    /// be cached (no whole page to shrink), so the first map draw after
    /// zooming renders the 160 px thumbnail once; in practice reaching a
    /// zoom passes through the fitted view, whose whole raster is cached
    /// and shrinks for free. `None` for other formats or a page past
    /// the end.
    pub fn pdf_thumb(&mut self, i: usize) -> Option<&GrayImage> {
        if !self.has_thumb(i) {
            let made = match self.wider_render(i) {
                Some(img) => img,
                None => self.pdf_page_at(i, PDF_THUMB_W)?.clone(),
            };
            if let Store::Pdf { thumbs, .. } = &mut self.store {
                thumbs.insert(0, (i, made));
                thumbs.truncate(PDF_THUMB_ENTRIES);
            }
        }
        let Store::Pdf { thumbs, .. } = &mut self.store else {
            return None;
        };
        let at = thumbs.iter().position(|(p, _)| *p == i)?;
        let hit = thumbs.remove(at);
        thumbs.insert(0, hit);
        thumbs.first().map(|(_, img)| img)
    }

    fn has_thumb(&self, i: usize) -> bool {
        matches!(&self.store, Store::Pdf { thumbs, .. } if thumbs.iter().any(|(p, _)| *p == i))
    }

    /// A cached whole-page render of page `i` at least [`PDF_THUMB_W`]
    /// wide (the newest such), shrunk to thumb size.
    fn wider_render(&self, i: usize) -> Option<GrayImage> {
        let Store::Pdf { rasters, .. } = &self.store else {
            return None;
        };
        rasters
            .iter()
            .find(|e| e.page == i && e.width >= PDF_THUMB_W && e.whole)
            .map(|e| shrink(&e.img, PDF_THUMB_W))
    }
}

/// Trim box of page `i` (see [`Book::pdf_page_at`] for trimming) as
/// fractions `[x0, y0, x1, y1]`, with the page size in points. Without
/// trimming, or for a blank page, the whole page.
fn pdf_box(
    doc: &PdfDoc,
    boxes: &mut HashMap<usize, Option<[f32; 4]>>,
    i: usize,
    pages: usize,
    trim: bool,
) -> Option<([f32; 4], (f32, f32))> {
    let size = doc.page_size(i).ok()?;
    let b = if trim {
        pdf_trim_box(doc, boxes, i, pages)
    } else {
        [0.0, 0.0, 1.0, 1.0]
    };
    Some((b, size))
}

/// Pixels per point for a `bw` x `bh` point box whose width is `width_px`,
/// lowered so the raster has at most `max_px` pixels.
fn pdf_scale_width(bw: f32, bh: f32, width_px: u32, max_px: u64) -> f32 {
    let (bw, bh) = (f64::from(bw.max(1.0)), f64::from(bh.max(1.0)));
    let s = f64::from(width_px) / bw;
    let shrink = (max_px as f64 / (bw * bh * s * s)).sqrt().min(1.0);
    // Each side stays a valid u16 for the renderer.
    let s = (s * shrink).min(f64::from(u16::MAX) / bw.max(bh));
    s as f32
}

/// `img` resampled to `width` pixels wide, keeping its shape. Averages the
/// source pixels, as the reader does for a page drawn smaller than its raster.
fn shrink(img: &GrayImage, width: u32) -> GrayImage {
    let height = ((u64::from(img.h) * u64::from(width) + u64::from(img.w) / 2)
        / u64::from(img.w.max(1)))
    .max(1) as u32;
    let mut c = Canvas::new(width, height);
    pdf_geom::draw(
        img,
        (0.0, 0.0, width as f32, height as f32),
        Rect::full(width, height),
        &mut c,
    );
    GrayImage {
        w: width,
        h: height,
        pixels: c.pixels,
    }
}

/// The box of page `i` to show, as fractions of the page: the union of
/// the content boxes of page `i` and its two neighbours. The union keeps
/// the scale steady across page turns (a short last page, a page number
/// on one side, odd and even margins) and, unlike a running union of the
/// whole book, does not depend on which pages were read first. A blank
/// page `i` is shown whole. Boxes are found once per page and cached.
fn pdf_trim_box(
    doc: &PdfDoc,
    boxes: &mut HashMap<usize, Option<[f32; 4]>>,
    i: usize,
    pages: usize,
) -> [f32; 4] {
    let mut get = |p: usize| *boxes.entry(p).or_insert_with(|| content_box(doc, p));
    let Some(mut u) = get(i) else {
        return [0.0, 0.0, 1.0, 1.0];
    };
    for n in [i.wrapping_sub(1), i + 1] {
        if n < pages {
            if let Some(b) = get(n) {
                u = [
                    u[0].min(b[0]),
                    u[1].min(b[1]),
                    u[2].max(b[2]),
                    u[3].max(b[3]),
                ];
            }
        }
    }
    u
}

/// Content box of page `p` from a low-res render: rows and columns with
/// at least `PDF_TRIM_MIN_INK` ink pixels, padded. `None` when blank (or
/// when the page does not render: it is then shown whole).
fn content_box(doc: &PdfDoc, p: usize) -> Option<[f32; 4]> {
    let page = doc.render_page(p, PDF_TRIM_SIDE).ok()?;
    let mut px = page.gray;
    tone_map(&mut px);
    ink_box(&px, page.w, page.h)
}

/// Cover of a PDF: page 1 trimmed like the reader, rendered at the target
/// size so that it is not resampled twice. Aspect fill, centre crop.
fn pdf_cover(doc: &PdfDoc, max_w: u32, max_h: u32) -> Option<GrayImage> {
    let (pw, ph) = doc.page_size(0).ok()?;
    let b = content_box(doc, 0).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (bw, bh) = ((b[2] - b[0]) * pw, (b[3] - b[1]) * ph);
    // The scale at which the trimmed box covers the target; the overflow
    // on the longer side is cropped equally from both ends.
    let scale = (max_w as f32 / bw.max(1.0)).max(max_h as f32 / bh.max(1.0));
    let x = b[0] * pw * scale + (bw * scale - max_w as f32) / 2.0;
    let y = b[1] * ph * scale + (bh * scale - max_h as f32) / 2.0;
    let gray = doc.render_region(0, scale, (x, y), (max_w, max_h)).ok()?;
    let mut pixels = gray.gray;
    tone_map(&mut pixels);
    Some(GrayImage {
        w: gray.w,
        h: gray.h,
        pixels,
    })
}

/// A TOC label as shown, as the prototype's `tok()` writes it: whitespace
/// collapsed, a leading "CHAPTER" written "Chapter", and one trailing full
/// stop dropped. `None` when nothing is left.
fn toc_title(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let cased = match collapsed.strip_prefix("CHAPTER") {
        Some(rest) => format!("Chapter{rest}"),
        None => collapsed.to_string(),
    };
    let title = cased
        .strip_suffix('.')
        .unwrap_or(&cased)
        .trim_end()
        .to_string();
    (!title.is_empty()).then_some(title)
}

/// The text of a block as pieces in reading order: `Some(text)` for text,
/// `None` where one block or item ends and the next begins.
fn block_pieces<'a>(b: &'a Block, out: &mut Vec<Option<&'a str>>) {
    match b {
        Block::Heading { text, .. } | Block::Paragraph(text) => runs_pieces(text, out),
        Block::List { items, .. } => {
            for item in items {
                for block in item {
                    block_pieces(block, out);
                }
                out.push(None);
            }
        }
        Block::Quote(blocks) => {
            for block in blocks {
                block_pieces(block, out);
                out.push(None);
            }
        }
        Block::Code(text) => out.push(Some(text.as_str())),
        Block::Table { rows } => {
            for cell in rows.iter().flatten() {
                runs_pieces(cell, out);
                out.push(None);
            }
        }
        Block::Image { .. } | Block::Rule => {}
    }
}

fn runs_pieces<'a>(runs: &'a [Run], out: &mut Vec<Option<&'a str>>) {
    out.extend(runs.iter().map(|r| Some(r.text.as_str())));
}

/// `text` without its first `*n` chars; `*n` is left as what was not
/// skipped. Chars are counted as `Block::text_len` counts them.
fn skip_chars<'a>(text: &'a str, n: &mut usize) -> &'a str {
    if *n == 0 {
        return text;
    }
    let chars = text.chars().count();
    if *n >= chars {
        *n -= chars;
        return "";
    }
    let at = text.char_indices().nth(*n).map_or(text.len(), |(at, _)| at);
    *n = 0;
    &text[at..]
}

/// Adds the words of `text` to `words`. `in_word` carries over between pieces.
fn count_words(text: &str, in_word: &mut bool, words: &mut usize) {
    for c in text.chars() {
        if c.is_whitespace() {
            *in_word = false;
        } else if !*in_word {
            *in_word = true;
            *words += 1;
        }
    }
}

/// The padded box around the ink in a `w` x `h` gray raster, as fractions.
fn ink_box(px: &[u8], w: u32, h: u32) -> Option<[f32; 4]> {
    let (w, h) = (w as usize, h as usize);
    let mut rows = vec![0usize; h];
    let mut cols = vec![0usize; w];
    for (y, row) in px.chunks_exact(w).enumerate() {
        for (x, &v) in row.iter().enumerate() {
            if v < PDF_TRIM_INK {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    let span = |counts: &[usize]| {
        let first = counts.iter().position(|&n| n >= PDF_TRIM_MIN_INK)?;
        let last = counts.iter().rposition(|&n| n >= PDF_TRIM_MIN_INK)?;
        Some((first as f32, last as f32 + 1.0))
    };
    let (x0, x1) = span(&cols)?;
    let (y0, y1) = span(&rows)?;
    let pad = (PDF_TRIM_PAD * w.max(h) as f32).max(PDF_TRIM_MIN_PAD);
    let (w, h) = (w as f32, h as f32);
    Some([
        (x0 - pad).max(0.0) / w,
        (y0 - pad).max(0.0) / h,
        (x1 + pad).min(w) / w,
        (y1 + pad).min(h) / h,
    ])
}

/// Applies `PDF_GAMMA` and quantises to the 16 grays the panel shows
/// (multiples of 17). No dithering: text edges stay clean, with no noise.
fn tone_map(pixels: &mut [u8]) {
    let mut lut = [0u8; 256];
    for (v, out) in lut.iter_mut().enumerate() {
        let toned = (v as f32 / 255.0).powf(PDF_GAMMA) * 15.0;
        *out = (toned.round() as u8) * 17;
    }
    for p in pixels {
        *p = lut[*p as usize];
    }
}

/// Image source for one book. Any failure gives `None`.
pub struct BookImages<'a> {
    book: &'a mut Book,
}

impl ImageSource for BookImages<'_> {
    fn load(&mut self, src: &str) -> Option<GrayImage> {
        if let Some(page) = src.strip_prefix("pdf:") {
            // Layout only sizes the page; the app draws it with `pdf_page_at`.
            return self.book.pdf_image(page.parse().ok()?).map(fit);
        }
        if self.book.pictures.sizes.get(src) == Some(&None) {
            return None;
        }
        let cache = &mut self.book.pictures.decoded;
        if let Some(at) = cache.iter().position(|(s, _)| s == src) {
            let hit = cache.remove(at);
            cache.insert(0, hit);
            return Some(cache[0].1.clone());
        }
        #[cfg(test)]
        decodes::bump();
        let img = self.book.image_bytes(src).and_then(|b| decode(&b));
        let size = img.as_ref().map(|i| (i.w, i.h));
        let known = self.book.pictures.sizes.insert(src.to_string(), size);
        if size.is_none() && matches!(known, Some(Some(_))) {
            self.book.pictures.misjudged = true;
        }
        let img = img?;
        let cache = &mut self.book.pictures.decoded;
        cache.insert(0, (src.to_string(), img.clone()));
        while cache.iter().map(|(_, i)| i.pixels.len()).sum::<usize>() > PICTURE_CACHE_BYTES {
            cache.pop();
        }
        Some(img)
    }

    /// From the header alone. A picture with a good header and broken data
    /// has a size until a `load` has failed; then it has none, so that later
    /// layouts agree with what is drawn.
    fn size(&mut self, src: &str) -> Option<(u32, u32)> {
        if let Some(page) = src.strip_prefix("pdf:") {
            // The size of the raster, from the trim box alone.
            let p = self
                .book
                .pdf_render_params(page.parse().ok()?, PDF_LAYOUT_W)?;
            let side = |v: f32| (v.round() as u32).max(1);
            return Some(fit_size(side(p.bw), side(p.bh)));
        }
        if let Some(&size) = self.book.pictures.sizes.get(src) {
            return size;
        }
        let size = self.book.image_bytes(src).and_then(|b| {
            let (w, h) = dimensions(&b)?;
            Some(fit_size(w, h))
        });
        self.book.pictures.sizes.insert(src.to_string(), size);
        size
    }
}

/// Lightweight metadata for the Library list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BookMetadata {
    pub title: String,
    pub author: Option<String>,
    /// PDF page count; `None` for other formats or on any error.
    pub pages: Option<usize>,
    /// Chapters (EPUB spine) or pages (PDF); 1 for Markdown and text.
    pub chapters: usize,
}

/// Title, author and PDF page count for the Library list.
/// Falls back to the file name on any error.
pub fn metadata(books_dir: &Path, rel: &str) -> BookMetadata {
    metadata_checked(books_dir, rel).unwrap_or_else(|fallback| fallback)
}

/// As `metadata`, but says whether the book opened: `Err` carries the
/// file-name fallback. The book is opened once either way.
pub fn metadata_checked(books_dir: &Path, rel: &str) -> Result<BookMetadata, BookMetadata> {
    match Book::open(books_dir, rel) {
        Ok(b) => {
            let pages = (b.format == Format::Pdf).then(|| b.spine_len());
            let chapters = b.spine_len();
            Ok(BookMetadata {
                title: b.title,
                author: b.author,
                pages,
                chapters,
            })
        }
        Err(_) => Err(BookMetadata {
            title: stem_or_name(rel),
            author: None,
            pages: None,
            chapters: 1,
        }),
    }
}

/// Title and author for the Library list. Falls back to the file name on any error.
pub fn title_author(books_dir: &Path, rel: &str) -> (String, Option<String>) {
    let m = metadata(books_dir, rel);
    (m.title, m.author)
}

/// The cover of the book at `books_dir/rel`, scaled to cover a `max_w` x
/// `max_h` box (aspect fill, centre crop), as 8-bit gray. EPUB: the cover
/// image named by the package. PDF: page 1, trimmed like the reader. `None`
/// for other formats, for a size that is empty or too large, and on any
/// failure. Obeys the same decode limits as page images.
pub fn cover_image(books_dir: &Path, rel: &str, max_w: u32, max_h: u32) -> Option<GrayImage> {
    if max_w == 0 || max_h == 0 || u64::from(max_w) * u64::from(max_h) > PDF_MAX_RASTER_PX {
        return None;
    }
    Book::open(books_dir, rel).ok()?.cover(max_w, max_h)
}

/// Page count for PDFs (the Library shows "Pg n/count").
/// `None` for other formats and on any error.
pub fn page_count(books_dir: &Path, rel: &str) -> Option<usize> {
    metadata(books_dir, rel).pages
}

fn open_folder(books_dir: &Path, rel: &str, name: &str) -> Result<Book, BookError> {
    // iBooks keeps some EPUBs as unpacked folders. We read only zipped EPUBs.
    if extension(rel) == "epub" {
        return Err(BookError::Damaged(format!(
            "{name} (unpacked EPUB folders are not supported)"
        )));
    }
    let dir = books_dir.join(rel);
    let md = find_md(&dir).ok_or_else(|| BookError::Damaged(format!("{name} (no .md file)")))?;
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

/// The first .md at the folder root, else the first .md in a subfolder.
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

fn open_epub(path: &Path, rel: &str, name: &str) -> Result<Book, BookError> {
    let size = fs::metadata(path)?.len();
    let file = BufReader::new(File::open(path)?);
    let epub = Epub::open(file).map_err(|e| named(e.into(), name))?;
    let meta: Meta = epub.meta();
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Epub,
        title: nonempty(meta.title).unwrap_or_else(|| stem(rel)),
        author: nonempty(meta.author),
        name: name.to_string(),
        size,
        store: Store::Epub(epub),
        toc: None,
        pictures: Pictures::default(),
    })
}

fn md_book(
    books_dir: &Path,
    rel: &str,
    md_path: &Path,
    dir_rel: String,
    name: &str,
    fallback: String,
) -> Result<Book, BookError> {
    let bytes = read_capped(md_path, name)?;
    let (text, replaced) = folio_doc::decode_utf8(&bytes);
    let (meta, mut chapter) = markdown::parse(&text);
    // Offsets are in decoded-text terms; the footer and saved position use file bytes.
    for at in &mut chapter.byte_offsets {
        *at = folio_doc::source_offset(&replaced, *at);
    }
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Md,
        title: nonempty(meta.title).unwrap_or(fallback),
        author: nonempty(meta.author),
        name: name.to_string(),
        size: bytes.len() as u64,
        store: Store::Md {
            chapter,
            root: books_dir.to_path_buf(),
            dir_rel,
        },
        toc: None,
        pictures: Pictures::default(),
    })
}

fn open_pdf(path: &Path, rel: &str, name: &str) -> Result<Book, BookError> {
    let size = fs::metadata(path)?.len();
    if size > MAX_PDF_BYTES {
        return Err(BookError::Damaged(format!("{name} (too large)")));
    }
    let doc = PdfDoc::open(fs::read(path)?).map_err(|e| match e {
        PdfError::Encrypted => BookError::Password(name.to_string()),
        PdfError::Invalid => BookError::Damaged(name.to_string()),
    })?;
    let pages = doc.page_count();
    let (title, author) = doc.meta();
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Pdf,
        title: nonempty(title).unwrap_or_else(|| stem(rel)),
        author: nonempty(author),
        name: name.to_string(),
        size,
        store: Store::Pdf {
            doc,
            pages,
            boxes: HashMap::new(),
            trim: PDF_TRIM,
            rasters: Vec::new(),
            thumbs: Vec::new(),
        },
        toc: None,
        pictures: Pictures::default(),
    })
}

fn open_txt(path: &Path, rel: &str, name: &str) -> Result<Book, BookError> {
    let bytes = read_capped(path, name)?;
    let chapter = folio_doc::txt::parse(&bytes);
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Txt,
        title: stem(rel),
        author: None,
        name: name.to_string(),
        size: bytes.len() as u64,
        store: Store::Txt { chapter },
        toc: None,
        pictures: Pictures::default(),
    })
}

fn read_capped(path: &Path, name: &str) -> Result<Vec<u8>, BookError> {
    if fs::metadata(path)?.len() > MAX_TEXT_BYTES {
        return Err(BookError::Damaged(format!("{name} (too large)")));
    }
    Ok(fs::read(path)?)
}

/// Decodes an image, refuses huge ones, and shrinks it to fit the page box.
fn decode(bytes: &[u8]) -> Option<GrayImage> {
    decode_luma(bytes).map(fit)
}

/// Decodes an image to 8-bit gray at its own size, refusing one over the
/// decode limits (`MAX_PIXELS`, `MAX_SIDE`, `MAX_DECODE_ALLOC`).
fn decode_luma(bytes: &[u8]) -> Option<GrayImage> {
    dimensions(bytes)?;
    let luma = image_reader(bytes)?.decode().ok()?.to_luma8();
    let (w, h) = luma.dimensions();
    Some(GrayImage {
        w,
        h,
        pixels: luma.into_raw(),
    })
}

/// The size in the header, `None` past the decode limits.
fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let (w, h) = image_reader(bytes)?.into_dimensions().ok()?;
    (u64::from(w) * u64::from(h) <= MAX_PIXELS).then_some((w, h))
}

/// A format-guessing reader over `bytes`, with decode limits set.
fn image_reader(bytes: &[u8]) -> Option<image::ImageReader<Cursor<&[u8]>>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    // `Limits` is non-exhaustive, so set the fields on a default value.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    Some(reader)
}

/// Box-average downscale so that the image fits in MAX_W x MAX_H.
fn fit(src: GrayImage) -> GrayImage {
    if src.w <= MAX_W && src.h <= MAX_H {
        return src;
    }
    let (nw, nh) = fit_size(src.w, src.h);
    resample(&src, nw, nh)
}

/// The size [`fit`] gives a `w` x `h` image.
fn fit_size(w: u32, h: u32) -> (u32, u32) {
    if w <= MAX_W && h <= MAX_H {
        return (w, h);
    }
    let scale = f64::min(
        f64::from(MAX_W) / f64::from(w),
        f64::from(MAX_H) / f64::from(h),
    );
    let nw = ((f64::from(w) * scale).floor() as u32).clamp(1, MAX_W);
    let nh = ((f64::from(h) * scale).floor() as u32).clamp(1, MAX_H);
    (nw, nh)
}

/// Scales `src` to cover a `max_w` x `max_h` box: cropped to the same
/// aspect ratio, centred, then resampled to the box size.
fn cover_fit(src: GrayImage, max_w: u32, max_h: u32) -> GrayImage {
    let (sw, sh) = (u64::from(src.w), u64::from(src.h));
    let (tw, th) = (u64::from(max_w.max(1)), u64::from(max_h.max(1)));
    // Compared by cross-multiplying, so that the ratios stay integers.
    let (cw, ch) = if sw * th > sh * tw {
        (sh * tw / th, sh)
    } else {
        (sw, sw * th / tw)
    };
    let (cw, ch) = (cw.max(1), ch.max(1));
    let (x0, y0) = ((sw - cw) / 2, (sh - ch) / 2);
    let mut pixels = Vec::with_capacity((cw * ch) as usize);
    for y in y0..y0 + ch {
        let row = (y * sw) as usize;
        pixels.extend_from_slice(&src.pixels[row + x0 as usize..row + (x0 + cw) as usize]);
    }
    let cropped = GrayImage {
        w: cw as u32,
        h: ch as u32,
        pixels,
    };
    resample(&cropped, max_w.max(1), max_h.max(1))
}

/// Box-average resample of `src` to `dw` x `dh` (both at least 1). Upscaling
/// repeats source pixels.
fn resample(src: &GrayImage, dw: u32, dh: u32) -> GrayImage {
    let (sw, sh) = (u64::from(src.w), u64::from(src.h));
    let (dw, dh) = (u64::from(dw), u64::from(dh));
    let mut out = vec![0u8; (dw * dh) as usize];
    for y in 0..dh {
        let y0 = y * sh / dh;
        let y1 = ((y + 1) * sh / dh).max(y0 + 1);
        for x in 0..dw {
            let x0 = x * sw / dw;
            let x1 = ((x + 1) * sw / dw).max(x0 + 1);
            let mut sum = 0u64;
            let mut n = 0u64;
            for sy in y0..y1 {
                let row = (sy * sw) as usize;
                for sx in x0..x1 {
                    sum += u64::from(src.pixels[row + sx as usize]);
                    n += 1;
                }
            }
            out[(y * dw + x) as usize] = (sum / n) as u8;
        }
    }
    GrayImage {
        w: dw as u32,
        h: dh as u32,
        pixels: out,
    }
}

fn epub_progress(spine: u32, len: usize) -> String {
    let len = len.max(1);
    let idx = spine as usize;
    let pct = idx * 100 / len;
    format!("Ch {}/{} · {}%", idx + 1, len, pct)
}

fn percent(byte: u64, size: u64) -> u64 {
    if size == 0 {
        return 0;
    }
    (byte.saturating_mul(100) / size).min(100)
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// File name with extension, or folder name.
fn display_name(rel: &str) -> String {
    Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

/// File name without extension.
fn stem(rel: &str) -> String {
    Path::new(rel)
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

/// Stem for book files, full name for folders.
fn stem_or_name(rel: &str) -> String {
    match extension(rel).as_str() {
        "epub" | "md" | "txt" | "pdf" => stem(rel),
        _ => display_name(rel),
    }
}

/// Folder of `rel` relative to the books folder: "" at the top level.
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

/// A small valid PDF with one line of text per page, for tests and
/// the `folio render --screens` seed.
pub fn sample_pdf(title: &str, page_texts: &[&str]) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: String = (0..page_texts.len())
        .map(|i| format!("{} 0 R ", 4 + i * 2))
        .collect();
    objs.push(
        format!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            page_texts.len()
        )
        .into_bytes(),
    );
    objs.push(format!("<< /Title ({title}) /Author (Folio Test) >>").into_bytes());
    for (i, text) in page_texts.iter().enumerate() {
        let cont = 5 + i * 2;
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                 /Resources << /Font << /F1 {} 0 R >> >> /Contents {cont} 0 R >>",
                4 + page_texts.len() * 2
            )
            .into_bytes(),
        );
        let stream = format!("BT /F1 24 Tf 72 720 Td ({text}) Tj ET");
        objs.push(
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            )
            .into_bytes(),
        );
    }
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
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

#[cfg(test)]
mod tests {
    use super::*;
    use folio_layout::Canvas;
    use tempfile::tempdir;

    fn write(dir: &Path, rel: &str, data: &[u8]) {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, data).unwrap();
    }

    fn write_pdf(dir: &Path, name: &str, title: &str, pages: &[&str]) {
        write(dir, name, &sample_pdf(title, pages));
    }

    #[test]
    fn pdf_opens_with_meta_and_page_count() {
        let d = tempdir().unwrap();
        write_pdf(d.path(), "doc.pdf", "Hello Title", &["First", "Second"]);
        let b = Book::open(d.path(), "doc.pdf").unwrap();
        assert_eq!(b.format, Format::Pdf);
        assert_eq!(b.spine_len(), 2);
        assert_eq!(b.title, "Hello Title");
        assert_eq!(b.author.as_deref(), Some("Folio Test"));
        assert_eq!(page_count(d.path(), "doc.pdf"), Some(2));
    }

    fn fixture_pdf() -> (tempfile::TempDir, Book) {
        let d = tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/three-page.pdf");
        fs::copy(src, d.path().join("three.pdf")).unwrap();
        let b = Book::open(d.path(), "three.pdf").unwrap();
        (d, b)
    }

    #[test]
    fn pdf_page_is_rastered_at_the_width_asked_and_is_tone_mapped() {
        let (_d, mut b) = fixture_pdf();
        // The whole page, so its shape is the paper's.
        b.set_pdf_trim(false);
        let img = b.pdf_page_at(0, 1800).unwrap().clone();
        assert!(img.w.abs_diff(1800) <= 1, "w {}", img.w);
        // Tone-mapped to the 16 panel grays, with the text drawn.
        assert!(img.pixels.iter().all(|&v| v % 17 == 0));
        let (w, h) = (img.w, img.h);
        let mut sharp = Canvas::new(w, h);
        pdf_geom::draw(
            &img,
            (0.0, 0.0, w as f32, h as f32),
            Rect::full(w, h),
            &mut sharp,
        );
        assert!(sharp.pixels.iter().any(|&v| v < 64), "text ink in view");
    }

    #[test]
    fn pdf_cache_renders_each_page_and_width_once() {
        let (_d, mut b) = fixture_pdf();
        let start = renders::get();
        b.pdf_page_at(0, 200).unwrap();
        let first = renders::get() - start;
        assert!(first >= 1);
        // Again (a pan, a redraw): no render.
        b.pdf_page_at(0, 200).unwrap();
        assert_eq!(renders::get() - start, first);
        // Turn forward: one new render. The page-0 raster is kept (bounded
        // cache), so turning back is a hit, not a re-render.
        b.pdf_page_at(1, 200).unwrap();
        assert_eq!(renders::get() - start, first + 1);
        b.pdf_page_at(0, 200).unwrap();
        assert_eq!(renders::get() - start, first + 1, "turn back: cached");
        // The layout's `pdf:` image is 600 wide: one more render.
        b.images().load("pdf:0").unwrap();
        assert_eq!(renders::get() - start, first + 2);
        // Another width renders again, and older widths stay cached too.
        b.pdf_page_at(0, 300).unwrap();
        assert_eq!(renders::get() - start, first + 3);
        b.pdf_page_at(0, 200).unwrap();
        assert_eq!(renders::get() - start, first + 3, "zoom back: cached");
        let Store::Pdf { rasters, .. } = &b.store else {
            unreachable!()
        };
        assert!(
            rasters
                .iter()
                .any(|e| e.page == 0 && e.width == 300 && e.ox == 0),
            "the newest raster is held, with older ones within the cap"
        );
        assert!(raster_bytes(rasters) <= PDF_RASTER_CACHE_BYTES);
    }

    #[test]
    fn raster_cache_evicts_oldest_past_the_byte_cap() {
        // Pure eviction, with fake entries of known sizes: three 8 MB
        // rasters cannot all fit under the 16 MB cap.
        let entry = |page: usize, px: usize| RasterEntry {
            page,
            width: 100,
            ox: 0,
            oy: 0,
            whole: true,
            img: GrayImage {
                w: px as u32,
                h: 1,
                pixels: vec![0; px],
            },
        };
        let mb = 8 * 1024 * 1024;
        let mut rasters = vec![entry(2, mb), entry(1, mb), entry(0, mb)];
        trim_rasters(&mut rasters);
        assert!(raster_bytes(&rasters) <= PDF_RASTER_CACHE_BYTES);
        assert_eq!(
            rasters.iter().map(|e| e.page).collect::<Vec<_>>(),
            vec![2, 1],
            "newest kept, oldest dropped"
        );
        // One entry bigger than the cap is still kept (it is the page on screen).
        let mut rasters = vec![entry(0, (PDF_RASTER_CACHE_BYTES + 16) as usize)];
        trim_rasters(&mut rasters);
        assert_eq!(rasters.len(), 1);
    }

    #[test]
    fn pdf_rasters_of_recent_pages_are_held_together() {
        let (_d, mut b) = fixture_pdf();
        b.pdf_page_at(0, 200).unwrap();
        b.pdf_page_at(1, 200).unwrap();
        let Store::Pdf { rasters, .. } = &b.store else {
            unreachable!()
        };
        assert!(rasters.iter().any(|e| e.page == 0 && e.width == 200));
        assert!(rasters.iter().any(|e| e.page == 1 && e.width == 200));
        assert_eq!(rasters.first().map(|e| (e.page, e.width)), Some((1, 200)));
    }

    #[test]
    fn an_a4_page_at_the_reader_width_is_not_shrunk() {
        // A4 is 595 x 842 points; the reader draws pages up to 2400 px wide.
        let s = pdf_scale_width(595.0, 842.0, 2400, PDF_MAX_RASTER_PX);
        assert!((595.0 * f64::from(s) - 2400.0).abs() < 1.0, "scale {s}");
        assert!(2400.0 * (842.0 * f64::from(s)) <= PDF_MAX_RASTER_PX as f64);
    }

    #[test]
    fn pdf_scale_width_fits_the_width_and_caps_pixels() {
        // A Letter page at 600 px wide is 600 px wide, 792 * 600 / 612 high.
        let s = pdf_scale_width(612.0, 792.0, 600, PDF_MAX_RASTER_PX);
        assert!((612.0 * s - 600.0).abs() < 1.0);
        // Past the cap the raster shrinks to hold at most the cap.
        for width in [600u32, 4000] {
            let cap = 1_000_000u64;
            let s = pdf_scale_width(612.0, 792.0, width, cap);
            let (w, h) = (612.0 * s, 792.0 * s);
            assert!(w * h <= cap as f32 * 1.001, "{} px > {cap}", w * h);
        }
        // Each side stays a valid u16 for the renderer, even for a tiny page.
        let s = pdf_scale_width(0.0, 1.0e9, 4000, PDF_MAX_RASTER_PX);
        assert!(1.0e9 * f64::from(s) <= f64::from(u16::MAX) + 1.0);
    }

    /// Ink pixels of page `p` rendered whole at `side`, as page fractions.
    fn ink_points(doc: &PdfDoc, p: usize, side: u32) -> Vec<(f32, f32)> {
        let page = doc.render_page(p, side).unwrap();
        let mut px = page.gray;
        tone_map(&mut px);
        let w = page.w as usize;
        px.iter()
            .enumerate()
            .filter(|(_, &v)| v < PDF_TRIM_INK)
            .map(|(k, _)| {
                (
                    (k % w) as f32 / page.w as f32,
                    (k / w) as f32 / page.h as f32,
                )
            })
            .collect()
    }

    #[test]
    fn pdf_trim_box_is_tighter_than_the_page_and_holds_all_ink() {
        let (d, _) = fixture_pdf();
        let doc = PdfDoc::open(fs::read(d.path().join("three.pdf")).unwrap()).unwrap();
        let mut boxes = HashMap::new();
        for p in 0..3 {
            let own = content_box(&doc, p).expect("page has ink");
            let b = pdf_trim_box(&doc, &mut boxes, p, 3);
            // One-inch margins of a Letter page: about 12% each side.
            assert!(b[0] > 0.05 && b[1] > 0.03, "page {p}: {b:?}");
            assert!(b[2] < 0.95 && b[3] < 0.97, "page {p}: {b:?}");
            // The shown box holds the page's own box (the union with its
            // neighbours only grows it) and every ink pixel, at high res.
            assert!(b[0] <= own[0] && b[1] <= own[1] && b[2] >= own[2] && b[3] >= own[3]);
            for (x, y) in ink_points(&doc, p, 1600) {
                assert!(
                    x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3],
                    "page {p}: ink at ({x}, {y}) outside {b:?}"
                );
            }
        }
        assert_eq!(boxes.len(), 3, "each page looked at once");
    }

    #[test]
    fn trimmed_page_fills_the_width_and_draws_its_content_larger() {
        let (_d, mut b) = fixture_pdf();
        let ink = |img: &GrayImage| img.pixels.iter().filter(|&&v| v < 128).count();
        let trimmed = b.pdf_page_at(0, 600).unwrap().clone();
        b.set_pdf_trim(false);
        let whole = b.pdf_page_at(0, 600).unwrap().clone();
        // The trimmed page is as wide as asked; the whole page is the same width
        // but shows its margins, so its content is smaller.
        assert!(trimmed.w.abs_diff(600) <= 1, "trimmed w {}", trimmed.w);
        assert!(
            ink(&trimmed) > ink(&whole) * 3 / 2,
            "trimmed {} vs whole {}",
            ink(&trimmed),
            ink(&whole)
        );
    }

    #[test]
    fn blank_page_is_not_trimmed() {
        let d = tempdir().unwrap();
        write_pdf(d.path(), "doc.pdf", "T", &["", "Text"]);
        let mut b = Book::open(d.path(), "doc.pdf").unwrap();
        {
            let Store::Pdf { doc, .. } = &b.store else {
                unreachable!()
            };
            assert_eq!(content_box(doc, 0), None);
            let mut boxes = HashMap::new();
            assert_eq!(pdf_trim_box(doc, &mut boxes, 0, 2), [0.0, 0.0, 1.0, 1.0]);
        }
        let trimmed = b.pdf_page_at(0, 600).unwrap().clone();
        b.set_pdf_trim(false);
        let whole = b.pdf_page_at(0, 600).unwrap();
        assert_eq!((trimmed.w, trimmed.h), (whole.w, whole.h));
    }

    #[test]
    fn ink_box_ignores_specks_and_pads() {
        let (w, h) = (100u32, 200u32);
        let mut px = vec![255u8; (w * h) as usize];
        // A lone speck: blank.
        px[(10 * w + 10) as usize] = 0;
        assert_eq!(ink_box(&px, w, h), None);
        // A block of ink at x 40..60, y 80..120: padded by 1.5% of 200 = 3,
        // raised to the 4 px minimum. The speck does not widen it.
        for y in 80..120 {
            for x in 40..60 {
                px[(y * w + x) as usize] = 0;
            }
        }
        let b = ink_box(&px, w, h).unwrap();
        assert_eq!(b, [36.0 / 100.0, 76.0 / 200.0, 64.0 / 100.0, 124.0 / 200.0]);
    }

    #[test]
    fn pan_clamps_inside_the_trimmed_box() {
        use crate::pdf_geom::{Panel, PdfGeom};
        let (_d, mut b) = fixture_pdf();
        let (w, h) = b.pdf_page_ratio(0).unwrap();
        let mut g = PdfGeom::new();
        g.set_page(w, h);
        g.set_screen(false, Panel::None);
        g.zoom_to(3.0, 300.0, 400.0);
        // Far pan: the page's far edges stop at the view's far edges, which
        // are the trimmed box's edges, not the paper's.
        g.pan_by(-100_000.0, -100_000.0);
        let (x, y, dw, dh) = g.dest();
        let view = g.view();
        assert!((x + dw - (view.x + view.w as i32) as f32).abs() < 1.0);
        assert!((y + dh - (view.y + view.h as i32) as f32).abs() < 1.5);
        // And the raster drawn there is the trimmed box: it is the width of the page.
        let img = b.pdf_page_at(0, dw.round() as u32).unwrap().clone();
        assert!(img.w.abs_diff(dw.round() as u32) <= 1);
    }

    #[test]
    fn tone_map_keeps_white_and_black_and_darkens_midtones() {
        let mut px: Vec<u8> = (0..=255).collect();
        tone_map(&mut px);
        assert_eq!(px[0], 0);
        assert_eq!(px[255], 255);
        assert_eq!(px[250], 255, "near-white paper stays white");
        assert!(px[128] < 128, "midtone darkened: {}", px[128]);
        assert!(px.iter().all(|&v| v % 17 == 0), "16 levels");
        assert!(px.windows(2).all(|w| w[0] <= w[1]), "monotonic");
    }

    #[test]
    fn pdf_chapter_renders_image_in_page_box() {
        let d = tempdir().unwrap();
        write_pdf(d.path(), "doc.pdf", "T", &["First", "Second"]);
        let mut b = Book::open(d.path(), "doc.pdf").unwrap();
        let ch = b.chapter(1).unwrap();
        assert!(matches!(ch.blocks.as_slice(), [Block::Image { .. }]));
        let img = b.images().load("pdf:1").expect("renders");
        assert!(img.w <= MAX_W && img.h <= MAX_H);
        assert_eq!(img.pixels.len(), img.w as usize * img.h as usize);
        assert!(img.pixels.iter().any(|&v| v < 128), "no text ink");
        assert!(b.chapter(2).is_err(), "only 2 pages");
    }

    #[test]
    fn pdf_progress_is_page_over_count() {
        let d = tempdir().unwrap();
        write_pdf(d.path(), "doc.pdf", "T", &["A", "B", "C"]);
        let b = Book::open(d.path(), "doc.pdf").unwrap();
        assert_eq!(b.progress_label(0, 0), "Pg 1/3");
        assert_eq!(b.progress_label(2, 0), "Pg 3/3");
        write(d.path(), "notes.txt", b"hi");
        assert_eq!(page_count(d.path(), "notes.txt"), None);
    }

    #[test]
    fn pdf_junk_is_damaged() {
        let d = tempdir().unwrap();
        write(d.path(), "bad.pdf", b"not a pdf");
        let err = Book::open(d.path(), "bad.pdf").err().expect("should fail");
        assert!(matches!(err, BookError::Damaged(_)));
    }

    #[test]
    fn txt_title_falls_back_to_file_name() {
        let d = tempdir().unwrap();
        write(d.path(), "Moby Dick.txt", b"Call me Ishmael.");
        let b = Book::open(d.path(), "Moby Dick.txt").unwrap();
        assert_eq!(b.title, "Moby Dick");
        assert_eq!(b.format, Format::Txt);
        assert_eq!(b.spine_len(), 1);
        assert_eq!(b.author, None);
    }

    #[test]
    fn md_title_falls_back_to_file_name() {
        let d = tempdir().unwrap();
        write(d.path(), "notes.md", b"Just some text.");
        let b = Book::open(d.path(), "notes.md").unwrap();
        assert_eq!(b.title, "notes");
        assert_eq!(b.format, Format::Md);
    }

    #[test]
    fn md_front_matter_title() {
        let d = tempdir().unwrap();
        write(
            d.path(),
            "plan.md",
            b"---\ntitle: Front Title\n---\n\nSome body text.\n",
        );
        let b = Book::open(d.path(), "plan.md").unwrap();
        assert_eq!(b.title, "Front Title");
    }

    #[test]
    fn folder_book_loads_image_from_md_folder() {
        let d = tempdir().unwrap();
        write(d.path(), "Trip/guide.md", b"Some text ![pic](pic.png)\n");
        let img = image::GrayImage::new(4, 4);
        img.save(d.path().join("Trip/pic.png")).unwrap();

        let mut b = Book::open(d.path(), "Trip").unwrap();
        assert_eq!(b.title, "Trip");
        assert_eq!(b.format, Format::Md);
        let loaded = b.images().load("pic.png");
        let loaded = loaded.expect("image should load");
        assert_eq!((loaded.w, loaded.h), (4, 4));
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::GrayImage::new(w, h)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn picture_size_is_the_loaded_size_without_a_decode() {
        use image::ImageFormat::{Gif, Jpeg, Png};
        let d = tempdir().unwrap();
        let mut names = Vec::new();
        for (ext, format) in [("png", Png), ("jpg", Jpeg), ("gif", Gif)] {
            for (w, h) in [(40, 30), (600, 800), (1300, 700), (601, 1999), (3000, 2)] {
                let name = format!("{w}x{h}.{ext}");
                let img = image::DynamicImage::ImageLuma8(image::GrayImage::new(w, h));
                let img = match format {
                    Gif => image::DynamicImage::ImageRgba8(img.to_rgba8()),
                    _ => img,
                };
                img.save_with_format(d.path().join(&name), format).unwrap();
                names.push(name);
            }
        }
        write_pdf(d.path(), "doc.pdf", "T", &["First", ""]);
        let mut b = md_fixture(d.path(), "text");
        for name in &names {
            let before = decodes::get();
            let size = b.images().size(name).expect(name);
            assert_eq!(decodes::get(), before, "{name}: header only");
            let img = b.images().load(name).unwrap();
            assert_eq!(size, (img.w, img.h), "{name}");
        }
        assert_eq!(b.images().size("gone.png"), None);
        let mut pdf = Book::open(d.path(), "doc.pdf").unwrap();
        for src in ["pdf:0", "pdf:1"] {
            let before = renders::get();
            let size = pdf.images().size(src).unwrap();
            assert_eq!(renders::get(), before, "no raster");
            let img = pdf.images().load(src).unwrap();
            assert_eq!(size, (img.w, img.h), "{src}");
        }
    }

    #[test]
    fn a_picture_decodes_once_and_the_cache_is_bounded() {
        let d = tempdir().unwrap();
        for i in 0..9 {
            write(d.path(), &format!("{i}.png"), &png_bytes(600, 800));
        }
        // A good header with no data after it.
        write(d.path(), "cut.png", &png_bytes(600, 800)[..45]);
        let mut b = md_fixture(d.path(), "text");
        let start = decodes::get();
        b.images().load("0.png").unwrap();
        b.images().load("0.png").unwrap();
        assert_eq!(decodes::get() - start, 1);
        for i in 0..9 {
            b.images().load(&format!("{i}.png")).unwrap();
        }
        let held: usize = b.pictures.decoded.iter().map(|(_, i)| i.pixels.len()).sum();
        assert!(held <= PICTURE_CACHE_BYTES && b.pictures.decoded.len() > 1);
        let start = decodes::get();
        b.images().load("7.png").unwrap();
        assert_eq!(decodes::get(), start, "one page back");
        assert!(b.images().size("cut.png").is_some());
        assert!(b.images().load("cut.png").is_none());
        assert!(b.images().load("cut.png").is_none());
        assert_eq!(decodes::get() - start, 1, "the failure is remembered");
        assert_eq!(b.images().size("cut.png"), None);
    }

    #[test]
    fn decode_refuses_too_wide_image() {
        // 8001 x 1 has few pixels but is wider than the side limit.
        assert!(decode(&png_bytes(MAX_SIDE + 1, 1)).is_none());
        assert!(decode(&png_bytes(MAX_SIDE, 1)).is_some());
    }

    #[test]
    fn decode_refuses_more_than_max_pixels() {
        // 3500 x 3500 is 12.25 M pixels, over the 12 M cap.
        assert!(decode(&png_bytes(3500, 3500)).is_none());
        assert!(decode(&png_bytes(100, 100)).is_some());
    }

    #[test]
    fn folder_book_finds_md_in_subfolder() {
        let d = tempdir().unwrap();
        write(d.path(), "Trip/sub/guide.md", b"text\n");
        let b = Book::open(d.path(), "Trip").unwrap();
        assert_eq!(b.format, Format::Md);
    }

    #[test]
    fn broken_epub_is_damaged() {
        let d = tempdir().unwrap();
        write(d.path(), "x.epub", b"this is not a zip file");
        let err = Book::open(d.path(), "x.epub").err().expect("should fail");
        assert!(matches!(err, BookError::Damaged(_)), "got {err:?}");
    }

    #[test]
    fn unknown_extension_is_unsupported() {
        let d = tempdir().unwrap();
        write(d.path(), "a.exe", b"MZ");
        let err = Book::open(d.path(), "a.exe").err().expect("should fail");
        assert!(matches!(err, BookError::Unsupported));
    }

    #[test]
    fn title_author_falls_back_on_error() {
        let d = tempdir().unwrap();
        write(d.path(), "x.epub", b"junk");
        assert_eq!(title_author(d.path(), "x.epub"), ("x".to_string(), None));
    }

    #[test]
    fn progress_labels() {
        let d = tempdir().unwrap();
        write(d.path(), "notes.txt", b"abcdefghij");
        let b = Book::open(d.path(), "notes.txt").unwrap();
        assert_eq!(b.progress_label(0, 0), "0%");
        assert_eq!(b.progress_label(0, 5), "50%");
        assert_eq!(b.progress_label(0, 99), "100%");
        assert_eq!(epub_progress(3, 10), "Ch 4/10 · 30%");
        assert_eq!(epub_progress(0, 0), "Ch 1/1 · 0%");
    }

    /// A zip with `files` (name, bytes), as an EPUB or any archive would be.
    fn zip_bytes(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            w.start_file(*name, o).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#;

    /// An EPUB whose package has `manifest` and `spine` and whose nav is
    /// `nav`, next to the given extra files (paths under OEBPS/).
    fn epub_with(manifest: &str, spine: &str, nav: &str, extra: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let opf = format!(
            r#"<?xml version="1.0"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Book</dc:title></metadata>
  <manifest>{manifest}<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>
  <spine>{spine}</spine>
</package>"#
        );
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            ("mimetype", b"application/epub+zip".to_vec()),
            ("META-INF/container.xml", CONTAINER.as_bytes().to_vec()),
            ("OEBPS/content.opf", opf.into_bytes()),
            ("OEBPS/nav.xhtml", nav.as_bytes().to_vec()),
        ];
        files.extend(extra.iter().map(|(n, d)| (*n, d.clone())));
        zip_bytes(&files)
    }

    const NAV_HTML: &str = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
        <nav epub:type="toc"><ol>
          <li><a href="text/c1.xhtml#s1">CHAPTER 1. Loomings.</a>
            <ol><li><a href="text/c1.xhtml#s2">  Sub&#32;part </a></li></ol></li>
          <li><a href="text/c2.xhtml">अध्याय १.</a></li>
        </ol></nav>
    </body></html>"#;

    fn two_chapter_epub(dir: &Path) -> &'static str {
        let c1 = r#"<h2 id="s1">One</h2><p>Words here now</p><h2 id="s2">Two</h2><p>more</p>"#;
        let c2 = "<p>Second file text</p>";
        let manifest = r#"<item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
            <item id="c2" href="text/c2.xhtml" media-type="application/xhtml+xml"/>"#;
        let bytes = epub_with(
            manifest,
            r#"<itemref idref="c1"/><itemref idref="c2"/>"#,
            NAV_HTML,
            &[
                ("OEBPS/text/c1.xhtml", page_xhtml(c1).into_bytes()),
                ("OEBPS/text/c2.xhtml", page_xhtml(c2).into_bytes()),
            ],
        );
        write(dir, "book.epub", &bytes);
        "book.epub"
    }

    fn page_xhtml(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body>{body}</body></html>"#
        )
    }

    fn entry(title: &str, spine: usize, fragment: Option<&str>, block: Option<usize>) -> TocEntry {
        TocEntry {
            title: title.to_string(),
            spine,
            fragment: fragment.map(str::to_string),
            block,
        }
    }

    #[test]
    fn toc_title_writes_chapter_and_drops_one_full_stop() {
        assert_eq!(
            toc_title("CHAPTER 1. Loomings.").as_deref(),
            Some("Chapter 1. Loomings")
        );
        assert_eq!(toc_title("  Part   two  ").as_deref(), Some("Part two"));
        assert_eq!(toc_title("Done..").as_deref(), Some("Done."));
        assert_eq!(toc_title("Chapter. x").as_deref(), Some("Chapter. x"));
        assert_eq!(toc_title("अध्याय १.").as_deref(), Some("अध्याय १"));
        assert_eq!(toc_title(" . "), None);
        assert_eq!(toc_title("   "), None);
    }

    #[test]
    fn epub_toc_has_fragments_and_devanagari_titles_and_is_cached() {
        let dir = tempdir().unwrap();
        let mut b = Book::open(dir.path(), two_chapter_epub(dir.path())).unwrap();
        assert_eq!(
            b.toc(),
            [
                entry("Chapter 1. Loomings", 0, Some("s1"), None),
                entry("Sub part", 0, Some("s2"), None),
                entry("अध्याय १", 1, None, None),
            ]
        );
        // Cached: the same slice again, without a second parse.
        let first = b.toc().as_ptr();
        assert_eq!(b.toc().as_ptr(), first);
    }

    #[test]
    fn epub_toc_is_empty_without_a_readable_nav() {
        let dir = tempdir().unwrap();
        let bytes = epub_with(
            r#"<item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>"#,
            r#"<itemref idref="c1"/>"#,
            "<html><body>not a nav</body></html>",
            &[("OEBPS/text/c1.xhtml", page_xhtml("<p>x</p>").into_bytes())],
        );
        write(dir.path(), "n.epub", &bytes);
        let mut b = Book::open(dir.path(), "n.epub").unwrap();
        assert!(b.toc().is_empty());
    }

    #[test]
    fn epub_toc_entry_into_a_missing_file_keeps_its_place() {
        let dir = tempdir().unwrap();
        let nav = r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>
            <nav epub:type="toc"><ol><li><a href="text/gone.xhtml#top">Lost part</a></li></ol></nav>
        </body></html>"#;
        let bytes = epub_with(
            r#"<item id="g" href="text/gone.xhtml" media-type="application/xhtml+xml"/>"#,
            r#"<itemref idref="g"/>"#,
            nav,
            &[],
        );
        write(dir.path(), "m.epub", &bytes);
        let mut b = Book::open(dir.path(), "m.epub").unwrap();
        let toc = b.toc().to_vec();
        assert_eq!(toc, [entry("Lost part", 0, Some("top"), None)]);
        // The missing document reads as a one-line note, and the fragment has no anchor.
        let ch = b.chapter(0).unwrap();
        assert_eq!(Book::toc_block(&ch, &toc[0]), 0);
    }

    #[test]
    fn epub_toc_blocks_and_indexes_follow_the_reading_position() {
        let dir = tempdir().unwrap();
        let mut b = Book::open(dir.path(), two_chapter_epub(dir.path())).unwrap();
        let c1 = b.chapter(0).unwrap();
        let toc = b.toc().to_vec();
        // "One" is block 0 and "Two" is block 2 of chapter 1.
        assert_eq!(Book::toc_block(&c1, &toc[0]), 0);
        assert_eq!(Book::toc_block(&c1, &toc[1]), 2);
        assert_eq!(b.toc_index(0, &c1, 0), Some(0));
        assert_eq!(b.toc_index(0, &c1, 1), Some(0));
        assert_eq!(b.toc_index(0, &c1, 2), Some(1));
        assert_eq!(b.toc_index(0, &c1, 3), Some(1));
        let c2 = b.chapter(1).unwrap();
        assert_eq!(b.toc_index(1, &c2, 0), Some(2));
    }

    #[test]
    fn markdown_toc_is_levels_one_and_two_with_blocks() {
        let dir = tempdir().unwrap();
        let mut b = md_fixture(
            dir.path(),
            "# Title\n\n## Part A\n\ntext\n\n### Deep\n\n## CHAPTER 2. Done.\n\nbody\n",
        );
        let toc = b.toc().to_vec();
        assert_eq!(
            toc,
            [
                entry("Title", 0, None, Some(0)),
                entry("Part A", 0, None, Some(1)),
                entry("Chapter 2. Done", 0, None, Some(4)),
            ]
        );
        let ch = b.chapter(0).unwrap();
        assert_eq!(Book::toc_block(&ch, &toc[2]), 4);
        assert_eq!(b.toc_index(0, &ch, 3), Some(1));
        assert_eq!(b.toc_index(0, &ch, 4), Some(2));
        // A place before the first entry has none.
        let mut early = md_fixture(dir.path(), "Intro text\n\n# A\n");
        let ch = early.chapter(0).unwrap();
        assert_eq!(early.toc_index(0, &ch, 0), None);
        assert_eq!(early.toc_index(0, &ch, 1), Some(0));
    }

    fn md_fixture(dir: &Path, text: &str) -> Book {
        write(dir, "b.md", text.as_bytes());
        Book::open(dir, "b.md").unwrap()
    }

    #[test]
    fn text_books_have_no_toc() {
        let dir = tempdir().unwrap();
        write(dir.path(), "t.txt", b"Just some text.\n\nMore.");
        let mut b = Book::open(dir.path(), "t.txt").unwrap();
        assert!(b.toc().is_empty());
        let ch = b.chapter(0).unwrap();
        assert_eq!(b.toc_index(0, &ch, 0), None);
    }

    /// A three-page PDF whose outline has "CHAPTER 2. Two." on page 1 and
    /// "Part One" on page 2 (0-based).
    fn pdf_with_outline() -> Vec<u8> {
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            "<< /Type /Outlines /First 6 0 R /Last 7 0 R /Count 2 >>",
            "<< /Title (Part One) /Next 7 0 R /Dest [4 0 R /Fit] >>",
            "<< /Title (CHAPTER 2. Two.) /Dest [3 0 R /Fit] >>",
        ];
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

    #[test]
    fn pdf_toc_is_the_outline_with_pages_as_spine() {
        let dir = tempdir().unwrap();
        write(dir.path(), "o.pdf", &pdf_with_outline());
        let mut b = Book::open(dir.path(), "o.pdf").unwrap();
        assert_eq!(
            b.toc(),
            [
                entry("Chapter 2. Two", 0, None, None),
                entry("Part One", 1, None, None),
            ]
        );
    }

    #[test]
    fn words_after_counts_from_a_place_to_the_end_or_a_block() {
        let ch = Chapter {
            blocks: vec![
                Block::Paragraph(vec![Run::plain("one two three")]),
                Block::Paragraph(vec![Run::plain("four five")]),
                Block::Heading {
                    level: 2,
                    text: vec![Run::plain("six")],
                },
                Block::List {
                    ordered: false,
                    start: 1,
                    items: vec![
                        vec![Block::Paragraph(vec![Run::plain("seven eight")])],
                        vec![Block::Paragraph(vec![Run::plain("nine")])],
                    ],
                },
                Block::Table {
                    rows: vec![vec![vec![Run::plain("ten")], vec![Run::plain("eleven")]]],
                },
                Block::Image {
                    src: "x.png".into(),
                    alt: "twelve".into(),
                },
                Block::Rule,
            ],
            byte_offsets: vec![],
            anchors: vec![],
        };
        // Items and table cells are separate words, and alt text is not text.
        assert_eq!(Book::words_after(&ch, 0, 0, None), 11);
        // Four chars in: "one " is skipped.
        assert_eq!(Book::words_after(&ch, 0, 4, None), 10);
        assert_eq!(Book::words_after(&ch, 0, 0, Some(2)), 5);
        assert_eq!(Book::words_after(&ch, 2, 0, Some(4)), 4);
        assert_eq!(Book::words_after(&ch, 5, 0, None), 0);
        assert_eq!(Book::words_after(&ch, 3, 0, Some(3)), 0);
        assert_eq!(Book::words_after(&ch, 9, 0, None), 0);
        // Chars are counted, not bytes: "é " is one char.
        let accents = Chapter {
            blocks: vec![Block::Paragraph(vec![Run::plain("héllo wörld")])],
            byte_offsets: vec![],
            anchors: vec![],
        };
        assert_eq!(Book::words_after(&accents, 0, 6, None), 1);
        assert_eq!(Book::words_after(&accents, 0, 0, None), 2);
    }

    #[test]
    fn toc_block_uses_the_entry_block_else_the_anchor_else_zero() {
        let ch = Chapter {
            blocks: vec![Block::Rule, Block::Rule, Block::Rule],
            byte_offsets: vec![],
            anchors: vec![("a".into(), 2), ("far".into(), 9)],
        };
        assert_eq!(Book::toc_block(&ch, &entry("x", 0, None, Some(1))), 1);
        assert_eq!(Book::toc_block(&ch, &entry("x", 0, Some("a"), None)), 2);
        assert_eq!(Book::toc_block(&ch, &entry("x", 0, Some("nope"), None)), 0);
        assert_eq!(Book::toc_block(&ch, &entry("x", 0, None, None)), 0);
        // Clamped to the last block.
        assert_eq!(Book::toc_block(&ch, &entry("x", 0, Some("far"), None)), 2);
        assert_eq!(Book::toc_block(&ch, &entry("x", 0, None, Some(7))), 2);
        assert_eq!(
            Book::toc_block(&Chapter::default(), &entry("x", 0, None, Some(3))),
            0
        );
    }

    fn png_cover_epub(manifest: &str, image: &str) -> Vec<u8> {
        epub_with(
            &format!(
                r#"<item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>{manifest}"#
            ),
            r#"<itemref idref="c1"/>"#,
            NAV_HTML,
            &[
                ("OEBPS/text/c1.xhtml", page_xhtml("<p>x</p>").into_bytes()),
                (image, png_bytes(200, 100)),
            ],
        )
    }

    #[test]
    fn epub_cover_is_scaled_to_cover_the_box() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "c.epub",
            &png_cover_epub(
                r#"<item id="cover-img" href="images/cover.png" media-type="image/png" properties="cover-image"/>"#,
                "OEBPS/images/cover.png",
            ),
        );
        let img = cover_image(dir.path(), "c.epub", 60, 80).unwrap();
        assert_eq!((img.w, img.h), (60, 80));
        assert_eq!(img.pixels.len(), 60 * 80);
        // A box past the raster budget is refused.
        assert!(cover_image(dir.path(), "c.epub", 10_000, 10_000).is_none());
        assert!(cover_image(dir.path(), "c.epub", 0, 80).is_none());
        assert!(cover_image(dir.path(), "missing.epub", 60, 80).is_none());
    }

    #[test]
    fn epub_cover_is_none_without_a_cover_or_with_a_broken_image() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "n.epub",
            &png_cover_epub(
                r#"<item id="pic" href="images/pic.png" media-type="image/png"/>"#,
                "OEBPS/images/pic.png",
            ),
        );
        assert!(cover_image(dir.path(), "n.epub", 60, 80).is_none());
        let bytes = epub_with(
            r#"<item id="c1" href="text/c1.xhtml" media-type="application/xhtml+xml"/>
               <item id="cover" href="images/cover.png" media-type="image/png" properties="cover-image"/>"#,
            r#"<itemref idref="c1"/>"#,
            NAV_HTML,
            &[
                ("OEBPS/text/c1.xhtml", page_xhtml("<p>x</p>").into_bytes()),
                ("OEBPS/images/cover.png", b"not a png".to_vec()),
            ],
        );
        write(dir.path(), "bad.epub", &bytes);
        assert!(cover_image(dir.path(), "bad.epub", 60, 80).is_none());
    }

    #[test]
    fn pdf_cover_is_page_one_at_the_requested_size() {
        let dir = tempdir().unwrap();
        write(
            dir.path(),
            "p.pdf",
            &sample_pdf("Cover", &["First page", "Second"]),
        );
        let img = cover_image(dir.path(), "p.pdf", 100, 140).unwrap();
        assert_eq!((img.w, img.h), (100, 140));
        assert!(img.pixels.iter().any(|&v| v < 128), "page one has ink");
        assert!(cover_image(dir.path(), "p.pdf", 16_000, 16_000).is_none());
    }

    #[test]
    fn cover_is_none_for_markdown_and_text() {
        let dir = tempdir().unwrap();
        write(dir.path(), "b.md", b"# Title\n\nText\n");
        write(dir.path(), "t.txt", b"Plain");
        assert!(cover_image(dir.path(), "b.md", 60, 80).is_none());
        assert!(cover_image(dir.path(), "t.txt", 60, 80).is_none());
    }

    #[test]
    fn cover_fit_crops_the_centre_to_the_box_aspect() {
        // A 100 x 50 ramp (value = column). A 20 x 40 box keeps the centre 25 columns.
        let src = GrayImage {
            w: 100,
            h: 50,
            pixels: (0..50).flat_map(|_| 0..100u8).collect(),
        };
        let out = cover_fit(src, 20, 40);
        assert_eq!((out.w, out.h), (20, 40));
        let lo = *out.pixels.iter().min().unwrap();
        let hi = *out.pixels.iter().max().unwrap();
        assert!(lo >= 37 && hi <= 61, "kept columns {lo}..={hi}");
        // A square box is taller than this source's aspect: the height is cropped, the width kept.
        let tall = GrayImage {
            w: 10,
            h: 40,
            pixels: vec![200; 400],
        };
        let out = cover_fit(tall, 30, 30);
        assert_eq!((out.w, out.h), (30, 30));
        assert!(out.pixels.iter().all(|&v| v == 200));
    }
}

#[cfg(test)]
mod width_tests {
    use super::*;
    use tempfile::tempdir;

    fn three_page() -> (tempfile::TempDir, Book) {
        let d = tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/three-page.pdf");
        fs::copy(src, d.path().join("three.pdf")).unwrap();
        let b = Book::open(d.path(), "three.pdf").unwrap();
        (d, b)
    }

    #[test]
    fn width_render_has_the_asked_width_and_the_page_shape() {
        let (_d, mut b) = three_page();
        let (w, h) = b.pdf_page_ratio(0).unwrap();
        let img = b.pdf_page_at(0, 300).unwrap();
        assert_eq!(img.w, 300);
        assert_eq!(img.pixels.len(), 300 * img.h as usize);
        let want = h / w * 300.0;
        assert!(
            (img.h as f32 - want).abs() <= 1.5,
            "h {} want {want}",
            img.h
        );
        assert!(img.pixels.iter().any(|&v| v < 128), "page has ink");
    }

    #[test]
    fn width_renders_are_cached_by_page_and_width() {
        let (_d, mut b) = three_page();
        let start = renders::get();
        b.pdf_page_at(0, 300).unwrap();
        assert_eq!(renders::get() - start, 1);
        b.pdf_page_at(0, 300).unwrap();
        assert_eq!(renders::get() - start, 1, "same page and width: no render");
        b.pdf_page_at(0, 200).unwrap();
        assert_eq!(renders::get() - start, 2, "another width renders again");
        b.pdf_page_at(1, 300).unwrap();
        assert_eq!(renders::get() - start, 3, "another page renders again");
        // Earlier widths are still cached within the byte cap.
        b.pdf_page_at(0, 300).unwrap();
        b.pdf_page_at(0, 200).unwrap();
        assert_eq!(renders::get() - start, 3, "no re-renders");
        let Store::Pdf { rasters, .. } = &b.store else {
            unreachable!()
        };
        assert!(rasters.iter().any(|e| e.page == 1 && e.width == 300));
        assert!(rasters.iter().any(|e| e.page == 0 && e.width == 200));
    }

    #[test]
    fn zoomed_view_region_matches_the_full_raster_within_a_gray_step() {
        use crate::pdf_geom::{Panel, PdfGeom};
        let (_d, mut b) = three_page();
        let (w, h) = b.pdf_page_ratio(0).unwrap();
        let mut g = PdfGeom::new();
        g.set_page(w, h);
        g.set_screen(false, Panel::None);
        g.zoom_to(2.5, 300.0, 400.0);
        g.sync();
        let (dest, view) = (g.dest(), g.view());
        let start = renders::get();
        let (region, place) = b.pdf_view_at(0, dest, view).unwrap();
        let (region, place) = (region.clone(), place);
        assert_eq!(renders::get() - start, 1, "one region render");
        // The region is the visible screenful, not the whole 1500 px page.
        assert_eq!((region.w, region.h), (view.w, view.h));
        // Placed over the view (within a pixel: the dest-to-raster scale
        // is not exact to the last fraction).
        assert!(
            (place.0 - view.x as f32).abs() <= 1.0
                && (place.1 - view.y as f32).abs() <= 1.0
                && (place.2 - view.w as f32).abs() <= 1.0
                && (place.3 - view.h as f32).abs() <= 1.0,
            "place {place:?} vs view {view:?}"
        );
        // Same page asked whole: the region is its matching sub-picture.
        let full = b.pdf_page_at(0, dest.2.round() as u32).unwrap().clone();
        let ox = (view.x as f32 - dest.0.round()) as usize;
        let oy = (view.y as f32 - dest.1.round()) as usize;
        // The region is rasterised at an integer offset into the same
        // transform, so it matches the full raster except where hayro's
        // coverage rounding flips at the translation: a couple of single
        // pixels by one 16-level step (17). That is the accepted cost of
        // rendering a screenful instead of the whole page at high zoom.
        let mut diff = 0usize;
        let mut worst = 0i32;
        let mut where_ = Vec::new();
        for y in 0..region.h as usize {
            for x in 0..region.w as usize {
                let a = region.pixels[y * region.w as usize + x] as i32;
                let b = full.pixels[(oy + y) * full.w as usize + ox + x] as i32;
                if a != b {
                    diff += 1;
                    worst = worst.max((a - b).abs());
                    if where_.len() < 8 {
                        where_.push((x, y, a, b));
                    }
                }
            }
        }
        assert!(
            diff <= 4 && worst <= 17,
            "region differs too much from the full raster: {diff} px, worst {worst}: {where_:?}"
        );
        // Drawn on screen (the whole raster through pdf_view_at's own
        // placement, as the reader draws it), both pictures agree: no
        // white-vs-ink pixel beyond one gray step, and only a handful
        // of pixels differ by more than that.
        let (_, fplace) = b.pdf_view_at(0, dest, view).unwrap();
        let mut a = Canvas::new(view.w, view.h);
        let mut c = Canvas::new(view.w, view.h);
        pdf_geom::draw(&full, fplace, view, &mut a);
        pdf_geom::draw(&region, place, view, &mut c);
        let (mut white_ink, mut big) = (0usize, 0usize);
        for (x, y) in a.pixels.iter().zip(&c.pixels) {
            let diff = (*x as i32 - *y as i32).abs();
            if diff > 17 {
                big += 1;
                if *x == 255 || *y == 255 {
                    white_ink += 1;
                }
            }
        }
        assert_eq!(white_ink, 0, "white-vs-ink pixels");
        assert!(big <= 8, "screen pictures differ in {big} px by >1 step");
        // Asking again is a cache hit on the region (or the full raster).
        let before = renders::get();
        b.pdf_view_at(0, dest, view).unwrap();
        assert_eq!(renders::get(), before);
    }

    #[test]
    fn prefetch_never_evicts_the_front_on_screen_raster() {
        use crate::pdf_geom::{Panel, PdfGeom};
        fn zoomed(b: &mut Book, page: usize) -> ((f32, f32, f32, f32), Rect) {
            let (w, h) = b.pdf_page_ratio(page).unwrap();
            let mut g = PdfGeom::new();
            g.set_page(w, h);
            g.set_screen(false, Panel::None);
            g.zoom_to(2.5, 300.0, 400.0);
            g.sync();
            (g.dest(), g.view())
        }
        // Allowed case: a real on-screen raster (page 0 at 600) plus the
        // page-1 region fit easily; the prefetch renders and page 0 stays.
        let (_d, mut b) = three_page();
        b.pdf_page_at(0, 600).unwrap();
        let (dest, view) = zoomed(&mut b, 1);
        let start = renders::get();
        assert!(b.pdf_prefetch_view(1, dest, view), "prefetch renders");
        assert_eq!(renders::get() - start, 1);
        assert!(b.pdf_raster_cached(0), "on-screen raster kept");
        assert!(b.pdf_raster_cached(1), "prefetched raster kept");
        // Skip case: the front (on-screen) entry alone is within one
        // region of the cap, so candidate + front would exceed it and
        // the prefetch must not render at all.
        let (_d, mut b) = three_page();
        let huge = (PDF_RASTER_CACHE_BYTES - 100_000) as usize;
        if let Store::Pdf { rasters, .. } = &mut b.store {
            rasters.push(RasterEntry {
                page: 0,
                width: 600,
                ox: 0,
                oy: 0,
                whole: true,
                img: GrayImage {
                    w: 1,
                    h: 1,
                    pixels: vec![0; huge],
                },
            });
        }
        let (dest, view) = zoomed(&mut b, 1);
        let start = renders::get();
        assert!(
            !b.pdf_prefetch_view(1, dest, view),
            "front + candidate exceeds the cap: skip"
        );
        assert_eq!(renders::get(), start, "nothing rendered");
        assert!(!b.pdf_raster_cached(1), "nothing prefetched");
        let Store::Pdf { rasters, .. } = &b.store else {
            unreachable!()
        };
        assert_eq!(rasters.len(), 1, "front entry untouched");
        assert_eq!(rasters[0].page, 0);
    }

    /// One-page PDF of size `w` x `h` with black bars on all four edges
    /// (so the trim box is the whole page and white-vs-ink mistakes at
    /// the edges are visible) plus two lines of text.
    fn edge_ink_pdf(w: u32, h: u32) -> Vec<u8> {
        let stream = format!(
            "0 g 0 0 {w} 12 re f 0 {} {w} 12 re f 0 0 12 {h} re f {} 0 12 {h} re f \
             BT /F1 14 Tf 40 {} Td (Edge ink) Tj 0 -30 Td (More edge ink here) Tj ET",
            h - 12,
            w - 12,
            h - 70
        );
        let objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
            b"<< /Title (Edge) /Author (Folio Test) >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] \
                 /Resources << /Font << /F1 6 0 R >> >> /Contents 5 0 R >>"
            )
            .into_bytes(),
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            )
            .into_bytes(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        ];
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

    #[test]
    fn region_draws_match_whole_raster_at_every_edge() {
        use crate::pdf_geom::{Panel, PdfGeom};
        for (pw, ph) in [(612u32, 792u32), (541, 733), (400, 900), (900, 400)] {
            let d = tempdir().unwrap();
            fs::write(d.path().join("edge.pdf"), edge_ink_pdf(pw, ph)).unwrap();
            let mut b = Book::open(d.path(), "edge.pdf").unwrap();
            for land in [false, true] {
                for zoom in [2.0f32, 2.5, 3.0] {
                    let (w, h) = b.pdf_page_ratio(0).unwrap();
                    let mut g = PdfGeom::new();
                    g.set_page(w, h);
                    g.set_screen(land, Panel::None);
                    let v = g.view();
                    g.zoom_to(
                        zoom,
                        v.x as f32 + v.w as f32 / 2.0,
                        v.y as f32 + v.h as f32 / 2.0,
                    );
                    g.sync();
                    let (mx, my) = g.lim();
                    let mut pans: Vec<(f32, f32)> = Vec::new();
                    for p in [
                        (0.0, 0.0),
                        (mx, 0.0),
                        (0.0, my),
                        (mx, my),
                        (mx / 2.0, my / 2.0),
                        (1.0, 1.0),
                        ((mx - 1.0).max(0.0), (my - 1.0).max(0.0)),
                    ] {
                        if !pans.contains(&p) {
                            pans.push(p);
                        }
                    }
                    for (px, py) in pans {
                        g.px = px;
                        g.py = py;
                        g.sync();
                        let (dest, view) = (g.dest(), g.view());
                        // Cold region render (the whole raster would make
                        // pdf_view_at serve it instead), then the whole.
                        b.set_pdf_trim(false);
                        b.set_pdf_trim(true);
                        let Some((rimg, place)) = b.pdf_view_at(0, dest, view) else {
                            continue;
                        };
                        let (rimg, place) = (rimg.clone(), place);
                        let width = (dest.2.round() as i64).clamp(1, 2400) as u32;
                        let fimg = b.pdf_page_at(0, width).unwrap().clone();
                        // The whole raster drawn as the reader draws it:
                        // through pdf_view_at's placement for this dest.
                        let (_, fplace) = b.pdf_view_at(0, dest, view).unwrap();
                        let (sw, sh) = if land { (800, 600) } else { (600, 800) };
                        let mut a = Canvas::new(sw, sh);
                        let mut c = Canvas::new(sw, sh);
                        pdf_geom::draw(&fimg, fplace, view, &mut a);
                        pdf_geom::draw(&rimg, place, view, &mut c);
                        let (mut white_ink, mut big) = (0usize, 0usize);
                        let mut first: Vec<(usize, u8, u8)> = Vec::new();
                        for (idx, (x, y)) in a.pixels.iter().zip(&c.pixels).enumerate() {
                            if (*x as i32 - *y as i32).abs() > 17
                                && (*x == 255 || *y == 255)
                                && first.len() < 6
                            {
                                first.push((idx, *x, *y));
                            }
                            let diff = (*x as i32 - *y as i32).abs();
                            if diff > 17 {
                                big += 1;
                                if *x == 255 || *y == 255 {
                                    white_ink += 1;
                                }
                            }
                        }
                        assert_eq!(
                            white_ink, 0,
                            "white-vs-ink: page {pw}x{ph} land={land} zoom={zoom} pan=({px},{py}) dest={dest:?} place={place:?} rimg={}x{} fimg={}x{} first={first:?}",
                            rimg.w, rimg.h, fimg.w, fimg.h
                        );
                        assert!(
                            big <= 8,
                            "{big} differing px: page {pw}x{ph} land={land} zoom={zoom} pan=({px},{py})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn fitted_view_uses_the_whole_page_raster() {
        use crate::pdf_geom::{Panel, PdfGeom};
        let (_d, mut b) = three_page();
        let (w, h) = b.pdf_page_ratio(0).unwrap();
        let mut g = PdfGeom::new();
        g.set_page(w, h);
        g.set_screen(false, Panel::None);
        g.sync();
        let (dest, view) = (g.dest(), g.view());
        let (img, place) = b.pdf_view_at(0, dest, view).unwrap();
        // Placed at the snapped integer rect (the rounded dest), which
        // is exactly where the old rounded-match copy drew it.
        assert_eq!(
            place,
            (
                dest.0.round(),
                dest.1.round(),
                dest.2.round(),
                dest.3.round()
            ),
            "whole page placed at the snapped dest"
        );
        assert_eq!(img.w, dest.2.round() as u32);
    }

    #[test]
    fn width_render_bad_requests_are_none() {
        let (_d, mut b) = three_page();
        assert!(b.pdf_page_at(0, 0).is_none(), "zero width");
        assert!(b.pdf_page_at(99, 300).is_none(), "past the end");
        assert!(b.pdf_page_ratio(99).is_none());
        assert!(b.pdf_thumb(99).is_none());
        let d = tempdir().unwrap();
        fs::write(d.path().join("a.txt"), "text").unwrap();
        let mut t = Book::open(d.path(), "a.txt").unwrap();
        assert!(t.pdf_page_at(0, 300).is_none(), "not a PDF");
        assert!(t.pdf_page_ratio(0).is_none());
        assert!(t.pdf_thumb(0).is_none());
    }

    #[test]
    fn page_ratio_is_the_trimmed_size_without_a_full_render() {
        let (_d, mut b) = three_page();
        let start = renders::get();
        let (w, h) = b.pdf_page_ratio(0).unwrap();
        assert_eq!(renders::get(), start, "no full-size render");
        assert!(w > 0.0 && h > 0.0);
        let Store::Pdf { doc, .. } = &b.store else {
            unreachable!()
        };
        let (pw, ph) = doc.page_size(0).unwrap();
        assert!(w <= pw + 0.01 && h <= ph + 0.01, "trimmed is no bigger");
    }

    #[test]
    fn thumb_is_160_wide_and_comes_from_a_cached_render() {
        let (_d, mut b) = three_page();
        b.pdf_page_at(0, 400).unwrap();
        let start = renders::get();
        let t = b.pdf_thumb(0).unwrap();
        assert_eq!(t.w, PDF_THUMB_W);
        assert_eq!(t.pixels.len(), t.w as usize * t.h as usize);
        assert_eq!(renders::get(), start, "shrunk from the 400 px render");
        // Asked again: from the thumbnail cache.
        b.pdf_thumb(0).unwrap();
        assert_eq!(renders::get(), start);
    }

    #[test]
    fn thumb_at_high_zoom_with_only_a_region_cached_renders_160_once() {
        use crate::pdf_geom::{Panel, PdfGeom};
        let (_d, mut b) = three_page();
        let (w, h) = b.pdf_page_ratio(0).unwrap();
        let mut g = PdfGeom::new();
        g.set_page(w, h);
        g.set_screen(false, Panel::None);
        g.zoom_to(2.5, 300.0, 400.0);
        g.sync();
        // Zoomed straight in: only a region of page 0 is cached, no whole page.
        let start = renders::get();
        b.pdf_view_at(0, g.dest(), g.view()).unwrap();
        assert_eq!(renders::get() - start, 1, "one region render");
        let Store::Pdf { rasters, .. } = &b.store else {
            unreachable!()
        };
        assert!(
            rasters.iter().all(|e| e.ox != 0 || e.oy != 0),
            "no whole-page raster cached"
        );
        // The map thumbnail therefore renders at 160 px, once.
        let start = renders::get();
        let t = b.pdf_thumb(0).unwrap();
        assert_eq!(t.w, PDF_THUMB_W);
        assert_eq!(renders::get() - start, 1, "one 160 px render");
        let start = renders::get();
        b.pdf_thumb(0).unwrap();
        assert_eq!(renders::get(), start, "then cached");
    }

    #[test]
    fn thumb_without_a_cached_render_renders_the_thumb_size() {
        let (_d, mut b) = three_page();
        let start = renders::get();
        let t = b.pdf_thumb(1).unwrap();
        assert_eq!(t.w, PDF_THUMB_W);
        assert_eq!(renders::get() - start, 1);
    }

    #[test]
    fn width_scale_is_capped_by_pixels() {
        let (w, h) = (612.0, 792.0);
        let s = pdf_scale_width(w, h, 100_000, PDF_MAX_RASTER_PX);
        let pixels = (w * s).floor() * (h * s).floor();
        assert!(pixels as u64 <= PDF_MAX_RASTER_PX, "got {pixels} pixels");
        let exact = pdf_scale_width(w, h, 300, PDF_MAX_RASTER_PX);
        assert!(
            (w * exact - 300.0).abs() < 0.01,
            "width is the asked one below the cap"
        );
    }

    #[test]
    fn shrink_averages_and_keeps_the_shape() {
        let mut img = GrayImage {
            w: 40,
            h: 20,
            pixels: vec![0; 800],
        };
        for (i, p) in img.pixels.iter_mut().enumerate() {
            *p = if (i % 40 + i / 40) % 2 == 0 { 0 } else { 200 };
        }
        let small = shrink(&img, 20);
        assert_eq!((small.w, small.h), (20, 10));
        assert!((small.pixels[5 * 20 + 10] as i32 - 100).abs() <= 20);
    }
}

//! Opening a book from the books folder (DESIGN §7.7, §7.8, §7.9).
//!
//! Three formats: EPUB (streamed), Markdown and plain text (read once).
//! A folder holds one `.md` file at its root or in one subfolder, with its
//! images next to it. Only text is parsed here; images are decoded on demand.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Cursor};
use std::path::{Path, PathBuf};

use crate::limits::{MAX_IMAGE_BYTES, MAX_PDF_BYTES, MAX_TEXT_BYTES};
use folio_doc::{Block, Chapter, Meta};
use folio_layout::{GrayImage, ImageSource};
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
pub use opens::{get as open_count, reset as reset_open_count};
/// Longer side of a rasterized PDF page. `fit` shrinks it to the 600x800
/// page box; rendering at 2x keeps text sharp on e-ink.
const PDF_RENDER_SIDE: u32 = 1200;
/// Rendered PDF pages kept around the current one. A page renders once
/// per visit instead of once per layout pass.
const PDF_CACHE_RADIUS: usize = 2;
/// Images with more pixels than this are refused before decoding.
const MAX_PIXELS: u64 = 12_000_000;
/// Largest side, and most bytes the decoder may allocate at once.
const MAX_SIDE: u32 = 8000;
const MAX_DECODE_ALLOC: u64 = 48 * 1024 * 1024;
/// Decoded images are shrunk to fit this box.
const MAX_W: u32 = 600;
const MAX_H: u32 = 800;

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
        /// Rasterized pages around the current one (page index to image).
        rendered: HashMap<usize, GrayImage>,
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
                })
            }
        }
    }

    pub fn file_size(&self) -> u64 {
        self.size
    }

    /// Image loader for `render`/layout. Borrows the book mutably.
    pub fn images(&mut self) -> BookImages<'_> {
        BookImages { book: self }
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

    /// Renders PDF page `i` into the page box, caching its neighbours.
    /// Rasterised PDF page `i` (see `pdf_page`). `None` for other formats.
    pub fn pdf_image(&mut self, i: usize) -> Option<GrayImage> {
        self.pdf_page(i)
    }

    fn pdf_page(&mut self, i: usize) -> Option<GrayImage> {
        let pages = match &self.store {
            Store::Pdf { pages, .. } => *pages,
            _ => return None,
        };
        if i >= pages {
            return None;
        }
        if let Store::Pdf { rendered, .. } = &self.store {
            if let Some(img) = rendered.get(&i) {
                return Some(img.clone());
            }
        }
        let gray = match &self.store {
            Store::Pdf { doc, .. } => doc.render_page(i, PDF_RENDER_SIDE).ok()?,
            _ => return None,
        };
        let img = fit(GrayImage {
            w: gray.w,
            h: gray.h,
            pixels: gray.gray,
        });
        if let Store::Pdf { rendered, .. } = &mut self.store {
            rendered.insert(i, img.clone());
            rendered.retain(|&k, _| k.abs_diff(i) <= PDF_CACHE_RADIUS);
        }
        Some(img)
    }
}

/// Image source for one book. Any failure gives `None`.
pub struct BookImages<'a> {
    book: &'a mut Book,
}

impl ImageSource for BookImages<'_> {
    fn load(&mut self, src: &str) -> Option<GrayImage> {
        if let Some(page) = src.strip_prefix("pdf:") {
            return self.book.pdf_page(page.parse().ok()?);
        }
        let bytes = self.book.image_bytes(src)?;
        decode(&bytes)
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
    match Book::open(books_dir, rel) {
        Ok(b) => {
            let pages = (b.format == Format::Pdf).then(|| b.spine_len());
            let chapters = b.spine_len();
            BookMetadata {
                title: b.title,
                author: b.author,
                pages,
                chapters,
            }
        }
        Err(_) => BookMetadata {
            title: stem_or_name(rel),
            author: None,
            pages: None,
            chapters: 1,
        },
    }
}

/// Title and author for the Library list. Falls back to the file name on any error.
pub fn title_author(books_dir: &Path, rel: &str) -> (String, Option<String>) {
    let m = metadata(books_dir, rel);
    (m.title, m.author)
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
            rendered: HashMap::new(),
        },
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
    let (w, h) = image_reader(bytes)?.into_dimensions().ok()?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return None;
    }
    let luma = image_reader(bytes)?.decode().ok()?.to_luma8();
    let (w, h) = luma.dimensions();
    Some(fit(GrayImage {
        w,
        h,
        pixels: luma.into_raw(),
    }))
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
    let scale = f64::min(
        f64::from(MAX_W) / f64::from(src.w),
        f64::from(MAX_H) / f64::from(src.h),
    );
    let nw = ((f64::from(src.w) * scale).floor() as u32).clamp(1, MAX_W);
    let nh = ((f64::from(src.h) * scale).floor() as u32).clamp(1, MAX_H);
    let (sw, sh) = (u64::from(src.w), u64::from(src.h));
    let (dw, dh) = (u64::from(nw), u64::from(nh));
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
        w: nw,
        h: nh,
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
}

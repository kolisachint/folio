//! Opening books (EPUB, Markdown, text) and decoding their images.
//!
//! The same three formats and the same decode limits as the Kindle
//! opener, without its PDF support (milestone 3) or any device code.
//! Every public fallible entry point is wrapped in `catch_unwind` by
//! the caller-visible helpers here as a last line of defence: a bad
//! file shows a message, never a panic, never a crash.

use std::fs::{self, File};
use std::io::BufReader;
use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use folio_doc::{Chapter, Meta};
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
const MAX_W: u32 = 1150;
const MAX_H: u32 = 1600;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Epub,
    Md,
    Txt,
}

enum Store {
    Epub(Epub<BufReader<File>>),
    Md {
        chapter: Chapter,
        root: PathBuf,
        dir_rel: String,
    },
    Txt {
        chapter: Chapter,
    },
}

pub struct Book {
    pub rel: String,
    pub format: Format,
    pub title: String,
    pub author: Option<String>,
    name: String,
    store: Store,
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
        if meta.len() == 0 && matches!(ext.as_str(), "epub" | "md" | "txt") {
            return Err(format!("Can't open {name}: the file is empty."));
        }
        match ext.as_str() {
            "epub" => open_epub(&path, rel, &name),
            "md" => {
                let dir_rel = parent_rel(rel);
                md_book(books_dir, rel, &path, dir_rel, &name, stem(rel))
            }
            "txt" => open_txt(&path, rel, &name),
            "pdf" => Err(format!(
                "Can't open {name}: PDF books are not supported yet."
            )),
            _ => Err("Only .epub, .md and .txt books.".to_string()),
        }
    }

    pub fn spine_len(&self) -> usize {
        match &self.store {
            Store::Epub(ep) => ep.spine_len(),
            Store::Md { .. } | Store::Txt { .. } => 1,
        }
    }

    /// TOC label for spine item `i` (EPUB nav/NCX), when the book has one.
    pub fn chapter_title(&self, i: usize) -> Option<String> {
        match &self.store {
            Store::Epub(ep) => ep.chapter_title(i),
            _ => None,
        }
    }

    /// Chapter `i`, panic-safe. Markdown/text return their one chapter
    /// for any index (clamped by the caller).
    pub fn chapter_safe(&mut self, i: usize) -> Result<Chapter, String> {
        let name = self.name.clone();
        match catch_unwind(AssertUnwindSafe(|| self.chapter_inner(i))) {
            Ok(r) => r.map_err(|e| format!("Can't read {name}: {e}.")),
            Err(_) => Err(format!("Can't read {name}: the file is damaged.")),
        }
    }

    fn chapter_inner(&mut self, i: usize) -> Result<Chapter, String> {
        match &mut self.store {
            Store::Epub(ep) => ep.chapter(i).map_err(|e| e.to_string()),
            Store::Md { chapter, .. } | Store::Txt { chapter } => Ok(chapter.clone()),
        }
    }

    /// Image loader for layout. Borrows the book mutably.
    pub fn images(&mut self) -> BookImages<'_> {
        BookImages { book: self }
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
            Store::Txt { .. } => None,
        }
    }
}

pub struct BookImages<'a> {
    book: &'a mut Book,
}

impl ImageSource for BookImages<'_> {
    fn load(&mut self, src: &str) -> Option<GrayImage> {
        let bytes = self.book.image_bytes(src)?;
        decode(&bytes)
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
        title: nonempty(meta.title).unwrap_or_else(|| stem(rel)),
        author: nonempty(meta.author),
        name: name.to_string(),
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
        title: nonempty(meta.title).unwrap_or(fallback),
        author: nonempty(meta.author),
        name: name.to_string(),
        store: Store::Md {
            chapter,
            root: books_dir.to_path_buf(),
            dir_rel,
        },
    })
}

fn open_txt(path: &Path, rel: &str, name: &str) -> Result<Book, String> {
    let bytes = read_capped(path, name)?;
    let chapter = folio_doc::txt::parse(&bytes);
    Ok(Book {
        rel: rel.to_string(),
        format: Format::Txt,
        title: stem(rel),
        author: None,
        name: name.to_string(),
        store: Store::Txt { chapter },
    })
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
    let luma = image_reader(bytes)?.decode().ok()?.to_luma8();
    let (w, h) = luma.dimensions();
    Some(GrayImage {
        w,
        h,
        pixels: luma.into_raw(),
    })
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
    let mut out = vec![0u8; (dw * dh) as usize];
    for y in 0..dh {
        let y0 = u64::from(y) * u64::from(src.h) / u64::from(dh);
        let y1 = ((u64::from(y) + 1) * u64::from(src.h) / u64::from(dh)).max(y0 + 1);
        for x in 0..dw {
            let x0 = u64::from(x) * u64::from(src.w) / u64::from(dw);
            let x1 = ((u64::from(x) + 1) * u64::from(src.w) / u64::from(dw)).max(x0 + 1);
            let mut sum = 0u64;
            let mut n = 0u64;
            for sy in y0..y1.min(u64::from(src.h)) {
                let row = (sy * u64::from(src.w)) as usize;
                for sx in x0..x1.min(u64::from(src.w)) {
                    sum += u64::from(src.pixels[row + sx as usize]);
                    n += 1;
                }
            }
            out[(y * dw + x) as usize] = sum.checked_div(n).unwrap_or(255) as u8;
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
        assert!(e.contains("not supported"), "{e}");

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

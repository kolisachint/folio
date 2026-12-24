//! Scanning `books/` for the desk: titles, authors, sort by last opened.
//!
//! Books are `.epub`/`.md`/`.txt`/`.pdf` files (found up to three
//! levels down, following the Kindle library's shape) and folders that
//! hold one Markdown book. Hidden names and `__MACOSX` are skipped and
//! symlinks are never followed. A book that fails to open still lists,
//! under its file name, so tapping it can show why it will not open.

use std::cmp::Ordering;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use crate::book::Book;
use crate::book::Format;
use crate::libmeta::{fingerprint, LibMeta, LibMetaCache};
use crate::state::State;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibEntry {
    pub rel: String,
    pub title: String,
    pub author: Option<String>,
    /// Pages of a PDF; 0 for other books and while not known.
    pub pages: u32,
    /// About how many characters of text; 0 while not known.
    pub chars: u64,
    /// Open counter from state; 0 = never opened here.
    pub opened: u64,
    /// The later of opened and arrived, on the same counter.
    pub recent: u64,
    /// Saved place label ("" when never opened).
    pub place_label: String,
    /// Pen highlights stored for this book (0 when none).
    pub highlights: usize,
    /// Bytes of its file.
    pub size: u64,
}

impl LibEntry {
    fn new(root: &Path, state: &State, rel: String, meta: LibMeta) -> LibEntry {
        LibEntry {
            place_label: state.place(&rel).label,
            highlights: crate::highlights::HighlightStore::count_for(root, &rel),
            opened: state.opened_seq(&rel),
            recent: state.recent_seq(&rel),
            size: meta.size,
            title: meta.title,
            author: meta.author,
            pages: meta.pages,
            chars: meta.chars,
            rel,
        }
    }

    pub fn is_pdf(&self) -> bool {
        extension(&self.rel) == "pdf"
    }

    /// The line under the title: the author, or "PDF, 3 pages".
    pub fn byline(&self) -> String {
        match (self.is_pdf(), self.pages) {
            (false, _) => self.author.clone().unwrap_or_default(),
            (true, 0) => "PDF".into(),
            (true, 1) => "PDF, 1 page".into(),
            (true, n) => format!("PDF, {n} pages"),
        }
    }

    /// How thick its spine is (see `art::thickness`); 0 while not known.
    pub fn thick(&self) -> f32 {
        match (self.pages, self.chars) {
            (0, 0) => 0.0,
            (0, n) => crate::art::thickness(n as usize),
            (n, _) => 1.0 + 0.7 * (n as f32).sqrt(),
        }
    }

    /// Takes over what was read from the book.
    pub fn learn(&mut self, meta: &LibMeta) {
        self.title.clone_from(&meta.title);
        self.author.clone_from(&meta.author);
        (self.pages, self.chars) = (meta.pages, meta.chars);
    }
}

/// Latest first, then by title, then by path.
fn by_recent(a: &LibEntry, b: &LibEntry) -> Ordering {
    b.recent
        .cmp(&a.recent)
        .then_with(|| natural_cmp(&a.title, &b.title))
        .then_with(|| a.rel.cmp(&b.rel))
}

/// Scans `books_dir`, annotates with state, and sorts the most recently
/// opened or arrived first, then by title (case-insensitive natural
/// order), then by path. Reads every book: see [`scan_cached`].
pub fn scan(books_dir: &Path, state: &State) -> Vec<LibEntry> {
    let root = books_dir.parent().unwrap_or(books_dir);
    let mut out: Vec<LibEntry> = rels(books_dir)
        .into_iter()
        .map(|rel| {
            let meta = read_meta(books_dir, &rel);
            LibEntry::new(root, state, rel, meta)
        })
        .collect();
    out.sort_by(by_recent);
    out
}

/// Like [`scan`], but titles and lengths come from `cache` by file
/// fingerprint; uncached books list under their file-name title.
/// Returns the entries (sorted exactly as [`scan`]) plus the indices
/// into them of the books still to be read. What is read then goes into
/// the entry in place ([`LibEntry::learn`]) and must not re-sort: the
/// order only changes on the next scan, so the list never jumps under a
/// finger while it is on screen.
pub fn scan_cached(
    books_dir: &Path,
    state: &State,
    cache: &LibMetaCache,
) -> (Vec<LibEntry>, Vec<usize>) {
    let root = books_dir.parent().unwrap_or(books_dir);
    let mut unread = std::collections::HashSet::new();
    let mut out: Vec<LibEntry> = rels(books_dir)
        .into_iter()
        .map(|rel| {
            let (size, mtime_ns) = fingerprint(books_dir, &rel);
            let meta = cache.get(&rel, size, mtime_ns).cloned();
            let meta = meta.unwrap_or_else(|| {
                unread.insert(rel.clone());
                LibMeta {
                    size,
                    mtime_ns,
                    title: fallback_title(&rel),
                    ..Default::default()
                }
            });
            LibEntry::new(root, state, rel, meta)
        })
        .collect();
    out.sort_by(by_recent);
    let pending = out
        .iter()
        .enumerate()
        .filter(|(_, e)| unread.contains(&e.rel))
        .map(|(i, _)| i)
        .collect();
    (out, pending)
}

/// Every book under `books_dir`, by path.
pub fn rels(books_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    collect(books_dir, "", 0, &mut out);
    out
}

/// What the library keeps about one book. Opens it: slow.
pub fn read_meta(books_dir: &Path, rel: &str) -> LibMeta {
    let book = match extension(rel).as_str() {
        // Nothing to read in it.
        "txt" => None,
        _ => Book::open_safe(books_dir, rel).ok(),
    };
    meta_of(books_dir, rel, book.as_ref())
}

/// [`read_meta`] for a book that is open; `None` when it does not open.
/// Its title is then the file's name.
pub fn meta_of(books_dir: &Path, rel: &str, book: Option<&Book>) -> LibMeta {
    let (size, mtime_ns) = fingerprint(books_dir, rel);
    let mut m = LibMeta {
        size,
        mtime_ns,
        title: fallback_title(rel),
        ..Default::default()
    };
    if let Some(b) = book {
        // Some books carry a source file name as their metadata title
        // (`987-tak-tak_6.html`): the cleaned file name reads better.
        if !looks_like_file_name(&b.title) {
            m.title.clone_from(&b.title);
        }
        m.author.clone_from(&b.author);
        if b.format == Format::Pdf {
            m.pages = b.spine_len() as u32;
            return m;
        }
    }
    let bytes = match (extension(rel).as_str(), book) {
        ("epub", Some(b)) => {
            catch_unwind(AssertUnwindSafe(|| b.spine_sizes())).map_or(0, |l| l.iter().sum())
        }
        ("epub", None) => 0,
        _ => size,
    };
    // A Devanagari letter takes three bytes.
    m.chars = match folio_layout::fonts::has_devanagari(&m.title) {
        true => bytes / 3,
        false => bytes,
    };
    m
}

pub fn books_dir(root: &Path) -> std::path::PathBuf {
    root.join("books")
}

/// A title that is really a file name: a path, or a stem with a book-ish
/// ending. A real title that happens to end in one of these is rare
/// enough that the file name is the safer listing.
fn looks_like_file_name(title: &str) -> bool {
    let t = title.trim();
    if t.is_empty() || t.contains(['/', '\\']) {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    // What office programs write into a PDF.
    if lower == "untitled" || lower.starts_with("microsoft ") && lower.contains(" - ") {
        return true;
    }
    [
        ".epub", ".pdf", ".md", ".txt", ".html", ".htm", ".xhtml", ".mobi", ".azw", ".azw3",
        ".cbz", ".zip", ".doc", ".docx", ".rtf", ".djvu",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

/// The title of a book not opened yet: its file name.
pub fn file_title(rel: &str) -> String {
    fallback_title(rel)
}

fn fallback_title(rel: &str) -> String {
    match extension(rel).as_str() {
        "epub" | "md" | "txt" | "pdf" => stem(rel),
        _ => display_name(rel),
    }
}

const MAX_DEPTH: usize = 3;

fn collect(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return,
    };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "__MACOSX" {
            continue;
        }
        let path = e.path();
        let Ok(ft) = fs::symlink_metadata(&path).map(|m| m.file_type()) else {
            continue;
        };
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if ft.is_dir() {
            if is_folder_book(&path) {
                out.push(rel);
            } else if depth < MAX_DEPTH {
                collect(&path, &rel, depth + 1, out);
            }
        } else if ft.is_file() && is_book_name(&name) {
            out.push(rel);
        }
    }
}

fn is_book_name(name: &str) -> bool {
    matches!(extension(name).as_str(), "epub" | "md" | "txt" | "pdf")
}

/// A folder that is one Markdown book kept with its pictures: exactly
/// one `.md`, no other book file at its root, and something besides the
/// Markdown itself (pictures, or a folder holding them) — or the same
/// inside its single subfolder, as `Book::open` finds. This is the
/// receiver's census (`receive::disk`), so a folder the phone may send
/// to is a shelf here too.
///
/// A folder with a lone `.md` and nothing else is a shelf that has one
/// book so far, not a folder book: classifying it as a book hid the
/// shelf and every other book in it. A lone `.md` beside other books
/// (or above a subfolder holding books) is a shelf for the same reason:
/// recurse and list each book on its own.
fn is_folder_book(dir: &Path) -> bool {
    let (mds, books, others, subs) = census(dir);
    match (mds, books, subs.as_slice()) {
        (1, 0, subs) => (others > 0 || !subs.is_empty()) && subs.iter().all(|s| !has_book_files(s)),
        (0, 0, [sub]) => {
            let (mds, books, others, subs) = census(sub);
            mds == 1
                && books == 0
                && (others > 0 || !subs.is_empty())
                && subs.iter().all(|s| !has_book_files(s))
        }
        _ => false,
    }
}

/// Markdown files, other book files, other files, and subfolders of
/// `dir`. Hidden names, `__MACOSX` and symlinks do not count (and are
/// never followed), as in `collect`.
fn census(dir: &Path) -> (usize, usize, usize, Vec<std::path::PathBuf>) {
    let mut n = (0, 0, 0, Vec::new());
    let Ok(rd) = fs::read_dir(dir) else {
        return n;
    };
    for e in rd.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || name == "__MACOSX" {
            continue;
        }
        let Ok(t) = e.file_type() else { continue };
        if t.is_symlink() {
            continue;
        } else if t.is_dir() {
            n.3.push(e.path());
        } else if t.is_file() {
            match extension(&name).as_str() {
                "md" => n.0 += 1,
                "epub" | "pdf" | "txt" => n.1 += 1,
                _ => n.2 += 1,
            }
        }
    }
    n
}

fn has_book_files(dir: &Path) -> bool {
    let (mds, books, _, _) = census(dir);
    mds > 0 || books > 0
}

fn extension(rel: &str) -> String {
    Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn stem(rel: &str) -> String {
    Path::new(rel)
        .file_stem()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

fn display_name(rel: &str) -> String {
    Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

/// Natural order ignoring case: digit runs compare as numbers, so
/// "Sample 2" precedes "Sample 10". (Same rule as the Kindle library.)
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                let mut nb = String::new();
                while ai.peek().is_some_and(|c| c.is_ascii_digit()) {
                    na.push(ai.next().unwrap());
                }
                while bi.peek().is_some_and(|c| c.is_ascii_digit()) {
                    nb.push(bi.next().unwrap());
                }
                let ta = na.trim_start_matches('0');
                let tb = nb.trim_start_matches('0');
                match ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb)) {
                    Ordering::Equal => continue,
                    ord => return ord,
                }
            }
            (Some(x), Some(y)) => {
                let lx: Vec<char> = x.to_lowercase().collect();
                let ly: Vec<char> = y.to_lowercase().collect();
                match lx.cmp(&ly) {
                    Ordering::Equal => {
                        ai.next();
                        bi.next();
                    }
                    ord => return ord,
                }
            }
        }
    }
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
    fn natural_order() {
        let mut v = vec!["Sample 10", "sample 2", "Sample 1", "Zeta", "apple"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["apple", "Sample 1", "sample 2", "Sample 10", "Zeta"]);
    }

    #[test]
    fn scan_lists_books_titles_and_sorts_by_last_opened() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        write(&books, "Zeta.txt", b"plain text");
        write(&books, "notes.md", b"# My Notes\n\nbody\n");
        write(&books, "broken.epub", b"junk");
        write(&books, ".hidden.txt", b"x");
        // A folder book is Markdown kept with its pictures.
        write(&books, "Trip/guide.md", b"# Trip\n");
        write(&books, "Trip/pic.png", b"not really a png");
        // A lone .md in a folder is a shelf with one book, not a folder
        // book hiding the shelf's other books.
        write(&books, "Hindi/Stories/one.md", b"# One\n");
        write(&books, "Hindi/Stories/two.epub", b"junk");
        write(&books, "plain/readme.txt", b"x");
        write(&books, "Sub/deep.txt", b"x");
        let mut state = State::default();
        state.record_opened("Zeta.txt");
        state.record_opened("notes.md");
        state.set_place(
            "notes.md",
            crate::state::Place {
                spine: 0,
                block: 1,
                ch: 0,
                label: "page 1/2".into(),
                ..Default::default()
            },
        );
        let entries = scan(&books, &state);
        let rels: Vec<&str> = entries.iter().map(|e| e.rel.as_str()).collect();
        assert_eq!(rels[0], "notes.md", "most recently opened first: {rels:?}");
        assert_eq!(rels[1], "Zeta.txt");
        assert!(
            rels.contains(&"broken.epub"),
            "bad books still list: {rels:?}"
        );
        assert!(rels.contains(&"Trip"), "folder book: {rels:?}");
        assert!(
            rels.contains(&"Hindi/Stories/one.md") && rels.contains(&"Hindi/Stories/two.epub"),
            "lone .md beside another book lists both on the shelf: {rels:?}"
        );
        assert!(rels.contains(&"Sub/deep.txt"), "nested: {rels:?}");
        assert!(!rels.iter().any(|r| r.contains("hidden")));
        assert!(rels.contains(&"plain/readme.txt"), "nested txt: {rels:?}");
        let notes = entries.iter().find(|e| e.rel == "notes.md").unwrap();
        assert_eq!(notes.title, "My Notes");
        assert_eq!(notes.place_label, "page 1/2");
        let broken = entries.iter().find(|e| e.rel == "broken.epub").unwrap();
        assert_eq!(broken.title, "broken");
    }

    #[test]
    fn scan_cached_fills_titles_and_caches_by_fingerprint() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        // 300 books: file stems sort nothing like their titles.
        for i in 0..300 {
            write(
                &books,
                &format!("f{i:03}.md"),
                format!("# Book Title {i:03}\n\nbody {i}\n").as_bytes(),
            );
        }
        let state = State::default();
        let mut cache = LibMetaCache::default();
        let t = std::time::Instant::now();
        let (mut entries, pending) = scan_cached(&books, &state, &cache);
        let first_scan = t.elapsed();
        assert_eq!(entries.len(), 300);
        assert_eq!(pending.len(), 300, "nothing cached yet");
        assert_eq!(entries[0].title, "f000", "fallback is the file stem");
        let order_before: Vec<String> = entries.iter().map(|e| e.rel.clone()).collect();
        // Fill every pending title in place; order must not move.
        for &i in &pending {
            let meta = read_meta(&books, &entries[i].rel);
            entries[i].learn(&meta);
        }
        let order_after: Vec<String> = entries.iter().map(|e| e.rel.clone()).collect();
        assert_eq!(order_before, order_after, "fill must keep order stable");
        assert!(entries.iter().any(|e| e.title == "Book Title 042"));
        // Cache them and persist.
        for e in &entries {
            cache.put(&e.rel, read_meta(&books, &e.rel));
        }
        cache.save(d.path()).unwrap();
        assert!(d.path().join("state/library.json").exists());
        // Second scan: all cached, no pending, real titles at once.
        let cache2 = LibMetaCache::load(d.path());
        let t = std::time::Instant::now();
        let (entries2, pending2) = scan_cached(&books, &state, &cache2);
        eprintln!(
            "library 300: first scan_cached {first_scan:?}, cached scan {:?}",
            t.elapsed()
        );
        assert!(pending2.is_empty(), "all titles from cache");
        assert!(entries2.iter().any(|e| e.title == "Book Title 299"));
        // A changed file (new size) invalidates only its own entry.
        write(
            &books,
            "f007.md",
            b"# Renamed Seven With Longer Body\n\nmore text here\n",
        );
        let (_, pending3) = scan_cached(&books, &state, &cache2);
        assert_eq!(pending3.len(), 1, "only the changed book: {pending3:?}");
        // Entries for missing files are dropped.
        let mut cache3 = cache2.clone();
        let rels: std::collections::HashSet<String> =
            entries2.iter().map(|e| e.rel.clone()).collect();
        assert!(!cache3.retain_rels(&rels), "nothing missing yet");
        fs::remove_file(books.join("f007.md")).unwrap();
        let (entries3, _) = scan_cached(&books, &state, &cache3);
        let rels3: std::collections::HashSet<String> =
            entries3.iter().map(|e| e.rel.clone()).collect();
        assert!(cache3.retain_rels(&rels3), "missing book dropped");
        assert_eq!(cache3.len(), 299);
    }

    #[test]
    fn corrupt_library_cache_is_set_aside() {
        let d = tempdir().unwrap();
        let dir = d.path().join("state");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("library.json"), b"{ not json").unwrap();
        fs::write(dir.join("library.json.tmp77"), b"partial").unwrap();
        let cache = LibMetaCache::load(d.path());
        assert_eq!(cache.len(), 0);
        assert!(!dir.join("library.json").exists(), "corrupt set aside");
        assert_eq!(
            fs::read(dir.join("library.json.corrupt")).unwrap(),
            b"{ not json"
        );
        assert!(
            !dir.join("library.json.tmp77").exists(),
            "stale tmp cleaned"
        );
    }

    #[test]
    fn scan_cached_includes_highlight_counts() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        write(&books, "a.txt", b"one");
        write(&books, "b.txt", b"two");
        let mut store = crate::highlights::HighlightStore::default();
        store.highlights.push(crate::highlights::Highlight::new(
            0,
            ((0, 0), (0, 3)),
            "one".into(),
            1000,
        ));
        store.highlights.push(crate::highlights::Highlight::new(
            0,
            ((0, 0), (0, 3)),
            "one".into(),
            2000,
        ));
        store.save(d.path(), "a.txt").unwrap();
        let cache = LibMetaCache::default();
        let (entries, pending) = scan_cached(&books, &State::default(), &cache);
        assert_eq!(pending.len(), 2);
        let a = entries.iter().find(|e| e.rel == "a.txt").unwrap();
        let b = entries.iter().find(|e| e.rel == "b.txt").unwrap();
        assert_eq!(a.highlights, 2, "cached scan keeps counts");
        assert_eq!(b.highlights, 0);
    }

    #[test]
    fn pdfs_list_with_cached_meta() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        fs::copy(&src, books.join("scan-me.pdf")).unwrap();
        write(&books, "broken.pdf", b"junk");
        let state = State::default();
        let mut cache = LibMetaCache::default();
        let (mut entries, pending) = scan_cached(&books, &state, &cache);
        assert_eq!(entries.len(), 2, "both PDFs list: {entries:?}");
        assert_eq!(pending.len(), 2, "uncached titles pending");
        let pdf_at = entries.iter().position(|e| e.rel == "scan-me.pdf").unwrap();
        assert_eq!(entries[pdf_at].title, "scan-me", "stem until filled");
        let meta = read_meta(&books, "scan-me.pdf");
        entries[pdf_at].learn(&meta);
        assert_eq!(entries[pdf_at].title, "Folio PDF fixture");
        assert_eq!(entries[pdf_at].author.as_deref(), Some("Folio tests"));
        assert_eq!(entries[pdf_at].byline(), "PDF, 3 pages");
        cache.put("scan-me.pdf", meta);
        let (entries2, pending2) = scan_cached(&books, &state, &cache);
        let again = entries2.iter().find(|e| e.rel == "scan-me.pdf").unwrap();
        assert_eq!(again.title, "Folio PDF fixture", "title from cache");
        assert!(
            !pending2.contains(&pdf_at) && pending2.len() == 1,
            "only broken pending: {pending2:?}"
        );
    }

    /// A minimal EPUB whose metadata title is `title`.
    fn epub_with_title(title: &str) -> Vec<u8> {
        use std::io::Write;
        use zip::write::{SimpleFileOptions, ZipWriter};
        let mut w = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut put = |name: &str, data: &str| {
            w.start_file(name, SimpleFileOptions::default()).unwrap();
            w.write_all(data.as_bytes()).unwrap();
        };
        put("mimetype", "application/epub+zip");
        put(
            "META-INF/container.xml",
            r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#,
        );
        put(
            "c.opf",
            &format!(
                r#"<package><metadata><title>{title}</title></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#
            ),
        );
        put("a.xhtml", "<html><body><p>Hi</p></body></html>");
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn a_metadata_title_that_is_a_file_name_gives_way_to_the_file_name() {
        assert!(looks_like_file_name("987-tak-tak_6.html"));
        assert!(looks_like_file_name("some/path/book.epub"));
        assert!(looks_like_file_name(""));
        assert!(!looks_like_file_name("The Real Title"));
        assert!(!looks_like_file_name("Node.js and the Web"));
        assert!(looks_like_file_name("Microsoft Word - Sheet 4"));
        assert!(looks_like_file_name("untitled"));
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        write(
            &books,
            "Tak Tak.epub",
            &epub_with_title("987-tak-tak_6.html"),
        );
        write(&books, "Good.epub", &epub_with_title("A Good Title"));
        let entries = scan(&books, &State::default());
        let tak = entries.iter().find(|e| e.rel == "Tak Tak.epub").unwrap();
        assert_eq!(
            tak.title, "Tak Tak",
            "cleaned file name, not the junk title"
        );
        let good = entries.iter().find(|e| e.rel == "Good.epub").unwrap();
        assert_eq!(good.title, "A Good Title");
    }

    #[test]
    fn empty_and_missing_books_dir_scan_empty() {
        let d = tempdir().unwrap();
        assert!(scan(&d.path().join("books"), &State::default()).is_empty());
        fs::create_dir_all(d.path().join("books")).unwrap();
        assert!(scan(&d.path().join("books"), &State::default()).is_empty());
    }
}

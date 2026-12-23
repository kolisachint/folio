//! Scanning `books/` for the desk: titles, authors, sort by last opened.
//!
//! Books are `.epub`/`.md`/`.txt` files (found in folders up to three
//! levels down, following the Kindle library's shape) and folders that
//! hold one Markdown book. Hidden names and `__MACOSX` are skipped and
//! symlinks are never followed. A book that fails to open still lists,
//! under its file name, so tapping it can show why it will not open.

use std::cmp::Ordering;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use crate::book::Book;
use crate::state::State;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibEntry {
    pub rel: String,
    pub title: String,
    pub author: Option<String>,
    /// Open counter from state; 0 = never opened here.
    pub opened: u64,
    /// Saved place label ("" when never opened).
    pub place_label: String,
    /// Pen highlights stored for this book (0 when none).
    pub highlights: usize,
}

/// Scans `books_dir`, annotates with state, and sorts most-recently
/// opened first, then by title (case-insensitive natural order), then
/// by path. Metadata lookups are panic-safe.
pub fn scan(books_dir: &Path, state: &State) -> Vec<LibEntry> {
    let mut rels = Vec::new();
    collect(books_dir, "", 0, &mut rels);
    let root = books_dir.parent().unwrap_or(books_dir);
    let mut out: Vec<LibEntry> = rels
        .into_iter()
        .map(|rel| {
            let (title, author) = title_author(books_dir, &rel);
            LibEntry {
                place_label: state.place(&rel).label,
                highlights: crate::highlights::HighlightStore::count_for(root, &rel),
                opened: state.opened_seq(&rel),
                title,
                author,
                rel,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.opened
            .cmp(&a.opened)
            .then_with(|| natural_cmp(&a.title, &b.title))
            .then_with(|| a.rel.cmp(&b.rel))
    });
    out
}

pub fn books_dir(root: &Path) -> std::path::PathBuf {
    root.join("books")
}

/// Title/author for the list; falls back to the file-name stem on any
/// error or panic. Text books need no open (their title is the stem).
fn title_author(books_dir: &Path, rel: &str) -> (String, Option<String>) {
    let ext = extension(rel);
    if ext == "txt" {
        return (stem(rel), None);
    }
    let fallback = fallback_title(rel);
    match catch_unwind(AssertUnwindSafe(|| Book::open_safe(books_dir, rel))) {
        Ok(Ok(b)) => (b.title, b.author),
        _ => (fallback, None),
    }
}

fn fallback_title(rel: &str) -> String {
    match extension(rel).as_str() {
        "epub" | "md" | "txt" => stem(rel),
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
    matches!(extension(name).as_str(), "epub" | "md" | "txt")
}

/// A folder holding exactly one `.md` at its root, or none at its root
/// and exactly one inside its single subfolder (as `Book::open` finds).
fn is_folder_book(dir: &Path) -> bool {
    let root_md = count_md(dir);
    if root_md == 1 {
        return true;
    }
    if root_md > 0 {
        return false;
    }
    let subs: Vec<_> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path().is_dir()
                    && !e.path().is_symlink()
                    && e.file_name().to_string_lossy() != "__MACOSX"
                    && !e.file_name().to_string_lossy().starts_with('.')
                    && e.file_name().to_string_lossy() != "__MACOSX"
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    subs.len() == 1 && count_md(&subs[0].path()) == 1
}

fn count_md(dir: &Path) -> usize {
    match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_file() && extension(&e.file_name().to_string_lossy()) == "md")
            .count(),
        Err(_) => 0,
    }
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
        write(&books, "Trip/guide.md", b"# Trip\n");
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
    fn empty_and_missing_books_dir_scan_empty() {
        let d = tempdir().unwrap();
        assert!(scan(&d.path().join("books"), &State::default()).is_empty());
        fs::create_dir_all(d.path().join("books")).unwrap();
        assert!(scan(&d.path().join("books"), &State::default()).is_empty());
    }
}

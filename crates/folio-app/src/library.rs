//! Library state: `state/library.json`, the book scan and the sort order
//! (design §7.8).
//!
//! A book's identity is its path relative to `books/`. Positions and order
//! use `seq`, a counter bumped on each open or upload, so no clock is needed.

use crate::naming::{self, Kind};
use crate::storage;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Format version written to and required from `library.json`.
pub const VERSION: u64 = 1;

/// Reading position. Missing fields default to 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Position {
    /// EPUB spine index (chapter).
    pub spine: u32,
    /// Block index within the spine item.
    pub block: u32,
    /// Character offset within the block.
    pub char: u32,
    /// Byte offset, used for the `.md` and `.txt` percentage.
    pub byte: u64,
}

/// One book's entry in `library.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// Flattened into the entry as `spine`, `block`, `char` and `byte`.
    #[serde(flatten)]
    pub pos: Position,
    /// `seq` value at the last open. `None` if never opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opened: Option<u64>,
    /// `seq` value when the book was first seen (upload or scan).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    /// EPUB whole-book page counts, once every chapter has been counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages: Option<crate::pagecount::Cached>,
    /// The reader marked the book as read to the end. Left out of the file
    /// when false, so older files and unread books look the same.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub finished: bool,
}

/// In-memory `library.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    /// Counter bumped on each open, upload or scan that finds new books.
    pub seq: u64,
    /// Entries keyed by path relative to `books/`.
    pub books: BTreeMap<String, Entry>,
}

#[derive(Serialize)]
struct DiskOut<'a> {
    v: u64,
    seq: u64,
    books: &'a BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
struct DiskIn {
    v: u64,
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    books: BTreeMap<String, Entry>,
}

impl Library {
    /// Load `library.json`.
    ///
    /// A missing file gives an empty library and no error. Broken JSON or
    /// `v != 1` gives an empty library plus an error message.
    pub fn load(path: &Path) -> (Library, Option<String>) {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Library::default(), None),
            Err(e) => {
                return (
                    Library::default(),
                    Some(format!("cannot read {}: {e}", path.display())),
                )
            }
        };
        match serde_json::from_str::<DiskIn>(&text) {
            Ok(d) if d.v == VERSION => (
                Library {
                    seq: d.seq,
                    books: d.books,
                },
                None,
            ),
            Ok(d) => (
                Library::default(),
                Some(format!("unsupported library version {}", d.v)),
            ),
            Err(e) => (
                Library::default(),
                Some(format!("broken {}: {e}", path.display())),
            ),
        }
    }

    /// Save atomically: write `<path>.tmp`, sync it, then rename over `path`.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let out = DiskOut {
            v: VERSION,
            seq: self.seq,
            books: &self.books,
        };
        let bytes = serde_json::to_vec(&out).map_err(io::Error::other)?;
        let tmp = tmp_path(path);
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path)
    }

    /// Bump `seq` and return the new value.
    pub fn bump_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    /// Record that `rel` was opened now: bump `seq`, then set `opened` to it.
    /// Creates the entry if it is missing.
    pub fn record_open(&mut self, rel: &str) {
        let seq = self.bump_seq();
        self.books.entry(rel.to_string()).or_default().opened = Some(seq);
    }

    /// Store the reading position for `rel`. Creates the entry if it is missing.
    pub fn set_position(&mut self, rel: &str, pos: Position) {
        self.books.entry(rel.to_string()).or_default().pos = pos;
    }

    /// Mark `rel` as finished. The position is kept, so the book still
    /// opens where it was left. Creates the entry if it is missing.
    pub fn mark_finished(&mut self, rel: &str) {
        self.books.entry(rel.to_string()).or_default().finished = true;
    }

    /// Start `rel` again from the beginning: clears `finished` and the
    /// reading position. Creates the entry if it is missing.
    pub fn restart(&mut self, rel: &str) {
        let entry = self.books.entry(rel.to_string()).or_default();
        entry.finished = false;
        entry.pos = Position::default();
    }

    /// The most recently opened book that is not finished, for the Library's
    /// "keep reading" card. `None` if nothing unfinished was ever opened.
    pub fn last_opened(&self) -> Option<&str> {
        self.books
            .iter()
            .filter(|(_, e)| !e.finished)
            .filter_map(|(rel, e)| e.opened.map(|seq| (seq, rel.as_str())))
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, rel)| rel)
    }

    /// Remove the entry for `rel`, returning it if it existed.
    pub fn remove(&mut self, rel: &str) -> Option<Entry> {
        self.books.remove(rel)
    }

    /// Remove the entry for `rel` and every entry under it (a folder's books).
    pub fn remove_tree(&mut self, rel: &str) {
        let prefix = format!("{rel}/");
        self.books
            .retain(|k, _| k != rel && !k.starts_with(&prefix));
    }

    /// Re-key the entry for `old` and every entry under it to `new`, so
    /// positions survive a move. Entries keep their data.
    pub fn rekey(&mut self, old: &str, new: &str) {
        let prefix = format!("{old}/");
        let moved: Vec<String> = self
            .books
            .keys()
            .filter(|k| *k == old || k.starts_with(&prefix))
            .cloned()
            .collect();
        for key in moved {
            if let Some(entry) = self.books.remove(&key) {
                let tail = &key[old.len()..];
                self.books.insert(format!("{new}{tail}"), entry);
            }
        }
    }

    /// Scan `books_dir` and update the entries.
    ///
    /// - Books are files ending in `.epub`, `.md`, `.txt` or `.pdf`, and
    ///   folders that hold one `.md` (see [`list_folder`]). Books are found
    ///   in every real folder up to [`MAX_DEPTH`] levels down.
    /// - Names starting with `.` and `__MACOSX` are skipped. Symlinks are
    ///   never followed.
    /// - New books get `added` = `seq`. `seq` is bumped once per scan, and
    ///   only when something is new.
    /// - Entries whose path no longer exists are dropped.
    pub fn scan(&mut self, books_dir: &Path) -> io::Result<()> {
        let mut found: Vec<String> = Vec::new();
        collect_books(books_dir, "", &mut found)?;

        let new: Vec<String> = found
            .into_iter()
            .filter(|name| !self.books.contains_key(name))
            .collect();
        if !new.is_empty() {
            let seq = self.bump_seq();
            for name in new {
                self.books.insert(
                    name,
                    Entry {
                        added: Some(seq),
                        ..Entry::default()
                    },
                );
            }
        }

        self.books.retain(|rel, _| books_dir.join(rel).exists());
        Ok(())
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Most folder levels under `books/`. `Home/A/B/C` is three (DESIGN §7.8).
pub const MAX_DEPTH: usize = 3;

/// One row of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A real subfolder.
    Folder { name: String, rel: String },
    /// A book: a supported file, or a folder that holds one Markdown book.
    Book { name: String, rel: String },
}

impl Item {
    /// Path relative to `books/`, with `/` between levels.
    pub fn rel(&self) -> &str {
        match self {
            Item::Folder { rel, .. } | Item::Book { rel, .. } => rel,
        }
    }

    /// Last path segment.
    pub fn name(&self) -> &str {
        match self {
            Item::Folder { name, .. } | Item::Book { name, .. } => name,
        }
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, Item::Folder { .. })
    }
}

/// Folder levels in `rel`: `""` (Home) is 0, `"A"` is 1, `"A/B"` is 2.
pub fn depth_of(rel: &str) -> usize {
    if rel.is_empty() {
        0
    } else {
        rel.split('/').count()
    }
}

/// `folder` and `name` joined with `/`. `folder` may be empty (Home).
pub fn join_rel(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// What a directory entry is, without following symlinks. Symlinks and
/// other special files give `None`, so they are never listed or scanned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    Dir,
    File,
}

fn entry_kind(path: &Path) -> Option<EntryKind> {
    let ft = fs::symlink_metadata(path).ok()?.file_type();
    if ft.is_dir() {
        Some(EntryKind::Dir)
    } else if ft.is_file() {
        Some(EntryKind::File)
    } else {
        None
    }
}

/// True for a real directory that is a plain folder, not a folder-book.
pub fn is_plain_folder(dir: &Path) -> bool {
    matches!(entry_kind(dir), Some(EntryKind::Dir)) && !is_folder_book(dir).unwrap_or(false)
}

/// Listing order: folders before books, each group in [`natural_cmp`] order
/// ignoring case, then by exact name so the order is total.
fn sort_items(items: &mut [Item]) {
    items.sort_by(|a, b| {
        a.is_folder()
            .cmp(&b.is_folder())
            .reverse()
            .then_with(|| natural_cmp(a.name(), b.name()))
            .then_with(|| a.name().cmp(b.name()))
    });
}

/// Compares two names the way a person reads them: letters ignoring case, and
/// runs of digits as numbers, so "Sample 2" comes before "Sample 10". Works
/// for any alphabet; digit runs of any length are compared without overflow.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().peekable();
    let mut b = b.chars().peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let da = take_digits(&mut a);
                let db = take_digits(&mut b);
                // Without leading zeros, a longer run is a bigger number.
                let (na, nb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
                match na.len().cmp(&nb.len()).then_with(|| na.cmp(nb)) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(x), Some(y)) => match x.to_lowercase().cmp(y.to_lowercase()) {
                Ordering::Equal => {
                    a.next();
                    b.next();
                }
                other => return other,
            },
        }
    }
}

/// Takes the run of ASCII digits at the front of `chars`.
fn take_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(&c) = chars.peek() {
        if !c.is_ascii_digit() {
            break;
        }
        digits.push(c);
        chars.next();
    }
    digits
}

/// Reading progress for the Library tiles, in whole percent (0 to 100).
///
/// - A finished book is 100.
/// - An EPUB (`kind` `Epub`, `units` = chapters) is the share of the whole
///   book before its chapter, by the cached page counts when every chapter
///   has been counted, else by chapter.
/// - A PDF (`units` = pages) is `(page + 1) / pages` once a page after the
///   first is open, else 0. The page is `pos.spine`.
/// - Markdown and text (`len_bytes` = file size) is the byte offset over the
///   size.
/// - A book with no known size gives 0. Result is clamped to 100.
pub fn progress_pct(entry: &Entry, kind: Kind, units: usize, len_bytes: u64) -> u8 {
    if entry.finished {
        return 100;
    }
    let pct = match kind {
        Kind::Epub => epub_pct(entry, units),
        Kind::Pdf => {
            let page = entry.pos.spine as u64;
            if page == 0 || units == 0 {
                0
            } else {
                ((page + 1) * 100 / units as u64).min(100)
            }
        }
        Kind::Md | Kind::Txt => entry
            .pos
            .byte
            .min(len_bytes)
            .checked_mul(100)
            .and_then(|n| n.checked_div(len_bytes))
            .map_or(0, |pct| pct.min(100)),
        Kind::Zip => 0,
    };
    pct as u8
}

/// The EPUB share of [`progress_pct`]: by cached page counts when they fit
/// the book, else by chapter.
fn epub_pct(entry: &Entry, chapters: usize) -> u64 {
    let spine = entry.pos.spine as usize;
    if chapters == 0 {
        return 0;
    }
    if let Some(cached) = entry.pages.as_ref().filter(|c| c.pages.len() == chapters) {
        let total: u64 = cached.pages.iter().map(|&n| u64::from(n)).sum();
        let before: u64 = cached.pages.iter().take(spine).map(|&n| u64::from(n)).sum();
        if let Some(share) = (before * 100).checked_div(total) {
            return share.min(100);
        }
    }
    ((spine.min(chapters) as u64) * 100 / chapters as u64).min(100)
}

/// The entries of `folder` (relative to `books/`, `""` for Home).
///
/// Folders come first, then books. Folder-books (a folder that holds one
/// `.md` at its root, or in one top folder) are books, not folders.
/// Folders below [`MAX_DEPTH`] are left out. Hidden names, `__MACOSX`,
/// symlinks and unknown file types are skipped.
pub fn list_folder(books_dir: &Path, folder: &str) -> io::Result<Vec<Item>> {
    let dir = storage::real_dir(books_dir, folder)?;
    let child_depth = depth_of(folder) + 1;
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if naming::is_skipped(&name) {
            continue;
        }
        let path = entry.path();
        let rel = join_rel(folder, &name);
        match entry_kind(&path) {
            Some(EntryKind::Dir) => {
                if is_folder_book(&path).unwrap_or(false) {
                    items.push(Item::Book { name, rel });
                } else if child_depth <= MAX_DEPTH {
                    items.push(Item::Folder { name, rel });
                }
            }
            Some(EntryKind::File)
                if matches!(
                    naming::kind_of(&name),
                    Some(Kind::Epub | Kind::Md | Kind::Txt | Kind::Pdf)
                ) =>
            {
                items.push(Item::Book { name, rel });
            }
            _ => {}
        }
    }
    sort_items(&mut items);
    Ok(items)
}

/// Every folder under `books/`, depth first, in listing order. Used by the
/// Move picker and the upload folder list.
pub fn all_folders(books_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    collect_folders(books_dir, "", &mut out);
    out
}

fn collect_folders(books_dir: &Path, folder: &str, out: &mut Vec<String>) {
    let Ok(items) = list_folder(books_dir, folder) else {
        return;
    };
    for item in items {
        if let Item::Folder { rel, .. } = item {
            out.push(rel.clone());
            collect_folders(books_dir, &rel, out);
        }
    }
}

/// Number of folder levels below `rel` (0 if it has no subfolders).
pub fn subtree_height(books_dir: &Path, rel: &str) -> usize {
    let Ok(items) = list_folder(books_dir, rel) else {
        return 0;
    };
    items
        .iter()
        .filter(|i| i.is_folder())
        .map(|i| 1 + subtree_height(books_dir, i.rel()))
        .max()
        .unwrap_or(0)
}

/// Number of books under `rel`, at any depth. Used for the delete prompt.
pub fn count_books(books_dir: &Path, rel: &str) -> usize {
    let Ok(items) = list_folder(books_dir, rel) else {
        return 0;
    };
    items
        .iter()
        .map(|i| match i {
            Item::Book { .. } => 1,
            Item::Folder { rel, .. } => count_books(books_dir, rel),
        })
        .sum()
}

/// Books and folders directly inside `rel`. Used for "Folder · 3 items".
pub fn direct_count(books_dir: &Path, rel: &str) -> usize {
    list_folder(books_dir, rel).map_or(0, |items| items.len())
}

fn collect_books(books_dir: &Path, folder: &str, out: &mut Vec<String>) -> io::Result<()> {
    for item in list_folder(books_dir, folder)? {
        match item {
            Item::Book { rel, .. } => out.push(rel),
            // An unreadable subfolder is skipped; the rest of the library is still found.
            Item::Folder { rel, .. } => {
                let _ = collect_books(books_dir, &rel, out);
            }
        }
    }
    Ok(())
}

/// True if `dir` holds exactly one `.md` at its root, or none at its root
/// and exactly one `.md` inside its single top folder. These are the
/// exploded Markdown books from zip uploads.
fn is_folder_book(dir: &Path) -> io::Result<bool> {
    let root = visible_entries(dir)?;
    let root_md = root.iter().filter(|e| !e.is_dir && is_md(&e.name)).count();
    match root_md {
        1 => Ok(true),
        0 => {
            let dirs: Vec<&Child> = root.iter().filter(|e| e.is_dir).collect();
            if dirs.len() != 1 {
                return Ok(false);
            }
            let sub = visible_entries(&dirs[0].path)?;
            let sub_md = sub.iter().filter(|e| !e.is_dir && is_md(&e.name)).count();
            Ok(sub_md == 1)
        }
        _ => Ok(false),
    }
}

struct Child {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

fn visible_entries(dir: &Path) -> io::Result<Vec<Child>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if naming::is_skipped(&name) {
            continue;
        }
        let path = entry.path();
        let is_dir = match entry_kind(&path) {
            Some(EntryKind::Dir) => true,
            Some(EntryKind::File) => false,
            None => continue,
        };
        out.push(Child { name, path, is_dir });
    }
    Ok(out)
}

fn is_md(name: &str) -> bool {
    naming::kind_of(name) == Some(Kind::Md)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"v":1,"seq":57,"books":{"Dune.epub":{"spine":3,"block":41,"char":120,"byte":84512,"opened":57,"added":12}}}"#;

    fn write(dir: &Path, rel: &str, body: &str) {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, body).unwrap();
    }

    #[test]
    fn load_missing_file_is_fresh_without_error() {
        let dir = tempfile::tempdir().unwrap();
        let (lib, err) = Library::load(&dir.path().join("library.json"));
        assert!(err.is_none());
        assert_eq!(lib, Library::default());
    }

    #[test]
    fn load_sample_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, SAMPLE).unwrap();
        let (lib, err) = Library::load(&path);
        assert!(err.is_none(), "{err:?}");
        assert_eq!(lib.seq, 57);
        let e = &lib.books["Dune.epub"];
        assert_eq!(e.pos.spine, 3);
        assert_eq!(e.pos.block, 41);
        assert_eq!(e.pos.char, 120);
        assert_eq!(e.pos.byte, 84512);
        assert_eq!(e.opened, Some(57));
        assert_eq!(e.added, Some(12));
    }

    #[test]
    fn load_broken_json_starts_fresh_with_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, "{not json").unwrap();
        let (lib, err) = Library::load(&path);
        assert!(err.is_some());
        assert_eq!(lib, Library::default());
    }

    #[test]
    fn page_counts_are_saved_and_older_entries_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        // An entry written before page counts existed still loads, without counts.
        fs::write(
            &path,
            r#"{"v":1,"seq":2,"books":{"a.epub":{"spine":1,"opened":2}}}"#,
        )
        .unwrap();
        let (mut lib, err) = Library::load(&path);
        assert!(err.is_none());
        assert_eq!(lib.books["a.epub"].pages, None);
        let key = crate::pagecount::Key::new(26.0, 40, 2, 1000);
        lib.books.get_mut("a.epub").unwrap().pages = Some(crate::pagecount::Cached {
            key,
            pages: vec![3, 4],
        });
        lib.save(&path).unwrap();
        let (back, err) = Library::load(&path);
        assert!(err.is_none());
        assert_eq!(back, lib);
        assert_eq!(back.books["a.epub"].pos.spine, 1);
    }

    #[test]
    fn load_wrong_version_starts_fresh_with_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, SAMPLE.replace("\"v\":1", "\"v\":2")).unwrap();
        let (lib, err) = Library::load(&path);
        assert!(err.is_some());
        assert_eq!(lib, Library::default());
    }

    #[test]
    fn load_missing_version_starts_fresh_with_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, r#"{"seq":4,"books":{}}"#).unwrap();
        let (lib, err) = Library::load(&path);
        assert!(err.is_some());
        assert_eq!(lib, Library::default());
    }

    #[test]
    fn entry_positions_default_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, r#"{"v":1,"seq":1,"books":{"a.md":{}}}"#).unwrap();
        let (lib, err) = Library::load(&path);
        assert!(err.is_none());
        let e = &lib.books["a.md"];
        assert_eq!(e.pos, Position::default());
        assert_eq!(e.opened, None);
        assert_eq!(e.added, None);
    }

    #[test]
    fn save_then_load_round_trips_and_writes_v1() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        let (mut lib, _) = Library::load(&path);
        lib.record_open("Dune.epub");
        lib.set_position(
            "Dune.epub",
            Position {
                spine: 3,
                block: 41,
                char: 120,
                byte: 84512,
            },
        );
        lib.save(&path).unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"v\":1"), "{text}");
        assert!(!tmp_path(&path).exists(), "tmp file should be renamed away");

        let (back, err) = Library::load(&path);
        assert!(err.is_none());
        assert_eq!(back, lib);
    }

    #[test]
    fn save_is_atomic_over_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        fs::write(&path, SAMPLE).unwrap();
        let lib = Library {
            seq: 1,
            books: BTreeMap::new(),
        };
        lib.save(&path).unwrap();
        let (back, _) = Library::load(&path);
        assert_eq!(back.seq, 1);
        assert!(back.books.is_empty());
    }

    #[test]
    fn bump_seq_increments() {
        let mut lib = Library::default();
        assert_eq!(lib.bump_seq(), 1);
        assert_eq!(lib.bump_seq(), 2);
        assert_eq!(lib.seq, 2);
    }

    #[test]
    fn record_open_bumps_then_sets_opened() {
        let mut lib = Library::default();
        lib.record_open("a.epub");
        assert_eq!(lib.seq, 1);
        assert_eq!(lib.books["a.epub"].opened, Some(1));
        lib.record_open("b.epub");
        lib.record_open("a.epub");
        assert_eq!(lib.seq, 3);
        assert_eq!(lib.books["a.epub"].opened, Some(3));
        assert_eq!(lib.books["b.epub"].opened, Some(2));
    }

    #[test]
    fn set_position_updates_entry() {
        let mut lib = Library::default();
        let pos = Position {
            spine: 1,
            block: 2,
            char: 3,
            byte: 4,
        };
        lib.set_position("x.md", pos);
        assert_eq!(lib.books["x.md"].pos, pos);
    }

    #[test]
    fn remove_returns_entry() {
        let mut lib = Library::default();
        lib.record_open("x.md");
        assert!(lib.remove("x.md").is_some());
        assert!(lib.remove("x.md").is_none());
        assert!(lib.books.is_empty());
    }

    #[test]
    fn scan_finds_files_and_folder_books() {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path();
        write(books, "a.epub", "x");
        write(books, "b.md", "x");
        write(books, "c.TXT", "x");
        write(books, "d.pdf", "x");
        write(books, "e.zip", "x");
        write(books, ".hidden.epub", "x");
        write(books, ".dotdir/inner.md", "x");
        write(books, "F/x.md", "x");
        write(books, "G/Top/y.md", "x");
        write(books, "H/a.md", "x");
        write(books, "H/b.md", "x");
        write(books, "I/readme.txt", "x");
        write(books, "J/A/x.md", "x");
        write(books, "J/B/y.md", "x");
        write(books, "K/__MACOSX/z.md", "x");
        write(books, "K/Top/w.md", "x");
        fs::create_dir_all(books.join("empty")).unwrap();

        let mut lib = Library::default();
        lib.scan(books).unwrap();
        let keys: Vec<&String> = lib.books.keys().collect();
        assert_eq!(
            keys,
            vec![
                "F",
                "G",
                "H/a.md",
                "H/b.md",
                "I/readme.txt",
                "J/A",
                "J/B",
                "K",
                "a.epub",
                "b.md",
                "c.TXT",
                "d.pdf",
            ]
        );
        assert_eq!(lib.seq, 1);
        assert!(lib.books.values().all(|e| e.added == Some(1)));
        assert!(lib.books.values().all(|e| e.opened.is_none()));
    }

    #[test]
    fn scan_bumps_once_and_only_for_new_books() {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path();
        write(books, "a.epub", "x");
        write(books, "b.epub", "x");
        let mut lib = Library::default();
        lib.scan(books).unwrap();
        assert_eq!(lib.seq, 1);

        lib.scan(books).unwrap();
        assert_eq!(lib.seq, 1, "no new books, no bump");

        write(books, "c.md", "x");
        write(books, "d.md", "x");
        lib.scan(books).unwrap();
        assert_eq!(lib.seq, 2, "one bump for both new books");
        assert_eq!(lib.books["c.md"].added, Some(2));
        assert_eq!(lib.books["d.md"].added, Some(2));
        assert_eq!(lib.books["a.epub"].added, Some(1));
    }

    #[test]
    fn scan_keeps_existing_entry_data() {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path();
        write(books, "a.epub", "x");
        let mut lib = Library::default();
        lib.scan(books).unwrap();
        lib.record_open("a.epub");
        lib.set_position(
            "a.epub",
            Position {
                spine: 9,
                block: 0,
                char: 0,
                byte: 0,
            },
        );
        lib.scan(books).unwrap();
        let e = &lib.books["a.epub"];
        assert_eq!(e.opened, Some(2));
        assert_eq!(e.pos.spine, 9);
        assert_eq!(e.added, Some(1));
    }

    #[test]
    fn scan_drops_missing_entries() {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path();
        write(books, "a.epub", "x");
        write(books, "gone.epub", "x");
        let mut lib = Library::default();
        lib.scan(books).unwrap();
        fs::remove_file(books.join("gone.epub")).unwrap();
        lib.scan(books).unwrap();
        assert!(lib.books.contains_key("a.epub"));
        assert!(!lib.books.contains_key("gone.epub"));
    }

    #[test]
    fn scan_missing_dir_is_an_error_and_keeps_entries() {
        let dir = tempfile::tempdir().unwrap();
        let mut lib = Library::default();
        lib.record_open("a.epub");
        assert!(lib.scan(&dir.path().join("nope")).is_err());
        assert!(lib.books.contains_key("a.epub"));
    }

    fn entry_at(spine: u32, byte: u64) -> Entry {
        Entry {
            pos: Position {
                spine,
                block: 0,
                char: 0,
                byte,
            },
            ..Entry::default()
        }
    }

    #[test]
    fn finished_flag_is_left_out_when_false_and_old_files_still_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.json");
        let (mut lib, _) = Library::load(&path);
        lib.record_open("a.epub");
        lib.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains("finished"), "{text}");

        lib.mark_finished("a.epub");
        lib.save(&path).unwrap();
        let (back, err) = Library::load(&path);
        assert!(err.is_none());
        assert!(back.books["a.epub"].finished);
        assert_eq!(back, lib);
        let (old, err) = Library::load(&path);
        assert!(err.is_none());
        assert!(old.books.contains_key("a.epub"));
    }

    #[test]
    fn mark_finished_keeps_the_position_and_restart_clears_it() {
        let mut lib = Library::default();
        lib.set_position(
            "a.epub",
            Position {
                spine: 4,
                block: 1,
                char: 2,
                byte: 9,
            },
        );
        lib.mark_finished("a.epub");
        assert!(lib.books["a.epub"].finished);
        assert_eq!(lib.books["a.epub"].pos.spine, 4);
        lib.restart("a.epub");
        assert!(!lib.books["a.epub"].finished);
        assert_eq!(lib.books["a.epub"].pos, Position::default());
        lib.restart("never-seen.epub");
        assert!(lib.books.contains_key("never-seen.epub"));
    }

    #[test]
    fn last_opened_is_the_newest_unfinished_book() {
        let mut lib = Library::default();
        assert_eq!(lib.last_opened(), None);
        lib.record_open("a.epub");
        lib.record_open("b.epub");
        assert_eq!(lib.last_opened(), Some("b.epub"));
        lib.mark_finished("b.epub");
        assert_eq!(
            lib.last_opened(),
            Some("a.epub"),
            "finished books are skipped"
        );
        lib.mark_finished("a.epub");
        assert_eq!(lib.last_opened(), None);
        lib.restart("a.epub");
        assert_eq!(lib.last_opened(), Some("a.epub"));
    }

    #[test]
    fn natural_order_compares_numbers_as_numbers() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("Sample 2", "Sample 10"), Less);
        assert_eq!(natural_cmp("Sample 10", "Sample 9"), Greater);
        assert_eq!(natural_cmp("Chapter 1 b", "Chapter 1 a"), Greater);
        assert_eq!(natural_cmp("a1", "A1"), Equal, "letters ignore case");
        assert_eq!(natural_cmp("x", "x2"), Less);
        assert_eq!(natural_cmp("", "a"), Less);
        let big = format!("n{}", "9".repeat(40));
        let bigger = format!("n1{}", "0".repeat(40));
        assert_eq!(
            natural_cmp(&big, &bigger),
            Less,
            "long digit runs do not overflow"
        );
    }

    #[test]
    fn natural_order_works_for_non_ascii_names() {
        use std::cmp::Ordering::*;
        assert_eq!(natural_cmp("कहानी 2", "कहानी 10"), Less);
        assert_eq!(natural_cmp("Ünïcode", "ünïcode"), Equal);
        assert_eq!(natural_cmp("हिंदी", "हिंदी"), Equal);
    }

    #[test]
    fn listing_is_folders_first_then_natural_order() {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path();
        for name in ["Sample 10.epub", "Sample 2.epub", "sample 1.md", "Zeta.txt"] {
            fs::write(books.join(name), "x").unwrap();
        }
        fs::create_dir_all(books.join("Folder 2")).unwrap();
        fs::create_dir_all(books.join("Folder 10")).unwrap();
        let names: Vec<String> = list_folder(books, "")
            .unwrap()
            .iter()
            .map(|i| i.name().to_string())
            .collect();
        assert_eq!(
            names,
            vec![
                "Folder 2",
                "Folder 10",
                "sample 1.md",
                "Sample 2.epub",
                "Sample 10.epub",
                "Zeta.txt",
            ]
        );
    }

    #[test]
    fn count_books_counts_folder_books_once_at_any_depth() {
        let dir = tempfile::tempdir().unwrap();
        let books = dir.path();
        write(books, "top.epub", "x");
        write(books, "A/one.md", "x");
        write(books, "A/two.md", "x");
        write(books, "A/Sub/three.md", "x");
        write(books, "B/Exploded/readme.md", "x");
        write(books, "B/Exploded/pic.png", "x");
        assert_eq!(count_books(books, ""), 5);
        assert_eq!(
            count_books(books, "A"),
            3,
            "two.md, one.md and the folder-book Sub"
        );
        assert_eq!(count_books(books, "B"), 1, "a folder-book is one book");
        assert_eq!(
            count_books(books, "A/Sub"),
            1,
            "the folder-book itself counts once"
        );
        assert_eq!(count_books(books, "missing"), 0);
    }

    #[test]
    fn progress_is_100_when_finished_whatever_the_format() {
        let mut e = entry_at(0, 0);
        e.finished = true;
        assert_eq!(progress_pct(&e, Kind::Epub, 10, 0), 100);
        assert_eq!(progress_pct(&e, Kind::Pdf, 10, 0), 100);
        assert_eq!(progress_pct(&e, Kind::Txt, 0, 500), 100);
    }

    #[test]
    fn epub_progress_uses_chapter_share_without_counts() {
        assert_eq!(progress_pct(&entry_at(0, 0), Kind::Epub, 4, 0), 0);
        assert_eq!(progress_pct(&entry_at(1, 0), Kind::Epub, 4, 0), 25);
        assert_eq!(progress_pct(&entry_at(3, 0), Kind::Epub, 4, 0), 75);
        assert_eq!(
            progress_pct(&entry_at(9, 0), Kind::Epub, 4, 0),
            100,
            "clamped"
        );
        assert_eq!(
            progress_pct(&entry_at(2, 0), Kind::Epub, 0, 0),
            0,
            "no chapters"
        );
    }

    #[test]
    fn epub_progress_uses_cached_page_counts_when_known() {
        let mut e = entry_at(1, 0);
        e.pages = Some(crate::pagecount::Cached {
            key: crate::pagecount::Key::new(26.0, 12, 3, 1000),
            pages: vec![10, 30, 60],
        });
        // Chapter 1 starts after 10 of 100 pages.
        assert_eq!(progress_pct(&e, Kind::Epub, 3, 0), 10);
        // Counts for another number of chapters are not used.
        assert_eq!(progress_pct(&e, Kind::Epub, 4, 0), 25);
    }

    #[test]
    fn pdf_progress_is_page_over_pages_after_the_first_page() {
        assert_eq!(progress_pct(&entry_at(0, 0), Kind::Pdf, 10, 0), 0);
        assert_eq!(progress_pct(&entry_at(1, 0), Kind::Pdf, 10, 0), 20);
        assert_eq!(progress_pct(&entry_at(9, 0), Kind::Pdf, 10, 0), 100);
        assert_eq!(progress_pct(&entry_at(3, 0), Kind::Pdf, 0, 0), 0);
    }

    #[test]
    fn text_progress_is_byte_over_size() {
        assert_eq!(progress_pct(&entry_at(0, 250), Kind::Md, 0, 1000), 25);
        assert_eq!(progress_pct(&entry_at(0, 1000), Kind::Txt, 0, 1000), 100);
        assert_eq!(progress_pct(&entry_at(0, 5000), Kind::Txt, 0, 1000), 100);
        assert_eq!(
            progress_pct(&entry_at(0, 10), Kind::Txt, 0, 0),
            0,
            "empty file"
        );
    }
}

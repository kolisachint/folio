//! Library state: `state/library.json`, the book scan and the sort order
//! (design §7.8).
//!
//! A book's identity is its path relative to `books/`. Positions and order
//! use `seq`, a counter bumped on each open or upload, so no clock is needed.

use crate::naming::{self, Kind};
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

    /// Remove the entry for `rel`, returning it if it existed.
    pub fn remove(&mut self, rel: &str) -> Option<Entry> {
        self.books.remove(rel)
    }

    /// Scan `books_dir` and update the entries.
    ///
    /// - Books are files ending in `.epub`, `.md` or `.txt`, and folders that
    ///   hold exactly one `.md` at their root, or inside one top folder.
    /// - Names starting with `.` and `__MACOSX` are skipped.
    /// - New books get `added` = `seq`. `seq` is bumped once per scan, and
    ///   only when something is new.
    /// - Entries whose path no longer exists are dropped.
    pub fn scan(&mut self, books_dir: &Path) -> io::Result<()> {
        let mut found: Vec<String> = Vec::new();
        for entry in fs::read_dir(books_dir)? {
            let entry = entry?;
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                continue;
            };
            if naming::is_skipped(name) {
                continue;
            }
            let path = entry.path();
            let is_book = if path.is_dir() {
                is_folder_book(&path)?
            } else {
                matches!(
                    naming::kind_of(name),
                    Some(Kind::Epub | Kind::Md | Kind::Txt | Kind::Pdf)
                )
            };
            if is_book {
                found.push(name.to_string());
            }
        }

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

    /// Entries in display order.
    ///
    /// Opened books come first, by `opened` descending. Then never-opened
    /// books, by `added` ascending (upload order). Ties go by path.
    pub fn sorted(&self) -> Vec<(String, Entry)> {
        let mut out: Vec<(String, Entry)> = self
            .books
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        out.sort_by(|a, b| match (a.1.opened, b.1.opened) {
            (Some(x), Some(y)) => y.cmp(&x).then_with(|| a.0.cmp(&b.0)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => {
                a.1.added
                    .unwrap_or(u64::MAX)
                    .cmp(&b.1.added.unwrap_or(u64::MAX))
                    .then_with(|| a.0.cmp(&b.0))
            }
        });
        out
    }
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    path.with_file_name(name)
}

/// True if `dir` holds exactly one `.md` at its root, or none at its root
/// and exactly one `.md` inside its single top folder.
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
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if naming::is_skipped(name) {
            continue;
        }
        let path = entry.path();
        let is_dir = path.is_dir();
        out.push(Child {
            name: name.to_string(),
            path,
            is_dir,
        });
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
            vec!["F", "G", "K", "a.epub", "b.md", "c.TXT", "d.pdf"]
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

    #[test]
    fn sorted_puts_opened_first_then_upload_order() {
        let mut lib = Library::default();
        lib.books.insert(
            "new-late.epub".into(),
            Entry {
                added: Some(9),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "new-early.epub".into(),
            Entry {
                added: Some(2),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "tie-b.epub".into(),
            Entry {
                added: Some(5),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "tie-a.epub".into(),
            Entry {
                added: Some(5),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "old-open.epub".into(),
            Entry {
                opened: Some(4),
                added: Some(8),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "recent.epub".into(),
            Entry {
                opened: Some(20),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "tie-open-b.epub".into(),
            Entry {
                opened: Some(10),
                ..Entry::default()
            },
        );
        lib.books.insert(
            "tie-open-a.epub".into(),
            Entry {
                opened: Some(10),
                ..Entry::default()
            },
        );

        let names: Vec<String> = lib.sorted().into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            names,
            vec![
                "recent.epub",
                "tie-open-a.epub",
                "tie-open-b.epub",
                "old-open.epub",
                "new-early.epub",
                "tie-a.epub",
                "tie-b.epub",
                "new-late.epub",
            ]
        );
    }
}

//! Cached book titles/authors for the library desk, in
//! `state/library.json`, keyed by relative path and validated by the
//! file's size and modification time. Opening every EPUB on every
//! library show is the slow path this removes: a show is a directory
//! walk plus stats, and uncached titles are filled in later.
//!
//! Writes are atomic (temp file, fsync, rename). A corrupt file is
//! set aside (`library.json.corrupt`) and the cache starts empty.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Cache format version in `library.json`.
const CACHE_VERSION: u32 = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibMeta {
    pub size: u64,
    pub mtime_ns: u64,
    pub title: String,
    #[serde(default)]
    pub author: Option<String>,
    /// Pages of a PDF; 0 for other books and for one that does not open.
    #[serde(default)]
    pub pages: u32,
    /// About how many characters of text; 0 for a PDF.
    #[serde(default)]
    pub chars: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LibMetaFile {
    v: u32,
    #[serde(default)]
    entries: HashMap<String, LibMeta>,
    /// Seen in the folder but not read yet.
    #[serde(default)]
    unread: HashSet<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibMetaCache {
    map: HashMap<String, LibMeta>,
    unread: HashSet<String>,
    dirty: bool,
}

impl LibMetaCache {
    pub fn file_path(root: &Path) -> PathBuf {
        root.join("state").join("library.json")
    }

    /// Loads the cache. Missing means empty. A file from another
    /// version (parsable, but not this format version) is set aside
    /// with an "older version, rebuilding" note; real damage keeps
    /// the "unreadable" note. Either way empty is returned; never
    /// fails. Version 2: titles that are file names are replaced on
    /// refill, so version 1 entries (which kept them) are dropped
    /// wholesale. Version 3: pages and length, for the piles.
    pub fn load(root: &Path) -> Self {
        let dir = root.join("state");
        cleanup_tmp(&dir);
        let path = Self::file_path(root);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(_) => return Self::default(),
        };
        match serde_json::from_slice::<LibMetaFile>(&bytes) {
            Ok(f) if f.v == CACHE_VERSION => LibMetaCache {
                map: f.entries,
                unread: f.unread,
                dirty: false,
            },
            Ok(_) => {
                eprintln!(
                    "folio-remarkable: {} is an older version; rebuilding",
                    path.display()
                );
                set_aside(&path);
                Self::default()
            }
            Err(_) => {
                eprintln!(
                    "folio-remarkable: {} is unreadable; setting it aside",
                    path.display()
                );
                set_aside(&path);
                Self::default()
            }
        }
    }

    /// Atomic write, only when something changed.
    pub fn save(&mut self, root: &Path) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let dir = root.join("state");
        fs::create_dir_all(&dir)?;
        let file = LibMetaFile {
            v: CACHE_VERSION,
            entries: self.map.clone(),
            unread: self.unread.clone(),
        };
        let data = serde_json::to_vec_pretty(&file)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = dir.join(format!("library.json.tmp{}", std::process::id()));
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&data)?;
            f.sync_all()?;
        }
        fs::rename(&tmp, Self::file_path(root))?;
        self.dirty = false;
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// What is known about a book, when its fingerprint still matches.
    pub fn get(&self, rel: &str, size: u64, mtime_ns: u64) -> Option<&LibMeta> {
        let m = self.map.get(rel)?;
        (m.size == size && m.mtime_ns == mtime_ns).then_some(m)
    }

    /// The book was in the folder before, perhaps with other contents.
    pub fn knows(&self, rel: &str) -> bool {
        self.map.contains_key(rel) || self.unread.contains(rel)
    }

    /// Books in the folder that are still to be read.
    pub fn set_unread(&mut self, rels: &[String]) {
        let l: HashSet<String> = rels.iter().cloned().collect();
        self.dirty |= l != self.unread;
        self.unread = l;
    }

    pub fn put(&mut self, rel: &str, meta: LibMeta) {
        if self.map.get(rel) != Some(&meta) {
            self.map.insert(rel.to_string(), meta);
            self.unread.remove(rel);
            self.dirty = true;
        }
    }

    /// The book's file moved.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(m) = self.map.remove(from) {
            self.map.insert(to.to_string(), m);
            self.dirty = true;
        }
    }

    /// Drops entries whose book is gone. Returns true when it changed
    /// anything.
    pub fn retain_rels(&mut self, rels: &HashSet<String>) -> bool {
        let before = self.map.len();
        self.map.retain(|rel, _| rels.contains(rel));
        let changed = self.map.len() != before;
        if changed {
            self.dirty = true;
        }
        changed
    }
}

/// `(size, mtime_ns)` identifying the book at `books_dir/rel`. For a
/// folder book the single Markdown file inside is the fingerprint
/// target (a folder's own stamps do not change when its text does).
pub fn fingerprint(books_dir: &Path, rel: &str) -> (u64, u64) {
    let path = books_dir.join(rel);
    let target = if path.is_dir() {
        find_md_file(&path).unwrap_or(path)
    } else {
        path
    };
    match fs::metadata(&target) {
        Ok(m) => (m.len(), mtime_ns(&m)),
        Err(_) => (0, 0),
    }
}

fn mtime_ns(m: &fs::Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

/// The Markdown file a folder book opens: first `.md` (sorted) at the
/// root, else the first inside the single subfolder. Mirrors
/// `book.rs` so both fingerprint the same file.
fn find_md_file(dir: &Path) -> Option<PathBuf> {
    if let Some(p) = first_md(dir) {
        return Some(p);
    }
    let mut subs: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect(),
        Err(_) => Vec::new(),
    };
    subs.sort();
    if subs.len() == 1 {
        first_md(&subs[0])
    } else {
        None
    }
}

fn first_md(dir: &Path) -> Option<PathBuf> {
    let mut out: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out.into_iter().next()
}

/// Renames a rejected cache file to `library.json.corrupt`.
fn set_aside(path: &Path) {
    let aside = path.with_extension("json.corrupt");
    let _ = fs::rename(path, &aside);
}

/// Removes leftover `library.json.tmp*` files from a killed save.
fn cleanup_tmp(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.filter_map(|e| e.ok()) {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("library.json.tmp")
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_cache(dir: &Path, body: &str) {
        let state = dir.join("state");
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("library.json"), body).unwrap();
    }

    #[test]
    fn an_older_version_is_set_aside_and_rebuilt_empty() {
        let d = tempfile::tempdir().unwrap();
        write_cache(
            d.path(),
            r#"{"v":1,"entries":{"a.epub":{"size":1,"mtime_ns":2,"title":"A"}}}"#,
        );
        let c = LibMetaCache::load(d.path());
        assert!(c.is_empty());
        assert!(!LibMetaCache::file_path(d.path()).exists());
        assert!(
            LibMetaCache::file_path(d.path())
                .with_extension("json.corrupt")
                .exists(),
            "the old file is kept aside, not deleted"
        );
    }

    #[test]
    fn real_damage_is_set_aside_too_and_valid_v3_loads() {
        let d = tempfile::tempdir().unwrap();
        write_cache(d.path(), "{ not json !!");
        assert!(LibMetaCache::load(d.path()).is_empty());
        assert!(LibMetaCache::file_path(d.path())
            .with_extension("json.corrupt")
            .exists());
        write_cache(
            d.path(),
            r#"{"v":3,"entries":{"a.epub":{"size":1,"mtime_ns":2,"title":"A","author":"B"}}}"#,
        );
        let c = LibMetaCache::load(d.path());
        assert_eq!(c.len(), 1);
        assert_eq!(c.get("a.epub", 1, 2).unwrap().title, "A");
    }
}

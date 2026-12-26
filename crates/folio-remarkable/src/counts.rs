//! What was learned by reading a whole book, kept in `state/pages/`: its
//! chapters, and the start of every page at the last few text settings.
//! Counting a long novel takes the tablet about a minute of idle time, so
//! it is done once for each setting, not at every opening. A book left half
//! counted keeps its counted chapters.
//!
//! Only a help: a file that is missing, damaged, or made by another build
//! or for another version of the book is counted again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use folio_layout::Pos;
use serde::{Deserialize, Serialize};

use crate::book_page::Lang;
use crate::highlights::safe_file_name;
use crate::reader::Outline;
use crate::state::Settings;

/// Page starts of every chapter; `None` for one that is not counted.
pub type Counted = Vec<Option<Vec<Pos>>>;

/// Settings remembered for a book.
pub const LAYOUTS: usize = 4;
/// Books remembered; the ones counted longest ago go first.
const FILES: usize = 40;
const VERSION: u32 = 1;

/// The state of a file when it was read: size and time.
type Stamp = (u64, u64);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Known {
    v: u32,
    /// Of this program: another one may break pages elsewhere.
    build: Stamp,
    book: Stamp,
    pub lang: Lang,
    pub outline: Outline,
    /// Newest last.
    pub layouts: Vec<(Settings, Counted)>,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let t = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((m.len(), t.as_millis() as u64))
}

fn build() -> Option<Stamp> {
    stamp(&std::env::current_exe().ok()?)
}

fn file_path(root: &Path, rel: &str) -> PathBuf {
    root.join("state/pages").join(safe_file_name(rel) + ".json")
}

/// What is known about a book, if it still holds.
pub fn load(root: &Path, books: &Path, rel: &str) -> Option<Known> {
    let bytes = fs::read(file_path(root, rel)).ok()?;
    let k: Known = serde_json::from_slice(&bytes).ok()?;
    let same =
        k.v == VERSION && Some(k.build) == build() && Some(k.book) == stamp(&books.join(rel));
    // A counted chapter has a first page.
    let counted = |c: &Counted| c.iter().flatten().all(|s| s.first() == Some(&(0, 0)));
    let sound = k.outline.is_sound() && k.layouts.iter().all(|l| counted(&l.1));
    (same && sound).then_some(k)
}

/// Keeps it. A book that is a folder is not kept.
pub fn save(
    root: &Path,
    books: &Path,
    rel: &str,
    lang: Lang,
    outline: &Outline,
    layouts: Vec<(Settings, Counted)>,
) -> io::Result<()> {
    let (Some(build), Some(book)) = (build(), stamp(&books.join(rel))) else {
        return Ok(());
    };
    let k = Known {
        v: VERSION,
        build,
        book,
        lang,
        outline: outline.clone(),
        layouts,
    };
    let path = file_path(root, rel);
    let dir = root.join("state/pages");
    fs::create_dir_all(&dir)?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(&k)?)?;
    fs::rename(&tmp, &path)?;
    clean(&dir);
    Ok(())
}

/// A book has a new name: nothing needs to be counted again.
pub fn rename(root: &Path, from: &str, to: &str) {
    let _ = fs::rename(file_path(root, from), file_path(root, to));
}

/// Takes the oldest files away.
fn clean(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut l: Vec<_> = rd
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    l.sort();
    let extra = l.len().saturating_sub(FILES);
    for (_, p) in &l[..extra] {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn it_holds_only_for_the_same_file() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("a.txt"), "one").unwrap();
        let outline = Outline::default();
        let layouts = vec![(Settings::default(), vec![Some(vec![(0, 0), (3, 9)])])];
        let put = |o: &Outline| {
            save(d.path(), &books, "a.txt", Lang::Indic, o, layouts.clone()).unwrap();
        };
        put(&outline);
        // An outline with nothing in it would break the reader.
        assert!(load(d.path(), &books, "a.txt").is_none());
        let sound = Outline::of_one_chapter(&[0, 3]);
        put(&sound);
        let k = load(d.path(), &books, "a.txt").unwrap();
        assert_eq!((k.lang, &k.layouts), (Lang::Indic, &layouts));
        assert!(load(d.path(), &books, "b.txt").is_none());
        // On another shelf it is the same file.
        fs::rename(books.join("a.txt"), books.join("b.txt")).unwrap();
        rename(d.path(), "a.txt", "b.txt");
        assert!(load(d.path(), &books, "b.txt").is_some());
        fs::write(books.join("a.txt"), "another").unwrap();
        assert!(load(d.path(), &books, "a.txt").is_none(), "a new file");
        let none = vec![(Settings::default(), vec![Some(Vec::new())])];
        save(d.path(), &books, "a.txt", Lang::Indic, &sound, none).unwrap();
        assert!(load(d.path(), &books, "a.txt").is_none(), "no first page");
        put(&sound);
        fs::write(file_path(d.path(), "a.txt"), "{").unwrap();
        assert!(load(d.path(), &books, "a.txt").is_none(), "damaged");
    }

    #[test]
    fn old_files_go() {
        let d = tempdir().unwrap();
        for i in 0..FILES + 3 {
            fs::write(d.path().join(format!("{i}.json")), "x").unwrap();
        }
        clean(d.path());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), FILES);
    }
}

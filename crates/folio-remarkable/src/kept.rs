//! What is kept about a book besides its file: the place, bookmarks and
//! settings of [`State`], the highlights, and the writing on a PDF and its
//! margins. All of it is filed under the book's path, so it has to go along
//! when the file moves, and has to wait for the file when that is removed.
//!
//! What waits is filed under a name made from the contents of the file
//! (`.away/<length>-<hash>`), so it comes back to the same file wherever
//! that is sent, and never to another file with the same name.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::highlights::HighlightStore;
use crate::library::LibEntry;
use crate::pdf_reader::PdfReader;
use crate::state::State;
use crate::worksheet::Worksheet;

/// No book has such a path: the library passes over hidden names.
const AWAY: &str = ".away/";
/// Read from each end of a file to know it again.
const ENDS: u64 = 64 * 1024;

/// The path is a name for something kept about a book that is gone.
pub fn is_away(rel: &str) -> bool {
    rel.starts_with(AWAY)
}

/// The files in which something is kept about `rel`, there or not.
fn files(root: &Path, rel: &str) -> [PathBuf; 3] {
    [
        HighlightStore::file_path(root, rel),
        Worksheet::file_path(root, rel),
        PdfReader::survey_path(root, rel),
    ]
}

/// Files everything kept under `from` under `to`. What was kept under `to`
/// is of a book that is not there any more; it is put aside. `State` is
/// saved by the caller.
pub fn rename(root: &Path, state: &mut State, from: &str, to: &str) {
    if from == to {
        return;
    }
    let old = files(root, to);
    if state.books.contains_key(to) || old.iter().any(|p| p.exists()) {
        let aside = (1..)
            .map(|n| format!("{AWAY}{n}/{to}"))
            .find(|k| !state.books.contains_key(k) && !files(root, k).iter().any(|p| p.exists()));
        if let Some(aside) = aside {
            shift(root, state, to, &aside);
        }
    }
    shift(root, state, from, to);
}

fn shift(root: &Path, state: &mut State, from: &str, to: &str) {
    state.rename(from, to);
    crate::counts::rename(root, from, to);
    for (a, b) in files(root, from).iter().zip(files(root, to)) {
        if !a.exists() {
            continue;
        }
        if let Err(e) = fs::rename(a, &b) {
            eprintln!("folio-remarkable: {} stays: {e}", a.display());
        }
    }
}

/// Before a book's file is removed: the name its notes will wait under.
pub fn away_name(path: &Path) -> io::Result<String> {
    let (len, hash) = print_of(path)?;
    Ok(format!("{AWAY}{len}-{hash:016x}"))
}

/// Length and a hash of both ends of a file. For a folder: of the names
/// and lengths of what is in it.
fn print_of(path: &Path) -> io::Result<(u64, u64)> {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |b: &[u8]| {
        for b in b {
            hash = (hash ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    };
    if path.is_dir() {
        let mut all = Vec::new();
        for e in fs::read_dir(path)?.flatten() {
            let len = e.metadata().map_or(0, |m| m.len());
            all.push((e.file_name().to_string_lossy().into_owned(), len));
        }
        all.sort();
        for (name, len) in &all {
            add(name.as_bytes());
            add(&len.to_le_bytes());
        }
        return Ok((all.len() as u64, hash));
    }
    let mut f = File::open(path)?;
    let len = f.metadata()?.len();
    let mut buf = Vec::new();
    f.by_ref().take(ENDS).read_to_end(&mut buf)?;
    f.seek(SeekFrom::Start(len.saturating_sub(ENDS)))?;
    f.take(ENDS).read_to_end(&mut buf)?;
    add(&buf);
    Ok((len, hash))
}

/// Gives books that came back what waited for them: the names it waited
/// under, each with the book's.
/// Only a file of a length that is waited for is read.
pub fn come_back(root: &Path, state: &mut State, books: &[LibEntry]) -> Vec<(String, String)> {
    let waits: Vec<String> = state.books.keys().filter(|k| is_away(k)).cloned().collect();
    let mut came_back = Vec::new();
    for name in waits {
        let Some((len, _)) = name[AWAY.len()..].split_once('-') else {
            continue;
        };
        let Ok(len) = len.parse::<u64>() else {
            continue;
        };
        let dir = crate::library::books_dir(root);
        let same = books.iter().find(|e| {
            let fresh = state.books.get(&e.rel).is_none_or(|b| b.opened == 0);
            let path = dir.join(&e.rel);
            fresh && (e.size == len || path.is_dir()) && away_name(&path).is_ok_and(|n| n == name)
        });
        if let Some(e) = same {
            let came = state.books.get(&e.rel).map_or(0, |b| b.came);
            // Nothing is kept about a book that was never opened.
            state.books.remove(&e.rel);
            rename(root, state, &name, &e.rel);
            state.book_mut(&e.rel).came = came;
            came_back.push((name, e.rel.clone()));
        }
    }
    came_back
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlights::Highlight;
    use crate::state::{Bookmark, Place};
    use crate::{libmeta::LibMetaCache, library};

    fn listed(root: &Path, state: &State) -> Vec<LibEntry> {
        library::scan_cached(&root.join("books"), state, &LibMetaCache::default()).0
    }

    fn mark(spine: u32) -> Bookmark {
        Bookmark {
            spine,
            block: 0,
            ch: 0,
            made_ms: 0,
            words: String::new(),
        }
    }

    fn book(root: &Path, rel: &str, text: &str) {
        let p = root.join("books").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn keep(root: &Path, state: &mut State, rel: &str) {
        state.record_opened(rel);
        state.add_bookmark(rel, mark(3));
        let place = Place {
            label: "Page 7".into(),
            ..Default::default()
        };
        state.set_place(rel, place);
        let mut h = HighlightStore::default();
        h.push(Highlight::new(0, ((0, 0), (0, 3)), "one".into(), 1));
        h.save(root, rel).unwrap();
        let ink = Worksheet::file_path(root, rel);
        fs::create_dir_all(ink.parent().unwrap()).unwrap();
        fs::write(ink, rel).unwrap();
    }

    #[test]
    fn notes_wait_for_the_same_file_and_not_for_its_name() {
        let d = tempfile::tempdir().unwrap();
        let (root, mut state) = (d.path(), State::default());
        book(root, "School/sheet.txt", "sums, first week");
        keep(root, &mut state, "School/sheet.txt");
        let path = root.join("books/School/sheet.txt");
        let away = away_name(&path).unwrap();
        fs::remove_file(&path).unwrap();
        rename(root, &mut state, "School/sheet.txt", &away);
        assert_eq!(state.last_opened(), None, "a book that is gone");
        assert!(HighlightStore::load(root, "School/sheet.txt").is_empty());

        // Next week's sheet: the same name and length, another text.
        book(root, "School/sheet.txt", "sums, other week");
        let l = listed(root, &state);
        assert!(come_back(root, &mut state, &l).is_empty());
        assert!(state.bookmarks("School/sheet.txt").is_empty());

        // The first one again, on another shelf.
        book(root, "Old/first.txt", "sums, first week");
        state.record_came(&["Old/first.txt".into()]);
        let l = listed(root, &state);
        assert_eq!(come_back(root, &mut state, &l).len(), 1);
        assert_eq!(state.bookmarks("Old/first.txt").len(), 1);
        assert_eq!(state.place("Old/first.txt").label, "Page 7");
        assert_eq!(
            HighlightStore::load(root, "Old/first.txt").highlights.len(),
            1
        );
        let ink = fs::read(Worksheet::file_path(root, "Old/first.txt")).unwrap();
        assert_eq!(ink, b"School/sheet.txt");
        assert!(state.books.keys().all(|k| !is_away(k)));
        assert_eq!(state.last_opened().as_deref(), Some("Old/first.txt"));
        // It arrived after it was last opened.
        assert!(state.recent_seq("Old/first.txt") > state.opened_seq("Old/first.txt"));
    }

    #[test]
    fn notes_of_an_older_book_are_not_written_over() {
        let d = tempfile::tempdir().unwrap();
        let (root, mut state) = (d.path(), State::default());
        for rel in ["a.txt", "Shelf/a.txt"] {
            keep(root, &mut state, rel);
        }
        state.add_bookmark("Shelf/a.txt", mark(9));
        rename(root, &mut state, "a.txt", "Shelf/a.txt");
        assert_eq!(state.bookmarks("Shelf/a.txt").len(), 1);
        let aside = ".away/1/Shelf/a.txt";
        assert_eq!(state.bookmarks(aside).len(), 2);
        assert_eq!(HighlightStore::load(root, aside).highlights.len(), 1);
        assert!(state.place("a.txt").label.is_empty());
    }
}

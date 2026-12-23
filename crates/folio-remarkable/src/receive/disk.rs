//! Shelves under `books/`, free space, and putting a checked file in place.

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::names;

/// Deepest shelf `library.rs` looks into.
const MAX_DEPTH: usize = 3;
const MAX_SHELVES: usize = 500;

/// Bytes free for us on the file system of `path`.
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let c = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: an all-zero statvfs is a valid value for a plain C struct.
    let mut buf: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` ends in NUL and `buf` is a valid place for the answer.
    if unsafe { libc::statvfs(c.as_ptr(), &mut buf) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(widen(buf.f_bavail).saturating_mul(widen(buf.f_frsize)))
}

/// The field types differ between platforms.
fn widen<T: Into<u64>>(x: T) -> u64 {
    x.into()
}

/// Makes `tmp` a real, empty folder.
pub fn empty_tmp(tmp: &Path) -> io::Result<()> {
    match fs::symlink_metadata(tmp) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(io::Error::other("tmp is not a folder")),
        Err(_) => fs::create_dir_all(tmp)?,
    }
    for e in fs::read_dir(tmp)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            fs::remove_dir_all(e.path())?;
        } else {
            fs::remove_file(e.path())?;
        }
    }
    Ok(())
}

/// Every shelf a book can go to, as paths inside `books`, in name order.
pub fn shelves(books: &Path) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        for name in names {
            let path = dir.join(&name);
            if out.len() >= MAX_SHELVES || !is_shelf(&path, &name) {
                continue;
            }
            let rel = format!("{prefix}{name}");
            out.push(rel.clone());
            if depth < MAX_DEPTH {
                walk(&path, &format!("{rel}/"), depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(books, "", 1, &mut out);
    out
}

/// A real folder that is not hidden and is not itself one Markdown book.
fn is_shelf(path: &Path, name: &str) -> bool {
    !name.starts_with('.')
        && name != "__MACOSX"
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
        && !is_markdown_book(path)
}

/// One Markdown file kept together with its pictures. A folder with
/// nothing but one `.md` in it is a shelf that has one book so far.
fn is_markdown_book(dir: &Path) -> bool {
    let (mds, books, others, subs) = census(dir);
    match (mds, books, subs.as_slice()) {
        (1, 0, _) => others > 0 || !subs.is_empty(),
        (0, 0, [sub]) => {
            let (mds, books, others, subs) = census(sub);
            mds == 1 && books == 0 && (others > 0 || !subs.is_empty())
        }
        _ => false,
    }
}

/// Markdown files, other books, other files, and folders of `dir`.
fn census(dir: &Path) -> (usize, usize, usize, Vec<PathBuf>) {
    let mut n = (0, 0, 0, Vec::new());
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(t) = e.file_type() else { continue };
        if name.starts_with('.') || name == "__MACOSX" || t.is_symlink() {
            continue;
        }
        if t.is_dir() {
            n.3.push(e.path());
        } else if name.to_ascii_lowercase().ends_with(".md") {
            n.0 += 1;
        } else if names::kind_of(&name).is_some() {
            n.1 += 1;
        } else {
            n.2 += 1;
        }
    }
    n
}

/// Where a book goes.
#[derive(Debug, PartialEq, Eq)]
pub struct Place {
    pub dir: PathBuf,
    /// The shelf inside `books`, "" for none.
    pub shelf: String,
    /// The shelf does not exist yet.
    pub new: bool,
}

/// Finds the shelf the phone asked for, without creating anything.
pub fn find_shelf(books: &Path, asked: &str) -> Option<Place> {
    if asked.is_empty() {
        return Some(Place {
            dir: books.to_path_buf(),
            shelf: String::new(),
            new: false,
        });
    }
    let parts: Vec<&str> = asked.split('/').collect();
    if parts.len() > MAX_DEPTH {
        return None;
    }
    let mut dir = books.to_path_buf();
    let mut shelf = String::new();
    for part in &parts {
        // A name with no '/' that is not "", "." or ".." stays inside `dir`.
        if part.is_empty() || part.starts_with('.') || part.contains('\0') {
            return None;
        }
        let found = if fs::symlink_metadata(dir.join(part)).is_ok() {
            Some(part.to_string())
        } else {
            same_name(&dir, part)
        };
        let Some(name) = found else {
            // Only a new top-level shelf may be made.
            let name = names::clean_shelf(part).filter(|_| parts.len() == 1)?;
            return Some(Place {
                dir: books.join(&name),
                shelf: name,
                new: true,
            });
        };
        dir.push(&name);
        if !is_shelf(&dir, &name) {
            return None;
        }
        if !shelf.is_empty() {
            shelf.push('/');
        }
        shelf.push_str(&name);
    }
    Some(Place {
        dir,
        shelf,
        new: false,
    })
}

/// An entry of `dir` that reads the same as `name` (case, accents).
fn same_name(dir: &Path, name: &str) -> Option<String> {
    let want = names::fold(name.trim());
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .find(|n| names::fold(n) == want)
}

/// Moves the finished `part` to `dir` as `name`, or as `name (2)` and so
/// on. A hard link fails when the name is taken, where a rename would
/// replace the file without a word.
pub fn put(part: &Path, dir: &Path, name: &str) -> io::Result<String> {
    let taken: std::collections::HashSet<String> = fs::read_dir(dir)?
        .flatten()
        .map(|e| names::fold(&e.file_name().to_string_lossy()))
        .collect();
    for n in 1..10_000 {
        let as_name = if n == 1 {
            name.to_string()
        } else {
            names::numbered(name, n)
        };
        if taken.contains(&names::fold(&as_name)) {
            continue;
        }
        match fs::hard_link(part, dir.join(&as_name)) {
            Ok(()) => {
                let _ = fs::remove_file(part);
                return Ok(as_name);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Makes a new name in `dir` survive a power cut.
pub fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

//! On-device layout, free space and deletion (design §7.8).
//!
//! Everything lives under one root, `/mnt/us/folio` on the device.

use crate::library::Library;
use std::ffi::CString;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// Log file is rotated to `log.old.txt` on start when over this size.
pub const LOG_ROTATE_BYTES: u64 = 256 * 1024;
/// An upload must leave at least this much free space (100 MB).
pub const RESERVE_BYTES: u64 = 100 * 1024 * 1024;

/// Every path Folio uses, all under `root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub root: PathBuf,
    /// `config.toml`
    pub config: PathBuf,
    /// `SAFE`: safe-mode marker (§6.2).
    pub safe: PathBuf,
    /// `log.txt`
    pub log: PathBuf,
    /// `log.old.txt`
    pub log_old: PathBuf,
    /// `books/`
    pub books: PathBuf,
    /// `state/library.json`
    pub library: PathBuf,
    /// `tmp/`: uploads in progress.
    pub tmp: PathBuf,
}

impl Paths {
    /// Build all paths under `root`. Nothing is created yet; see [`Paths::prepare`].
    pub fn new(root: impl Into<PathBuf>) -> Paths {
        let root = root.into();
        Paths {
            config: root.join("config.toml"),
            safe: root.join("SAFE"),
            log: root.join("log.txt"),
            log_old: root.join("log.old.txt"),
            books: root.join("books"),
            library: root.join("state").join("library.json"),
            tmp: root.join("tmp"),
            root,
        }
    }

    /// Create the directories, empty `tmp/`, and rotate the log if it is over 256 KB.
    pub fn prepare(&self) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.books)?;
        if let Some(state) = self.library.parent() {
            fs::create_dir_all(state)?;
        }
        match fs::remove_dir_all(&self.tmp) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        fs::create_dir_all(&self.tmp)?;
        if let Ok(meta) = fs::metadata(&self.log) {
            if meta.len() > LOG_ROTATE_BYTES {
                fs::rename(&self.log, &self.log_old)?;
            }
        }
        Ok(())
    }
}

/// Free bytes available to unprivileged users on the file system holding `path`.
/// Computed as `f_bavail * f_frsize` from `statvfs`.
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut buf: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: c_path is a valid NUL-terminated string and buf is a valid out-pointer.
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut buf) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(widen(buf.f_bavail).saturating_mul(widen(buf.f_frsize)))
}

/// Widen a `statvfs` field to `u64`. Its type differs by platform, so this is
/// generic. A concrete `u64::from(u64)` would trip clippy's useless_conversion.
fn widen<T: Into<u64>>(x: T) -> u64 {
    x.into()
}

/// Refused when an upload would leave less than 100 MB free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageFull;

impl fmt::Display for StorageFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Storage full")
    }
}

impl std::error::Error for StorageFull {}

/// Check that `free - needed` is at least 100 MB. Uses saturating arithmetic.
pub fn check_space(needed: u64, free: u64) -> Result<(), StorageFull> {
    if free.saturating_sub(needed) < RESERVE_BYTES {
        Err(StorageFull)
    } else {
        Ok(())
    }
}

/// Delete a book (file or folder under `books/`) and its library entry.
///
/// `rel` is the path relative to `books/`. Absolute paths, `..`, `.` and
/// empty paths are refused. A file that is already gone still has its entry
/// removed. The library is changed in memory. The caller saves it.
pub fn delete_book(paths: &Paths, lib: &mut Library, rel: &str) -> io::Result<()> {
    let path = safe_join(&paths.books, rel)?;
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path)?,
        Ok(_) => fs::remove_file(&path)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    lib.remove(rel);
    Ok(())
}

/// Join `rel` onto `base`, accepting only plain names (no `..`, no root, no `.`).
fn safe_join(base: &Path, rel: &str) -> io::Result<PathBuf> {
    // Path::components() drops "." silently, so check the raw segments too.
    if rel.split('/').any(|seg| seg == ".." || seg == ".") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unsafe book path: {rel:?}"),
        ));
    }
    let rel_path = Path::new(rel);
    let mut count = 0usize;
    for component in rel_path.components() {
        match component {
            Component::Normal(_) => count += 1,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unsafe book path: {rel:?}"),
                ))
            }
        }
    }
    if count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "empty book path",
        ));
    }
    Ok(base.join(rel_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Position;

    #[test]
    fn paths_are_built_under_root() {
        let p = Paths::new("/mnt/us/folio");
        assert_eq!(p.root, PathBuf::from("/mnt/us/folio"));
        assert_eq!(p.config, PathBuf::from("/mnt/us/folio/config.toml"));
        assert_eq!(p.safe, PathBuf::from("/mnt/us/folio/SAFE"));
        assert_eq!(p.log, PathBuf::from("/mnt/us/folio/log.txt"));
        assert_eq!(p.log_old, PathBuf::from("/mnt/us/folio/log.old.txt"));
        assert_eq!(p.books, PathBuf::from("/mnt/us/folio/books"));
        assert_eq!(p.library, PathBuf::from("/mnt/us/folio/state/library.json"));
        assert_eq!(p.tmp, PathBuf::from("/mnt/us/folio/tmp"));
    }

    #[test]
    fn prepare_creates_dirs_and_empties_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path().join("folio"));
        p.prepare().unwrap();
        assert!(p.books.is_dir());
        assert!(p.tmp.is_dir());
        assert!(p.library.parent().unwrap().is_dir());

        fs::write(p.tmp.join("half-upload.epub"), b"partial").unwrap();
        p.prepare().unwrap();
        assert!(p.tmp.is_dir());
        assert!(!p.tmp.join("half-upload.epub").exists());
    }

    #[test]
    fn prepare_rotates_log_over_256k() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::write(&p.log, vec![b'x'; (LOG_ROTATE_BYTES + 1) as usize]).unwrap();
        p.prepare().unwrap();
        assert!(!p.log.exists());
        assert_eq!(
            fs::metadata(&p.log_old).unwrap().len(),
            LOG_ROTATE_BYTES + 1
        );
    }

    #[test]
    fn prepare_keeps_log_at_or_under_256k() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::write(&p.log, vec![b'x'; LOG_ROTATE_BYTES as usize]).unwrap();
        p.prepare().unwrap();
        assert!(p.log.exists());
        assert!(!p.log_old.exists());
    }

    #[test]
    fn prepare_is_ok_without_log() {
        let dir = tempfile::tempdir().unwrap();
        Paths::new(dir.path()).prepare().unwrap();
    }

    #[test]
    fn free_bytes_reports_something_on_a_real_dir() {
        let dir = tempfile::tempdir().unwrap();
        let free = free_bytes(dir.path()).unwrap();
        assert!(free > 0);
    }

    #[test]
    fn free_bytes_missing_path_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_bytes(&dir.path().join("nope")).is_err());
    }

    #[test]
    fn check_space_boundary() {
        let mb = 1024 * 1024;
        assert_eq!(check_space(0, 100 * mb), Ok(()));
        assert_eq!(check_space(50 * mb, 150 * mb), Ok(()));
        assert_eq!(check_space(0, 100 * mb - 1), Err(StorageFull));
        assert_eq!(check_space(50 * mb, 149 * mb), Err(StorageFull));
    }

    #[test]
    fn check_space_saturates() {
        assert_eq!(check_space(u64::MAX, 10), Err(StorageFull));
        assert_eq!(check_space(0, 0), Err(StorageFull));
    }

    #[test]
    fn delete_file_removes_it_and_entry() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::create_dir_all(&p.books).unwrap();
        fs::write(p.books.join("Dune.epub"), b"x").unwrap();
        let mut lib = Library::default();
        lib.record_open("Dune.epub");
        delete_book(&p, &mut lib, "Dune.epub").unwrap();
        assert!(!p.books.join("Dune.epub").exists());
        assert!(!lib.books.contains_key("Dune.epub"));
    }

    #[test]
    fn delete_folder_removes_tree_and_entry() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::create_dir_all(p.books.join("Book/img")).unwrap();
        fs::write(p.books.join("Book/book.md"), b"x").unwrap();
        fs::write(p.books.join("Book/img/a.png"), b"x").unwrap();
        let mut lib = Library::default();
        lib.set_position("Book", Position::default());
        delete_book(&p, &mut lib, "Book").unwrap();
        assert!(!p.books.join("Book").exists());
        assert!(lib.books.is_empty());
    }

    #[test]
    fn delete_missing_file_still_drops_entry() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::create_dir_all(&p.books).unwrap();
        let mut lib = Library::default();
        lib.record_open("gone.epub");
        delete_book(&p, &mut lib, "gone.epub").unwrap();
        assert!(!lib.books.contains_key("gone.epub"));
    }

    #[test]
    fn delete_rejects_unsafe_paths_and_keeps_library() {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::create_dir_all(&p.books).unwrap();
        fs::write(dir.path().join("secret.txt"), b"keep").unwrap();
        let mut lib = Library::default();
        lib.record_open("Dune.epub");
        for bad in [
            "",
            ".",
            "/",
            "/etc/passwd",
            "../secret.txt",
            "a/../../secret.txt",
            "a/./b",
        ] {
            let err = delete_book(&p, &mut lib, bad).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "path {bad:?}");
        }
        assert!(dir.path().join("secret.txt").exists());
        assert!(lib.books.contains_key("Dune.epub"));
    }
}

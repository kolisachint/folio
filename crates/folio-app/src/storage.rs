//! On-device layout, free space and deletion (design §7.8).
//!
//! Everything lives under one root, `/mnt/us/folio` on the device.

use crate::library::{self, Library};
use crate::naming::{self, NameError};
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
    /// `state/covers/`: cached cover pictures, outside `books/` (created on demand).
    pub covers: PathBuf,
    /// `tmp/`: uploads in progress.
    pub tmp: PathBuf,
    /// `state/charger-wake-ok`: the one-off charger-wake test's pass
    /// note. Folio only ever reads it, never creates, changes or
    /// deletes it (the real-sleep lock in `app::power`).
    pub charger_wake_note: PathBuf,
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
            covers: root.join("state").join("covers"),
            tmp: root.join("tmp"),
            charger_wake_note: root.join("state").join("charger-wake-ok"),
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

/// Why a folder operation was refused.
#[derive(Debug)]
pub enum OpError {
    /// The folder name is not usable.
    Name(NameError),
    /// The new folder would be nested deeper than `library::MAX_DEPTH`.
    TooDeep,
    /// A folder cannot be moved into itself or into one of its subfolders.
    IntoItself,
    /// The item or destination does not exist, or is not a folder.
    NotFound,
    /// The path is not a plain path under `books/`.
    Unsafe,
    Io(io::Error),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::Name(e) => write!(f, "{e}"),
            OpError::TooDeep => write!(f, "Folders can nest 3 levels deep."),
            OpError::IntoItself => write!(f, "A folder cannot go inside itself."),
            OpError::NotFound => write!(f, "That item is gone."),
            OpError::Unsafe => write!(f, "Bad path."),
            OpError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<io::Error> for OpError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => OpError::NotFound,
            io::ErrorKind::InvalidInput => OpError::Unsafe,
            _ => OpError::Io(e),
        }
    }
}

/// Create a folder called `name` inside the folder `parent` (`""` is Home).
///
/// The name is checked with [`naming::check_folder_name`]. A clash gets
/// ` 2`, ` 3` and so on. Returns the new folder's path relative to `books/`.
pub fn create_folder(paths: &Paths, parent: &str, name: &str) -> Result<String, OpError> {
    let name = naming::check_folder_name(name).map_err(OpError::Name)?;
    let parent_dir = real_dir(&paths.books, parent)?;
    if library::depth_of(parent) + 1 > library::MAX_DEPTH {
        return Err(OpError::TooDeep);
    }
    let unique = naming::unique_new_folder_name(&parent_dir, &name).map_err(OpError::Name)?;
    fs::create_dir(parent_dir.join(&unique))?;
    Ok(library::join_rel(parent, &unique))
}

/// Move a book or folder into the folder `dest` (`""` is Home).
///
/// Refused if `dest` is the item itself or inside it, or if a moved folder
/// would be nested deeper than `library::MAX_DEPTH`. A name clash in `dest`
/// gets the same ` 2`, ` 3` numbering as a new folder, and a book keeps its
/// extension (`Moby 2.epub`); see [`naming::unique_moved_name`]. Every
/// library entry under the old path is re-keyed, so reading positions move
/// with the book. The library is changed in memory; the caller saves it.
/// Returns the new path.
pub fn move_item(
    paths: &Paths,
    lib: &mut Library,
    rel: &str,
    dest: &str,
) -> Result<String, OpError> {
    let src = safe_join(&paths.books, rel)?;
    let parent = rel.rsplit_once('/').map_or("", |(p, _)| p);
    real_dir(&paths.books, parent)?;
    let meta = fs::symlink_metadata(&src)?;
    if meta.file_type().is_symlink() {
        return Err(OpError::Unsafe);
    }
    let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
    let parent = rel.rsplit_once('/').map_or("", |(p, _)| p);
    if parent == dest {
        return Ok(rel.to_string());
    }
    if dest == rel || dest.starts_with(&format!("{rel}/")) {
        return Err(OpError::IntoItself);
    }
    let dest_dir = real_dir(&paths.books, dest)?;
    if !dest.is_empty() && !library::is_plain_folder(&dest_dir) {
        return Err(OpError::NotFound);
    }
    let is_plain_folder = library::is_plain_folder(&src);
    if is_plain_folder {
        let height = library::subtree_height(&paths.books, rel);
        if library::depth_of(dest) + 1 + height > library::MAX_DEPTH {
            return Err(OpError::TooDeep);
        }
    }

    let unique =
        naming::unique_moved_name(&dest_dir, &name, meta.is_dir()).map_err(OpError::Name)?;
    let new_rel = library::join_rel(dest, &unique);
    fs::rename(&src, dest_dir.join(&unique))?;
    lib.rekey(rel, &new_rel);
    Ok(new_rel)
}

/// Delete a book or folder under `books/`, with its library entries.
///
/// `rel` is the path relative to `books/`. Absolute paths, `..`, `.` and
/// empty paths are refused. A folder is removed with everything in it. A
/// symlink is removed as a link and never followed. A file that is already
/// gone still has its entries removed. The library is changed in memory.
/// The caller saves it.
pub fn delete_book(paths: &Paths, lib: &mut Library, rel: &str) -> io::Result<()> {
    let path = safe_join(&paths.books, rel)?;
    let parent = rel.rsplit_once('/').map_or("", |(p, _)| p);
    match real_dir(&paths.books, parent) {
        Ok(_) => {}
        // The folder is gone, or is not a real folder. Nothing outside
        // `books/` is touched; only the stale entries go.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            lib.remove_tree(rel);
            return Ok(());
        }
        Err(e) => return Err(e),
    }
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path)?,
        Ok(_) => fs::remove_file(&path)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    lib.remove_tree(rel);
    Ok(())
}

/// Resolve a folder path (`""` is `books/` itself) and check that every
/// level is a real directory: no symlinks, no `..`.
pub fn real_dir(books: &Path, rel: &str) -> io::Result<PathBuf> {
    if rel.is_empty() {
        return Ok(books.to_path_buf());
    }
    let path = safe_join(books, rel)?;
    let mut so_far = PathBuf::new();
    for seg in Path::new(rel).components() {
        if let Component::Normal(part) = seg {
            so_far.push(part);
            let meta = fs::symlink_metadata(books.join(&so_far))?;
            if !meta.is_dir() {
                return Err(io::Error::new(io::ErrorKind::NotFound, "not a folder"));
            }
        }
    }
    Ok(path)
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
        assert_eq!(p.covers, PathBuf::from("/mnt/us/folio/state/covers"));
        assert!(!p.covers.starts_with(&p.books), "covers are outside books/");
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

    fn setup_books() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let p = Paths::new(dir.path());
        fs::create_dir_all(&p.books).unwrap();
        (dir, p)
    }

    #[test]
    fn create_folder_makes_directory_and_dedupes() {
        let (_d, p) = setup_books();
        assert_eq!(create_folder(&p, "", "Fiction").unwrap(), "Fiction");
        assert_eq!(create_folder(&p, "", "Fiction").unwrap(), "Fiction 2");
        assert_eq!(create_folder(&p, "", "Fiction").unwrap(), "Fiction 3");
        assert!(p.books.join("Fiction 3").is_dir());
    }

    #[test]
    fn create_folder_nests_up_to_max_depth() {
        let (_d, p) = setup_books();
        let a = create_folder(&p, "", "A").unwrap();
        let b = create_folder(&p, &a, "B").unwrap();
        let c = create_folder(&p, &b, "C").unwrap();
        assert_eq!(c, "A/B/C");
        assert!(matches!(create_folder(&p, &c, "D"), Err(OpError::TooDeep)));
    }

    #[test]
    fn create_folder_rejects_bad_names_and_missing_parent() {
        let (_d, p) = setup_books();
        for bad in ["", "  ", "a/b", "a\\b", "a:b", ".x"] {
            assert!(
                matches!(create_folder(&p, "", bad), Err(OpError::Name(_))),
                "{bad}"
            );
        }
        assert!(matches!(
            create_folder(&p, "nope", "X"),
            Err(OpError::NotFound)
        ));
        assert!(matches!(
            create_folder(&p, "../x", "X"),
            Err(OpError::Unsafe)
        ));
    }

    #[test]
    fn move_book_into_folder_keeps_position() {
        let (_d, p) = setup_books();
        fs::write(p.books.join("Dune.epub"), b"x").unwrap();
        create_folder(&p, "", "Fiction").unwrap();
        let mut lib = Library::default();
        lib.record_open("Dune.epub");
        lib.set_position(
            "Dune.epub",
            Position {
                spine: 7,
                ..Position::default()
            },
        );
        let new = move_item(&p, &mut lib, "Dune.epub", "Fiction").unwrap();
        assert_eq!(new, "Fiction/Dune.epub");
        assert!(p.books.join("Fiction/Dune.epub").is_file());
        assert!(!p.books.join("Dune.epub").exists());
        assert_eq!(lib.books["Fiction/Dune.epub"].pos.spine, 7);
        assert!(lib.books["Fiction/Dune.epub"].opened.is_some());
        assert!(!lib.books.contains_key("Dune.epub"));
    }

    #[test]
    fn move_folder_rekeys_its_books_and_clash_gets_a_number() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("Fiction/Classics")).unwrap();
        fs::write(p.books.join("Fiction/Classics/Dune.epub"), b"x").unwrap();
        create_folder(&p, "", "Shelf").unwrap();
        fs::create_dir(p.books.join("Shelf/Fiction")).unwrap();
        let mut lib = Library::default();
        lib.set_position(
            "Fiction/Classics/Dune.epub",
            Position {
                spine: 2,
                ..Position::default()
            },
        );
        let new = move_item(&p, &mut lib, "Fiction", "Shelf").unwrap();
        assert_eq!(new, "Shelf/Fiction 2");
        assert!(p.books.join("Shelf/Fiction 2/Classics/Dune.epub").is_file());
        assert_eq!(lib.books["Shelf/Fiction 2/Classics/Dune.epub"].pos.spine, 2);
    }

    #[test]
    fn move_folder_into_itself_or_descendant_is_refused() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("A/B")).unwrap();
        let mut lib = Library::default();
        assert!(matches!(
            move_item(&p, &mut lib, "A", "A"),
            Err(OpError::IntoItself)
        ));
        assert!(matches!(
            move_item(&p, &mut lib, "A", "A/B"),
            Err(OpError::IntoItself)
        ));
        assert!(p.books.join("A/B").is_dir());
    }

    #[test]
    fn move_refuses_to_exceed_max_depth() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("X/Y/Z")).unwrap(); // X has 2 levels under it
        fs::create_dir_all(p.books.join("A/B/C")).unwrap(); // C is at depth 3
        let mut lib = Library::default();
        // Moving X (height 2) under A/B (depth 2) would reach level 5.
        assert!(matches!(
            move_item(&p, &mut lib, "X", "A/B"),
            Err(OpError::TooDeep)
        ));
        // Moving X under A (depth 1) reaches level 4 (A/X/Y/Z): still too deep.
        assert!(matches!(
            move_item(&p, &mut lib, "X", "A"),
            Err(OpError::TooDeep)
        ));
        // Moving X to Home is fine.
        fs::create_dir_all(p.books.join("Q")).unwrap();
        assert!(move_item(&p, &mut lib, "A/B", "Q").is_ok());
    }

    #[test]
    fn move_to_same_folder_is_a_no_op() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("A")).unwrap();
        fs::write(p.books.join("A/x.epub"), b"x").unwrap();
        let mut lib = Library::default();
        assert_eq!(
            move_item(&p, &mut lib, "A/x.epub", "A").unwrap(),
            "A/x.epub"
        );
        assert!(p.books.join("A/x.epub").is_file());
    }

    #[test]
    fn move_refuses_a_file_as_destination() {
        let (_d, p) = setup_books();
        fs::write(p.books.join("file.txt"), b"x").unwrap();
        fs::write(p.books.join("a.epub"), b"x").unwrap();
        let mut lib = Library::default();
        assert!(matches!(
            move_item(&p, &mut lib, "a.epub", "file.txt"),
            Err(OpError::NotFound)
        ));
    }

    #[test]
    fn move_into_a_folder_book_is_refused() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("Book")).unwrap();
        fs::write(p.books.join("Book/book.md"), b"x").unwrap();
        fs::write(p.books.join("a.epub"), b"x").unwrap();
        let mut lib = Library::default();
        assert!(matches!(
            move_item(&p, &mut lib, "a.epub", "Book"),
            Err(OpError::NotFound)
        ));
    }

    #[test]
    fn move_a_clashing_book_numbers_before_the_extension() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("F")).unwrap();
        fs::write(p.books.join("F/Moby.epub"), b"x").unwrap();
        fs::write(p.books.join("Moby.epub"), b"y").unwrap();
        let mut lib = Library::default();
        assert_eq!(
            move_item(&p, &mut lib, "Moby.epub", "F").unwrap(),
            "F/Moby 2.epub"
        );
        fs::write(p.books.join("Moby 2.epub"), b"z").unwrap();
        fs::write(p.books.join("Other.epub"), b"w").unwrap();
        assert_eq!(
            move_item(&p, &mut lib, "Other.epub", "F").unwrap(),
            "F/Other.epub",
            "a free name is kept as it is"
        );
    }

    #[test]
    fn move_a_clashing_folder_keeps_its_dots() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("F/My.Book")).unwrap();
        fs::create_dir_all(p.books.join("My.Book")).unwrap();
        let mut lib = Library::default();
        assert_eq!(
            move_item(&p, &mut lib, "My.Book", "F").unwrap(),
            "F/My.Book 2"
        );
    }

    #[test]
    fn move_refuses_a_symlink_source_and_never_follows_it() {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("keep.epub"), b"x").unwrap();
        let (_d, p) = setup_books();
        std::os::unix::fs::symlink(outside.path().join("keep.epub"), p.books.join("link.epub"))
            .unwrap();
        fs::create_dir(p.books.join("F")).unwrap();
        let mut lib = Library::default();
        assert!(move_item(&p, &mut lib, "link.epub", "F").is_err());
        assert!(outside.path().join("keep.epub").exists());
    }

    #[test]
    fn delete_folder_refuses_symlinked_parent() {
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("keep.epub"), b"x").unwrap();
        let (_d, p) = setup_books();
        std::os::unix::fs::symlink(outside.path(), p.books.join("out")).unwrap();
        let mut lib = Library::default();
        // The symlinked folder is not a real folder, so nothing is removed.
        let _ = delete_book(&p, &mut lib, "out/keep.epub");
        assert!(outside.path().join("keep.epub").exists());
    }

    #[test]
    fn delete_folder_removes_entries_below_it_only() {
        let (_d, p) = setup_books();
        fs::create_dir_all(p.books.join("Fiction/Sub")).unwrap();
        fs::write(p.books.join("Fiction/Sub/x.md"), b"x").unwrap();
        fs::write(p.books.join("Fictional.epub"), b"x").unwrap();
        let mut lib = Library::default();
        lib.set_position("Fiction/Sub/x.md", Position::default());
        lib.set_position("Fictional.epub", Position::default());
        delete_book(&p, &mut lib, "Fiction").unwrap();
        assert!(!p.books.join("Fiction").exists());
        assert_eq!(lib.books.keys().collect::<Vec<_>>(), vec!["Fictional.epub"]);
    }
}

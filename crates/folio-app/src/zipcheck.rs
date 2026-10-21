//! Safe extraction of `.zip` uploads (design §7.8).
//!
//! A zip must hold exactly one `.md` file, at its root or inside one top
//! folder. That folder is stripped, so the `.md` lands at the root of the
//! destination. Images and other files in the same folder come along.
//! Entries are checked before anything is written.

use crate::naming;
use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Most entries a zip may hold.
pub const MAX_ENTRIES: usize = 500;
/// Most bytes that may be written when unpacking (100 MB).
pub const MAX_UNPACKED: u64 = 100 * 1024 * 1024;

const S_IFMT: u32 = 0o170000;
const S_IFLNK: u32 = 0o120000;

/// Why a zip upload was refused.
#[derive(Debug)]
pub enum ZipError {
    /// The file could not be read as a zip (corrupt, truncated or encrypted).
    Damaged,
    /// Not exactly one `.md` file, or it is not at root or in one top folder.
    NotOneMd,
    /// Too many entries, too many bytes, an absolute or `..` path, or a symlink.
    TooLargeOrUnsafe,
    /// A file could not be written to the destination.
    Io(io::Error),
    /// The caller asked to stop (USB drive mode started). Nothing more is written.
    Stopped,
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZipError::Damaged => write!(f, "Zip file is damaged"),
            ZipError::NotOneMd => write!(f, "Zip must hold exactly one .md file"),
            ZipError::TooLargeOrUnsafe => write!(f, "Zip too large or unsafe paths"),
            ZipError::Io(e) => write!(f, "Could not unpack zip: {e}"),
            ZipError::Stopped => write!(f, "Upload stopped."),
        }
    }
}

impl std::error::Error for ZipError {}

/// Extract the single `.md` book from `zip_path` into `dest_dir`.
///
/// Returns the path of the `.md` inside `dest_dir`. On error, `dest_dir` may
/// hold partial files. The caller owns it (`tmp/`) and clears it.
pub fn extract(zip_path: &Path, dest_dir: &Path) -> Result<PathBuf, ZipError> {
    extract_with_limit(zip_path, dest_dir, MAX_UNPACKED, &|| false)
}

/// Like `extract`, but refuses to write more than `max_unpacked` bytes.
///
/// `stop` is polled before each directory or file is created and before each
/// write. Once it returns true, extraction ends with `ZipError::Stopped`.
pub fn extract_with_limit(
    zip_path: &Path,
    dest_dir: &Path,
    max_unpacked: u64,
    stop: &dyn Fn() -> bool,
) -> Result<PathBuf, ZipError> {
    extract_limited(zip_path, dest_dir, MAX_ENTRIES, max_unpacked, stop)
}

fn extract_limited(
    zip_path: &Path,
    dest_dir: &Path,
    max_entries: usize,
    max_bytes: u64,
    stop: &dyn Fn() -> bool,
) -> Result<PathBuf, ZipError> {
    let file = fs::File::open(zip_path).map_err(ZipError::Io)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| ZipError::Damaged)?;
    if archive.len() > max_entries {
        return Err(ZipError::TooLargeOrUnsafe);
    }

    // Pass 1: check every entry before writing anything.
    // Keep the non-ignored files as (index, name).
    let mut files: Vec<(usize, String)> = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|_| ZipError::Damaged)?;
        let name = entry.name().map_err(|_| ZipError::Damaged)?.into_owned();
        if !is_safe_name(&name) || entry.enclosed_name().is_none() {
            return Err(ZipError::TooLargeOrUnsafe);
        }
        if entry.unix_mode().is_some_and(|m| m & S_IFMT == S_IFLNK) {
            return Err(ZipError::TooLargeOrUnsafe);
        }
        if entry.is_dir() || components(&name).any(naming::is_skipped) {
            continue;
        }
        files.push((index, name));
    }

    // Exactly one .md among the kept files, at depth 1 (root) or 2 (one top folder).
    let md_names: Vec<&String> = files
        .iter()
        .map(|(_, name)| name)
        .filter(|name| is_md_path(name))
        .collect();
    if md_names.len() != 1 {
        return Err(ZipError::NotOneMd);
    }
    let md_name = md_names[0];
    let parts: Vec<&str> = components(md_name).collect();
    let (prefix, md_file) = match parts.as_slice() {
        [file] => (String::new(), *file),
        [top, file] => (format!("{top}/"), *file),
        _ => return Err(ZipError::NotOneMd),
    };

    // Pass 2: write the entries under the prefix, minus the prefix.
    check_stop(stop)?;
    fs::create_dir_all(dest_dir).map_err(ZipError::Io)?;
    let mut total: u64 = 0;
    for (index, name) in &files {
        let Some(rel) = name.strip_prefix(prefix.as_str()) else {
            continue;
        };
        if rel.is_empty() {
            continue;
        }
        let out_path = safe_join(dest_dir, rel)?;
        check_stop(stop)?;
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(ZipError::Io)?;
        }
        let mut src = archive.by_index(*index).map_err(|_| ZipError::Damaged)?;
        check_stop(stop)?;
        let mut out = fs::File::create(&out_path).map_err(ZipError::Io)?;
        copy_counted(&mut src, &mut out, &mut total, max_bytes, stop)?;
    }

    Ok(dest_dir.join(md_file))
}

/// Fails with `Stopped` once `stop` says so.
fn check_stop(stop: &dyn Fn() -> bool) -> Result<(), ZipError> {
    if stop() {
        return Err(ZipError::Stopped);
    }
    Ok(())
}

/// Copy `src` to `dst`, counting the bytes actually read. Stops with
/// `TooLargeOrUnsafe` once the running total goes over `max_bytes`.
/// Read errors (bad data, CRC) are `Damaged`. Write errors are `Io`.
/// `stop` is checked before each write.
fn copy_counted(
    src: &mut impl Read,
    dst: &mut impl Write,
    total: &mut u64,
    max_bytes: u64,
    stop: &dyn Fn() -> bool,
) -> Result<(), ZipError> {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match src.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(ZipError::Damaged),
        };
        *total = total.saturating_add(n as u64);
        if *total > max_bytes {
            return Err(ZipError::TooLargeOrUnsafe);
        }
        check_stop(stop)?;
        dst.write_all(&buf[..n]).map_err(ZipError::Io)?;
    }
}

/// Join `rel` onto `dest_dir` using only normal path components.
///
/// Anything else (root, drive prefix, `..`, `.`) is refused, so the result
/// always stays under `dest_dir`.
fn safe_join(dest_dir: &Path, rel: &str) -> Result<PathBuf, ZipError> {
    let mut out_path = dest_dir.to_path_buf();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => out_path.push(part),
            _ => return Err(ZipError::TooLargeOrUnsafe),
        }
    }
    if !out_path.starts_with(dest_dir) || out_path == dest_dir {
        return Err(ZipError::TooLargeOrUnsafe);
    }
    Ok(out_path)
}

/// Path components, ignoring empty ones (from a trailing `/`).
fn components(name: &str) -> impl Iterator<Item = &str> {
    name.split('/').filter(|c| !c.is_empty())
}

/// Reject absolute paths, backslashes, NULs, drive prefixes, `..` and empty
/// segments (`a//b`), which can turn a relative path into an absolute one.
fn is_safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains("//")
    {
        return false;
    }
    let mut first = true;
    for c in components(name) {
        if c == ".." {
            return false;
        }
        if first && c.contains(':') {
            return false;
        }
        first = false;
    }
    true
}

fn is_md_path(name: &str) -> bool {
    components(name)
        .last()
        .is_some_and(|file| naming::kind_of(file) == Some(naming::Kind::Md))
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::{SimpleFileOptions, ZipWriter};

    /// Build a zip at `path` from (name, body) pairs.
    fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
        let f = fs::File::create(path).unwrap();
        let mut zw = ZipWriter::new(f);
        for (name, body) in files {
            zw.start_file(*name, SimpleFileOptions::default()).unwrap();
            zw.write_all(body).unwrap();
        }
        zw.finish().unwrap();
    }

    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("in.zip");
        let dest = dir.path().join("out");
        (dir, zip, dest)
    }

    #[test]
    fn md_at_root_with_image() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("book.md", b"# Hi"), ("img/a.png", b"png")]);
        let md = extract(&zip, &dest).unwrap();
        assert_eq!(md, dest.join("book.md"));
        assert_eq!(fs::read(&md).unwrap(), b"# Hi");
        assert_eq!(fs::read(dest.join("img/a.png")).unwrap(), b"png");
    }

    #[test]
    fn single_top_folder_is_stripped() {
        let (_d, zip, dest) = setup();
        make_zip(
            &zip,
            &[("Dune/book.md", b"# Dune"), ("Dune/img/a.png", b"png")],
        );
        let md = extract(&zip, &dest).unwrap();
        assert_eq!(md, dest.join("book.md"));
        assert!(dest.join("img/a.png").exists());
        assert!(!dest.join("Dune").exists());
    }

    #[test]
    fn macosx_and_dotfiles_are_ignored() {
        let (_d, zip, dest) = setup();
        make_zip(
            &zip,
            &[
                ("__MACOSX/Dune/._book.md", b"junk"),
                ("Dune/book.md", b"# Dune"),
                ("Dune/.DS_Store", b"junk"),
                ("Dune/.hidden/x.md", b"junk"),
            ],
        );
        let md = extract(&zip, &dest).unwrap();
        assert_eq!(fs::read(&md).unwrap(), b"# Dune");
        assert!(!dest.join(".DS_Store").exists());
        assert!(!dest.join("__MACOSX").exists());
    }

    #[test]
    fn no_md_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("readme.txt", b"x")]);
        assert!(matches!(extract(&zip, &dest), Err(ZipError::NotOneMd)));
    }

    #[test]
    fn two_md_files_are_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("a.md", b"x"), ("b.md", b"y")]);
        assert!(matches!(extract(&zip, &dest), Err(ZipError::NotOneMd)));
    }

    #[test]
    fn md_in_two_top_folders_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("One/a.md", b"x"), ("Two/b.md", b"y")]);
        assert!(matches!(extract(&zip, &dest), Err(ZipError::NotOneMd)));
    }

    #[test]
    fn md_too_deep_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("a/b/book.md", b"x")]);
        assert!(matches!(extract(&zip, &dest), Err(ZipError::NotOneMd)));
    }

    #[test]
    fn md_root_plus_nested_md_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("book.md", b"x"), ("sub/other.md", b"y")]);
        assert!(matches!(extract(&zip, &dest), Err(ZipError::NotOneMd)));
    }

    #[test]
    fn parent_dir_path_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("book.md", b"x"), ("../evil.txt", b"y")]);
        assert!(matches!(
            extract(&zip, &dest),
            Err(ZipError::TooLargeOrUnsafe)
        ));
        assert!(!dir_has(&dest, "evil.txt"));
    }

    #[test]
    fn absolute_path_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("book.md", b"x"), ("/etc/evil.txt", b"y")]);
        assert!(matches!(
            extract(&zip, &dest),
            Err(ZipError::TooLargeOrUnsafe)
        ));
    }

    #[test]
    fn backslash_and_drive_paths_are_rejected() {
        assert!(!is_safe_name("..\\evil.txt"));
        assert!(!is_safe_name("C:/evil.txt"));
        assert!(!is_safe_name("a/../b"));
        assert!(!is_safe_name("/abs"));
        assert!(is_safe_name("ok/fine.md"));
    }

    #[test]
    fn double_slash_entry_is_rejected() {
        // `Dune//etc/x` used to strip to `/etc/x`, an absolute path.
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("Dune/book.md", b"x"), ("Dune//x", b"y")]);
        assert!(matches!(
            extract(&zip, &dest),
            Err(ZipError::TooLargeOrUnsafe)
        ));
        assert!(!is_safe_name("Dune//x"));
    }

    #[test]
    fn dot_dot_inside_top_folder_is_rejected() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("Dune/book.md", b"x"), ("Dune/../x", b"y")]);
        assert!(matches!(
            extract(&zip, &dest),
            Err(ZipError::TooLargeOrUnsafe)
        ));
        assert!(!is_safe_name("Dune/../x"));
        assert!(!dir_has(&dest, "x"));
    }

    #[test]
    fn safe_join_keeps_paths_under_dest() {
        let base = Path::new("/tmp/dest");
        assert_eq!(
            safe_join(base, "img/a.png").unwrap(),
            base.join("img").join("a.png")
        );
        assert!(safe_join(base, "/etc/x").is_err());
        assert!(safe_join(base, "../x").is_err());
        assert!(safe_join(base, "./x").is_err());
        assert!(safe_join(base, "").is_err());
    }

    #[test]
    fn symlink_is_rejected() {
        let (_d, zip, dest) = setup();
        let f = fs::File::create(&zip).unwrap();
        let mut zw = ZipWriter::new(f);
        zw.start_file("book.md", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"x").unwrap();
        zw.add_symlink("link", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        zw.finish().unwrap();
        assert!(matches!(
            extract(&zip, &dest),
            Err(ZipError::TooLargeOrUnsafe)
        ));
    }

    #[test]
    fn too_many_entries_is_rejected() {
        let (_d, zip, dest) = setup();
        let mut names: Vec<String> = (0..MAX_ENTRIES).map(|i| format!("f{i}.txt")).collect();
        names.push("book.md".to_string());
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        make_zip(&zip, &files);
        assert!(matches!(
            extract(&zip, &dest),
            Err(ZipError::TooLargeOrUnsafe)
        ));
    }

    #[test]
    fn exactly_max_entries_is_allowed() {
        let (_d, zip, dest) = setup();
        let mut names: Vec<String> = (0..MAX_ENTRIES - 1).map(|i| format!("f{i}.txt")).collect();
        names.push("book.md".to_string());
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        make_zip(&zip, &files);
        assert!(extract(&zip, &dest).is_ok());
    }

    #[test]
    fn unpacked_size_is_counted_not_trusted() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("book.md", &[b'a'; 4000][..])]);
        // A 4000-byte file with a 1000-byte limit must fail.
        assert!(matches!(
            extract_limited(&zip, &dest, MAX_ENTRIES, 1000, &|| false),
            Err(ZipError::TooLargeOrUnsafe)
        ));
        // The same file under the limit is fine.
        assert!(extract_limited(&zip, &dest, MAX_ENTRIES, 4000, &|| false).is_ok());
    }

    #[test]
    fn stop_partway_writes_nothing_further() {
        let (_d, zip, dest) = setup();
        make_zip(
            &zip,
            &[
                ("a.md", b"# a"),
                ("img/one.png", b"1"),
                ("img/two.png", b"2"),
            ],
        );
        // Report stop once the first file has been written.
        let first = dest.join("a.md");
        let stop = || first.exists();
        let result = extract_limited(&zip, &dest, MAX_ENTRIES, MAX_UNPACKED, &stop);
        assert!(matches!(result, Err(ZipError::Stopped)), "{result:?}");
        assert!(dest.join("a.md").exists(), "the first file was written");
        assert!(!dest.join("img").exists(), "wrote after stop");
    }

    #[test]
    fn stop_before_extraction_writes_nothing() {
        let (_d, zip, dest) = setup();
        make_zip(&zip, &[("book.md", b"# hi"), ("img/a.png", b"png")]);
        let result = extract_with_limit(&zip, &dest, MAX_UNPACKED, &|| true);
        assert!(matches!(result, Err(ZipError::Stopped)), "{result:?}");
        assert!(!dest.exists(), "wrote after stop");
    }

    #[test]
    fn damaged_zip_is_reported() {
        let (_d, zip, dest) = setup();
        fs::write(&zip, b"this is not a zip file at all").unwrap();
        assert!(matches!(extract(&zip, &dest), Err(ZipError::Damaged)));
    }

    #[test]
    fn missing_zip_is_an_io_error() {
        let (_d, zip, dest) = setup();
        assert!(matches!(extract(&zip, &dest), Err(ZipError::Io(_))));
    }

    #[test]
    fn display_texts_match_spec() {
        assert_eq!(
            ZipError::NotOneMd.to_string(),
            "Zip must hold exactly one .md file"
        );
        assert_eq!(
            ZipError::TooLargeOrUnsafe.to_string(),
            "Zip too large or unsafe paths"
        );
    }

    fn dir_has(dir: &Path, name: &str) -> bool {
        dir.join(name).exists()
    }
}

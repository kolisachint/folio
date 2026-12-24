//! Ready-made real covers on disk, in `state/covers`, so that no screen
//! ever opens a book to show its cover.
//!
//! A book is opened once ([`make`]); every size wanted then is written in 16
//! grays, two pixels to a byte. A file is named by the book's path and the
//! size, and holds the book's size and time: a changed book is a miss. "This
//! book has no picture" is remembered too. Writing goes to a temporary file
//! first. Everything here can be made again, so damage is only a miss, and
//! the oldest files go when the folder is full.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use folio_layout::GrayImage;

use super::photo;

const MAGIC: &[u8; 8] = b"FLCOV002";
/// The folder stays under this: about 60 books at all sizes.
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILES: usize = 1200;
/// Largest side a file may claim.
const MAX_SIDE: u32 = 2000;

/// Cover boxes with one fixed size: All books, the Home menu, the book
/// sheet, the end screen. Home's own depends on its pile, see
/// [`super::home_geo`].
pub const SIZES: [(u32, u32); 4] = [(212, 297), (285, 399), (214, 300), (470, 658)];

/// Largest picture worth asking a book for (a little over Home's cover).
pub const SOURCE: (u32, u32) = (720, 1000);

/// A book file's length and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    pub mtime_ns: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> Stamp {
        let m = fs::metadata(path).ok();
        let time = m.as_ref().and_then(|m| m.modified().ok());
        Stamp {
            len: m.map_or(0, |m| m.len()),
            mtime_ns: time
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos() as u64),
        }
    }
}

/// What the disk knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Picture(GrayImage),
    /// The book has none: draw a made cover.
    NoPicture,
    /// Not made yet, or the book changed.
    Unknown,
}

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}

fn file(state: &Path, rel: &str, (w, h): (u32, u32)) -> PathBuf {
    let name = format!("{:016x}-{w}x{h}.g4", fnv1a(rel));
    state.join("covers").join(name)
}

/// The cover of `rel` made for the box `size`.
pub fn read(state: &Path, rel: &str, stamp: Stamp, size: (u32, u32)) -> Found {
    let known = |size| {
        fs::read(file(state, rel, size))
            .ok()
            .and_then(|b| parse(&b, rel, stamp))
    };
    match known(size) {
        Some(Some(p)) => Found::Picture(p),
        Some(None) => Found::Unknown,
        None if matches!(known((0, 0)), Some(None)) => Found::NoPicture,
        None => Found::Unknown,
    }
}

/// `Some(None)` is a "no picture" note.
fn parse(bytes: &[u8], rel: &str, stamp: Stamp) -> Option<Option<GrayImage>> {
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (a, b) = rest.split_at_checked(n)?;
        rest = b;
        Some(a)
    };
    let mut number = || -> Option<u64> { Some(u64::from_le_bytes(take(8)?.try_into().ok()?)) };
    let (len, mtime_ns) = (number()?, number()?);
    let (w, h, name) = (number()?, number()?, number()?);
    if (Stamp { len, mtime_ns }) != stamp || take(usize::try_from(name).ok()?)? != rel.as_bytes() {
        return None;
    }
    if w == 0 && h == 0 {
        return rest.is_empty().then_some(None);
    }
    if w == 0 || h == 0 || w > MAX_SIDE as u64 || h > MAX_SIDE as u64 {
        return None;
    }
    let n = (w * h) as usize;
    if rest.len() != n.div_ceil(2) {
        return None;
    }
    let pixels = rest.iter().flat_map(|b| [(b >> 4) * 17, (b & 15) * 17]);
    Some(Some(GrayImage {
        w: w as u32,
        h: h as u32,
        pixels: pixels.take(n).collect(),
    }))
}

/// Makes the covers of one book from its picture, for each box in `sizes`,
/// and writes them. `picture` None writes down that there is none. Returns
/// what was made, in the order of `sizes`. A full or read-only disk only
/// means that they are made again next time.
pub fn make(
    state: &Path,
    rel: &str,
    stamp: Stamp,
    picture: Option<&GrayImage>,
    sizes: &[(u32, u32)],
) -> Vec<Option<GrayImage>> {
    let dir = state.join("covers");
    let _ = fs::create_dir_all(&dir);
    let made: Vec<Option<GrayImage>> = sizes
        .iter()
        .map(|&(w, h)| photo::prepare(picture?, w.min(MAX_SIDE), h.min(MAX_SIDE)))
        .collect();
    let mut any = false;
    for (size, p) in sizes.iter().zip(&made) {
        if let Some(p) = p {
            any = true;
            write(&file(state, rel, *size), rel, stamp, Some(p));
        }
    }
    if !any && !sizes.is_empty() {
        write(&file(state, rel, (0, 0)), rel, stamp, None);
    }
    tidy(&dir, MAX_BYTES, MAX_FILES);
    made
}

fn write(path: &Path, rel: &str, stamp: Stamp, p: Option<&GrayImage>) {
    let mut buf = MAGIC.to_vec();
    let (w, h) = p.map_or((0, 0), |p| (p.w as u64, p.h as u64));
    for n in [stamp.len, stamp.mtime_ns, w, h, rel.len() as u64] {
        buf.extend_from_slice(&n.to_le_bytes());
    }
    buf.extend_from_slice(rel.as_bytes());
    if let Some(p) = p {
        let pair = |c: &[u8]| (c[0] & 0xf0) | (c.get(1).unwrap_or(&0) >> 4);
        buf.extend(p.pixels.chunks(2).map(pair));
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if fs::write(&tmp, &buf).is_err() || fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// Keeps the newest files within the budget. Other files than covers (also
/// those of older versions and broken-off writes) go: the folder is ours.
fn tidy(dir: &Path, max_bytes: u64, max_files: usize) {
    let Ok(list) = fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for e in list.flatten() {
        let path = e.path();
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or("");
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        if ext == "g4" {
            files.push((
                m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                m.len(),
                path,
            ));
        } else if ext == "gray" || ext.starts_with("tmp") {
            let _ = fs::remove_file(path);
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut sum = 0;
    for (i, (_, len, path)) in files.iter().enumerate() {
        sum += len;
        if i >= max_files || sum > max_bytes {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: Stamp = Stamp {
        len: 10,
        mtime_ns: 20,
    };

    fn picture() -> GrayImage {
        GrayImage {
            w: 60,
            h: 85,
            pixels: (0..60 * 85).map(|i| (i % 251) as u8).collect(),
        }
    }

    #[test]
    fn covers_come_back_as_made() {
        let d = tempfile::tempdir().unwrap();
        let sizes = [(21, 29), (40, 56)];
        let made = make(d.path(), "Hindi/a.epub", STAMP, Some(&picture()), &sizes);
        for (size, p) in sizes.iter().zip(made) {
            let p = p.unwrap();
            assert_eq!((p.w, p.h), *size);
            assert_eq!(
                read(d.path(), "Hindi/a.epub", STAMP, *size),
                Found::Picture(p)
            );
        }
        // Another size, another book, a changed book: not known.
        let other = Stamp { len: 11, ..STAMP };
        assert_eq!(
            read(d.path(), "Hindi/a.epub", STAMP, (9, 9)),
            Found::Unknown
        );
        assert_eq!(read(d.path(), "b.epub", STAMP, sizes[0]), Found::Unknown);
        assert_eq!(
            read(d.path(), "Hindi/a.epub", other, sizes[0]),
            Found::Unknown
        );
    }

    #[test]
    fn no_picture_is_remembered_until_the_book_changes() {
        let d = tempfile::tempdir().unwrap();
        make(d.path(), "a.txt", STAMP, None, &SIZES);
        assert_eq!(read(d.path(), "a.txt", STAMP, SIZES[0]), Found::NoPicture);
        let other = Stamp { len: 11, ..STAMP };
        assert_eq!(read(d.path(), "a.txt", other, SIZES[0]), Found::Unknown);
        make(d.path(), "a.txt", other, Some(&picture()), &SIZES[..1]);
        assert!(matches!(
            read(d.path(), "a.txt", other, SIZES[0]),
            Found::Picture(_)
        ));
    }

    #[test]
    fn damage_is_a_miss() {
        let d = tempfile::tempdir().unwrap();
        make(d.path(), "a.epub", STAMP, Some(&picture()), &[(20, 28)]);
        let path = file(d.path(), "a.epub", (20, 28));
        let good = fs::read(&path).unwrap();
        for n in 0..good.len() {
            fs::write(&path, &good[..n]).unwrap();
            assert_eq!(read(d.path(), "a.epub", STAMP, (20, 28)), Found::Unknown);
        }
        let mut huge = good.clone();
        huge[24..32].fill(0xff);
        fs::write(&path, &huge).unwrap();
        assert_eq!(read(d.path(), "a.epub", STAMP, (20, 28)), Found::Unknown);
    }

    #[test]
    fn the_folder_stays_small_and_loses_old_kinds_of_files() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("covers");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("0123.gray"), "old").unwrap();
        fs::write(dir.join("0123-1x1.tmp77"), "half").unwrap();
        for (i, rel) in ["a", "b", "c", "d"].iter().enumerate() {
            make(d.path(), rel, STAMP, Some(&picture()), &[(20, 28)]);
            let path = file(d.path(), rel, (20, 28));
            let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 + i as u64);
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        tidy(&dir, u64::MAX, 2);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert!(matches!(
            read(d.path(), "d", STAMP, (20, 28)),
            Found::Picture(_)
        ));
        assert_eq!(read(d.path(), "a", STAMP, (20, 28)), Found::Unknown);
        tidy(&dir, 1, 100);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }
}

//! Covers as small gray pictures, kept in the state folder, so a screen of
//! books never opens them all at once. The library fills it between
//! messages, one cover at a time.

use std::path::{Path, PathBuf};

use folio_layout::GrayImage;

/// A book's file stamp: length, mtime seconds and nanoseconds.
type Stamp = (u64, u64, u32);

fn stamp_of(path: &Path) -> Stamp {
    match std::fs::metadata(path) {
        Ok(m) => {
            let (sec, nanos) = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
            (m.len(), sec, nanos)
        }
        Err(_) => (0, 0, 0),
    }
}

/// Total budget for the cover cache directory.
const COVER_CACHE_MAX_BYTES: u64 = 24 * 1024 * 1024;
const COVER_CACHE_MAX_FILES: usize = 128;

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn cover_cache_file(state_dir: &Path, rel: &str) -> PathBuf {
    state_dir
        .join("covers")
        .join(format!("{:016x}.gray", fnv1a(rel)))
}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// Reads a cached cover. `Some(None)` means the book is known to
/// have no cover; `None` is a miss (no file, corrupt, or the book
/// changed since). Never panics on bad bytes.
fn read_cover_cache(
    state_dir: &Path,
    rel: &str,
    stamp: Stamp,
) -> Option<Option<GrayImage>> {
    let bytes = std::fs::read(cover_cache_file(state_dir, rel)).ok()?;
    let mut at = 0usize;
    let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
        let s = bytes.get(*at..*at + n)?;
        *at += n;
        Some(s)
    };
    if take(&mut at, 8)? != b"FLCOV001" {
        return None;
    }
    let u32v =
        |at: &mut usize| -> Option<u32> { Some(u32::from_le_bytes(take(at, 4)?.try_into().ok()?)) };
    let u64v =
        |at: &mut usize| -> Option<u64> { Some(u64::from_le_bytes(take(at, 8)?.try_into().ok()?)) };
    let rel_len = u32v(&mut at)? as usize;
    if take(&mut at, rel_len)? != rel.as_bytes() {
        return None;
    }
    if (u64v(&mut at)?, u64v(&mut at)?, u32v(&mut at)?) != stamp {
        return None;
    }
    let (w, h) = (u32v(&mut at)?, u32v(&mut at)?);
    if w == 0 || h == 0 {
        return (w == 0 && h == 0 && at == bytes.len()).then_some(None);
    }
    if w > 2000 || h > 2000 || (w as usize) * (h as usize) != bytes.len() - at {
        return None;
    }
    Some(Some(GrayImage {
        w,
        h,
        pixels: bytes[at..].to_vec(),
    }))
}

/// Writes a cover (or the known-no-cover marker) atomically:
/// a temp file in the same directory, then a rename. Evicts the
/// oldest cache files past the size/count budget.
fn write_cover_cache(
    state_dir: &Path,
    rel: &str,
    stamp: Stamp,
    cover: &Option<GrayImage>,
) {
    write_cover_cache_limited(
        state_dir,
        rel,
        stamp,
        cover,
        COVER_CACHE_MAX_BYTES,
        COVER_CACHE_MAX_FILES,
    );
}

fn write_cover_cache_limited(
    state_dir: &Path,
    rel: &str,
    stamp: Stamp,
    cover: &Option<GrayImage>,
    max_bytes: u64,
    max_files: usize,
) {
    let dir = state_dir.join("covers");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut buf = Vec::new();
    buf.extend_from_slice(b"FLCOV001");
    put_u32(&mut buf, rel.len() as u32);
    buf.extend_from_slice(rel.as_bytes());
    put_u64(&mut buf, stamp.0);
    put_u64(&mut buf, stamp.1);
    put_u32(&mut buf, stamp.2);
    match cover {
        Some(g) => {
            put_u32(&mut buf, g.w);
            put_u32(&mut buf, g.h);
            buf.extend_from_slice(&g.pixels);
        }
        None => {
            put_u32(&mut buf, 0);
            put_u32(&mut buf, 0);
        }
    }
    let file = cover_cache_file(state_dir, rel);
    let tmp = dir.join(format!(
        "{}.tmp{}",
        file.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    if std::fs::write(&tmp, &buf).is_err() {
        return;
    }
    if std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    evict_cover_cache(&dir, max_bytes, max_files);
}

fn evict_cover_cache(dir: &Path, max_bytes: u64, max_files: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().is_some_and(|x| x == "gray") {
            if let Ok(m) = e.metadata() {
                files.push((
                    m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                    m.len(),
                    path,
                ));
            }
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut kept_bytes: u64 = 0;
    for (i, (_, len, path)) in files.iter().enumerate() {
        kept_bytes += len;
        if i >= max_files || kept_bytes > max_bytes {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The cover when the disk has it: no book is opened. `Some(None)`: the
/// book has none.
pub fn known(root: &Path, rel: &str) -> Option<Option<GrayImage>> {
    let stamp = stamp_of(&crate::library::books_dir(root).join(rel));
    read_cover_cache(&root.join("state"), rel, stamp)
}

/// One cover, from the disk or by opening the book once. The result
/// ("no cover" too) is remembered on disk.
pub fn load_cover(root: &Path, rel: &str) -> Option<GrayImage> {
    if let Some(c) = known(root, rel) {
        return c;
    }
    let books = crate::library::books_dir(root);
    let cover = crate::book::Book::open_safe(&books, rel)
        .ok()
        .and_then(|mut b| b.cover_image())
        .map(|g| folio_layout::smooth_image(&g, 560.0, 462.0, 4.0));
    write_cover_cache(&root.join("state"), rel, stamp_of(&books.join(rel)), &cover);
    cover
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_cache_roundtrip_no_cover_corrupt_and_stale() {
        let d = tempfile::tempdir().unwrap();
        let state = d.path();
        let stamp: Stamp = (1234, 1700000000, 42);
        let img = GrayImage {
            w: 4,
            h: 3,
            pixels: (0..12).map(|i| i as u8 * 9).collect(),
        };
        write_cover_cache(state, "Hindi/story.epub", stamp, &Some(img.clone()));
        assert_eq!(
            read_cover_cache(state, "Hindi/story.epub", stamp),
            Some(Some(img))
        );
        // A known no-cover is remembered, distinctly from a miss.
        write_cover_cache(state, "plain.txt", stamp, &None);
        assert_eq!(read_cover_cache(state, "plain.txt", stamp), Some(None));
        assert_eq!(read_cover_cache(state, "missing.epub", stamp), None);
        // Stale: the book changed size/mtime since.
        assert_eq!(
            read_cover_cache(state, "Hindi/story.epub", (999, stamp.1, stamp.2)),
            None
        );
        // Corrupt: truncated and garbage files are misses, not panics.
        let f = cover_cache_file(state, "Hindi/story.epub");
        let bytes = std::fs::read(&f).unwrap();
        std::fs::write(&f, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(read_cover_cache(state, "Hindi/story.epub", stamp), None);
        std::fs::write(&f, b"garbage!!!").unwrap();
        assert_eq!(read_cover_cache(state, "Hindi/story.epub", stamp), None);
    }

    #[test]
    fn cover_cache_evicts_oldest_past_the_budget() {
        let d = tempfile::tempdir().unwrap();
        let state = d.path();
        let stamp: Stamp = (7, 1700000000, 0);
        let img = GrayImage {
            w: 30,
            h: 30,
            pixels: vec![120; 900],
        };
        for rel in ["a.epub", "b.epub", "c.epub", "d.epub"] {
            write_cover_cache_limited(state, rel, stamp, &Some(img.clone()), 2000, 2);
        }
        let kept: Vec<String> = std::fs::read_dir(state.join("covers"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".gray"))
            .collect();
        assert_eq!(kept.len(), 2, "at most 2 files kept: {kept:?}");
        assert!(read_cover_cache(state, "d.epub", stamp).is_some());
        assert!(read_cover_cache(state, "a.epub", stamp).is_none());
    }
}

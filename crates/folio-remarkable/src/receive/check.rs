//! Is a finished upload really the book its name says? Every check reads
//! from the file in small pieces and stops at fixed limits.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use super::names::Kind;

/// Most files inside an EPUB, and most bytes of its list of files. The
/// list is read into memory, so it is checked before any zip code runs.
const MAX_ENTRIES: u64 = 10_000;
const MAX_LIST_BYTES: u64 = 4 << 20;
/// Most bytes an EPUB may unpack to, whole and for one file.
const MAX_UNPACKED: u64 = 1 << 30;
const MAX_ENTRY: u64 = 256 << 20;
/// Text packs about 5 to 1. A file far past this is a zip bomb.
const MAX_RATIO: u64 = 200;
const RATIO_FROM: u64 = 16 << 20;

#[derive(Debug, PartialEq, Eq)]
pub enum Bad {
    /// Not the kind of file its name says.
    Kind,
    Damaged,
    TooBig,
    Stopped,
}

impl From<io::Error> for Bad {
    fn from(_: io::Error) -> Bad {
        Bad::Damaged
    }
}

pub fn check(path: &Path, kind: Kind, stop: &dyn Fn() -> bool) -> Result<(), Bad> {
    let mut f = File::open(path)?;
    match kind {
        Kind::Pdf => pdf(&mut f),
        Kind::Text => text(&mut f, stop),
        Kind::Epub => epub(f),
    }
}

/// PDF readers accept a little junk before the header, within 1 KB.
fn pdf(f: &mut File) -> Result<(), Bad> {
    let mut head = Vec::with_capacity(1024);
    f.take(1024).read_to_end(&mut head)?;
    if head.windows(5).any(|w| w == b"%PDF-") {
        Ok(())
    } else {
        Err(Bad::Damaged)
    }
}

/// UTF-8 or Latin-1. Every byte is a Latin-1 character, so what tells text
/// from other files is the lack of control characters.
fn text(f: &mut File, stop: &dyn Fn() -> bool) -> Result<(), Bad> {
    let mut buf = [0u8; 16 * 1024];
    loop {
        if stop() {
            return Err(Bad::Stopped);
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        let odd = |b: &u8| *b == 0x7f || (*b < 0x20 && !matches!(b, 0x09..=0x0d | 0x1a | 0x1b));
        if buf[..n].iter().any(odd) {
            return Err(Bad::Kind);
        }
    }
}

fn epub(mut f: File) -> Result<(), Bad> {
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)?;
    if &magic != b"PK\x03\x04" {
        return Err(Bad::Damaged);
    }
    file_list(&mut f)?;
    f.seek(SeekFrom::Start(0))?;
    let f = BufReader::new(f);
    catch_unwind(AssertUnwindSafe(|| -> Result<(), Bad> {
        let mut zip = zip::ZipArchive::new(f).map_err(|_| Bad::Damaged)?;
        let mut total = 0u64;
        for i in 0..zip.len() {
            let e = zip.by_index_raw(i).map_err(|_| Bad::Damaged)?;
            let (big, small) = (e.size(), e.compressed_size());
            total = total.saturating_add(big);
            let bomb = big > RATIO_FROM && big / small.max(1) > MAX_RATIO;
            if bomb || big > MAX_ENTRY || total > MAX_UNPACKED {
                return Err(Bad::TooBig);
            }
        }
        // The reader's own opener: container, package file, copy
        // protection. Each of its reads has a limit, whatever sizes the
        // zip claims.
        match folio_parse::Epub::open(zip.into_inner()) {
            Ok(_) => Ok(()),
            Err(folio_parse::Error::TooLarge) => Err(Bad::TooBig),
            Err(_) => Err(Bad::Damaged),
        }
    }))
    .unwrap_or(Err(Bad::Damaged))
}

/// Checks the record at the end of a zip that says how long its list of
/// files is. Books never need the zip64 form.
fn file_list(f: &mut File) -> Result<(), Bad> {
    let len = f.seek(SeekFrom::End(0))?;
    let from = len.saturating_sub(65_557);
    f.seek(SeekFrom::Start(from))?;
    let mut tail = Vec::new();
    f.take(65_557).read_to_end(&mut tail)?;
    if tail.windows(4).any(|w| w == b"PK\x06\x07") {
        return Err(Bad::TooBig);
    }
    let at = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .ok_or(Bad::Damaged)?;
    let end = tail.get(at..at + 22).ok_or(Bad::Damaged)?;
    let n = |i: usize, len: usize| {
        end[i..i + len]
            .iter()
            .rev()
            .fold(0u64, |v, b| v << 8 | u64::from(*b))
    };
    let (count, size, offset) = (n(10, 2), n(12, 4), n(16, 4));
    if count > MAX_ENTRIES || size > MAX_LIST_BYTES {
        return Err(Bad::TooBig);
    }
    if count == 0 || offset + size > from + at as u64 {
        return Err(Bad::Damaged);
    }
    let mut sig = [0u8; 4];
    f.seek(SeekFrom::Start(offset))?;
    f.read_exact(&mut sig)?;
    if &sig != b"PK\x01\x02" {
        return Err(Bad::Damaged);
    }
    Ok(())
}

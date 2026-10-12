//! Shared size limits for files Folio opens and accepts (DESIGN §7.9).
//! Keeping the caps in one place keeps the upload filter and the book
//! opener from disagreeing about what is too large.

use crate::naming::Kind;

/// Largest upload request body Folio accepts.
pub const MAX_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;

/// Largest text file we read whole (DESIGN §7.9).
pub const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;

/// Largest encoded image we read from a Markdown folder.
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Largest PDF file we open whole (DESIGN §7.9). The bytes stay in memory
/// while the book is open, so this caps RAM as well as parse time.
pub const MAX_PDF_BYTES: u64 = 32 * 1024 * 1024;

/// Largest file Folio will store for a given upload kind.
pub const fn max_bytes_for(kind: Kind) -> u64 {
    match kind {
        Kind::Md | Kind::Txt => MAX_TEXT_BYTES,
        Kind::Pdf => MAX_PDF_BYTES,
        Kind::Epub | Kind::Zip => MAX_UPLOAD_BYTES,
    }
}

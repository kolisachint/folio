//! Markdown and EPUB parsers (DESIGN §7.2). Both produce `folio-doc` values.

pub mod epub;
pub mod markdown;

pub use epub::{Epub, Error};

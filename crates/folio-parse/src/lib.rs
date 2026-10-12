//! Markdown, EPUB and PDF parsers (DESIGN §7.2).

pub mod epub;
pub mod markdown;
pub mod pdf;

pub use epub::{Epub, Error};

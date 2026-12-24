//! What stands on a PDF page while reading it: the ribbon and the handle.
//! The page itself and the page map are drawn by `pdf_reader`.

use folio_layout::Canvas;

use crate::kit::shapes;
use crate::state::Margin;

/// What only this area does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Opens a page, from Pages or a bookmark.
    Page(usize),
}

/// Drawn over the page image. A picture book has neither.
pub fn around(c: &mut Canvas, margin: Margin, kept: bool) {
    shapes::handle(c);
    shapes::page_ribbon(c, margin == Margin::Thin, kept);
}

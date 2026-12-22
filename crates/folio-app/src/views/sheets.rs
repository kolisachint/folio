//! Sheets over the library and the reader (`vSheet`, `listSheet` and `board`).

use folio_layout::{Canvas, Fonts};

use crate::scene::{Scene, SheetView};

/// Draw a sheet over what is on the canvas. A touch outside it closes it.
pub fn draw(_fonts: &mut Fonts, _c: &mut Canvas, _s: &mut Scene, _v: &SheetView) {}

/// How many rows a paged list sheet shows on this screen.
pub fn rows_per_page(landscape: bool) -> usize {
    if landscape {
        7
    } else {
        8
    }
}

/// Number of pages for a list of `n` rows.
pub fn list_pages(n: usize, landscape: bool) -> usize {
    n.div_ceil(rows_per_page(landscape)).max(1)
}

/// Where a portrait sheet starts, so the app can keep whole lines of text above it.
pub fn top(_fonts: &mut Fonts, _w: u32, h: u32, _v: &SheetView) -> i32 {
    h as i32
}

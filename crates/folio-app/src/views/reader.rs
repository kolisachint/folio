//! What lies over a page: footer, reading menu, page map, first-time tip and
//! name bubble (`vRead` in the prototype).

use folio_layout::{Canvas, Fonts};

use crate::scene::{FooterView, MapView, ReadMenuView, Scene};

/// Time left and place, under a page of text.
pub fn draw_footer(_fonts: &mut Fonts, _c: &mut Canvas, _v: &FooterView) {}

/// The reading menu: bars above and below the page, or a panel at the right in landscape.
pub fn draw_menu(_fonts: &mut Fonts, _c: &mut Canvas, _s: &mut Scene, _v: &ReadMenuView) {}

/// Top edge of the lower panel of the portrait menu.
pub fn panel_top(h: u32) -> i32 {
    h as i32 - 158
}

/// The map in the corner of a zoomed page with the menu hidden. Small at rest, `big` while in use.
pub fn draw_corner_map(_c: &mut Canvas, _s: &mut Scene, _v: &MapView, _big: bool) {}

/// First-time help over the first page: where to touch.
pub fn draw_tip(_fonts: &mut Fonts, _c: &mut Canvas, _s: &mut Scene) {}

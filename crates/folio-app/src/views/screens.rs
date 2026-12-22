//! Whole-screen messages: get books, the end of a book, sleep and the rest
//! (`vWifi`, `vEnd`, `vSleep` and `.msg` in the prototype).

use folio_layout::{Canvas, Fonts};

use crate::scene::{Scene, Status, WifiView};

/// "Get books": Wi-Fi upload.
pub fn draw_wifi(_fonts: &mut Fonts, _c: &mut Canvas, _s: &mut Scene, _st: &Status, _v: &WifiView) {
}

/// "The End" after the last page.
pub fn draw_end(_fonts: &mut Fonts, _c: &mut Canvas, _s: &mut Scene, _st: &Status, _title: &str) {}

/// The soft-sleep picture. A touch anywhere wakes.
pub fn draw_sleep(_fonts: &mut Fonts, _c: &mut Canvas, _s: &mut Scene) {}

/// A plain message in the middle of the screen: "Opening…", USB drive mode, leaving for the Kindle.
pub fn draw_message(_fonts: &mut Fonts, _c: &mut Canvas, _heading: &str, _body: &str) {}

//! Rest and "Folio is closed": still pictures without buttons.

use folio_layout::{Canvas, Face, Fonts};

use super::covers::BookFace;
use crate::art::{rest_scene, ArtBook};
use crate::kit::path::{stroke, At, Path, Stroke};
use crate::kit::text::{self, text, text_centre};
use crate::kit::{self, INK};

/// Under the table on the Rest screen, which a tap leaves.
pub const TAP: &str = "Resting. Tap to go on reading.";
/// While the tablet is suspended, where a tap does nothing.
pub const POWER: &str = "Resting. Press the power button to go on.";

/// The table at night: the books, the open one on top, and the cat.
pub fn rest(f: &mut Fonts, books: &[BookFace], s: &str) -> Canvas {
    let mut c = kit::page();
    let l: Vec<ArtBook> = books.iter().map(BookFace::art).collect();
    rest_scene(&mut c, f, &l);
    text_centre(f, &mut c, Face::Sans, 32.0, 702.0, 34.0, 46.0, s, INK);
    c
}

pub fn closed(f: &mut Fonts) -> Canvas {
    let mut c = kit::page();
    let d = "M4 20h16M6 20v-3h13v-4H5V9h14V5H7v4";
    let p = Path::parse(d, At::new(7.5, 162.0, 560.0));
    stroke(&mut c, &p, Stroke::round(12.0), INK);
    let (x, y) = (162.0, 780.0);
    text(
        f,
        &mut c,
        Face::SerifBold,
        78.0,
        x,
        y,
        96.0,
        "Folio is closed",
        INK,
    );
    let s = "Your place, bookmarks and writing are saved. On the tablet, reMarkable’s own screen is here now. Hold five fingers on the glass to open Folio again.";
    text::block(
        f,
        &mut c,
        Face::Serif,
        38.0,
        x,
        y + 120.0,
        58.0,
        1080.0,
        6,
        s,
        INK,
    );
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_have_ink_and_rest_works_without_books() {
        let mut f = Fonts::new();
        let b = BookFace {
            title: "Emma".into(),
            ..Default::default()
        };
        for c in [
            rest(&mut f, &[], TAP),
            rest(&mut f, &[b], POWER),
            closed(&mut f),
        ] {
            assert!(c.pixels.contains(&0));
        }
    }
}

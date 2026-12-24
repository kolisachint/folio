//! Rest and "Folio is closed": still pictures without buttons.

use folio_layout::{Canvas, Face, Fonts};

use super::covers::{cat, pile, sky, spine, BookFace, Tod};
use crate::kit::path::{stroke, At, Path, Stroke};
use crate::kit::text::{self, text, text_centre};
use crate::kit::{self, block, Rect, H, INK, W};

/// The table at night: the books, the open one on top, and the cat.
pub fn rest(f: &mut Fonts, books: &[(BookFace, f32)]) -> Canvas {
    let mut c = kit::page();
    let base = H - 60;
    let l: Vec<(&str, f32)> = books.iter().map(|(b, t)| (b.title.as_str(), *t)).collect();
    let places = pile(&l, base, 620.0);
    let top = places.first().map_or(base, |r| r.y);
    sky(&mut c, 702, top - 460, 546, Tod::Night);
    for ((b, _), r) in books.iter().zip(&places) {
        spine(f, &mut c, *r, b, "");
    }
    cat(&mut c, Rect::new(440, top - 430, 524, 436));
    block(&mut c, Rect::new(0, base, W, 60), INK);
    // Behind the words nothing is drawn: the disc ends below them.
    block(&mut c, Rect::new(0, 0, W, 90), kit::PAPER);
    let s = "Resting. Tap to go on reading.";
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
        for c in [rest(&mut f, &[]), rest(&mut f, &[(b, 2.0)]), closed(&mut f)] {
            assert!(c.pixels.iter().any(|&p| p == 0));
        }
    }
}

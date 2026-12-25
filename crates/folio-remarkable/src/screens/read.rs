//! What lies over a page of a book (`book_page` draws the page itself):
//! Undo, the first-book page, and the small page that follows a finger on
//! the scrub line or the page edge.

use folio_layout::{Canvas, Face, Fonts};

use super::{Act as All, Hits, Rect};
use crate::kit::shapes::{self, bubble, outline};
use crate::kit::text::{measure, one, text, text_mid, text_right};
use crate::kit::{self, block, icon, Button, Icon, INK, PAPER, W};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Undo,
    /// "Start reading" on the first-book page.
    TipDone,
    /// "Writing tools" beside Undo in a PDF.
    Write,
}

/// Undo at the bottom right, after a stroke. In a PDF "Writing tools" too.
pub fn undo(f: &mut Fonts, c: &mut Canvas, pdf: bool, hits: &mut Hits) {
    let mut right = W - 44;
    let y = kit::H - 44 - 104;
    if pdf {
        let b = Button::new("Writing tools").icon(Icon::Pen).main();
        let r = b.draw_right(f, c, right, y);
        hits.add(r, All::Read(Act::Write));
        right = r.x - 20;
    }
    let r = Button::new("Undo")
        .icon(Icon::Undo)
        .draw_right(f, c, right, y);
    hits.add(r, All::Read(Act::Undo));
}

/// A dashed frame inside `r`. Every side begins and ends with a dash.
fn dashes(c: &mut Canvas, r: Rect) {
    const T: i32 = 6;
    let mut side = |x: i32, y: i32, len: i32, down: bool| {
        let n = (len + T) / (3 * T);
        for i in 0..n {
            let at = i * (len - 2 * T) / (n - 1).max(1);
            block(
                c,
                match down {
                    true => Rect::new(x, y + at, T, 2 * T),
                    false => Rect::new(x + at, y, 2 * T, T),
                },
                INK,
            );
        }
    };
    side(r.x, r.y, r.w, false);
    side(r.x, r.bottom() - T, r.w, false);
    side(r.x, r.y, r.h, true);
    side(r.right() - T, r.y, r.h, true);
}

/// The page shown once, over the first book: where to tap.
pub fn tip(f: &mut Fonts) -> (Canvas, Hits) {
    let mut c = kit::page();
    let mut hits = Hits::new();
    let zone = |f: &mut Fonts, c: &mut Canvas, r: Rect, s: &str| {
        dashes(c, r);
        let (x, y) = r.centre();
        let w = measure(f, Face::SerifBold, 42.0, s);
        text_mid(
            f,
            c,
            Face::SerifBold,
            42.0,
            x as f32 - w / 2.0,
            y as f32,
            s,
            INK,
        );
    };
    zone(
        f,
        &mut c,
        Rect::new(104, 60, 900, 150),
        "Tap here for tools",
    );
    zone(f, &mut c, Rect::new(1044, 60, 300, 350), "");
    shapes::ribbon(&mut c, 1171.0, 60.0, 46.0, 86.0, true);
    let s = "Tap the ribbon to keep this page";
    for (i, l) in kit::text::lines(f, Face::SerifBold, 36.0, s, 280.0, 4)
        .iter()
        .enumerate()
    {
        let y = 180.0 + i as f32 * 50.0;
        kit::text::text_centre(f, &mut c, Face::SerifBold, 36.0, 1194.0, y, 50.0, l, INK);
    }
    zone(f, &mut c, Rect::new(104, 250, 370, 1030), "Back");
    zone(f, &mut c, Rect::new(506, 450, 838, 830), "Next page");
    icon(&mut c, Icon::Highlight, 104.0, 1340.0, 120.0, INK);
    let w = text(
        f,
        &mut c,
        Face::SerifBold,
        38.0,
        264.0,
        1342.0,
        58.0,
        "With the pen:",
        INK,
    );
    let s = " draw over words to highlight them.";
    text(
        f,
        &mut c,
        Face::Serif,
        38.0,
        264.0 + w,
        1342.0,
        58.0,
        s,
        INK,
    );
    let s = "Your bookmarks and highlights are in the tools.";
    text(f, &mut c, Face::Serif, 38.0, 264.0, 1400.0, 58.0, s, INK);
    let b = Button::new("Start reading").main();
    let x = 702 - b.width(f) / 2;
    hits.add(b.draw(f, &mut c, x, 1638), All::Read(Act::TipDone));
    (c, hits)
}

/// Scale of the page in [`preview`].
const SMALL: f32 = 0.44;

/// The place [`preview`] covers: so it can be taken away again with
/// exactly the rectangle it was drawn in.
pub fn preview_rect() -> Rect {
    let (w, h) = ((W as f32 * SMALL) as i32, (kit::H as f32 * SMALL) as i32);
    Rect::new((W - w) / 2 - 30, 120, w + 60, h + 170)
}

/// The small page under a finger on the scrub line. `page` is a whole
/// page. Returns the place it covers.
pub fn preview(f: &mut Fonts, c: &mut Canvas, page: &Canvas, title: &str, number: &str) -> Rect {
    let (w, h) = ((W as f32 * SMALL) as i32, (kit::H as f32 * SMALL) as i32);
    let r = preview_rect();
    block(c, r, PAPER);
    outline(c, r, 7, INK);
    let right = r.right() as f32 - 37.0;
    text_right(
        f,
        c,
        Face::SansBold,
        66.0,
        right,
        r.y as f32 + 21.0,
        90.0,
        number,
        INK,
    );
    let room = r.w as f32 - 104.0 - measure(f, Face::SansBold, 66.0, number);
    let x = r.x as f32 + 37.0;
    one(
        f,
        c,
        Face::Sans,
        31.0,
        x,
        r.y as f32 + 21.0,
        90.0,
        room,
        title,
        INK,
    );
    let at = Rect::new(r.x + 30, r.y + 119, w, h);
    outline(c, at.grow(4), 4, INK);
    shrink(c, at, page);
    r
}

/// Draws `from` into `at`, each pixel the mean of those it stands for.
pub fn shrink(c: &mut Canvas, at: Rect, from: &Canvas) {
    let (fw, fh) = (from.width as usize, from.height as usize);
    let span = |i: usize, n: usize, all: usize| {
        let a = i * all / n;
        (a, ((i + 1) * all / n).clamp(a + 1, all))
    };
    let (w, h) = (at.w.max(1) as usize, at.h.max(1) as usize);
    for y in 0..h {
        let (y0, y1) = span(y, h, fh);
        for x in 0..w {
            let (x0, x1) = span(x, w, fw);
            let mut sum = 0u32;
            for row in y0..y1 {
                let line = &from.pixels[row * fw + x0..row * fw + x1];
                sum += line.iter().map(|&p| u32::from(p)).sum::<u32>();
            }
            let v = sum / ((y1 - y0) * (x1 - x0)) as u32;
            let (px, py) = (at.x + x as i32, at.y + y as i32);
            if px >= 0 && py >= 0 && px < c.width as i32 && py < c.height as i32 {
                c.pixels[py as usize * c.width as usize + px as usize] = v as u8;
            }
        }
    }
}

/// A message near the top for a moment.
pub fn message(f: &mut Fonts, c: &mut Canvas, s: &str) -> Rect {
    bubble(f, c, s)
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    #[test]
    fn overlays_have_their_buttons() {
        let mut f = Fonts::new();
        let (_, hits) = tip(&mut f);
        assert_hits(&hits);
        assert!(hits.of(&All::Read(Act::TipDone)).is_some());
        for pdf in [false, true] {
            let mut hits = Hits::new();
            undo(&mut f, &mut kit::page(), pdf, &mut hits);
            assert_hits(&hits);
            assert_eq!(hits.0.len(), 1 + usize::from(pdf));
        }
    }

    #[test]
    fn a_small_page_keeps_its_gray() {
        let mut from = kit::page();
        block(&mut from, Rect::new(0, 0, W, kit::H / 2), 0);
        let mut c = kit::page();
        let at = Rect::new(100, 100, 140, 187);
        shrink(&mut c, at, &from);
        let p = |x: usize, y: usize| c.pixels[y * W as usize + x];
        assert_eq!((p(170, 120), p(170, 270), p(99, 120)), (0, 255, 255));
        preview(&mut Fonts::new(), &mut c, &from, "ईदगाह", "41");
    }
}

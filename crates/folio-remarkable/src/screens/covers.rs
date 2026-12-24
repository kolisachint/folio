//! CALL SITE for the art: covers, spines, the sky and the cat.
//!
//! These are plain stand-ins with the final signatures. The drawings of
//! the prototype belong in `src/art/`; put them behind these functions and
//! no screen has to change.

use folio_layout::{Canvas, Face, Fonts, GrayImage};

use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::{outline, rule};
use crate::kit::text::{cut, text, text_mid, text_right, title_lines};
use crate::kit::{block, Rect, INK, MARK, PAPER, SECOND};

/// What a cover or a spine shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookFace {
    pub rel: String,
    pub title: String,
    pub author: String,
    /// The book's own cover, if it has one.
    pub image: Option<GrayImage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tod {
    #[default]
    Morning,
    Evening,
    Night,
}

/// The part of the day for an hour of the local clock.
pub fn tod(hour: u32) -> Tod {
    match hour {
        6..=16 => Tod::Morning,
        17..=19 => Tod::Evening,
        _ => Tod::Night,
    }
}

/// A number from a title that never changes: its place on the pile.
pub fn seed(title: &str) -> u32 {
    title
        .chars()
        .fold(7u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32))
}

/// A cover in `r`.
pub fn cover(f: &mut Fonts, c: &mut Canvas, r: Rect, b: &BookFace) {
    block(c, r, PAPER);
    if let Some(img) = &b.image {
        image(c, r, img);
    } else {
        let k = r.w as f32 / 507.0;
        block(c, Rect::new(r.x, r.y, r.w, r.h * 2 / 5), MARK);
        let (px, lh) = ((62.0 * k).max(24.0), (74.0 * k).max(30.0));
        let (x, w) = (r.x as f32 + 28.0 * k + 6.0, r.w as f32 - 56.0 * k - 12.0);
        let ls = title_lines(f, Face::SerifBold, px, &b.title, w, 3);
        for (i, l) in ls.iter().enumerate() {
            let top = r.y as f32 + r.h as f32 * 0.44 + i as f32 * lh;
            text(f, c, Face::SerifBold, px, x, top, lh, l, INK);
        }
        let px = (34.0 * k).max(18.0);
        let a = cut(f, Face::Serif, px, &b.author, w);
        let top = r.bottom() as f32 - 2.4 * px;
        text(f, c, Face::Serif, px, x, top, px * 1.5, &a, INK);
    }
    outline(c, r, if r.w > 250 { 6 } else { 4 }, INK);
}

/// A book lying down. `right` stands at its far end ("New").
pub fn spine(f: &mut Fonts, c: &mut Canvas, r: Rect, b: &BookFace, right: &str) {
    fill(
        c,
        &Path::rounded(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 8.0),
        PAPER,
    );
    let edge = Path::rounded(
        r.x as f32 + 2.5,
        r.y as f32 + 2.5,
        r.w as f32 - 5.0,
        r.h as f32 - 5.0,
        6.0,
    );
    stroke(c, &edge, Stroke::round(5.0), INK);
    for x in [26, 40] {
        block(c, Rect::new(r.x + x, r.y + 5, 4, r.h - 10), INK);
    }
    let cy = r.y as f32 + r.h as f32 / 2.0;
    let end = if right.is_empty() { &b.author } else { right };
    let end = cut(f, Face::Sans, 28.0, end, 330.0);
    let top = cy - 25.0;
    let edge = r.right() as f32 - 40.0;
    text_right(f, c, Face::Sans, 28.0, edge, top, 50.0, &end, SECOND);
    let w = r.w as f32 - 74.0 - 60.0 - crate::kit::text::measure(f, Face::Sans, 28.0, &end);
    let t = cut(f, Face::SerifBold, 38.0, &b.title, w);
    text_mid(f, c, Face::SerifBold, 38.0, r.x as f32 + 74.0, cy, &t, INK);
}

/// The sky of the hour as a disc.
pub fn sky(c: &mut Canvas, cx: i32, cy: i32, r: i32, tod: Tod) {
    let (x, y, r) = (cx as f32, cy as f32, r as f32);
    fill(c, &Path::circle(x, y, r), INK);
    let inside = if tod == Tod::Night { INK } else { PAPER };
    fill(c, &Path::circle(x, y, r - 5.0), inside);
    if tod == Tod::Evening {
        rule(c, cx - r as i32 + 40, cy, 2 * r as i32 - 80, 5, INK);
    }
}

/// The cat asleep; `r` is 524 x 436 on the Rest screen.
pub fn cat(c: &mut Canvas, r: Rect) {
    let x = r.x as f32 + r.w as f32 / 2.0;
    let y = r.bottom() as f32 - 6.0;
    let k = r.w as f32 / 524.0;
    let d = format!(
        "M{} {y}C{} {} {} {} {} {y}Z",
        x - 210.0 * k,
        x - 210.0 * k,
        y - 260.0 * k,
        x + 210.0 * k,
        y - 260.0 * k,
        x + 210.0 * k
    );
    let p = Path::parse(&d, crate::kit::path::At::ONE);
    fill(c, &p, PAPER);
    stroke(c, &p, Stroke::round(6.0), INK);
}

/// A gray picture filling `r`, cut at the sides or at the bottom.
fn image(c: &mut Canvas, r: Rect, img: &GrayImage) {
    if img.w == 0 || img.h == 0 {
        return;
    }
    let k = (r.w as f32 / img.w as f32).max(r.h as f32 / img.h as f32);
    let (w, h) = (r.w as f32 / k, r.h as f32 / k);
    let x0 = (img.w as f32 - w) / 2.0;
    let box_ = |v: f32, n: u32| (v as u32).min(n - 1) as usize;
    for y in r.y.max(0)..r.bottom().min(c.height as i32) {
        let sy = box_((y - r.y) as f32 * h / r.h as f32, img.h);
        for x in r.x.max(0)..r.right().min(c.width as i32) {
            let sx = box_(x0 + (x - r.x) as f32 * w / r.w as f32, img.w);
            c.pixels[y as usize * c.width as usize + x as usize] =
                img.pixels[sy * img.w as usize + sx];
        }
    }
}

/// Places of books lying on a pile: `(title, thickness 0 to 4)`, the first
/// on top, the last on `base`. At most `max` px high in all.
pub fn pile(books: &[(&str, f32)], base: i32, max: f32) -> Vec<Rect> {
    let mut hs: Vec<f32> = books
        .iter()
        .map(|b| 94.0 + (b.1 * 8.0).clamp(0.0, 34.0))
        .collect();
    let sum: f32 = hs.iter().sum();
    if sum > max {
        for h in &mut hs {
            *h = (*h * max / sum).max(97.0);
        }
    }
    let mut y = base;
    let mut out: Vec<Rect> = books
        .iter()
        .zip(&hs)
        .rev()
        .map(|((title, _), h)| {
            let k = seed(title);
            let w = 930 + (k % 6) as i32 * 52;
            let shift = ((k >> 6) % 7) as i32 - 3;
            let h = h.round() as i32;
            y -= h;
            Rect::new(702 - w / 2 + shift * 14, y, w, h)
        })
        .collect();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pile_stands_on_its_base_and_stays_on_the_page() {
        let l: Vec<(&str, f32)> = [
            "Maths Worksheet 4",
            "ईदगाह",
            "The Time Machine",
            "मनू बाबा",
            "Emma",
        ]
        .iter()
        .map(|t| (*t, 9.0))
        .collect();
        let p = pile(&l, 1736, 540.0);
        assert_eq!(p[4].bottom(), 1736);
        for w in p.windows(2) {
            assert_eq!(w[0].bottom(), w[1].y);
        }
        assert!(p.iter().all(|r| r.x >= 0 && r.right() <= 1404 && r.h >= 80));
        assert!(1736 - p[0].y <= 545);
        assert_eq!(tod(6), Tod::Morning);
        assert_eq!(tod(17), Tod::Evening);
        assert_eq!((tod(20), tod(5)), (Tod::Night, Tod::Night));
    }
}

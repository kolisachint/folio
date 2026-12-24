//! Rules, dashed boxes, the leaves that show progress, the scrub line,
//! the ribbon, the page edge and the message bubble.

use folio_layout::{Canvas, Face, Fonts};

use super::path::{fill, stroke, At, Path, Stroke};
use super::text::{measure, text_centre};
use super::{block, Rect, H, INK, PAPER, RULE, W};

/// A level line.
pub fn rule(c: &mut Canvas, x: i32, y: i32, w: i32, thick: i32, ink: u8) {
    block(c, Rect::new(x, y, w, thick), ink);
}

/// An outline `t` px thick inside `r`.
pub fn outline(c: &mut Canvas, r: Rect, t: i32, ink: u8) {
    block(c, Rect::new(r.x, r.y, r.w, t), ink);
    block(c, Rect::new(r.x, r.bottom() - t, r.w, t), ink);
    block(c, Rect::new(r.x, r.y, t, r.h), ink);
    block(c, Rect::new(r.right() - t, r.y, t, r.h), ink);
}

/// A dashed outline `t` px thick inside `r` ("Your first book goes here").
pub fn dashed(c: &mut Canvas, r: Rect, t: f32, on: f32, off: f32, ink: u8) {
    let i = t / 2.0;
    let p = Path::rounded(
        r.x as f32 + i,
        r.y as f32 + i,
        r.w as f32 - t,
        r.h as f32 - t,
        0.0,
    );
    stroke(c, &p, Stroke::dashed(t, on, off), ink);
}

/// Progress as the leaves of a book, one every 10 px: tall and black when
/// read. 46 px high.
pub fn leaves(c: &mut Canvas, x: i32, y: i32, w: i32, share: f32) {
    let n = w / 10;
    for i in 0..n {
        if (i as f32) < share * n as f32 {
            block(c, Rect::new(x + i * 10, y, 6, 46), INK);
        } else {
            block(c, Rect::new(x + i * 10, y + 19, 3, 27), RULE);
        }
    }
}

/// The leaves of one chapter: one every 9 px, at most 70, `read` of
/// `pages` read. 18 px high.
pub fn chapter_leaves(c: &mut Canvas, x: i32, y: i32, pages: usize, read: usize) {
    let k = (70.0 / pages.max(1) as f32).min(1.0);
    let n = ((pages as f32 * k).round() as i32).max(1);
    let r = (read as f32 * k).round() as i32;
    for i in 0..n {
        if i < r {
            block(c, Rect::new(x + i * 9, y, 6, 18), INK);
        } else {
            block(c, Rect::new(x + i * 9, y + 8, 3, 10), RULE);
        }
    }
}

/// The line to drag through a book.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scrub {
    /// Place of the knob, 0 to 1.
    pub at: f32,
    /// Chapter starts (none when there are too many) or pages.
    pub ticks: Vec<f32>,
    /// Ticks of pages are taller than those of chapters.
    pub pages: bool,
    pub bookmarks: Vec<f32>,
    /// Where "Back to page" goes.
    pub back: Option<f32>,
}

/// Left end and length of the scrub line on the page.
pub const SCRUB_X: i32 = 120;
pub const SCRUB_W: i32 = W - 240;

/// The share of the book under a finger at `x`.
pub fn scrub_share(x: i32) -> f32 {
    ((x - SCRUB_X) as f32 / SCRUB_W as f32).clamp(0.0, 1.0)
}

/// Draws the scrub line in the 128 px from `y`. Returns its touch area.
pub fn scrub(c: &mut Canvas, y: i32, d: &Scrub) -> Rect {
    let (x0, w) = (SCRUB_X as f32, SCRUB_W as f32);
    let line = y + 12 + 56;
    let cy = line as f32;
    let at = d.at.clamp(0.0, 1.0) * w;
    rule(c, SCRUB_X, line - 2, SCRUB_W, 4, RULE);
    rule(c, SCRUB_X, line - 7, at.round() as i32, 14, INK);
    let (t, b) = if d.pages { (22, 22) } else { (18, 18) };
    for k in &d.ticks {
        let x = (x0 + k * w - 1.5).round() as i32;
        block(c, Rect::new(x, line - t, 3, t + b), INK);
    }
    for k in &d.bookmarks {
        let at = At::new(1.0, x0 + k * w - 11.0, (y + 12 - 4) as f32);
        fill(c, &Path::parse("M0 0h22v30l-11 -9 -11 9z", at), INK);
    }
    if let Some(k) = d.back {
        ring(c, x0 + k * w, cy, 15.0, 5.0);
    }
    fill(c, &Path::circle(x0 + at, cy, 31.0), INK);
    fill(c, &Path::circle(x0 + at, cy, 11.0), PAPER);
    Rect::new(0, y, W, 128)
}

/// A white disc with a black outline centred on radius `r`.
pub fn ring(c: &mut Canvas, x: f32, y: f32, r: f32, t: f32) {
    fill(c, &Path::circle(x, y, r + t / 2.0), INK);
    fill(c, &Path::circle(x, y, r - t / 2.0), PAPER);
}

/// A bookmark ribbon hanging from `y`, `w` by `h`: black when the page is
/// kept, else an empty outline.
pub fn ribbon(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, kept: bool) {
    let d = format!(
        "M2 -4V{}L{} {} {} {}V-4Z",
        h - 3.0,
        w / 2.0,
        h - w * 0.36,
        w - 2.0,
        h - 3.0
    );
    // The part above `y` is not shown.
    let from = (y.max(0.0) as usize) * c.width as usize;
    let above = c.pixels[..from.min(c.pixels.len())].to_vec();
    let p = Path::parse(&d, At::new(1.0, x, y));
    fill(c, &p, if kept { INK } else { PAPER });
    let ink = if kept { INK } else { 0x66 };
    stroke(c, &p, Stroke::round(4.0), ink);
    c.pixels[..above.len()].copy_from_slice(&above);
}

/// The ribbon of a reading page: 46 px wide, 84 px from the right edge
/// (52 with thin margins).
pub fn page_ribbon(c: &mut Canvas, thin: bool, kept: bool) {
    let x = W - 46 - if thin { 52 } else { 84 };
    let h = if kept { 86.0 } else { 58.0 };
    ribbon(c, x as f32, 0.0, 46.0, h, kept);
}

/// The short bar at the bottom of a reading page: tap here for tools.
pub fn handle(c: &mut Canvas) {
    fill(c, &Path::rounded(627.0, 1843.0, 150.0, 18.0, 9.0), PAPER);
    fill(c, &Path::rounded(632.0, 1848.0, 140.0, 8.0, 4.0), INK);
}

/// Height on the page of a share of the book, at the right edge.
pub fn edge_y(share: f32) -> f32 {
    190.0 + share * (H - 260) as f32
}

/// The share of the book for a finger at `y` on the right edge.
pub fn edge_share(y: i32) -> f32 {
    ((y - 190) as f32 / (H - 260) as f32).clamp(0.0, 1.0)
}

/// The edge of the page block: leaves left at the right, leaves read at
/// the left, bookmarks as tabs, and the place in the book.
pub fn page_edge(c: &mut Canvas, share: f32, bookmarks: &[f32], thin: bool) {
    let f = share.clamp(0.0, 1.0);
    let n = if thin { 3.0 } else { 11.0 };
    let r = ((1.0 - f) * n).round() as i32 + i32::from(f < 1.0);
    let l = (f * n).round() as i32 + i32::from(f > 0.0);
    let n = n as i32;
    let mut leaf = |x: i32, i: i32| block(c, Rect::new(x - 1, i * 3, 2, H - i * 6), 0x55);
    for i in 0..r {
        leaf(W - 2 - i * 5, n - i);
    }
    for i in 0..l {
        leaf(2 + i * 5, n - i);
    }
    let x = (W - 2 - r * 5) as f32 - if thin { 8.0 } else { 20.0 };
    for m in bookmarks {
        let y = edge_y(*m);
        let w = W as f32;
        let p = [
            (w, y - 11.0),
            (x, y - 11.0),
            (x + 9.0, y),
            (x, y + 11.0),
            (w, y + 11.0),
        ];
        fill(c, &Path::poly(&p, true), INK);
    }
    ring(c, W as f32, edge_y(f), 17.0, 6.0);
}

/// A black message near the top, in the middle. Returns its place.
pub fn bubble(f: &mut Fonts, c: &mut Canvas, s: &str) -> Rect {
    let w = (measure(f, Face::SansBold, 40.0, s) + 88.0).round() as i32;
    let w = w.min(W - 40);
    let r = Rect::new((W - w) / 2, 90, w, 112);
    fill(
        c,
        &Path::rounded(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 10.0),
        INK,
    );
    let s = super::text::cut(f, Face::SansBold, 40.0, s, w as f32 - 40.0);
    text_centre(f, c, Face::SansBold, 40.0, 702.0, 90.0, 112.0, &s, PAPER);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::page;

    #[test]
    fn shares_and_places_agree() {
        assert_eq!(scrub_share(0), 0.0);
        assert_eq!(scrub_share(2000), 1.0);
        assert!((scrub_share(702) - 0.5).abs() < 0.01);
        for f in [0.0, 0.3, 1.0] {
            assert!((edge_share(edge_y(f) as i32) - f).abs() < 0.01);
        }
    }

    #[test]
    fn shapes_do_not_leave_their_box() {
        let mut c = page();
        let d = Scrub {
            at: 1.0,
            ticks: vec![0.0, 0.5, 1.0],
            pages: false,
            bookmarks: vec![0.2],
            back: Some(0.4),
        };
        let r = scrub(&mut c, 1585, &d);
        for (i, &p) in c.pixels.iter().enumerate() {
            let y = i as i32 / W;
            assert!(p == 255 || (r.y..r.bottom()).contains(&y), "row {y}");
        }
        let mut c = page();
        ribbon(&mut c, 100.0, 300.0, 24.0, 34.0, true);
        assert!(c.pixels[..(300 * W) as usize].iter().all(|&p| p == 255));
        assert_eq!(c.pixels[(310 * W + 112) as usize], 0);
    }

    #[test]
    fn leaves_fill_with_reading() {
        let count = |s| {
            let mut c = page();
            leaves(&mut c, 0, 0, 600, s);
            c.pixels[..600].iter().filter(|&&p| p == 0).count()
        };
        assert_eq!(count(0.0), 0);
        assert_eq!(count(0.5), 180);
        assert_eq!(count(1.0), 360);
    }
}

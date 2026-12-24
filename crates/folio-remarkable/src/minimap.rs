//! The page map of an enlarged PDF page: the whole page, small, in the bottom
//! right corner, with a frame around what is on the glass.

use folio_layout::{Canvas, GrayImage};
use folio_pdf::{Placement, PAGE_UNITS};

use crate::kit::{block, Rect, H, INK, PAPER, W};

/// Width of the small page. A very tall page gets a narrower one.
const WIDTH: i32 = 196;
const HIGHEST: i32 = 420;
/// From the right and bottom edges of the screen.
const GAP: i32 = 28;
/// The black line around it, and the white around that.
const LINE: i32 = 5;
const HALO: i32 = 14;
/// The frame around the view, and the white inside it.
const FRAME: i32 = 7;
const FRAME_LIGHT: i32 = 3;

/// Where the small page of a page `height` units high lies.
pub fn place(height: f32) -> Rect {
    let tall = (WIDTH as f32 * height / PAGE_UNITS).round() as i32;
    let (w, h) = match tall > HIGHEST {
        true => ((HIGHEST as f32 * PAGE_UNITS / height) as i32, HIGHEST),
        false => (WIDTH, tall),
    };
    let (w, h) = (w.max(24), h.max(24));
    Rect::new(W - GAP - w, H - GAP - h, w, h)
}

/// The part of the small page `map` that `view` shows of the page at `at`.
pub fn frame(map: Rect, at: &Placement, view: Rect, height: f32) -> Rect {
    let k = map.w as f32 / PAGE_UNITS;
    let x = |v: i32| (((v as f32 - at.x) / at.scale).clamp(0.0, PAGE_UNITS) * k).round() as i32;
    let y = |v: i32| (((v as f32 - at.y) / at.scale).clamp(0.0, height) * k).round() as i32;
    let (x0, x1) = (x(view.x), x(view.right()));
    let (y0, y1) = (y(view.y), y(view.bottom()).min(map.h));
    Rect::new(map.x + x0, map.y + y0, (x1 - x0).max(1), (y1 - y0).max(1))
}

pub fn draw(c: &mut Canvas, map: Rect, page: Option<&GrayImage>, frame: Rect) {
    block(c, map.grow(HALO), PAPER);
    block(c, map.grow(LINE), INK);
    block(c, map, PAPER);
    if let Some(p) = page {
        let n = (p.w as i32).min(map.w) as usize;
        for row in 0..(p.h as i32).min(map.h) as usize {
            let from = row * p.w as usize;
            let to = (map.y as usize + row) * c.width as usize + map.x as usize;
            c.pixels[to..to + n].copy_from_slice(&p.pixels[from..from + n]);
        }
    }
    ring(c, frame, FRAME, INK);
    ring(c, frame.grow(-FRAME), FRAME_LIGHT, PAPER);
}

/// A line `t` wide just inside `r`.
fn ring(c: &mut Canvas, r: Rect, t: i32, gray: u8) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    let t = t.min(r.w).min(r.h);
    block(c, Rect::new(r.x, r.y, r.w, t), gray);
    block(c, Rect::new(r.x, r.bottom() - t, r.w, t), gray);
    block(c, Rect::new(r.x, r.y, t, r.h), gray);
    block(c, Rect::new(r.right() - t, r.y, t, r.h), gray);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(scale: f32, x: f32, y: f32) -> Placement {
        Placement {
            scale,
            x,
            y,
            cx: 0.5,
            cy: 0.5,
        }
    }

    #[test]
    fn the_map_has_the_shape_of_the_page_and_stays_in_the_corner() {
        let a4 = place(1754.0);
        assert_eq!((a4.w, a4.h), (196, 277));
        assert_eq!((W - a4.right(), H - a4.bottom()), (GAP, GAP));
        let tall = place(PAGE_UNITS * 6.0);
        assert_eq!((tall.w, tall.h), (70, HIGHEST));
        assert!(place(100.0).h >= 24);
    }

    #[test]
    fn the_frame_is_what_the_view_shows() {
        let map = place(1754.0);
        let view = Rect::new(0, 0, W, H);
        // The whole page, with room around it.
        assert_eq!(frame(map, &at(1.0, 80.0, 60.0), view, 1754.0), map);
        // Twice the size, from the middle on: the right lower part.
        let f = frame(map, &at(2.0, -1076.0, -1636.0), view, 1754.0);
        assert_eq!((f.right(), f.bottom()), (map.right(), map.bottom()));
        assert!((f.w - 111).abs() <= 1 && (f.h - 148).abs() <= 1, "{f:?}");
    }

    #[test]
    fn the_map_reads_over_print() {
        let mut c = Canvas::new(W as u32, H as u32);
        c.pixels.fill(120);
        let map = place(1754.0);
        draw(&mut c, map, None, Rect::new(map.x, map.y, 60, 80));
        let px = |c: &Canvas, x: i32, y: i32| c.pixels[(y * W + x) as usize];
        assert_eq!(px(&c, map.x - HALO - 1, map.y), 120);
        assert_eq!(px(&c, map.x - HALO, map.y), 255);
        assert_eq!(px(&c, map.x - LINE, map.y), 0);
        assert_eq!(
            (px(&c, map.x + 3, map.y + 3), px(&c, map.x + 8, map.y + 40)),
            (0, 255)
        );
        assert_eq!(px(&c, map.x + 30, map.y + 40), 255);
        // A frame smaller than its own lines does not leave the map.
        draw(
            &mut c,
            map,
            None,
            Rect::new(map.right() - 1, map.bottom() - 1, 1, 1),
        );
        assert_eq!(px(&c, map.right() + LINE, map.bottom()), 255);
    }
}

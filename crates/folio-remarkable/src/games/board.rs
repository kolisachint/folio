//! What the games share: a grid of square cells, thick lines, discs, text in
//! the middle of a cell, and a number pad. More of the kit is in `crate::kit`
//! (`block`, `invert`, `shapes::outline`, `path`, `text`, `icon`).

use folio_layout::{Canvas, Face, Fonts};

use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::text_centre;
use crate::kit::{block, Rect, INK, PAPER};

/// `cols` x `rows` square cells of `cell` px from (`x`, `y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub x: i32,
    pub y: i32,
    pub cell: i32,
    pub cols: usize,
    pub rows: usize,
}

impl Grid {
    /// The largest such grid in `area`, in its middle.
    pub fn fit(area: Rect, cols: usize, rows: usize) -> Grid {
        let (c, r) = (cols.max(1) as i32, rows.max(1) as i32);
        let cell = (area.w / c).min(area.h / r);
        Grid {
            x: area.x + (area.w - cell * c) / 2,
            y: area.y + (area.h - cell * r) / 2,
            cell,
            cols,
            rows,
        }
    }
    pub fn rect(&self) -> Rect {
        Rect::new(
            self.x,
            self.y,
            self.cell * self.cols as i32,
            self.cell * self.rows as i32,
        )
    }
    /// The place of a cell.
    pub fn cell(&self, col: usize, row: usize) -> Rect {
        let (x, y) = (col as i32 * self.cell, row as i32 * self.cell);
        Rect::new(self.x + x, self.y + y, self.cell, self.cell)
    }
    /// The cell under a point, as (column, row).
    pub fn hit(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        let inside = self.rect().contains(x, y);
        inside.then(|| {
            (
                ((x - self.x) / self.cell) as usize,
                ((y - self.y) / self.cell) as usize,
            )
        })
    }
    /// Lines `thin` px between the cells and a frame `thick` px inside the
    /// grid's rectangle.
    pub fn lines(&self, c: &mut Canvas, thin: i32, thick: i32) {
        let r = self.rect();
        for i in 1..self.cols as i32 {
            let x = self.x + i * self.cell - thin / 2;
            block(c, Rect::new(x, r.y, thin, r.h), INK);
        }
        for i in 1..self.rows as i32 {
            let y = self.y + i * self.cell - thin / 2;
            block(c, Rect::new(r.x, y, r.w, thin), INK);
        }
        outline(c, r, thick, INK);
    }
}

/// A line `thick` px wide with round ends.
pub fn line(c: &mut Canvas, a: (i32, i32), b: (i32, i32), thick: i32, ink: u8) {
    let p = Path::line((a.0 as f32, a.1 as f32), (b.0 as f32, b.1 as f32));
    stroke(c, &p, Stroke::round(thick as f32), ink);
}

/// A filled circle.
pub fn disc(c: &mut Canvas, x: i32, y: i32, r: i32, ink: u8) {
    fill(c, &Path::circle(x as f32, y as f32, r as f32), ink);
}

/// A circle that leaves what is inside it.
pub fn hoop(c: &mut Canvas, x: i32, y: i32, r: i32, thick: i32, ink: u8) {
    let p = Path::circle(x as f32, y as f32, (r - thick / 2) as f32);
    stroke(c, &p, Stroke::round(thick as f32), ink);
}

/// A ring `thick` px wide, `r` to its outer edge, white inside.
pub fn ring(c: &mut Canvas, x: i32, y: i32, r: i32, thick: i32, ink: u8) {
    disc(c, x, y, r, ink);
    disc(c, x, y, r - thick, PAPER);
}

/// One line of text in the middle of `r`.
#[allow(clippy::too_many_arguments)]
pub fn centred(f: &mut Fonts, c: &mut Canvas, r: Rect, face: Face, px: f32, s: &str, ink: u8) {
    let cx = r.x as f32 + r.w as f32 / 2.0;
    text_centre(f, c, face, px, cx, r.y as f32, r.h as f32, s, ink);
}

/// A key of a [`Pad`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Digit(u8),
    Erase,
}

/// A number pad: the digits 1 to `digits` and, if wanted, a key that rubs
/// out, `cols` to a row, filling `area`. Keys are at least 72 px when the
/// area is large enough for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pad {
    pub area: Rect,
    pub cols: usize,
    pub digits: u8,
    pub erase: bool,
}

/// Room between keys.
const GAP: i32 = 12;

impl Pad {
    pub fn keys(&self) -> impl Iterator<Item = Key> {
        (1..=self.digits)
            .map(Key::Digit)
            .chain(self.erase.then_some(Key::Erase))
    }
    fn len(&self) -> usize {
        usize::from(self.digits) + usize::from(self.erase)
    }
    /// The place of key number `i`.
    pub fn key_rect(&self, i: usize) -> Rect {
        let cols = self.cols.max(1);
        let rows = self.len().div_ceil(cols).max(1);
        let (col, row) = ((i % cols) as i32, (i / cols) as i32);
        let w = (self.area.w - GAP * (cols as i32 - 1)) / cols as i32;
        let h = (self.area.h - GAP * (rows as i32 - 1)) / rows as i32;
        let (x, y) = (col * (w + GAP), row * (h + GAP));
        Rect::new(self.area.x + x, self.area.y + y, w, h)
    }
    /// `chosen` is black; the digits in `off` are struck out (all placed).
    pub fn draw(&self, f: &mut Fonts, c: &mut Canvas, chosen: Option<Key>, off: &[u8]) {
        for (i, k) in self.keys().enumerate() {
            let r = self.key_rect(i);
            let black = chosen == Some(k);
            if black {
                block(c, r, INK);
            } else {
                outline(c, r, 4, INK);
            }
            let ink = if black { PAPER } else { INK };
            let px = (r.h.min(r.w) as f32 * 0.55).min(72.0);
            match k {
                Key::Digit(d) => {
                    centred(f, c, r, Face::SansBold, px, &d.to_string(), ink);
                    if off.contains(&d) {
                        let (x, y) = r.centre();
                        line(c, (x - 24, y + 24), (x + 24, y - 24), 8, ink);
                    }
                }
                Key::Erase => {
                    let (x, y) = r.centre();
                    let d = r.h.min(r.w) / 5;
                    line(c, (x - d, y - d), (x + d, y + d), 10, ink);
                    line(c, (x - d, y + d), (x + d, y - d), 10, ink);
                }
            }
        }
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<Key> {
        self.keys()
            .enumerate()
            .find(|(i, _)| self.key_rect(*i).contains(x, y))
            .map(|(_, k)| k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::page;

    #[test]
    fn a_grid_stands_in_the_middle_and_knows_its_cells() {
        let g = Grid::fit(Rect::new(82, 236, 1240, 1368), 7, 6);
        assert_eq!((g.cell, g.x, g.y), (177, 82, 389));
        assert_eq!(g.hit(82, 389), Some((0, 0)));
        assert_eq!(g.hit(g.cell(6, 5).right() - 1, 1450), Some((6, 5)));
        assert_eq!(g.hit(81, 500), None);
        assert_eq!(g.hit(500, g.rect().bottom()), None);
        let mut c = page();
        g.lines(&mut c, 4, 8);
        let r = g.rect();
        for (i, &p) in c.pixels.iter().enumerate() {
            let (x, y) = (i as i32 % 1404, i as i32 / 1404);
            assert!(p == 255 || r.contains(x, y));
        }
    }

    #[test]
    fn a_pad_finds_the_key_it_drew() {
        let p = Pad {
            area: Rect::new(82, 1400, 1240, 180),
            cols: 5,
            digits: 9,
            erase: true,
        };
        assert_eq!(p.keys().count(), 10);
        for (i, k) in p.keys().enumerate() {
            let r = p.key_rect(i);
            let (x, y) = r.centre();
            assert_eq!(p.hit(x, y), Some(k));
            assert!(r.w >= 72 && r.h >= 72);
            assert!(r.bottom() <= p.area.bottom() && r.right() <= p.area.right());
        }
        assert_eq!(p.hit(0, 0), None);
        p.draw(&mut Fonts::new(), &mut page(), Some(Key::Erase), &[3]);
    }
}

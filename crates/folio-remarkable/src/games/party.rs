//! What the games for several people share: who sits at the tablet, their
//! counters, dice, and big keys. Four counters are told apart by shape, not
//! by a colour or by reading.

use folio_layout::{Canvas, Face, Fonts};

use super::board::{centred, disc, line, ring};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::text_mid;
use crate::kit::{block, Rect, INK, PAPER};

/// Who plays, chosen before the first move.
pub const SEATS: [&str; 4] = ["You and tablet", "2 players", "3 players", "4 players"];

/// The players of a choice in [`SEATS`], and whether the last is the tablet.
pub fn seats(choice: usize) -> (usize, bool) {
    match choice {
        0 => (2, true),
        n => (n.min(3) + 1, false),
    }
}

/// The names of the counters.
pub const NAMES: [&str; 4] = ["Circle", "Square", "Triangle", "Star"];

/// What to call player `p`.
pub fn name(p: usize, tablet: bool) -> &'static str {
    match (tablet, p) {
        (true, 0) => "You",
        (true, _) => "Tablet",
        (false, p) => NAMES[p.min(3)],
    }
}

/// The points of a star with five arms.
pub fn star(x: f32, y: f32, r: f32) -> Path {
    let points: Vec<(f32, f32)> = (0..10)
        .map(|k| {
            let t = k as f32 * std::f32::consts::PI / 5.0;
            let r = if k % 2 == 0 { r } else { r * 0.45 };
            (x + r * t.sin(), y - r * t.cos())
        })
        .collect();
    Path::poly(&points, true)
}

fn body(who: usize, x: f32, y: f32, r: f32) -> Path {
    match who {
        0 => Path::circle(x, y, r * 0.9),
        1 => {
            let s = r * 0.82;
            Path::poly(
                &[
                    (x - s, y - s),
                    (x + s, y - s),
                    (x + s, y + s),
                    (x - s, y + s),
                ],
                true,
            )
        }
        2 => Path::poly(
            &[(x, y - r), (x + r, y + r * 0.8), (x - r, y + r * 0.8)],
            true,
        ),
        _ => star(x, y + r * 0.05, r * 1.12),
    }
}

/// The counter of player `who` in a circle of `r`: circle and triangle are
/// black, square and star white, all with a white edge so that they stand
/// out on a drawing.
pub fn token(c: &mut Canvas, x: i32, y: i32, r: i32, who: usize) {
    let (x, y, r) = (x as f32, y as f32, r as f32);
    let thick = (r / 5.0).max(5.0);
    let p = body(who, x, y, r - thick);
    stroke(c, &p, Stroke::round(thick * 2.0), PAPER);
    stroke(c, &p, Stroke::round(thick), INK);
    fill(c, &p, if who.is_multiple_of(2) { INK } else { PAPER });
}

/// A die showing `n` (1 to 6; 0 is an empty one).
pub fn die(c: &mut Canvas, r: Rect, n: u8) {
    let (x, y, s) = (r.x as f32, r.y as f32, r.w.min(r.h) as f32);
    fill(c, &Path::rounded(x, y, s, s, s * 0.18), INK);
    let t = (s * 0.04).max(5.0);
    let inner = Path::rounded(x + t, y + t, s - 2.0 * t, s - 2.0 * t, s * 0.15);
    fill(c, &inner, PAPER);
    let at: &[(i32, i32)] = match n {
        1 => &[(0, 0)],
        2 => &[(-1, -1), (1, 1)],
        3 => &[(-1, -1), (0, 0), (1, 1)],
        4 => &[(-1, -1), (1, -1), (-1, 1), (1, 1)],
        5 => &[(-1, -1), (1, -1), (0, 0), (-1, 1), (1, 1)],
        6 => &[(-1, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (1, 1)],
        _ => &[],
    };
    for &(dx, dy) in at {
        let (cx, cy) = (x + s / 2.0, y + s / 2.0);
        let d = s * 0.25;
        disc(
            c,
            (cx + dx as f32 * d) as i32,
            (cy + dy as f32 * d) as i32,
            (s * 0.09) as i32,
            INK,
        );
    }
}

/// A key on the board: a frame with words, black when `on`, dashed and gray
/// words when it cannot be used now.
pub fn key(f: &mut Fonts, c: &mut Canvas, r: Rect, s: &str, px: f32, on: bool) {
    if on {
        block(c, r, INK);
    } else {
        block(c, r, PAPER);
        outline(c, r, 5, INK);
    }
    centred(f, c, r, Face::SansBold, px, s, if on { PAPER } else { INK });
}

/// A picture of X (`who` 0) or O in `r`.
pub fn mark(c: &mut Canvas, r: Rect, who: usize, thick: i32) {
    let (x, y) = r.centre();
    let d = r.w.min(r.h) * 3 / 10;
    if who == 0 {
        line(c, (x - d, y - d), (x + d, y + d), thick, INK);
        line(c, (x - d, y + d), (x + d, y - d), thick, INK);
    } else {
        ring(c, x, y, d + thick / 2, thick, INK);
    }
}

/// The two sides of a game in one row: a piece and a name each, with a line
/// under the one to move.
pub fn versus(
    f: &mut Fonts,
    c: &mut Canvas,
    y: i32,
    names: [&str; 2],
    turn: Option<usize>,
    piece: impl Fn(&mut Canvas, i32, i32, usize),
) {
    for (i, name) in names.into_iter().enumerate() {
        let x = 342 + i as i32 * 560;
        piece(c, x, y, i);
        let wide = text_mid(
            f,
            c,
            Face::SerifBold,
            48.0,
            (x + 72) as f32,
            y as f32,
            name,
            INK,
        );
        if turn == Some(i) {
            block(c, Rect::new(x + 72, y + 36, wide as i32, 7), INK);
        }
    }
}

/// Everybody at the tablet in one row, two to four, with a line under the
/// one to move.
pub fn lineup(f: &mut Fonts, c: &mut Canvas, y: i32, names: &[&str], turn: Option<usize>) {
    let w = 1240 / names.len().max(1) as i32;
    for (p, s) in names.iter().enumerate() {
        let x = 82 + p as i32 * w + (w - 230) / 2;
        token(c, x + 30, y, 30, p);
        let (tx, ty) = ((x + 72) as f32, y as f32);
        let wide = text_mid(f, c, Face::SerifBold, 44.0, tx, ty, s, INK);
        if turn == Some(p) {
            block(c, Rect::new(x + 72, y + 34, wide as i32, 7), INK);
        }
    }
}

/// The dark squares of a chess board: slanting lines, not a gray.
pub fn hatch(c: &mut Canvas, r: Rect) {
    let step = 15;
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            if (x + y).rem_euclid(step) < 4 {
                if let Some(p) = c.pixels.get_mut((y * 1404 + x) as usize) {
                    *p = INK;
                }
            }
        }
    }
}

/// The letters A to Z and, if wanted, a key that rubs out, in three rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Letters {
    pub area: Rect,
    pub erase: bool,
}

const ROWS: [&str; 3] = ["ABCDEFGHI", "JKLMNOPQR", "STUVWXYZ"];

/// The key that rubs out.
pub const RUB: char = '<';

impl Letters {
    pub fn keys(&self) -> impl Iterator<Item = (char, Rect)> {
        let a = self.area;
        let erase = self.erase;
        let gap = 12;
        let (w, h) = ((a.w - 8 * gap) / 9, (a.h - 2 * gap) / 3);
        ROWS.into_iter().enumerate().flat_map(move |(row, s)| {
            let s: Vec<char> = s
                .chars()
                .chain((row == 2 && erase).then_some(RUB))
                .collect();
            s.into_iter().enumerate().map(move |(col, l)| {
                let x = a.x + col as i32 * (w + gap);
                (l, Rect::new(x, a.y + row as i32 * (h + gap), w, h))
            })
        })
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<char> {
        self.keys().find(|(_, r)| r.contains(x, y)).map(|(l, _)| l)
    }
    /// The letters in `off` are used up: no frame, struck through.
    pub fn draw(&self, f: &mut Fonts, c: &mut Canvas, off: &str) {
        for (l, r) in self.keys() {
            let (x, y) = r.centre();
            if l == RUB {
                outline(c, r, 5, INK);
                line(c, (x - 30, y), (x + 30, y), 9, INK);
                line(c, (x - 30, y), (x - 6, y - 24), 9, INK);
                line(c, (x - 30, y), (x - 6, y + 24), 9, INK);
            } else if off.contains(l) {
                centred(f, c, r, Face::Sans, 50.0, &l.to_string(), INK);
                line(c, (x - 36, y + 32), (x + 36, y - 32), 7, INK);
            } else {
                outline(c, r, 5, INK);
                centred(f, c, r, Face::SansBold, 58.0, &l.to_string(), INK);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::page;

    #[test]
    fn every_letter_has_a_big_key_of_its_own() {
        let k = Letters {
            area: Rect::new(82, 1200, 1240, 380),
            erase: true,
        };
        let all: Vec<_> = k.keys().collect();
        assert_eq!(all.len(), 27);
        for (l, r) in &all {
            let (x, y) = r.centre();
            assert_eq!(k.hit(x, y), Some(*l));
            assert!(r.w >= 90 && r.h >= 90, "{l} {r:?}");
            assert!(r.right() <= k.area.right() && r.bottom() <= k.area.bottom());
        }
        k.draw(&mut Fonts::new(), &mut page(), "AZ");
    }

    #[test]
    fn counters_are_all_different_and_stay_in_their_circle() {
        let mut seen = Vec::new();
        for who in 0..4 {
            let mut c = page();
            token(&mut c, 500, 500, 40, who);
            let r = Rect::new(456, 456, 88, 88);
            assert!(c.pixels.contains(&INK));
            for (i, &v) in c.pixels.iter().enumerate() {
                assert!(v == PAPER || r.contains(i as i32 % 1404, i as i32 / 1404));
            }
            assert!(!seen.contains(&c.pixels));
            seen.push(c.pixels);
        }
    }

    #[test]
    fn seats_say_who_plays() {
        assert_eq!(seats(0), (2, true));
        assert_eq!(seats(1), (2, false));
        assert_eq!(seats(3), (4, false));
        assert_eq!((name(1, true), name(1, false)), ("Tablet", "Square"));
    }
}

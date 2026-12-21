//! Stroke icons for the screens, drawn from the same paths as the approved
//! HTML demo (its 24 x 24 SVG icons, stroked with square-ish brushes).
//!
//! An [`Icon`] is a set of polylines on the 24 x 24 grid plus a stroke width in
//! grid units. Arcs are flattened from SVG arc endpoints, so the shapes match
//! the demo's `d` attributes. [`draw`] rasterises an icon at any size and ink
//! colour: `v` is the ink, so the same icon works on white and on a selected
//! (inverted) row.

use std::f32::consts::TAU;

use folio_layout::Canvas;

/// A point on the 24 x 24 icon grid.
type Pt = (f32, f32);

/// An icon: polylines on the 24 x 24 grid and the stroke width in grid units.
pub struct Icon {
    lines: Vec<Vec<Pt>>,
    stroke: f32,
}

/// Points along a circular SVG arc from `a` to `b` with radius `r`.
/// `large` and `sweep` pick the arc as the SVG `A` command does (endpoint
/// parameterisation, implementation notes F.6.5, for a circle).
fn arc(a: Pt, b: Pt, r: f32, large: bool, sweep: bool) -> Vec<Pt> {
    let (dx, dy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let d2 = dx * dx + dy * dy;
    // A radius too small for the chord is scaled up to fit it.
    let r = r.max(d2.sqrt());
    let k = ((r * r - d2).max(0.0) / d2.max(f32::EPSILON)).sqrt();
    let sign = if large != sweep { 1.0 } else { -1.0 };
    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (cx, cy) = (mx + sign * k * dy, my - sign * k * dx);
    let t1 = (a.1 - cy).atan2(a.0 - cx);
    let t2 = (b.1 - cy).atan2(b.0 - cx);
    let mut dt = t2 - t1;
    if sweep && dt < 0.0 {
        dt += TAU;
    } else if !sweep && dt > 0.0 {
        dt -= TAU;
    }
    let steps = ((dt.abs() * r * 4.0) as usize).max(8);
    (0..=steps)
        .map(|i| {
            let t = t1 + dt * i as f32 / steps as f32;
            (cx + r * t.cos(), cy + r * t.sin())
        })
        .collect()
}

/// The moon: a crescent, the outer edge of the disc with a bite out of the
/// upper right (demo `ICON.moon`).
pub fn moon() -> Icon {
    Icon {
        lines: vec![
            arc((21.0, 12.8), (11.2, 3.0), 9.0, true, true),
            arc((11.2, 3.0), (21.0, 12.8), 7.0, false, false),
        ],
        stroke: 2.2,
    }
}

/// Wi-Fi: three arcs and a dot (demo `ICON.wifi`). `big` is the thin
/// variant used on the Turning-on screen.
pub fn wifi(big: bool) -> Icon {
    Icon {
        lines: vec![
            arc((2.0, 9.0), (22.0, 9.0), 15.0, false, true),
            arc((5.5, 12.8), (18.5, 12.8), 10.0, false, true),
            arc((9.0, 16.2), (15.0, 16.2), 5.0, false, true),
            vec![(12.0, 20.0), (12.0, 20.01)],
        ],
        stroke: if big { 1.6 } else { 3.0 },
    }
}

/// Folder outline with a tab (demo `ICON.folder`).
pub fn folder() -> Icon {
    Icon {
        lines: vec![vec![
            (2.5, 5.5),
            (9.5, 5.5),
            (11.5, 8.0),
            (21.5, 8.0),
            (21.5, 19.5),
            (2.5, 19.5),
            (2.5, 5.5),
        ]],
        stroke: 2.4,
    }
}

/// A page with two text lines (demo `ICON.book`).
pub fn book() -> Icon {
    Icon {
        lines: vec![
            vec![
                (5.0, 2.5),
                (15.0, 2.5),
                (19.0, 6.5),
                (19.0, 21.5),
                (5.0, 21.5),
                (5.0, 2.5),
            ],
            vec![(9.0, 11.0), (16.0, 11.0)],
            vec![(9.0, 15.0), (16.0, 15.0)],
        ],
        stroke: 2.4,
    }
}

/// Direction of a chevron or a pan arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// A chevron pointing in `dir` (demo `ICON.left` and friends).
pub fn chevron(dir: Dir) -> Icon {
    let lines = match dir {
        Dir::Left => vec![vec![(15.0, 4.0), (7.0, 12.0), (15.0, 20.0)]],
        Dir::Right => vec![vec![(9.0, 4.0), (17.0, 12.0), (9.0, 20.0)]],
        Dir::Up => vec![vec![(4.0, 15.0), (12.0, 7.0), (20.0, 15.0)]],
        Dir::Down => vec![vec![(4.0, 9.0), (12.0, 17.0), (20.0, 9.0)]],
    };
    Icon { lines, stroke: 3.0 }
}

/// A plus sign (demo `ICON.plus`).
pub fn plus() -> Icon {
    Icon {
        lines: vec![
            vec![(12.0, 4.0), (12.0, 20.0)],
            vec![(4.0, 12.0), (20.0, 12.0)],
        ],
        stroke: 3.0,
    }
}

/// Backspace key glyph (demo `ICON.bs`).
pub fn backspace() -> Icon {
    Icon {
        lines: vec![
            vec![
                (9.0, 5.0),
                (20.0, 5.0),
                (20.0, 19.0),
                (9.0, 19.0),
                (3.0, 12.0),
                (9.0, 5.0),
            ],
            vec![(12.0, 9.0), (18.0, 15.0)],
            vec![(18.0, 9.0), (12.0, 15.0)],
        ],
        stroke: 2.4,
    }
}

/// The rotate button: the screen shape a tap switches to, with a turning
/// arrow. `to_landscape` draws a wide screen and a clockwise arrow (the
/// device turns clockwise into landscape); otherwise a tall screen and an
/// anticlockwise arrow back to portrait.
pub fn rotate(to_landscape: bool) -> Icon {
    if to_landscape {
        Icon {
            lines: vec![
                // Wide screen, bottom left.
                vec![
                    (2.5, 13.5),
                    (16.5, 13.5),
                    (16.5, 21.5),
                    (2.5, 21.5),
                    (2.5, 13.5),
                ],
                // Clockwise quarter turn, top right, with its head at the end.
                arc((11.0, 3.0), (19.0, 11.0), 8.0, false, true),
                vec![(16.0, 8.5), (19.0, 11.5), (22.0, 8.5)],
            ],
            stroke: 2.2,
        }
    } else {
        Icon {
            lines: vec![
                // Tall screen, bottom right.
                vec![
                    (12.5, 9.5),
                    (20.5, 9.5),
                    (20.5, 21.5),
                    (12.5, 21.5),
                    (12.5, 9.5),
                ],
                // Anticlockwise quarter turn, top left, with its head at the end.
                arc((13.0, 3.0), (5.0, 11.0), 8.0, false, false),
                vec![(2.0, 8.5), (5.0, 11.5), (8.0, 8.5)],
            ],
            stroke: 2.2,
        }
    }
}

/// Distance from `p` to the segment `a`-`b`.
fn dist_to_segment(p: Pt, a: Pt, b: Pt) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qy) = (a.0 + t * vx - p.0, a.1 + t * vy - p.1);
    (qx * qx + qy * qy).sqrt()
}

/// Draws `icon` in the `size` x `size` box at `(x, y)` with ink `v`.
pub fn draw(c: &mut Canvas, icon: &Icon, x: i32, y: i32, size: i32, v: u8) {
    let s = size as f32 / 24.0;
    let half = icon.stroke * s / 2.0;
    for line in &icon.lines {
        for seg in line.windows(2) {
            let a = (x as f32 + seg[0].0 * s, y as f32 + seg[0].1 * s);
            let b = (x as f32 + seg[1].0 * s, y as f32 + seg[1].1 * s);
            let x0 = (a.0.min(b.0) - half).floor() as i32;
            let x1 = (a.0.max(b.0) + half).ceil() as i32;
            let y0 = (a.1.min(b.1) - half).floor() as i32;
            let y1 = (a.1.max(b.1) + half).ceil() as i32;
            for py in y0..=y1 {
                for px in x0..=x1 {
                    let p = (px as f32 + 0.5, py as f32 + 0.5);
                    if dist_to_segment(p, a, b) <= half {
                        c.fill_rect(px, py, 1, 1, v);
                    }
                }
            }
        }
    }
}

/// Draws `icon` centred on `(cx, cy)`.
pub fn draw_centred(c: &mut Canvas, icon: &Icon, cx: i32, cy: i32, size: i32, v: u8) {
    draw(c, icon, cx - size / 2, cy - size / 2, size, v);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_hits_both_endpoints_and_stays_on_its_circle() {
        let pts = arc((2.0, 9.0), (22.0, 9.0), 15.0, false, true);
        let first = pts[0];
        let last = pts[pts.len() - 1];
        assert!((first.0 - 2.0).abs() < 1e-3 && (first.1 - 9.0).abs() < 1e-3);
        assert!((last.0 - 22.0).abs() < 1e-3 && (last.1 - 9.0).abs() < 1e-3);
        // The wifi arc bulges upwards: its highest point is above both ends
        // (the centre is at y 20.18, so the top is at 20.18 - 15).
        let top = pts.iter().map(|p| p.1).fold(f32::INFINITY, f32::min);
        assert!((top - 5.18).abs() < 0.05, "top {top}");
    }

    #[test]
    fn moon_is_an_outline_not_a_disc() {
        let mut c = Canvas::new(48, 48);
        c.fill(255);
        draw(&mut c, &moon(), 0, 0, 48, 0);
        // A point inside both the disc and the bite is empty: (16, 7) grid units.
        let (x, y) = ((16.0 * 2.0) as usize, (7.0 * 2.0) as usize);
        assert_eq!(c.pixels[y * 48 + x], 255);
        assert!(c.pixels.iter().filter(|&&p| p == 0).count() > 20);
    }

    #[test]
    fn rotate_icon_shows_the_screen_shape_it_switches_to() {
        // Ink bounding box of the screen outline (the lower half of the icon).
        let bbox = |icon: &Icon| {
            let mut c = Canvas::new(48, 48);
            c.fill(255);
            draw(&mut c, icon, 0, 0, 48, 0);
            let (mut x0, mut x1, mut y0, mut y1) = (48, 0, 48, 0);
            for y in 26..48 {
                for x in 0..48 {
                    if c.pixels[y * 48 + x] == 0 {
                        x0 = x0.min(x);
                        x1 = x1.max(x);
                        y0 = y0.min(y);
                        y1 = y1.max(y);
                    }
                }
            }
            (x1 - x0, y1 - y0, x0)
        };
        let (w, h, left) = bbox(&rotate(true));
        assert!(w > h, "wide screen: {w} x {h}");
        assert!(left < 12, "wide screen sits on the left");
        let (w, _, left) = bbox(&rotate(false));
        assert!(left > 20, "tall screen sits on the right");
        assert!(w < 24, "tall screen is narrow: {w}");
    }

    #[test]
    fn chevron_points_the_way_it_says() {
        let mut c = Canvas::new(32, 32);
        c.fill(255);
        draw(&mut c, &chevron(Dir::Left), 0, 0, 32, 0);
        let ink_left: usize = (0..32)
            .filter(|&x| c.pixels[(16 * 32 + x) as usize] == 0)
            .count();
        assert!(ink_left > 0);
        // The tip (grid x 7 of 24) is at about pixel 9 on the middle row.
        assert_eq!(c.pixels[(16 * 32 + 9) as usize], 0);
        // Nothing is drawn at the right edge.
        assert!((0..32).all(|y| c.pixels[(y * 32 + 30) as usize] == 255));
    }
}

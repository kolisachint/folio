//! The icons of the v6 prototype (`IC` in `docs/design/prototype/folio-v6.html`).
//!
//! Each icon is the prototype's own path data on a 24 x 24 grid, stroked with
//! round caps and joins. `rect` and `circle` elements are written as the
//! equivalent path, so one drawing routine serves every icon. `aa` is two
//! letters in Noto Serif Bold on a 38 x 38 grid, as in the prototype.

use folio_layout::{Canvas, Face, Fonts};

use super::vector::{fill_path, stroke_path, within, Xf};
use super::widgets::MAX_TEXT_PX;
use folio_hal::Rect;

/// Every icon of the prototype.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ic {
    Wifi,
    TurnL,
    TurnP,
    Menu,
    Left,
    Right,
    Books,
    Moon,
    Lock,
    Fold,
    Move,
    Trash,
    Edit,
    Exit,
    Open,
    First,
    Last,
    List,
    Zo,
    Zi,
    Fit,
    Am,
    Ap,
    Close,
    Bs,
    Shift,
    Undo,
    Home,
    Ok,
    Again,
    Time,
    Phone,
    Scan,
    Ls1,
    Ls2,
    Star,
    Aa,
}

/// One drawn piece of an icon: path data, stroke width (0 for a fill) and a
/// vertical shift in grid units (the prototype's `translate` on a path).
struct Part {
    d: &'static str,
    w: f32,
    dy: f32,
}

/// The five-point star, filled. The finished badge on a cover uses it too.
pub const STAR_PATH: &str =
    "M12 2l3 6.7 7.2.8-5.4 4.9 1.5 7.2L12 18l-6.3 3.6 1.5-7.2L1.8 9.5 9 8.7z";

/// The prototype's default stroke width for an `I(...)` icon.
const W: f32 = 2.2;

/// The drawing of each icon. The `d` strings are the prototype's own; the
/// `rect` and `circle` elements are rewritten as arcs.
fn parts(ic: Ic) -> &'static [Part] {
    match ic {
        // The prototype's `h.01` dots are zero-length strokes with round caps,
        // which are discs. zeno does not draw zero-length strokes, so they are
        // drawn here as filled discs of the same radius (half the stroke width).
        Ic::Wifi => &[
            Part { d: "M2 9a15 15 0 0 1 20 0M5.5 12.8a10 10 0 0 1 13 0M9 16.4a5 5 0 0 1 6 0", w: W, dy: 0.0 },
            Part { d: "M10.9 20a1.1 1.1 0 1 0 2.2 0a1.1 1.1 0 1 0-2.2 0", w: 0.0, dy: 0.0 },
        ],
        Ic::TurnL => &[
            Part { d: "M5.5 8h13A1.5 1.5 0 0 1 20 9.5v7A1.5 1.5 0 0 1 18.5 18h-13A1.5 1.5 0 0 1 4 16.5v-7A1.5 1.5 0 0 1 5.5 8z", w: 2.0, dy: 0.0 },
            Part { d: "M3 5.5C5 3 8 2 11 2M8.5 0l3 2-2.5 2.5", w: 2.0, dy: 1.0 },
        ],
        Ic::TurnP => &[
            Part { d: "M9.5 6h7A1.5 1.5 0 0 1 18 7.5v13A1.5 1.5 0 0 1 16.5 22h-7A1.5 1.5 0 0 1 8 20.5v-13A1.5 1.5 0 0 1 9.5 6z", w: 2.0, dy: 0.0 },
            Part { d: "M4 11C3 7 5 4 8.5 2.5M5.5 1l3.5 1.3L7.5 6", w: 2.0, dy: 0.0 },
        ],
        Ic::Menu => &[Part { d: "M4 6h16M4 12h16M4 18h16", w: 2.6, dy: 0.0 }],
        Ic::Left => &[Part { d: "M15 4l-8 8 8 8", w: 2.8, dy: 0.0 }],
        Ic::Right => &[Part { d: "M9 4l8 8-8 8", w: 2.8, dy: 0.0 }],
        Ic::Books => &[Part { d: "M4 4h4v16H4zM8 4h4v16H8zM13 5l4-1 4 15-4 1z", w: 2.0, dy: 0.0 }],
        Ic::Moon => &[Part { d: "M20.5 13.5A8.5 8.5 0 1 1 10.5 3.5a7 7 0 0 0 10 10z", w: W, dy: 0.0 }],
        Ic::Lock => &[Part { d: "M6 11h12A2 2 0 0 1 20 13v6A2 2 0 0 1 18 21H6A2 2 0 0 1 4 19v-6A2 2 0 0 1 6 11zM8 11V7a4 4 0 0 1 8 0v4", w: W, dy: 0.0 }],
        Ic::Fold => &[Part { d: "M3 6h6l2 2.5h10V19H3zM12 11v5M9.5 13.5h5", w: W, dy: 0.0 }],
        Ic::Move => &[Part { d: "M3 6h6l2 2.5h10V19H3zM8 13.7h7M12.5 11l3 2.7-3 2.7", w: W, dy: 0.0 }],
        Ic::Trash => &[Part { d: "M4 7h16M9 7V4h6v3M6 7l1 14h10l1-14M10 11v6M14 11v6", w: W, dy: 0.0 }],
        Ic::Edit => &[Part { d: "M4 20l1-5L16 4l4 4L9 19zM13.5 6.5l4 4", w: W, dy: 0.0 }],
        Ic::Exit => &[Part { d: "M10 4H4v16h6M9 12h12M17 8l4 4-4 4", w: W, dy: 0.0 }],
        Ic::Open => &[Part { d: "M12 6c-2-2-6-2-9-1v14c3-1 7-1 9 1 2-2 6-2 9-1V5c-3-1-7-1-9 1zM12 6v14", w: W, dy: 0.0 }],
        Ic::First => &[Part { d: "M12 5l-7 7 7 7M20 5l-7 7 7 7", w: 2.6, dy: 0.0 }],
        Ic::Last => &[Part { d: "M12 5l7 7-7 7M4 5l7 7-7 7", w: 2.6, dy: 0.0 }],
        Ic::List => &[
            Part { d: "M8 6h12M8 12h12M8 18h12", w: 2.8, dy: 0.0 },
            Part { d: "M1.6 6a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0-2.8 0M1.6 12a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0-2.8 0M1.6 18a1.4 1.4 0 1 0 2.8 0a1.4 1.4 0 1 0-2.8 0", w: 0.0, dy: 0.0 },
        ],
        Ic::Zo => &[Part { d: "M3 10a7 7 0 1 0 14 0a7 7 0 1 0-14 0M15.5 15.5L21 21M7 10h6", w: W, dy: 0.0 }],
        Ic::Zi => &[Part { d: "M3 10a7 7 0 1 0 14 0a7 7 0 1 0-14 0M15.5 15.5L21 21M7 10h6M10 7v6", w: W, dy: 0.0 }],
        Ic::Fit => &[Part { d: "M7.5 3h9A1.5 1.5 0 0 1 18 4.5v15A1.5 1.5 0 0 1 16.5 21h-9A1.5 1.5 0 0 1 6 19.5v-15A1.5 1.5 0 0 1 7.5 3zM12 7v10M10 9l2-2 2 2M10 15l2 2 2-2", w: 2.0, dy: 0.0 }],
        Ic::Am => &[Part { d: "M3 19l5.5-14L14 19M5 14.5h7M16.5 11h5.5", w: W, dy: 0.0 }],
        Ic::Ap => &[Part { d: "M2 19L7.5 5 13 19M4 14.5h7M15.5 11h7M19 7.5v7", w: W, dy: 0.0 }],
        Ic::Close => &[Part { d: "M5 5l14 14M19 5L5 19", w: 2.6, dy: 0.0 }],
        Ic::Bs => &[Part { d: "M9 5h11v14H9l-6-7zM12.5 9.5l5 5M17.5 9.5l-5 5", w: W, dy: 0.0 }],
        Ic::Shift => &[Part { d: "M12 4l8 8h-4v7H8v-7H4z", w: W, dy: 0.0 }],
        Ic::Undo => &[Part { d: "M8 5L3 10l5 5M3 10h11a6 6 0 0 1 0 12h-2", w: W, dy: -2.0 }],
        Ic::Home => &[Part { d: "M3 11.5L12 4l9 7.5M5.5 10v10h13V10M10 20v-6h4v6", w: W, dy: 0.0 }],
        Ic::Ok => &[Part { d: "M4 12.5l5.5 5.5L20 6.5", w: 3.0, dy: 0.0 }],
        Ic::Again => &[Part { d: "M20 12a8 8 0 1 1-2.5-5.8M20 3v5h-5", w: 2.4, dy: 0.0 }],
        Ic::Time => &[Part { d: "M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0M12 7v5l3.5 2", w: W, dy: 0.0 }],
        Ic::Phone => &[Part { d: "M9 2.5h6A2 2 0 0 1 17 4.5v15A2 2 0 0 1 15 21.5H9A2 2 0 0 1 7 19.5v-15A2 2 0 0 1 9 2.5zM11 18.5h2", w: W, dy: 0.0 }],
        Ic::Scan => &[Part { d: "M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4M8 12h8", w: W, dy: 0.0 }],
        Ic::Ls1 => &[Part { d: "M4 5h16M4 9.5h16M4 14h16M4 18.5h16", w: W, dy: 0.0 }],
        Ic::Ls2 => &[Part { d: "M4 4h16M4 12h16M4 20h16", w: W, dy: 0.0 }],
        Ic::Star => &[Part { d: STAR_PATH, w: 0.0, dy: 0.0 }],
        Ic::Aa => &[],
    }
}

/// Draw `ic` with its 24 x 24 box (38 x 38 for `Aa`) scaled to `size` pixels
/// square, its top left at (`x`, `y`), in `ink` (0 black, 255 white).
pub fn draw(fonts: &mut Fonts, c: &mut Canvas, ic: Ic, x: i32, y: i32, size: u32, ink: u8) {
    // Like an inline SVG, the icon is cut at its box.
    let rect = Rect {
        x,
        y,
        w: size,
        h: size,
    };
    within(c, rect, ink, |m, ox, oy| {
        let (x, y) = ((x + ox) as f32, (y + oy) as f32);
        if ic == Ic::Aa {
            // The letters are text, so their size is capped like any text.
            let s = size as f32 / 38.0;
            let big = |units: f32| (units * s).min(MAX_TEXT_PX);
            fonts.draw_text_ink(m, Face::SerifBold, big(29.0), x + s, y + 31.0 * s, "A", 0);
            fonts.draw_text_ink(
                m,
                Face::SerifBold,
                big(20.0),
                x + 22.0 * s,
                y + 31.0 * s,
                "a",
                0,
            );
            return;
        }
        let base = Xf::new(x, y, size as f32 / 24.0);
        for p in parts(ic) {
            let t = base.shift(0.0, p.dy);
            if p.w > 0.0 {
                stroke_path(m, p.d, p.w, t, 0);
            } else {
                fill_path(m, p.d, t, 0);
            }
        }
    });
}

/// The battery of the status line (`battery()` in the prototype): a 44 x 22
/// outline, a terminal nub, and either a bolt (charging) or a level bar.
/// `h` is its height in pixels; its width is `h * 2`. The level is `pct`
/// (clamped to 100), and the bar is never narrower than 2 units.
pub fn battery(c: &mut Canvas, x: i32, y: i32, h: u32, pct: u8, charging: bool, ink: u8) {
    let t = Xf::new(x as f32, y as f32, h as f32 / 22.0);
    stroke_path(
        c,
        "M4.5 1.5H35.5A3 3 0 0 1 38.5 4.5V17.5A3 3 0 0 1 35.5 20.5H4.5A3 3 0 0 1 1.5 17.5V4.5A3 3 0 0 1 4.5 1.5z",
        3.0,
        t,
        ink,
    );
    fill_path(c, "M40 7h4v8h-4z", t, ink);
    if charging {
        fill_path(c, "M22 3l-9 9h6l-2 7 9-9h-6z", t, ink);
    } else {
        let level = (30.0 * pct.min(100) as f32 / 100.0).max(2.0);
        fill_path(c, &format!("M5 5h{level}v12h-{level}z"), t, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Ic; 37] = [
        Ic::Wifi,
        Ic::TurnL,
        Ic::TurnP,
        Ic::Menu,
        Ic::Left,
        Ic::Right,
        Ic::Books,
        Ic::Moon,
        Ic::Lock,
        Ic::Fold,
        Ic::Move,
        Ic::Trash,
        Ic::Edit,
        Ic::Exit,
        Ic::Open,
        Ic::First,
        Ic::Last,
        Ic::List,
        Ic::Zo,
        Ic::Zi,
        Ic::Fit,
        Ic::Am,
        Ic::Ap,
        Ic::Close,
        Ic::Bs,
        Ic::Shift,
        Ic::Undo,
        Ic::Home,
        Ic::Ok,
        Ic::Again,
        Ic::Time,
        Ic::Phone,
        Ic::Scan,
        Ic::Ls1,
        Ic::Ls2,
        Ic::Star,
        Ic::Aa,
    ];

    #[test]
    fn every_path_parses_completely() {
        for ic in ALL {
            for p in parts(ic) {
                assert!(
                    zeno::validate_svg(p.d).is_ok(),
                    "{ic:?} does not parse: {}",
                    p.d
                );
            }
        }
    }

    #[test]
    fn every_icon_draws_some_ink_inside_its_box() {
        let mut f = Fonts::new();
        for ic in ALL {
            let mut c = Canvas::new(60, 60);
            draw(&mut f, &mut c, ic, 10, 10, 40, 0);
            let dark = c.pixels.iter().filter(|&&p| p < 128).count();
            assert!(dark > 10, "{ic:?} draws {dark} dark pixels");
            for y in 0..60 {
                for x in 0..60 {
                    let inside = (10..50).contains(&x) && (10..50).contains(&y);
                    if !inside {
                        assert_eq!(c.pixels[y * 60 + x], 255, "{ic:?} leaks to {x},{y}");
                    }
                }
            }
        }
    }

    #[test]
    fn ink_sets_the_grey_and_star_is_filled() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(30, 30);
        draw(&mut f, &mut c, Ic::Star, 0, 0, 30, 0);
        let centre = c.pixels[15 * 30 + 15];
        assert_eq!(centre, 0, "a filled star covers its centre");
        let mut grey = Canvas::new(30, 30);
        draw(&mut f, &mut grey, Ic::Star, 0, 0, 30, 170);
        assert!(grey.pixels.iter().all(|&p| p >= 170));
    }

    #[test]
    fn zero_and_huge_sizes_do_not_panic() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(8, 8);
        for ic in ALL {
            draw(&mut f, &mut c, ic, 0, 0, 0, 0);
            draw(&mut f, &mut c, ic, -50, 3, 1, 0);
            draw(&mut f, &mut c, ic, 5, 5, 100_000, 0);
        }
    }

    #[test]
    fn battery_fills_by_level_and_shows_the_bolt_when_charging() {
        let mut c = Canvas::new(60, 30);
        battery(&mut c, 2, 2, 22, 100, false, 0);
        assert_eq!(c.pixels[13 * 60 + 33], 0, "level bar reaches the right");
        let mut low = Canvas::new(60, 30);
        battery(&mut low, 2, 2, 22, 0, false, 0);
        assert_eq!(low.pixels[13 * 60 + 8], 0, "never narrower than 2 units");
        assert_eq!(
            low.pixels[13 * 60 + 14],
            255,
            "empty part of the bar is white"
        );
        let mut bolt = Canvas::new(60, 30);
        battery(&mut bolt, 2, 2, 22, 50, true, 0);
        assert_eq!(bolt.pixels[13 * 60 + 33], 255, "bolt replaces the bar");
    }

    #[test]
    fn battery_zero_height_and_huge_percent_do_not_panic() {
        let mut c = Canvas::new(10, 10);
        battery(&mut c, 0, 0, 0, 255, false, 0);
        battery(&mut c, 0, 0, 1_000_000, 255, true, 0);
    }
}

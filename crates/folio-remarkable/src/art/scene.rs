//! The sky, the sleeping cat, the postcard, and the pictures of whole
//! screens made from them. Texts and buttons are not drawn here.

use folio_layout::{Canvas, Fonts};

use super::cover::{draw_cover, star};
use super::raster::{Ends, Path, Pen};
use super::spine::{draw_spine, lay_pile, PILE_MAX};
use super::{ArtBook, Rect, TABLE_Y};

/// Which of the three skies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DayPart {
    /// 6:00 to 16:59, a sun with rays.
    Morning,
    /// 17:00 to 19:59, a setting sun.
    Evening,
    /// The rest, moon and stars.
    #[default]
    Night,
}

impl DayPart {
    pub fn at_hour(hour: u32) -> DayPart {
        match hour {
            6..=16 => DayPart::Morning,
            17..=19 => DayPart::Evening,
            _ => DayPart::Night,
        }
    }
}

/// Stars: place in parts of the radius from the centre, and size in px.
const STARS: [(f32, f32, f32); 11] = [
    (0.02, -0.84, 20.0),
    (-0.36, -0.72, 12.0),
    (-0.7, -0.42, 17.0),
    (-0.84, -0.02, 10.0),
    (-0.74, 0.4, 14.0),
    (0.8, 0.3, 13.0),
    (0.88, -0.06, 9.0),
    (0.7, 0.56, 9.0),
    (-0.14, -0.6, 8.0),
    (-0.52, -0.62, 7.0),
    (0.3, -0.9, 8.0),
];

/// The disc of sky round (`cx`, `cy`). `step` goes from 0 to 1 as it rises
/// (see [`super::moves::SKY_STEPS`]); 1 is the finished picture. Only the
/// disc is painted, so clear its box before drawing a step.
pub fn sky(c: &mut Canvas, cx: f32, cy: f32, radius: f32, part: DayPart, step: f32) {
    if !(radius > 1.0 && cx.is_finite() && cy.is_finite()) {
        return;
    }
    let (r, step) = (radius, step.clamp(0.0, 1.0));
    let mut pen = Pen::new(c, sky_rect(cx, cy, r));
    match part {
        DayPart::Night => {
            pen.fill(&Path::circle(cx, cy, r), 0);
            let n = (STARS.len() as f32 * step).ceil() as usize;
            for &(x, y, size) in &STARS[..n] {
                pen.fill(&star(cx + x * r, cy + y * r, size, 0.22), 255);
            }
            pen.fill(&Path::circle(cx + r * 0.56, cy - r * 0.56, r * 0.17), 255);
            pen.fill(&Path::circle(cx + r * 0.5, cy - r * 0.6, r * 0.145), 0);
        }
        DayPart::Evening => {
            pen.fill(&Path::circle(cx, cy, r), 0);
            // White bands across the disc, thinner towards the bottom.
            for i in 0..15 {
                let k = i as f32;
                let y = cy - r + k * r / 7.4 + 4.0 + k * 1.1;
                let h = ((r / 7.4 - 5.0) * (1.0 - k / 17.0)).max(3.0) * step;
                pen.fill(&band(cx, cy, r, y, y + h), 255);
            }
            pen.stroke(&Path::circle(cx, cy, r - 3.0), 6.0, 0, Ends::Sharp, &[]);
        }
        DayPart::Morning => {
            for i in 0..36 {
                let a = i as f32 * 10.0;
                let (w, reach) = if i % 2 == 1 { (1.5, 0.86) } else { (3.0, 1.0) };
                let r1 = r * 0.6;
                let r2 = r1 + (r * reach - r1) * step;
                let at = |deg: f32, r: f32| {
                    let (s, c) = deg.to_radians().sin_cos();
                    (cx + c * r, cy + s * r)
                };
                pen.fill(&Path::poly(&[at(a - w, r1), at(a, r2), at(a + w, r1)]), 0);
            }
            let sun = Path::circle(cx, cy, r * 0.55);
            pen.fill(&sun, 255);
            pen.stroke(&sun, 8.0, 0, Ends::Sharp, &[]);
            pen.stroke(&Path::circle(cx, cy, r * 0.5), 3.0, 0, Ends::Sharp, &[]);
        }
    }
}

/// The part of a disc between two heights.
fn band(cx: f32, cy: f32, r: f32, y0: f32, y1: f32) -> Path {
    let (y0, y1) = (y0.max(cy - r), y1.min(cy + r));
    if y1 <= y0 {
        return Path::new();
    }
    let n = ((y1 - y0) / 1.5).ceil().max(1.0) as usize;
    let side = |k: f32| {
        (0..=n).map(move |i| {
            let i = if k > 0.0 { i } else { n - i };
            let y = y0 + (y1 - y0) * i as f32 / n as f32;
            (cx + k * (r * r - (y - cy).powi(2)).max(0.0).sqrt(), y)
        })
    };
    let pts: Vec<_> = side(1.0).chain(side(-1.0)).collect();
    Path::poly(&pts)
}

/// The box [`sky`] paints in.
pub fn sky_rect(cx: f32, cy: f32, radius: f32) -> Rect {
    let r = radius + 1.0;
    let (x0, y0) = ((cx - r).floor() as i32, (cy - r).floor() as i32);
    let (x1, y1) = ((cx + r).ceil() as i32, (cy + r).ceil() as i32);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Where the pictures of Home go. Texts stand in the column at `text_x`,
/// `text_w` wide: title from `cover.y + 6`, place and button from
/// `cover.y + cover.h - 276`.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeGeo {
    pub cover: Rect,
    /// Centre and radius of the sky.
    pub sky: (f32, f32, f32),
    pub text_x: i32,
    pub text_w: i32,
    /// One for each other book, the first on top.
    pub pile: Vec<Rect>,
}

/// Lays out Home for the books under the lead (at most [`PILE_MAX`]).
pub fn home_geo(others: &[ArtBook]) -> HomeGeo {
    let pile = lay_pile(&others[..others.len().min(PILE_MAX)], TABLE_Y, 540.0);
    let high = pile.len() > 2;
    let top = pile.first().map_or(TABLE_Y, |r| r.y);
    let h = (top - if high { 486 } else { 600 }).clamp(640, 960);
    let w = super::round(h as f32 / 1.4);
    let cover = Rect::new(if high { 150 } else { 110 }, top - h, w, h);
    let text_x = cover.x + w + 64;
    let cx = cover.x as f32 + w as f32 * 0.44;
    let r = (cover.y as f32 - 130.0)
        .min(330.0)
        .min(text_x as f32 - cx - 24.0);
    HomeGeo {
        cover,
        sky: (cx, cover.y as f32 + 34.0, r),
        text_x,
        text_w: 1404 - 64 - text_x,
        pile,
    }
}

/// Sky, cover and pile of Home.
pub fn home_scene(
    c: &mut Canvas,
    fonts: &mut Fonts,
    geo: &HomeGeo,
    lead: &ArtBook,
    others: &[ArtBook],
    part: DayPart,
    step: f32,
) {
    let (cx, cy, r) = geo.sky;
    sky(c, cx, cy, r, part, step);
    draw_cover(c, fonts, lead, geo.cover);
    for (book, r) in others.iter().zip(&geo.pile) {
        draw_spine(c, fonts, book, *r);
    }
}

/// The sky and the empty place of [`first_book_card`].
pub const FIRST_SKY: (f32, f32, f32) = (426.0, 994.0, 300.0);
pub const FIRST_CARD: Rect = Rect::new(164, 1016, 516, 720);

/// Home without any book: sky and the empty place with a plus.
pub fn first_book_card(c: &mut Canvas, part: DayPart, step: f32) {
    let (cx, cy, r) = FIRST_SKY;
    sky(c, cx, cy, r, part, step);
    let mut pen = Pen::fitted(c, FIRST_CARD, 516.0, 720.0);
    let card = Path::rect(4.0, 4.0, 508.0, 716.0);
    pen.fill(&card, 255);
    pen.stroke(&card, 6.0, 0, Ends::Sharp, &[22.0, 16.0]);
    let at = super::raster::Mat::place(182.0, 280.0, 6.4, 6.4);
    pen.with(at, |p| p.s("M12 5v14M5 12h14", 1.6, 0, Ends::RoundCap));
}

/// The whole picture of Rest: night, the cat asleep on the books (the one
/// being read on top), the table. Its one line of text goes at the top.
pub fn rest_scene(c: &mut Canvas, fonts: &mut Fonts, books: &[ArtBook]) {
    let books = &books[..books.len().min(PILE_MAX + 1)];
    let pile = lay_pile(books, 1872 - 60, 620.0);
    let top = pile.first().map_or(1812, |r| r.y);
    sky(c, 702.0, top as f32 - 460.0, 546.0, DayPart::Night, 1.0);
    for (book, r) in books.iter().zip(&pile) {
        draw_spine(c, fonts, book, *r);
    }
    sleeping_cat(c, Rect::new(440, top - 430, 524, 436));
    c.fill_rect(0, 1812, 1404, 60, 0);
}

/// The library cat asleep, 250 x 208 units in `r`.
pub fn sleeping_cat(c: &mut Canvas, r: Rect) {
    let mut p = Pen::fitted(c, r, 250.0, 208.0);
    let mut solid = |d: &str, ends: Ends| {
        let path = Path::svg(d);
        p.fill(&path, 255);
        p.stroke(&path, 5.0, 0, ends, &[]);
    };
    solid(
        "M20 206C4 146 60 98 134 102 210 106 250 152 230 206Z",
        Ends::Sharp,
    );
    solid(
        "M26 190C10 160 34 128 64 132L58 104 84 122 108 108 104 138C122 160 110 196 78 202 \
         56 206 36 204 26 190Z",
        Ends::RoundJoin,
    );
    p.s(
        "M42 160q10 10 20 0M76 160q10 10 20 0",
        4.5,
        0,
        Ends::RoundCap,
    );
    p.d("M65 173h8l-4 5z", 0);
    let tail = "M226 192C200 214 130 212 98 196";
    p.s(tail, 22.0, 0, Ends::RoundCap);
    p.s(tail, 13.0, 255, Ends::RoundCap);
    p.s(
        "M160 104C152 124 154 136 160 148M184 112C176 130 178 142 184 152",
        4.0,
        0,
        Ends::RoundCap,
    );
}

/// The End: evening sky and the cover of the finished book.
pub fn end_scene(c: &mut Canvas, fonts: &mut Fonts, book: &ArtBook) {
    sky(c, 702.0, 550.0, 396.0, DayPart::Evening, 1.0);
    draw_cover(c, fonts, book, Rect::new(467, 330, 470, 658));
}

/// The postcard of Add books and Export: a thick line and a thin one inside
/// it. White within.
pub fn card_frame(c: &mut Canvas, r: Rect) {
    let mut ring = |r: Rect, t: i32| {
        if r.w > 2 * t && r.h > 2 * t {
            c.fill_rect(r.x, r.y, r.w as u32, r.h as u32, 0);
            let (w, h) = (r.w - 2 * t, r.h - 2 * t);
            c.fill_rect(r.x + t, r.y + t, w as u32, h as u32, 255);
        }
    };
    ring(r, 5);
    ring(Rect::new(r.x + 14, r.y + 14, r.w - 28, r.h - 28), 2);
}

/// The stamp with an open book, 234 x 186, its corner at (`x`, `y`). On the
/// card of Add books it goes at 1016, 278.
pub fn stamp(c: &mut Canvas, x: i32, y: i32) {
    let mut p = Pen::fitted(c, Rect::new(x, y, 234, 186), 234.0, 186.0);
    // Half-round bites, 14 along and 11 down.
    let teeth = |n: usize, a: i32, b: i32| {
        let step = format!("l{} {}", 4 * a, 4 * b);
        let bite = format!("{step}a6 6 0 0 0 {} {}", 12 * a, 12 * b);
        bite.repeat(n) + &step
    };
    let edge = format!(
        "M3 3{}{}{}{}z",
        teeth(14, 1, 0),
        teeth(11, 0, 1),
        teeth(14, -1, 0),
        teeth(11, 0, -1)
    );
    let mut shape = |path: Path, fill: u8, width: f32| {
        p.fill(&path, fill);
        if width > 0.0 {
            p.stroke(&path, width, 0, Ends::RoundJoin, &[]);
        }
    };
    shape(Path::svg(&edge), 255, 3.0);
    shape(Path::rect(22.0, 22.0, 190.0, 142.0), 0xdd, 2.0);
    shape(
        Path::svg("M36 58H198V146H126Q117 151 108 146H36Z"),
        0x22,
        3.0,
    );
    shape(
        Path::svg("M42 54H192V140H126L117 145 108 140H42Z"),
        255,
        3.0,
    );
    shape(
        Path::svg(
            "M117 62Q86 44 50 52V132Q86 124 117 138Q148 124 184 132V52Q148 44 117 62ZM117 62V138",
        ),
        255,
        3.0,
    );
    p.s(
        "M62 72h40M62 86h40M62 100h40M132 72h40M132 86h40M132 100h40",
        4.0,
        0,
        Ends::RoundJoin,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sky_follows_the_clock() {
        let at = DayPart::at_hour;
        assert_eq!(at(5), DayPart::Night);
        assert_eq!(at(6), DayPart::Morning);
        assert_eq!(at(16), DayPart::Morning);
        assert_eq!(at(17), DayPart::Evening);
        assert_eq!(at(20), DayPart::Night);
        assert_eq!(at(99), DayPart::Night);
    }

    #[test]
    fn home_leaves_room_for_the_text_with_any_pile() {
        let b = ArtBook {
            title: "Some book",
            thick: 9.0,
            ..Default::default()
        };
        for n in 0..8 {
            let g = home_geo(&vec![b; n]);
            assert_eq!(g.pile.len(), n.min(PILE_MAX));
            assert_eq!(g.cover.y + g.cover.h, g.pile.first().map_or(1736, |r| r.y));
            assert!(g.text_w > 400 && g.text_x + g.text_w == 1340);
            let (cx, cy, r) = g.sky;
            assert!(r > 200.0 && cx - r > 0.0 && cy - r > 130.0, "{g:?}");
        }
    }

    #[test]
    fn a_rising_sky_only_adds_ink_or_light() {
        for part in [DayPart::Morning, DayPart::Evening, DayPart::Night] {
            let mut last = None;
            for step in super::super::moves::SKY_STEPS {
                let mut c = Canvas::new(500, 500);
                sky(&mut c, 250.0, 250.0, 200.0, part, step);
                assert_ne!(last.as_ref(), Some(&c.pixels), "{part:?} {step}");
                last = Some(c.pixels);
            }
        }
        // Off the page or no size: nothing, and no panic.
        let mut c = Canvas::new(50, 50);
        sky(&mut c, 9000.0, 0.0, 100.0, DayPart::Morning, 1.0);
        sky(&mut c, 9.0, f32::NAN, 100.0, DayPart::Evening, 1.0);
        sky(&mut c, 9.0, 9.0, 0.0, DayPart::Night, 1.0);
        assert!(c.pixels.iter().all(|p| *p == 255));
    }
}

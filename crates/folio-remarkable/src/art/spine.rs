//! Book spines: lying in a pile (Home, Rest, Add books) and standing on a
//! shelf (All books). Style, width and place come from the title's seed.

use folio_layout::fonts::has_devanagari;
use folio_layout::{Canvas, Face, Fonts};

use super::cover::look;
use super::raster::{Ends, Path, Pen};
use super::{ellipsis, round, seed, ArtBook, Rect, TABLE_Y};

/// Most books in a pile.
pub const PILE_MAX: usize = 5;
/// Where the title starts, from either end of a lying spine.
const PAD: f32 = 74.0;
const EDGE: f32 = 5.0;

/// Places the books of a pile, first book on top, standing on `base`. The
/// pile is about `max` high at most.
pub fn lay_pile(books: &[ArtBook], base: i32, max: f32) -> Vec<Rect> {
    let natural: Vec<f32> = books
        .iter()
        .map(|b| 94.0 + (b.thick() * 8.0).min(34.0))
        .collect();
    let sum: f32 = natural.iter().sum();
    let mut y = base;
    let mut out: Vec<Rect> = books
        .iter()
        .zip(&natural)
        .rev()
        .map(|(b, &n)| {
            let k = seed(b.title);
            let w = 930 + (k % 6) as i32 * 52;
            let h = round(if sum > max {
                (n * max / sum).max(97.0)
            } else {
                n
            });
            y -= h;
            let shift = ((k >> 6) % 7) as f32 - 3.0;
            Rect::new(round(702.0 - w as f32 / 2.0 + shift * 14.0), y, w, h)
        })
        .collect();
    out.reverse();
    out
}

/// A black edge line inside the shape's own box.
fn edge(pen: &mut Pen, w: f32, h: f32) {
    let path = Path::round_rect(EDGE / 2.0, EDGE / 2.0, w - EDGE, h - EDGE, 7.0);
    pen.stroke(&path, EDGE, 0, Ends::Sharp, &[]);
}

/// Draws a spine lying in `r`: bands at both ends, the title along it, and
/// at the right the note, or the author when there is room.
pub fn draw_spine(c: &mut Canvas, fonts: &mut Fonts, book: &ArtBook, r: Rect) {
    if r.w < 2 * PAD as i32 || r.h < 20 {
        return;
    }
    let (w, h) = (r.w as f32, r.h as f32);
    let tone = look(book.title).1;
    let (g, f) = (tone.ground, tone.figure);
    let hindi = has_devanagari(book.title);
    let mut pen = Pen::fitted(c, r, w, h);
    pen.fill(&Path::round_rect(0.0, 0.0, w, h, 9.0), g);
    match (seed(book.title) >> 3) % 4 {
        0 => {
            for x in [26.0, 36.0, w - 26.0, w - 36.0] {
                pen.fill(&Path::rect(x - 2.0, 0.0, 4.0, h), f);
            }
        }
        1 => {
            pen.fill(&Path::rect(22.0, 0.0, 18.0, h), f);
            pen.fill(&Path::rect(w - 40.0, 0.0, 18.0, h), f);
        }
        2 => {
            for i in 0..(h / 16.0).ceil() as i32 {
                let (y0, y1) = (i * 16, i * 16 + 16);
                let d = format!("M20 {y0}L46 {y1}M{} {y1}L{} {y0}", w - 46.0, w - 20.0);
                pen.s(&d, 4.0, f, Ends::Sharp);
            }
        }
        _ => {
            pen.fill(&Path::circle(36.0, h / 2.0, 11.0), f);
            pen.fill(&Path::circle(w - 36.0, h / 2.0, 11.0), f);
        }
    }
    edge(&mut pen, w, h);
    if g == 0 {
        // A light on the upper edge keeps two black books apart.
        pen.fill(&Path::rect(8.0, 7.0, w - 16.0, 2.0), 255);
    }

    let bold = Face::SerifBold;
    let size = (h * 0.46).min(if hindi { 46.0 } else { 42.0 });
    let title_w = fonts.measure_text(bold, size, book.title);
    let author = match book.note {
        Some(_) => String::new(),
        None => ellipsis(fonts, Face::Serif, 27.0, book.author, 288.0),
    };
    let author_w = fonts.measure_text(Face::Serif, 27.0, &author);
    let with_author = !author.is_empty() && title_w + author_w + 12.0 + PAD * 2.0 + 30.0 < w;
    let room = w
        - PAD * 2.0
        - match book.note {
            Some(_) => 230.0,
            None if with_author => author_w + 42.0,
            None => 0.0,
        };
    let title = ellipsis(fonts, bold, size, book.title, room);
    let (x, y) = (r.x as f32, r.y as f32);
    let base = y + h / 2.0 + size * if hindi { 0.3 } else { 0.34 };
    fonts.draw_text_ink(c, bold, size, x + PAD, base, &title, f);
    if with_author {
        let x = x + w - PAD - author_w;
        fonts.draw_text_ink(c, Face::Serif, 27.0, x, y + h / 2.0 + 9.0, &author, f);
    }
    if let Some(note) = book.note {
        let nw = fonts.measure_text(Face::Sans, 28.0, note);
        let x = x + w - PAD - nw;
        fonts.draw_text_ink(c, Face::Sans, 28.0, x, y + h / 2.0 + 10.0, note, f);
    }
}

/// One book on the table of Add books.
#[derive(Debug, Clone, Copy)]
pub enum Arrival<'a> {
    /// Arrived. Give the book the note "Tap to read".
    Here(ArtBook<'a>),
    /// On its way: `percent` of its spine is black.
    Coming { name: &'a str, percent: u32 },
    /// Not taken, with a few words why.
    Refused { name: &'a str, why: &'a str },
}

impl Arrival<'_> {
    fn title(&self) -> &str {
        match self {
            Arrival::Here(b) => b.title,
            Arrival::Coming { name, .. } | Arrival::Refused { name, .. } => name,
        }
    }
}

/// Places the pile of Add books on the table, first one on top.
pub fn lay_arrivals(list: &[Arrival]) -> Vec<Rect> {
    let n = list.len() as i32;
    list.iter()
        .enumerate()
        .map(|(i, a)| {
            let k = seed(a.title());
            let (w, h) = (1040 + (k % 5) as i32 * 38, 108);
            let x = 702.0 - w as f32 / 2.0 + ((k % 7) as f32 - 3.0) * 8.0;
            Rect::new(round(x), TABLE_Y - (n - i as i32) * h, w, h)
        })
        .collect()
}

/// Draws one book of Add books.
pub fn draw_arrival(c: &mut Canvas, fonts: &mut Fonts, a: &Arrival, r: Rect) {
    let (name, right) = match a {
        Arrival::Here(book) => return draw_spine(c, fonts, book, r),
        Arrival::Coming { name, percent } => (*name, format!("{}%", percent.min(&100))),
        Arrival::Refused { name, why } => (*name, why.to_string()),
    };
    if r.w < 2 * PAD as i32 || r.h < 20 {
        return;
    }
    let (w, h) = (r.w as f32, r.h as f32);
    c.fill_rect(r.x, r.y, r.w as u32, r.h as u32, 255);
    let (x, y) = (r.x as f32, r.y as f32);
    let right = ellipsis(fonts, Face::Sans, 29.0, &right, w * 0.55);
    let right_w = fonts.measure_text(Face::Sans, 29.0, &right);
    let title = ellipsis(fonts, Face::SerifBold, 38.0, name, w - PAD - 90.0 - right_w);
    let (tx, ty) = (x + PAD, y + h / 2.0 + 13.0);
    fonts.draw_text_ink(c, Face::SerifBold, 38.0, tx, ty, &title, 0);
    let (rx, ry) = (x + w - 60.0 - right_w, y + h / 2.0 + 11.0);
    fonts.draw_text_ink(c, Face::Sans, 29.0, rx, ry, &right, 0);
    if let Arrival::Coming { percent, .. } = a {
        // The part that is here turns black, its letters white.
        let done = r.w as i64 * (*percent).min(100) as i64 / 100;
        invert(c, Rect::new(r.x, r.y, done as i32, r.h));
        edge(&mut Pen::fitted(c, r, w, h), w, h);
    } else {
        let mut pen = Pen::fitted(c, r, w, h);
        let path = Path::rect(3.0, 3.0, w - 6.0, h - 6.0);
        pen.stroke(&path, 5.0, 0, Ends::Sharp, &[18.0, 12.0]);
    }
}

fn invert(c: &mut Canvas, r: Rect) {
    let w = c.width as i32;
    let (x0, x1) = (r.x.clamp(0, w), (r.x + r.w).clamp(0, w));
    for y in r.y.max(0)..(r.y + r.h).min(c.height as i32) {
        let row = y as usize * w as usize;
        for p in &mut c.pixels[row + x0 as usize..row + x1 as usize] {
            *p = 255 - *p;
        }
    }
}

/// Width and height of a book standing on a shelf `high` px high.
fn standing_size(b: &ArtBook, high: f32) -> (f32, f32) {
    let k = seed(b.title);
    let w = 14.0 + (k % 5) as f32 * 4.0 + if b.thick() > 2.0 { 8.0 } else { 0.0 };
    (w, high * (0.68 + ((k >> 4) % 6) as f32 * 0.055))
}

/// Width [`draw_shelf_row`] will use.
pub fn shelf_row_width(books: &[ArtBook], max_w: f32) -> f32 {
    let mut x = 0.0;
    for b in books {
        let (w, _) = standing_size(b, 100.0);
        if x + w > max_w {
            break;
        }
        x += w + 3.0;
    }
    x + 4.0
}

/// Books standing side by side in `r`, spines to the front, on its lower
/// edge. Those that do not fit are left out. Returns the width used.
pub fn draw_shelf_row(c: &mut Canvas, books: &[ArtBook], r: Rect) -> f32 {
    let (max_w, high) = (r.w as f32, r.h as f32);
    let used = shelf_row_width(books, max_w);
    // The last book's edge may stand a little past the box.
    let mut pen = Pen::new(c, Rect::new(r.x, r.y, used as i32, r.h));
    pen.mat = super::raster::Mat::place(r.x as f32, r.y as f32, 1.0, 1.0);
    let mut x = 0.0;
    for b in books {
        let (w, h) = standing_size(b, high);
        if x + w > max_w {
            break;
        }
        let tone = look(b.title).1;
        let k = seed(b.title);
        let body = Path::rect(x + 1.5, high - h, w, h);
        pen.fill(&body, tone.ground);
        pen.stroke(&body, 3.0, 0, Ends::Sharp, &[]);
        if !k.is_multiple_of(3) {
            for y in [high - h + 16.0, high - 18.0] {
                pen.fill(&Path::rect(x + 2.0, y - 1.5, w - 2.0, 3.0), tone.figure);
            }
        } else {
            let mut line = Path::new();
            line.move_to((x + w / 2.0 + 1.0, high - h + 22.0));
            line.line_to((x + w / 2.0 + 1.0, high - 26.0));
            let dash = [5.0 + (k % 7) as f32, 4.0];
            pen.stroke(&line, 3.0, tone.figure, Ends::Sharp, &dash);
        }
        x += w + 3.0;
    }
    used
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(title: &str) -> ArtBook<'_> {
        ArtBook {
            title,
            author: "Somebody",
            ..Default::default()
        }
    }

    #[test]
    fn a_pile_stands_on_its_base_and_keeps_its_height() {
        let titles = ["One", "Two", "मनू बाबा", "Four", "Five", "Six"];
        let books: Vec<ArtBook> = titles.iter().map(|t| book(t)).collect();
        for n in 0..=6 {
            let r = lay_pile(&books[..n], 1736, 540.0);
            assert_eq!(r.len(), n);
            let mut y = 1736;
            for r in r.iter().rev() {
                assert_eq!(r.y + r.h, y, "no gaps");
                assert!(r.h >= 94 && r.x > 0 && r.x + r.w < 1404);
                y = r.y;
            }
            assert!(1736 - y <= 97 * n as i32 + 60);
        }
    }

    #[test]
    fn progress_turns_the_spine_black() {
        let mut f = Fonts::new();
        let r = Rect::new(10, 10, 1000, 108);
        let ink = |f: &mut Fonts, percent| {
            let mut c = Canvas::new(1020, 130);
            let a = Arrival::Coming {
                name: "Heidi",
                percent,
            };
            draw_arrival(&mut c, f, &a, r);
            c.pixels.iter().filter(|p| **p < 128).count()
        };
        let (a, b, d) = (ink(&mut f, 0), ink(&mut f, 60), ink(&mut f, 100));
        assert!(a < 14_000, "{a}");
        assert!((60_000..72_000).contains(&b), "{b}");
        assert!(d > 98_000, "{d}");
        assert_eq!(d, ink(&mut f, 250), "never past the end");
    }

    #[test]
    fn odd_sizes_and_texts_do_not_panic() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(300, 200);
        let long = "A very long title that goes on ".repeat(20);
        for r in [
            Rect::new(-500, -20, 1000, 108),
            Rect::new(0, 0, 100, 10),
            Rect::new(10, 10, 200, 60),
        ] {
            for t in ["", long.as_str(), "ईदगाह"] {
                let b = ArtBook {
                    title: t,
                    author: &long,
                    ..Default::default()
                };
                draw_spine(&mut c, &mut f, &b, r);
                let why = long.as_str();
                draw_arrival(&mut c, &mut f, &Arrival::Refused { name: t, why }, r);
                draw_shelf_row(&mut c, &[b, b, b], r);
            }
        }
        assert_eq!(shelf_row_width(&[], 640.0), 4.0);
    }
}

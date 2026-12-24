//! Covers made in code for books without a picture.
//!
//! The title sits in the top 170 of 420 units on plain ground; a drawing
//! fills the rest. Some words in a title pick a drawing that suits it (a
//! clock for "time", sums for "worksheet"); every other title gets one from
//! the general pool by its [`seed`].

use folio_layout::fonts::has_devanagari;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::raster::{Ends, Mat, Path, Pen};
use super::{ellipsis, is_mark, seed, ArtBook, Rect};

/// Cover units.
const UW: f32 = 300.0;
const UH: f32 = 420.0;
/// Lower edge of the plain title area, in units.
const TITLE_H: f32 = 170.0;
/// Room for the title.
const TITLE_X: f32 = 22.0;
const TITLE_W: f32 = 256.0;

/// Ground, ink of the figure, and the one gray between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tone {
    pub ground: u8,
    pub figure: u8,
    pub mid: u8,
}

const fn tone(ground: u8, figure: u8, mid: u8) -> Tone {
    Tone {
        ground,
        figure,
        mid,
    }
}

const TONES: [Tone; 6] = [
    tone(0, 255, 0x8a),
    tone(255, 0, 0x9a),
    tone(0xd4, 0, 255),
    tone(0, 255, 0x8a),
    tone(255, 0, 0xc4),
    tone(0x4a, 255, 0xbd),
];

/// The drawings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Drawing {
    // General, in any tone.
    Rainbow,
    Waves,
    Mountains,
    Arches,
    Leaf,
    Sunburst,
    Zigzag,
    // General, each in its own tone.
    Spiral,
    Clock,
    Weave,
    Boat,
    Tides,
    // Only for titles that name them.
    Rabbit,
    Whale,
    Prince,
    Mosque,
    Sums,
}

impl Drawing {
    pub const ALL: [Drawing; 17] = [
        Drawing::Rainbow,
        Drawing::Waves,
        Drawing::Mountains,
        Drawing::Arches,
        Drawing::Leaf,
        Drawing::Sunburst,
        Drawing::Zigzag,
        Drawing::Spiral,
        Drawing::Clock,
        Drawing::Weave,
        Drawing::Boat,
        Drawing::Tides,
        Drawing::Rabbit,
        Drawing::Whale,
        Drawing::Prince,
        Drawing::Mosque,
        Drawing::Sums,
    ];

    /// The tone a drawing insists on.
    fn own_tone(self) -> Option<Tone> {
        use Drawing::*;
        match self {
            Spiral | Rabbit | Whale | Tides => Some(tone(255, 0, 0x9a)),
            Weave => Some(tone(255, 0, 0xc4)),
            Sums => Some(tone(255, 0, 0x9a)),
            Clock | Boat | Mosque => Some(tone(0, 255, 0x8a)),
            Prince => Some(tone(0xd4, 0, 255)),
            _ => None,
        }
    }
}

/// Words that pick a drawing. A star matches any ending.
const WORDS: [(Drawing, &str); 9] = [
    (
        Drawing::Sums,
        "worksheet worksheets math maths mathematics arithmetic algebra sums गणित* अंकगणित* कार्यपत्र*",
    ),
    (Drawing::Rabbit, "alice alice’s wonderland rabbit rabbits"),
    (Drawing::Whale, "whale whales moby sea seas ocean oceans समुद्र* सागर"),
    (Drawing::Prince, "prince princess राजकुमार* राजपुत्र*"),
    (Drawing::Mosque, "eid mosque mosques ramadan ramzan ईद* मस्जिद* मशीद*"),
    (Drawing::Weave, "weaver weavers weaving cloth मनू"),
    (Drawing::Boat, "boat boats ship ships होडी नाव नौका"),
    (Drawing::Tides, "tide tides"),
    (Drawing::Clock, "time clock clocks hours समय घड़ी घड्याळ"),
];

/// Drawings any title may get. The first seven also come in the tones.
const POOL: [Drawing; 12] = [
    Drawing::Rainbow,
    Drawing::Waves,
    Drawing::Mountains,
    Drawing::Arches,
    Drawing::Leaf,
    Drawing::Sunburst,
    Drawing::Zigzag,
    Drawing::Spiral,
    Drawing::Clock,
    Drawing::Weave,
    Drawing::Boat,
    Drawing::Tides,
];

/// The drawing and tone of a title. The spine uses the same tone.
pub fn look(title: &str) -> (Drawing, Tone) {
    let h = seed(title);
    let drawing = by_word(title).unwrap_or_else(|| {
        // One book in four gets one of the last five, the others one of the
        // first seven, picked as in the prototype.
        match (((h ^ (h >> 15)).wrapping_mul(SALT) >> 16) % 20) as usize {
            n @ 0..5 => POOL[7 + n],
            _ => POOL[(h >> 5) as usize % 7],
        }
    });
    let tone = drawing.own_tone().unwrap_or(TONES[h as usize % 6]);
    (drawing, tone)
}

/// Any odd number would do. This one lets every sample book of the prototype
/// keep the cover it has there, so the two can be compared.
const SALT: u32 = 0x8b2e_229f;

fn by_word(title: &str) -> Option<Drawing> {
    let low = title.to_lowercase();
    let words: Vec<&str> = low
        .split(|c: char| {
            c.is_whitespace() || c.is_ascii_punctuation() || matches!(c, '–' | '—' | '“' | '”')
        })
        .filter(|w| !w.is_empty())
        .collect();
    WORDS.iter().find_map(|(drawing, list)| {
        let hit = list.split(' ').any(|k| match k.strip_suffix('*') {
            Some(start) => words.iter().any(|w| w.starts_with(start)),
            None => words.contains(&k),
        });
        hit.then_some(*drawing)
    })
}

/// Draws the cover of `book` in `r` and returns the part it covers: all of
/// `r` for a made cover, less for a picture of another shape (it stands on
/// the lower edge, centred).
pub fn draw_cover(c: &mut Canvas, fonts: &mut Fonts, book: &ArtBook, r: Rect) -> Rect {
    if r.w <= 0 || r.h <= 0 {
        return Rect::new(r.x, r.y, 0, 0);
    }
    match book.photo.filter(|p| p.w > 0 && p.h > 0 && p.pixels.len() >= (p.w * p.h) as usize) {
        Some(p) => draw_photo(c, p, r),
        None => {
            let (drawing, tone) = look(book.title);
            draw_made(c, fonts, book.title, book.author, drawing, tone, r);
            r
        }
    }
}

/// Where a picture of `w` x `h` goes in the box `r`: whole box when it was
/// prepared for it, else fitted, on the lower edge.
pub fn photo_rect(w: u32, h: u32, r: Rect) -> Rect {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let k = (r.w as f32 / w).min(r.h as f32 / h);
    let near = |a: f32, b: i32| (a * k - b as f32).abs() < 2.0;
    let pw = if near(w, r.w) { r.w } else { (w * k) as i32 }.max(1);
    let ph = if near(h, r.h) { r.h } else { (h * k) as i32 }.max(1);
    Rect::new(r.x + (r.w - pw) / 2, r.y + r.h - ph, pw, ph)
}

fn draw_photo(c: &mut Canvas, p: &GrayImage, r: Rect) -> Rect {
    let at = photo_rect(p.w, p.h, r);
    let (cw, ch) = (c.width as i32, c.height as i32);
    let cols: Vec<(usize, usize)> = (at.x.max(0)..(at.x + at.w).min(cw))
        .map(|x| {
            let sx = (x - at.x) as u64 * p.w as u64 / at.w as u64;
            (x as usize, sx as usize)
        })
        .collect();
    for y in at.y.max(0)..(at.y + at.h).min(ch) {
        let sy = ((y - at.y) as u64 * p.h as u64 / at.h as u64) as usize;
        let src = &p.pixels[sy * p.w as usize..][..p.w as usize];
        let dst = &mut c.pixels[y as usize * cw as usize..][..cw as usize];
        if at.w == p.w as i32 {
            if let (Some(a), Some(b)) = (cols.first(), cols.last()) {
                dst[a.0..=b.0].copy_from_slice(&src[a.1..=b.1]);
            }
        } else {
            for &(x, sx) in &cols {
                dst[x] = src[sx];
            }
        }
    }
    frame(c, at);
    at
}

/// The black edge of every cover, 3 px or a little more.
fn frame(c: &mut Canvas, r: Rect) {
    let mut pen = Pen::fitted(c, r, UW, UH);
    let width = (900.0 / r.w as f32).max(3.0);
    pen.stroke(
        &Path::rect(1.5, 1.5, 297.0, 417.0),
        width,
        0,
        Ends::Sharp,
        &[],
    );
}

/// A made cover with a given drawing and tone.
pub fn draw_made(
    c: &mut Canvas,
    fonts: &mut Fonts,
    title: &str,
    author: &str,
    drawing: Drawing,
    tone: Tone,
    r: Rect,
) {
    let (sx, sy) = (r.w as f32 / UW, r.h as f32 / UH);
    c.fill_rect(r.x, r.y, r.w as u32, r.h as u32, tone.ground);
    // The drawing never shows above the title area: do not draw it there.
    let top = (TITLE_H * sy) as i32;
    let mut pen = Pen::new(c, Rect::new(r.x, r.y + top, r.w, r.h - top));
    pen.mat = Mat::place(r.x as f32, r.y as f32, sx, sy);
    draw_art(&mut pen, drawing, tone);
    pen.fill(&Path::rect(0.0, 0.0, UW, TITLE_H), tone.ground);

    let hindi = has_devanagari(title);
    let (size, lh, lines) = title_lines(fonts, title);
    let first = 24.0 + size * if hindi { 0.98 } else { 0.82 };
    let x = r.x as f32 + TITLE_X * sx;
    for (i, line) in lines.iter().enumerate() {
        let y = r.y as f32 + (first + i as f32 * lh) * sy;
        fonts.draw_text_ink(c, Face::SerifBold, size * sx, x, y, line, tone.figure);
    }
    if r.w >= 300 && !author.is_empty() {
        let size = if hindi { 20.0 } else { 18.0 };
        let s = ellipsis(fonts, Face::Serif, size, author, TITLE_W);
        let y = r.y as f32 + 156.0 * sy;
        fonts.draw_text_ink(c, Face::Serif, size * sx, x, y, &s, tone.figure);
    }
    frame(c, r);
}

/// Title size, line height and lines, in cover units: the largest size
/// whose lines fit the title area. A title too long for the smallest size
/// ends in an ellipsis; a word too long for a line is broken there.
fn title_lines(fonts: &mut Fonts, title: &str) -> (f32, f32, Vec<String>) {
    let title = title.trim();
    let hindi = has_devanagari(title);
    let (sizes, line, room): (&[f32], f32, f32) = if hindi {
        (&[62., 56., 48., 42., 36., 31., 27.], 1.34, 112.0)
    } else {
        (&[50., 46., 42., 38., 35., 32., 29., 26., 23.], 1.08, 110.0)
    };
    // Widths grow with the size: measure each word once.
    let words: Vec<(&str, f32)> = title
        .split_whitespace()
        .map(|w| (w, fonts.measure_text(Face::SerifBold, 100.0, w) / 100.0))
        .collect();
    let space = fonts.measure_text(Face::SerifBold, 100.0, " ") / 100.0;
    let widest = words.iter().fold(0.0f32, |a, w| a.max(w.1));
    let count = |size: f32| {
        let (mut n, mut x) = (1, 0.0);
        for (i, w) in words.iter().enumerate() {
            let next = if i == 0 { w.1 } else { x + space + w.1 };
            if i > 0 && next * size > TITLE_W {
                n += 1;
                x = w.1;
            } else {
                x = next;
            }
        }
        n
    };
    let fits = |s: f32| widest * s <= TITLE_W && count(s) as f32 * s * line <= room;
    let last = sizes[sizes.len() - 1];
    let size = sizes.iter().copied().find(|&s| fits(s)).unwrap_or(last);
    let most = (room / (size * line)) as usize;

    let face = Face::SerifBold;
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut rest: std::collections::VecDeque<String> =
        words.iter().map(|w| w.0.to_string()).collect();
    while let Some(word) = rest.pop_front() {
        let next = if cur.is_empty() {
            word.clone()
        } else {
            format!("{cur} {word}")
        };
        if fonts.measure_text(face, size, &next) <= TITLE_W {
            cur = next;
            continue;
        }
        if lines.len() + 1 == most {
            // No room below: the last line takes what it can.
            lines.push(ellipsis(fonts, face, size, &next, TITLE_W));
            return (size, size * line, lines);
        }
        if cur.is_empty() {
            let cut = word_cut(fonts, face, size, &word);
            rest.push_front(word[cut..].to_string());
            lines.push(word[..cut].to_string());
        } else {
            lines.push(std::mem::take(&mut cur));
            rest.push_front(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    (size, size * line, lines)
}

/// Byte place where a word wider than the line is broken: after a mark such
/// as `_` or `-` when there is one, else between letters. Never 0.
fn word_cut(fonts: &mut Fonts, face: Face, size: f32, word: &str) -> usize {
    let adv = fonts.byte_advances(face, size, word);
    let mut x = 0.0;
    let (mut letter, mut mark) = (0, 0);
    let mut before = ' ';
    for (i, ch) in word.char_indices() {
        if i > 0 && !is_mark(ch) && !matches!(before as u32, 0x094D | 0x200D) {
            if letter > 0 && x > TITLE_W {
                break;
            }
            if x <= TITLE_W || letter == 0 {
                letter = i;
            }
            if x <= TITLE_W && matches!(before, '_' | '-' | '.' | '/') {
                mark = i;
            }
        }
        x += adv[i..i + ch.len_utf8()].iter().sum::<f32>();
        before = ch;
    }
    match (mark, letter) {
        (0, 0) => word.len(),
        (0, n) => n,
        (n, _) => n,
    }
}

/// A wavy line across the whole cover.
fn wavy(p: &mut Pen, y: f32, a: f32, w: f32, ink: u8, width: f32, phase: f32) {
    let mut d = format!("M{} {y}", phase - 60.0);
    for _ in 0..(440.0 / w).ceil() as usize + 1 {
        d += &format!("q{} {} {} 0t{} 0", w / 4.0, -a, w / 2.0, w / 2.0);
    }
    p.s(&d, width, ink, Ends::Sharp);
}

/// The drawing itself, in cover units, on ground that is already there.
fn draw_art(p: &mut Pen, drawing: Drawing, t: Tone) {
    let (g, f, m) = (t.ground, t.figure, t.mid);
    match drawing {
        Drawing::Rainbow => {
            for i in 0..9 {
                let ink = match (i % 2, i % 4) {
                    (1, _) => g,
                    (_, 0) => f,
                    _ => m,
                };
                p.fill(&Path::circle(150.0, 420.0, 250.0 - i as f32 * 26.0), ink);
            }
        }
        Drawing::Waves => {
            for i in 0..9 {
                let (ink, width) = if i % 3 == 1 { (m, 7.0) } else { (f, 14.0) };
                let k = i as f32;
                wavy(p, 196.0 + k * 28.0, 26.0, 86.0, ink, width, k * 9.0);
            }
        }
        Drawing::Mountains => {
            p.fill(&Path::circle(212.0, 222.0, 44.0), f);
            p.d("M-10 420V326L78 222 150 312 206 262 310 360V420Z", m);
            p.d("M-10 420V392L72 326 164 402 238 340 310 388V420Z", f);
        }
        Drawing::Arches => {
            for i in 0..20 {
                let (col, row) = (i % 5, i / 5);
                let (x, y) = (col as f32 * 60.0, 176.0 + row as f32 * 61.0);
                if (i + row) % 2 == 1 {
                    let ink = if i % 3 != 0 { f } else { m };
                    let (y0, y1, x1) = (y + 61.0, y + 30.0, x + 60.0);
                    p.d(&format!("M{x} {y0}V{y1}A30 30 0 0 1 {x1} {y1}V{y0}Z"), ink);
                } else {
                    let ring = Path::circle(x + 30.0, y + 31.0, 14.0);
                    p.stroke(&ring, 6.0, f, Ends::Sharp, &[]);
                }
            }
        }
        Drawing::Leaf => {
            p.s("M150 430V196", 7.0, f, Ends::Sharp);
            for i in 0..5 {
                let (y, w) = (404.0 - i as f32 * 46.0, 112.0 - i as f32 * 14.0);
                let (a, b) = if i % 2 == 1 { (m, f) } else { (f, m) };
                let k = w * 0.45;
                p.d(
                    &format!("M150 {y}q{k} -66 {w} -52 -14 52 {} 52z", -w),
                    a,
                );
                p.d(
                    &format!("M150 {}q{} -66 {} -52 14 52 {w} 52z", y - 18.0, -k, -w),
                    b,
                );
            }
        }
        Drawing::Sunburst => {
            for i in 0..24 {
                let ray = |deg: f32| {
                    let (s, c) = deg.to_radians().sin_cos();
                    (150.0 + c * 330.0, 300.0 + s * 330.0)
                };
                let a = i as f32 * 15.0;
                let ink = if i % 2 == 1 { f } else { m };
                p.fill(&Path::poly(&[(150.0, 300.0), ray(a), ray(a + 7.5)]), ink);
            }
            p.fill(&Path::circle(150.0, 300.0, 52.0), g);
            p.fill(&Path::circle(150.0, 300.0, 38.0), f);
        }
        Drawing::Zigzag => {
            for i in 0..40 {
                let (col, row) = (i % 8, i / 8);
                let (x, y) = (col as f32 * 42.0 - 12.0, 176.0 + row as f32 * 50.0);
                match (i * 7 + row * 3) % 5 {
                    0 | 1 => p.s(
                        &format!("M{x} {}L{} {y}", y + 44.0, x + 38.0),
                        9.0,
                        f,
                        Ends::Sharp,
                    ),
                    2 | 3 => p.s(
                        &format!("M{x} {y}L{} {}", x + 38.0, y + 44.0),
                        9.0,
                        f,
                        Ends::Sharp,
                    ),
                    _ => p.fill(&Path::circle(x + 19.0, y + 22.0, 11.0), m),
                }
            }
        }
        Drawing::Spiral => spiral(p),
        Drawing::Rabbit => {
            spiral(p);
            rabbit(p);
        }
        Drawing::Clock => clock(p, f, m),
        Drawing::Weave => {
            for row in 0..6 {
                for col in 0..8 {
                    let (x, y) = (col as f32 * 40.0 - 8.0, 190.0 + row as f32 * 40.0);
                    if (row + col) % 2 == 1 {
                        p.fill(&Path::rect(x, y + 3.0, 40.0, 30.0), f);
                        let d = format!("M{x} {}h40M{x} {}h40", y + 13.0, y + 23.0);
                        p.s(&d, 3.0, g, Ends::Sharp);
                    } else {
                        let cell = Path::rect(x + 3.0, y - 4.0, 30.0, 46.0);
                        p.fill(&cell, m);
                        p.stroke(&cell, 5.0, f, Ends::Sharp, &[]);
                    }
                }
            }
            p.fill(&Path::rect(0.0, 176.0, 300.0, 12.0), f);
        }
        Drawing::Boat => {
            p.d("M56 268C80 356 220 356 244 268 212 306 88 306 56 268Z", f);
            p.s("M150 292V196", 7.0, f, Ends::Sharp);
            p.d("M158 200V276H222Z", f);
            p.d("M142 214V276H92Z", m);
            for i in 0..4 {
                let k = i as f32;
                let ink = if i % 2 == 1 { m } else { f };
                wavy(p, 350.0 + k * 22.0, 14.0, 66.0, ink, 8.0, k * 15.0);
            }
            for (x, y) in [(40.0, 210.0), (262.0, 196.0), (70.0, 176.0), (232.0, 240.0)] {
                p.fill(&star(x, y, 11.0, 3.0 / 11.0), f);
            }
        }
        Drawing::Tides => {
            for i in 0..18 {
                let k = i as f32;
                let mut d = format!("M{} {}", -10.0 - k * 6.0, 206.0 + k * 13.0);
                for _ in 0..5 {
                    d += &format!("q28 {} 56 0t56 0", -34.0 + k * 1.4);
                }
                p.s(&d, 1.5 + k * 0.45, f, Ends::Sharp);
            }
        }
        Drawing::Whale => {
            p.d(
                "M132 420C140 350 142 316 128 286 96 292 44 276 18 214 62 226 118 224 150 262 \
                 182 224 238 226 282 214 256 276 204 292 172 286 158 316 160 350 168 420Z",
                f,
            );
            for i in 0..5 {
                let k = i as f32;
                let ink = if i % 2 == 1 { g } else { f };
                wavy(p, 352.0 + k * 17.0, 13.0, 70.0, ink, 9.0, k * 17.0);
            }
        }
        Drawing::Prince => {
            for i in 0..16 {
                let (s, c) = (180.0 + i as f32 * 12.0).to_radians().sin_cos();
                let mut ray = Path::new();
                ray.move_to((150.0, 420.0));
                ray.line_to((150.0 + c * 330.0, 420.0 + s * 330.0));
                let width = if i % 2 == 1 { 8.0 } else { 16.0 };
                p.stroke(&ray, width, m, Ends::Sharp, &[]);
            }
            p.d("M116 420V372H184V420ZM106 372V356H194V372Z", f);
            p.d(
                "M128 356L134 284 118 296 112 286 136 256H164L190 292 180 300 166 284 172 356Z",
                f,
            );
            p.fill(&Path::circle(150.0, 238.0, 19.0), f);
            p.d(
                "M132 226L130 206 141 216 150 202 159 216 170 206 168 226Z",
                f,
            );
            p.s("M188 296L206 250", 7.0, f, Ends::Sharp);
            for (x, y, k) in [(74.0, 226.0, 0.72), (246.0, 196.0, 0.42)] {
                p.with(Mat::place(x, y, k, k), |p| {
                    p.d(
                        "M0 0C-14 -10 -40 -22 -66 -18 -48 -12 -34 0 -24 10 -34 16 -52 22 -70 40 \
                         -50 36 -36 30 -20 24 -8 32 10 30 22 16L36 14 24 6C18 -2 8 -4 0 0Z\
                         M-8 4C-2 -20 14 -42 40 -52 34 -34 24 -12 10 6Z",
                        f,
                    )
                });
            }
        }
        Drawing::Mosque => {
            p.fill(&Path::circle(222.0, 206.0, 34.0), f);
            p.fill(&Path::circle(236.0, 196.0, 31.0), g);
            p.with(Mat::place(56.0, 24.0, 0.8, 0.8), |p| {
                p.d(
                    "M196 172l4 11 11 1-9 7 3 11-9-6-10 6 3-11-9-7 11-1z",
                    f,
                )
            });
            p.d(
                "M0 420V356H30V262H24V252H31L42 222 53 252H60V262H54V356H92C84 316 108 292 150 262 \
                 192 292 216 316 208 356H246V262H240V252H247L258 222 269 252H276V262H270V356H300V420Z",
                f,
            );
            p.s("M150 262V240", 5.0, f, Ends::Sharp);
            p.d(
                "M128 420V384A22 24 0 0 1 172 384V420ZM86 420V390A12 14 0 0 1 110 390V420Z\
                 M190 420V390A12 14 0 0 1 214 390V420Z",
                g,
            );
            for i in 0..5i32 {
                let d = format!("M{} {}V352", 112 + i * 19, 330 + (i - 2).abs() * 6);
                p.s(&d, 3.0, g, Ends::Sharp);
            }
        }
        Drawing::Sums => {
            for i in 0..9 {
                p.s(&format!("M0 {}H300", 190 + i * 27), 2.0, m, Ends::Sharp);
            }
            p.s("M34 172V420", 3.0, m, Ends::Sharp);
            p.s(
                "M98 202V262M68 232H128M190 232H250M76 318L120 362M120 318L76 362M190 340H250",
                15.0,
                f,
                Ends::RoundCap,
            );
            p.fill(&Path::circle(220.0, 314.0, 10.0), f);
            p.fill(&Path::circle(220.0, 366.0, 10.0), f);
        }
    }
}

/// A star of four points; `waist` is the inner radius in parts of `r`.
pub(super) fn star(x: f32, y: f32, r: f32, waist: f32) -> Path {
    let k = r * waist;
    Path::poly(&[
        (x, y - r),
        (x + k, y - k),
        (x + r, y),
        (x + k, y + k),
        (x, y + r),
        (x - k, y + k),
        (x - r, y),
        (x - k, y - k),
    ])
}

fn spiral(p: &mut Pen) {
    for i in 0..13 {
        let k = (1.0 - i as f32 / 13.0).powf(1.25);
        let (x, y) = (
            150.0 + (i as f32 * 0.55).sin() * 16.0,
            296.0 + i as f32 * 3.4,
        );
        let ink = if i % 2 == 1 { 255 } else { 0 };
        p.fill(&Path::ellipse(x, y, 204.0 * k, 158.0 * k), ink);
    }
}

fn rabbit(p: &mut Pen) {
    let place = Mat::place(150.0, 268.0, 1.0, 1.0).of(Mat::rotate(-14.0));
    p.with(place, |p| {
        let both = |p: &mut Pen, path: &Path| {
            p.fill(path, 255);
            p.stroke(path, 5.0, 0, Ends::Sharp, &[]);
        };
        // The ears are open below, so their outline is too.
        both(
            p,
            &Path::svg(
                "M-13 -30C-30 -74 -22 -92 -14 -92 -4 -92 -2 -62 -3 -36\
                 M5 -36C8 -78 22 -92 28 -86 36 -78 24 -50 14 -30",
            ),
        );
        both(p, &Path::ellipse(0.0, -14.0, 25.0, 24.0));
        p.fill(&Path::circle(-8.0, -18.0, 3.6), 0);
        p.fill(&Path::circle(10.0, -18.0, 3.6), 0);
        p.s("M-4 -7L0 -3 5 -7M0 -3V2", 3.0, 0, Ends::Sharp);
        let coat = Path::svg("M-20 8L0 18 20 8 26 58H-26Z");
        p.fill(&coat, 0);
        p.stroke(&coat, 4.0, 255, Ends::Sharp, &[]);
        both(p, &Path::circle(30.0, 40.0, 13.0));
        p.s("M30 33V41H36", 3.0, 0, Ends::Sharp);
    });
}

fn clock(p: &mut Pen, f: u8, m: u8) {
    let (cx, cy) = (150.0, 290.0);
    for i in 0..60 {
        let (s, c) = (i as f32 * 6.0).to_radians().sin_cos();
        let (r, width) = if i % 5 != 0 { (118.0, 3.0) } else { (104.0, 8.0) };
        let mut tick = Path::new();
        tick.move_to((cx + c * r, cy + s * r));
        tick.line_to((cx + c * 128.0, cy + s * 128.0));
        p.stroke(&tick, width, f, Ends::Sharp, &[]);
    }
    for (i, (len, turn)) in [(300.0, 20.0), (190.0, 140.0), (250.0, 250.0), (60.0, 80.0)]
        .into_iter()
        .enumerate()
    {
        let ink = if i % 2 == 1 { m } else { f };
        p.with(Mat::place(cx, cy, 1.0, 1.0).of(Mat::rotate(turn)), |p| {
            let ring = Path::circle(0.0, 0.0, 84.0 - i as f32 * 18.0);
            p.stroke(&ring, 6.0, ink, Ends::Sharp, &[len, 400.0]);
        });
    }
    p.s("M150 290L150 196M150 290L222 330", 10.0, f, Ends::RoundCap);
    p.fill(&Path::circle(cx, cy, 13.0), f);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_titles_get_the_prototype_drawings() {
        for (title, want) in [
            ("Alice’s Adventures in Wonderland", Drawing::Rabbit),
            ("The Time Machine", Drawing::Clock),
            ("ईदगाह", Drawing::Mosque),
            ("मनू बाबा", Drawing::Weave),
            ("The Happy Prince and Other Tales", Drawing::Prince),
            ("Moby-Dick; or, The Whale", Drawing::Whale),
            ("चांदोबाची होडी", Drawing::Boat),
            ("Reading a Tide Table", Drawing::Tides),
            ("Maths Worksheet 4", Drawing::Sums),
            // By seed.
            ("Treasure Island", Drawing::Zigzag),
            ("A Tale of Two Cities", Drawing::Mountains),
            ("The Wind in the Willows", Drawing::Rainbow),
            ("Just So Stories", Drawing::Waves),
            ("The Jungle Book", Drawing::Waves),
            ("Kabuliwala and Other Stories", Drawing::Arches),
        ] {
            assert_eq!(look(title).0, want, "{title}");
        }
    }

    #[test]
    fn every_general_drawing_and_tone_is_used() {
        let mut seen = std::collections::HashMap::new();
        for i in 0..600 {
            let (d, t) = look(&format!("Volume {i} of many"));
            *seen.entry(d).or_insert(0) += 1;
            assert!(TONES.contains(&t) || d.own_tone() == Some(t));
        }
        for d in POOL {
            assert!(seen.get(&d).is_some_and(|n| *n > 10), "{d:?} {seen:?}");
        }
        // A special drawing needs its word.
        assert_eq!(seen.len(), POOL.len(), "{seen:?}");
    }

    #[test]
    fn titles_shrink_then_end_in_an_ellipsis() {
        let mut f = Fonts::new();
        let mut check = |t: &str| {
            let (size, lh, l) = title_lines(&mut f, t);
            assert!(l.len() as f32 * lh <= 112.0, "{t}: {l:?}");
            for line in &l {
                let w = f.measure_text(Face::SerifBold, size, line);
                assert!(w <= TITLE_W + 0.1, "{t}: {line} {w}");
            }
            (size, l)
        };
        assert_eq!(check("Emma"), (50.0, vec!["Emma".into()]));
        assert_eq!(check("ईदगाह").0, 62.0);
        let (size, l) = check(
            "The Life and Strange Surprizing Adventures of Robinson Crusoe, of York, Mariner, \
             Who lived Eight and Twenty Years all alone in an un-inhabited Island",
        );
        assert_eq!(size, 23.0);
        assert!(l.last().unwrap().ends_with('…'));
        // A file name: one long word, broken at its marks, nothing lost.
        let name = "chapter_07_photosynthesis_and_respiration_notes";
        assert_eq!(check(name).1.concat(), name);
        let (_, l) = check(&"x".repeat(400));
        assert!(l.last().unwrap().ends_with('…'));
        check("विद्यार्थ्यांच्या जीवनातील अत्यंत महत्त्वाचे प्रसंग आणि त्यांचे परिणाम यांचा विस्तृत अभ्यास");
        check("");
        check("  ");
    }

    #[test]
    fn covers_stay_in_their_box_at_any_size() {
        let mut f = Fonts::new();
        for d in Drawing::ALL {
            for (w, h) in [(1, 1), (40, 56), (212, 297), (301, 417)] {
                let mut c = Canvas::new(400, 460);
                let r = Rect::new(20, 30, w, h);
                draw_made(&mut c, &mut f, "", "", d, tone(255, 0, 99), r);
                for (i, &p) in c.pixels.iter().enumerate() {
                    let (x, y) = ((i % 400) as i32, (i / 400) as i32);
                    assert!(p == 255 || r.contains(x, y), "{d:?} {w}x{h} at {x},{y}");
                }
            }
        }
        // Partly or wholly off the page: no panic.
        let mut c = Canvas::new(100, 100);
        let book = ArtBook {
            title: "Off the page",
            ..Default::default()
        };
        for r in [
            Rect::new(-50, -50, 120, 168),
            Rect::new(500, 500, 120, 168),
            Rect::new(0, 0, 0, -4),
        ] {
            draw_cover(&mut c, &mut f, &book, r);
        }
    }

    #[test]
    fn a_picture_fills_its_box_or_stands_on_the_edge() {
        let mut f = Fonts::new();
        let img = |w: u32, h: u32| GrayImage {
            w,
            h,
            pixels: vec![100; (w * h) as usize],
        };
        let r = Rect::new(10, 10, 212, 297);
        let mut draw = |p: &GrayImage| {
            let mut c = Canvas::new(300, 340);
            let book = ArtBook {
                title: "T",
                photo: Some(p),
                ..Default::default()
            };
            let at = draw_cover(&mut c, &mut f, &book, r);
            (at, c)
        };
        let (at, c) = draw(&img(212, 297));
        assert_eq!(at, r);
        assert_eq!(c.pixels[100 * 300 + 100], 100);
        assert_eq!(c.pixels[10 * 300 + 100], 0, "black edge");
        let (at, c) = draw(&img(212, 150));
        assert_eq!(at, Rect::new(10, 157, 212, 150));
        assert_eq!(c.pixels[100 * 300 + 100], 255);
        // Junk pictures fall back to the made cover.
        let mut bad = img(212, 297);
        bad.pixels.clear();
        assert_eq!(draw(&bad).0, r);
    }
}

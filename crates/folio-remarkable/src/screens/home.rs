//! Home: a morning/night scene banner, the current book with its
//! cover, title, progress and a large Continue button, a shelf of
//! up to five other books standing on a thick line, and the bottom
//! button row (Close, All books, Add books). With no books at all,
//! the same page offers Add books and All books.
//!
//! The scene is chosen from the hour when Home is drawn (morning
//! 06:00-17:59 local time, night otherwise); Home is never redrawn
//! just because the hour changes. Books without a cover get a
//! generated one (black frame, white arch, title, lotus).

use std::sync::OnceLock;

use folio_layout::fonts::has_devanagari;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::{fit_line, hit, lines, measure, new_page, text, title_lines, Action, Hit, INK};
use crate::draw;
use crate::ui::{ButtonIcon, ButtonSpec, ButtonStyle, Rect, RowPiece};

/// The book that continues: shown as the lead with its cover.
#[derive(Debug, Clone, PartialEq)]
pub struct Lead {
    pub title: String,
    pub author: String,
    /// Chapter and page, as one line ("Chapter Seven, page 8").
    pub place: String,
    /// Read fraction; NaN and out-of-range values are clamped to 0..=1.
    pub progress: f32,
    /// The book's cover, if it has one.
    pub cover: Option<GrayImage>,
}

/// A marked passage. `page_label` is shown as given ("page 9").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub text: String,
    pub page_label: String,
    pub target: Action,
}

/// One of the most recent other books, on the shelf.
#[derive(Debug, Clone, PartialEq)]
pub struct BookLine {
    pub index: usize,
    pub title: String,
    pub author: String,
    /// Read fraction; NaN and out-of-range values are clamped to 0..=1.
    pub progress: f32,
    /// The book's cover, if it has one.
    pub cover: Option<GrayImage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HomeData {
    /// Morning scene (06:00-17:59) rather than night.
    pub morning: bool,
    /// `None` means no book yet: the first-run page.
    pub lead: Option<Lead>,
    /// Up to five other recent books, on the shelf.
    pub also: Vec<BookLine>,
    pub total_books: usize,
}

/// Shown on the Notes screen when nothing is marked yet.
pub const NO_MARKS_HELP: &str = "Draw over any line with the pen, and it will be kept here.";
/// Shown on the first run.
pub const FIRST_RUN_HELP: &str = "Send it from your phone over Wi-Fi. Or copy an EPUB or PDF \
     file into the books folder over USB, then tap Look again.";

const SCENE_H: i32 = 690;
const LEAD_Y: i32 = 732;
const LEAD_H: i32 = 470;
const MARGIN: i32 = 64;
const CONTENT_R: i32 = 1340;
const SHELF_HEAD_Y: f32 = 1226.0;
const SHELF_LINE_Y: i32 = 1662;
const ROW_Y: i32 = 1734;
const GEN_W: u32 = 330;
const GEN_H: u32 = 462;
const SHELF_GEN_W: u32 = 220;
const SHELF_GEN_H: u32 = 320;
const SHELF_MAX_W: u32 = 300;
const SHELF_MAX_H: u32 = 350;
const SHELF_GAP: i32 = 26;

/// Morning is 06:00 to 17:59 local time.
pub fn is_morning_hour(hour: u32) -> bool {
    (6..=17).contains(&hour)
}

fn decode_scene(bytes: &[u8]) -> GrayImage {
    // The bundled scenes are 1404x690 gray PNGs; anything else is
    // clipped or padded by the paste in `draw`.
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let g = img.to_luma8();
            GrayImage {
                w: g.width(),
                h: g.height(),
                pixels: g.into_raw(),
            }
        }
        Err(_) => GrayImage {
            w: 1,
            h: 1,
            pixels: vec![255],
        },
    }
}

/// The bundled scene for the time of day, decoded once.
pub fn scene_image(morning: bool) -> &'static GrayImage {
    static MORNING: OnceLock<GrayImage> = OnceLock::new();
    static NIGHT: OnceLock<GrayImage> = OnceLock::new();
    if morning {
        MORNING.get_or_init(|| decode_scene(include_bytes!("../../assets/home-morning.png")))
    } else {
        NIGHT.get_or_init(|| decode_scene(include_bytes!("../../assets/home-night.png")))
    }
}

fn paste(c: &mut Canvas, img: &GrayImage, x: i32, y: i32) {
    let w = (img.w as i32).min(c.width as i32 - x.max(0)).max(0) as usize;
    let h = (img.h as i32).min(c.height as i32 - y.max(0)).max(0) as usize;
    for row in 0..h {
        let dst = (y.max(0) as usize + row) * c.width as usize + x.max(0) as usize;
        let src = row * img.w as usize;
        if let (Some(d), Some(s)) = (c.pixels.get_mut(dst..dst + w), img.pixels.get(src..src + w)) {
            d.copy_from_slice(s);
        }
    }
}

/// A cover fitted into a box, keeping its aspect. `wide` covers
/// (landscape) may use the wider lead box.
fn fitted_size(img: &GrayImage, max_w: u32, max_h: u32) -> (u32, u32) {
    let (iw, ih) = (img.w.max(1) as f32, img.h.max(1) as f32);
    let s = (max_w as f32 / iw).min(max_h as f32 / ih);
    (
        ((iw * s).round() as u32).max(1),
        ((ih * s).round() as u32).max(1),
    )
}

fn lead_cover_size(lead: &Lead) -> (u32, u32) {
    match &lead.cover {
        Some(img) => {
            let max_w = if img.w >= img.h { 560 } else { 420 };
            fitted_size(img, max_w, 462)
        }
        None => (GEN_W, GEN_H),
    }
}

/// The size a shelf book wants before the group is scaled to fit.
fn shelf_natural_size(b: &BookLine) -> (u32, u32) {
    match &b.cover {
        Some(img) => fitted_size(img, SHELF_MAX_W, SHELF_MAX_H),
        None => (SHELF_GEN_W, SHELF_GEN_H),
    }
}

/// Shelf rects: every book scaled by one factor so the row always
/// fits inside the margins, each standing on the shelf line.
fn shelf_rects(books: &[BookLine]) -> Vec<Rect> {
    if books.is_empty() {
        return Vec::new();
    }
    let sizes: Vec<(u32, u32)> = books.iter().map(shelf_natural_size).collect();
    let sum_w: f32 = sizes.iter().map(|(w, _)| *w as f32).sum();
    let avail = (CONTENT_R - MARGIN) as f32 - SHELF_GAP as f32 * (sizes.len() - 1) as f32;
    let k = if sum_w > 0.0 {
        (avail / sum_w).min(1.0)
    } else {
        1.0
    };
    let mut x = MARGIN as f32;
    let mut out = Vec::with_capacity(sizes.len());
    for (w, h) in &sizes {
        let (wf, hf) = (*w as f32 * k, *h as f32 * k);
        let x0 = x.round() as i32;
        let x1 = (x + wf).round() as i32;
        let hh = hf.round() as i32;
        out.push(Rect::new(x0, SHELF_LINE_Y - hh, (x1 - x0).max(1), hh));
        x += wf + SHELF_GAP as f32;
    }
    out
}

/// Draws `img` inside `rect` with a black frame of `frame` px.
fn draw_cover(c: &mut Canvas, rect: Rect, img: Option<&GrayImage>, frame: i32) {
    draw::rect_fill(
        c,
        rect.x as f32,
        rect.y as f32,
        rect.w as f32,
        rect.h as f32,
        INK,
    );
    let inner = Rect::new(
        rect.x + frame,
        rect.y + frame,
        (rect.w - 2 * frame).max(1),
        (rect.h - 2 * frame).max(1),
    );
    if let Some(img) = img {
        let fitted = folio_layout::smooth_image(img, inner.w as f32, inner.h as f32, 4.0);
        // Centre the fitted image in the inner box.
        let dx = inner.x + (inner.w - fitted.w.min(inner.w as u32) as i32) / 2;
        let dy = inner.y + (inner.h - fitted.h.min(inner.h as u32) as i32) / 2;
        paste(c, &fitted, dx, dy);
    }
}

/// The lotus of a generated cover, in a `w` x `w*0.56` box at (`x`,`y`).
/// Five pointed petals from one base point, centre petal filled gray.
fn lotus(c: &mut Canvas, x: f32, y: f32, w: f32) {
    let sx = w / 100.0;
    let sy = (w * 0.56) / 56.0;
    let pt = |px: f32, py: f32| (x + px * sx, y + py * sy);
    // One petal: two quadratic curves from the base to the tip.
    let mut petal =
        |base: (f32, f32), tip: (f32, f32), cl: (f32, f32), cr: (f32, f32), fill: u8| {
            let quad = |a: (f32, f32), ctl: (f32, f32), b: (f32, f32)| -> Vec<(f32, f32)> {
                (0..=6)
                    .map(|i| {
                        let t = i as f32 / 6.0;
                        let u = 1.0 - t;
                        pt(
                            u * u * a.0 + 2.0 * u * t * ctl.0 + t * t * b.0,
                            u * u * a.1 + 2.0 * u * t * ctl.1 + t * t * b.1,
                        )
                    })
                    .collect()
            };
            let mut v = quad(base, cl, tip);
            v.extend(quad(tip, cr, base).into_iter().skip(1));
            draw::polygon_fill(c, &v, fill);
            let mut close = v;
            if let Some(&f) = close.first() {
                close.push(f);
            }
            draw::polyline(c, &close, (w * 0.022).max(1.5), INK);
        };
    let base = (50.0, 52.0);
    petal(base, (4.0, 30.0), (6.0, 50.0), (28.0, 30.0), 255);
    petal(base, (96.0, 30.0), (72.0, 30.0), (94.0, 50.0), 255);
    petal(base, (24.0, 12.0), (16.0, 34.0), (38.0, 26.0), 255);
    petal(base, (76.0, 12.0), (62.0, 26.0), (84.0, 34.0), 255);
    petal(base, (50.0, 3.0), (36.0, 36.0), (64.0, 36.0), 187);
}

/// Title lines for a generated cover: the largest size (from
/// `cover_w * 0.17` down to 12) whose lines fit `max_h` and whose
/// longest word fits `tw_max` whole. Only at the smallest size may
/// a word too long for the arch be split.
fn generated_title(
    fonts: &mut Fonts,
    title: &str,
    cover_w: f32,
    tw_max: f32,
    max_h: f32,
) -> (f32, Vec<String>) {
    let longest = title
        .split_whitespace()
        .map(|w| measure(fonts, Face::SerifBold, 1.0, w))
        .fold(0.0f32, f32::max);
    let mut size = (cover_w * 0.17).round().max(12.0);
    loop {
        let ls = title_lines(fonts, Face::SerifBold, size, title, tw_max, 6);
        let lh = size * 1.25;
        let height_ok = ls.len() as f32 * lh <= max_h;
        let words_ok = longest * size <= tw_max;
        if (height_ok && words_ok) || size <= 12.0 {
            return (size, ls);
        }
        size = (size - 2.0).max(12.0);
    }
}

/// A generated cover: black ground, a white arch, the title in it,
/// and a small lotus at the foot of the arch.
pub fn generated_cover(fonts: &mut Fonts, c: &mut Canvas, rect: Rect, title: &str) {
    let (x, y, w, h) = (rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
    draw::rect_fill(c, x, y, w, h, INK);
    let inset = w * 0.09;
    let (ax, ay, aw, ah) = (x + inset, y + inset, w - 2.0 * inset, h - 2.0 * inset);
    // The arch: a semicircle on top, straight sides, small foot corners.
    let cx = ax + aw / 2.0;
    let top_cy = ay + aw / 2.0;
    let foot = (aw * 0.05).clamp(2.0, 8.0);
    let mut arch: Vec<(f32, f32)> = Vec::new();
    for i in 0..=16 {
        let a = std::f32::consts::PI * (1.0 - i as f32 / 16.0);
        arch.push((cx + a.cos() * aw / 2.0, top_cy - a.sin() * aw / 2.0));
    }
    arch.push((ax + aw, ay + ah - foot));
    arch.push((ax + aw, ay + ah));
    arch.push((ax + foot, ay + ah));
    arch.push((ax, ay + ah - foot));
    draw::polygon_fill(c, &arch, 255);
    // Title: the largest size whose lines fit the upper arch and
    // whose longest word fits the arch width whole (a word is only
    // split when it does not fit even at the smallest size).
    let tw_max = aw * 0.76;
    let (size, chosen) = generated_title(fonts, title, w, tw_max, ah);
    let lh = size * 1.25;
    let block_h = chosen.len() as f32 * lh;
    let mut ty = ay + ah * 0.42 - block_h / 2.0;
    for line in &chosen {
        let lw = measure(fonts, Face::SerifBold, size, line);
        text(
            fonts,
            c,
            Face::SerifBold,
            size,
            cx - lw / 2.0,
            ty,
            lh,
            line,
            INK,
        );
        ty += lh;
    }
    let lw = w * 0.56;
    lotus(c, cx - lw / 2.0, y + h - h * 0.09 - lw * 0.56, lw);
}

/// Where the lead book's parts go. Pure layout, so tests can check
/// every state without reading pixels.
struct LeadLayout {
    /// The whole lead block (cover, text and button): one touch area.
    zone: Rect,
    cover: Rect,
    text_x: f32,
    text_w: f32,
    title_size: f32,
    title_lh: f32,
    title: Vec<String>,
    button: Rect,
}

fn lead_layout(fonts: &mut Fonts, lead: &Lead) -> LeadLayout {
    let (cw, ch) = lead_cover_size(lead);
    let text_x = (MARGIN + cw as i32 + 48) as f32;
    let text_w = CONTENT_R as f32 - text_x;
    let hindi = has_devanagari(&lead.title);
    let mut size = if hindi { 120.0 } else { 78.0 };
    let (mut ls, mut lh, mut block);
    loop {
        lh = size * if hindi { 1.25 } else { 1.12 };
        ls = title_lines(fonts, Face::SerifBold, size, &lead.title, text_w, 3);
        block = ls.len() as f32 * lh;
        if !lead.author.is_empty() {
            block += 8.0 + 52.0;
        }
        if !lead.place.is_empty() {
            block += 14.0 + 44.0;
        }
        block += 16.0 + 26.0 + 26.0 + 116.0;
        if block <= LEAD_H as f32 || size <= 54.0 {
            break;
        }
        size = (size - 4.0).max(54.0);
    }
    let content_h = (ch as f32).max(block);
    let top = LEAD_Y as f32 + ((LEAD_H as f32 - content_h) / 2.0).max(0.0);
    let cover_y = top + (content_h - ch as f32) / 2.0;
    let button_y = (top + block - 116.0).round() as i32;
    LeadLayout {
        zone: Rect::new(
            MARGIN,
            top.round() as i32,
            CONTENT_R - MARGIN,
            content_h.round() as i32,
        ),
        cover: Rect::new(MARGIN, cover_y.round() as i32, cw as i32, ch as i32),
        text_x,
        text_w,
        title_size: size,
        title_lh: lh,
        title: ls,
        button: Rect::new(text_x.round() as i32, button_y, text_w.round() as i32, 116),
    }
}

fn progress_of(p: f32) -> f32 {
    if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn lead_section(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, lead: &Lead) {
    let lay = lead_layout(fonts, lead);
    if let Some(img) = &lead.cover {
        draw_cover(c, lay.cover, Some(img), 4);
    } else {
        draw::rect_fill(
            c,
            lay.cover.x as f32,
            lay.cover.y as f32,
            lay.cover.w as f32,
            lay.cover.h as f32,
            INK,
        );
        generated_cover(fonts, c, lay.cover, &lead.title);
    }
    hits.push(hit(
        lay.zone.x,
        lay.zone.y,
        lay.zone.w,
        lay.zone.h,
        Action::ContinueBook,
    ));
    // The title top, walked back from the Continue button (whose
    // rect the layout fixed) over the runs below the title.
    let below: f32 = (if lead.author.is_empty() { 0.0 } else { 60.0 })
        + (if lead.place.is_empty() { 0.0 } else { 58.0 })
        + 16.0
        + 26.0
        + 26.0;
    let mut y = lay.button.y as f32 - below - lay.title.len() as f32 * lay.title_lh;
    for (i, l) in lay.title.iter().enumerate() {
        text(
            fonts,
            c,
            Face::SerifBold,
            lay.title_size,
            lay.text_x,
            y + i as f32 * lay.title_lh,
            lay.title_lh,
            l,
            INK,
        );
    }
    y += lay.title.len() as f32 * lay.title_lh;
    if !lead.author.is_empty() {
        y += 8.0;
        let au = fit_line(fonts, Face::SerifItalic, 42.0, &lead.author, lay.text_w);
        text(
            fonts,
            c,
            Face::SerifItalic,
            42.0,
            lay.text_x,
            y,
            52.0,
            &au,
            INK,
        );
        y += 52.0;
    }
    if !lead.place.is_empty() {
        y += 14.0;
        let pl = fit_line(fonts, Face::Serif, 34.0, &lead.place, lay.text_w);
        text(fonts, c, Face::Serif, 34.0, lay.text_x, y, 44.0, &pl, INK);
        y += 44.0;
    }
    y += 16.0;
    let bar_w = lay.text_w;
    draw::rounded_fill(c, lay.text_x, y, bar_w, 26.0, 13.0, 187);
    let p = progress_of(lead.progress);
    if p > 0.0 {
        draw::rounded_fill(c, lay.text_x, y, (bar_w * p).max(1.0), 26.0, 13.0, INK);
    }
    let spec = ButtonSpec::new(None, "Continue", ButtonStyle::Main);
    crate::ui::button(fonts, c, lay.button, &spec);
}

fn shelf_section(c: &mut Canvas, hits: &mut Vec<Hit>, fonts: &mut Fonts, also: &[BookLine]) {
    let heading = if also.is_empty() {
        "Your shelf is waiting for more books"
    } else {
        "Pick up again"
    };
    text(
        fonts,
        c,
        Face::SerifBold,
        42.0,
        MARGIN as f32,
        SHELF_HEAD_Y,
        56.0,
        heading,
        INK,
    );
    let rects = shelf_rects(&also[..also.len().min(5)]);
    for (b, r) in also.iter().take(5).zip(&rects) {
        if let Some(img) = &b.cover {
            draw_cover(c, *r, Some(img), 3);
        } else {
            draw::rect_fill(c, r.x as f32, r.y as f32, r.w as f32, r.h as f32, INK);
            generated_cover(fonts, c, *r, &b.title);
        }
        hits.push(hit(r.x, r.y, r.w, r.h, Action::OpenBook(b.index)));
    }
    draw::rounded_fill(
        c,
        40.0,
        SHELF_LINE_Y as f32,
        (CONTENT_R + 24 - 40) as f32,
        18.0,
        4.0,
        INK,
    );
}

fn bottom_row(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>) {
    let pieces = [
        RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::Close),
            "Close",
            ButtonStyle::Normal,
        )),
        RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::Screen(super::Icon::Shelf)),
            "All books",
            ButtonStyle::Normal,
        )),
        RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::Plus),
            "Add books",
            ButtonStyle::Normal,
        )),
    ];
    let rects = crate::ui::draw_row(fonts, c, 40, ROW_Y, 1324, 100, 28, &pieces);
    for (r, a) in rects
        .iter()
        .zip([Action::Close, Action::AllBooks, Action::AddBooks])
    {
        hits.push(hit(r.x, r.y, r.w, r.h, a));
    }
}

fn first_run(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>) {
    let head = fit_line(
        fonts,
        Face::SerifBold,
        76.0,
        "Your first book goes here",
        1276.0,
    );
    text(
        fonts,
        c,
        Face::SerifBold,
        76.0,
        MARGIN as f32,
        760.0,
        88.0,
        &head,
        INK,
    );
    let help = lines(fonts, Face::Serif, 36.0, FIRST_RUN_HELP, 1000.0, 4);
    for (i, l) in help.iter().enumerate() {
        text(
            fonts,
            c,
            Face::Serif,
            36.0,
            MARGIN as f32,
            880.0 + i as f32 * 54.0,
            54.0,
            l,
            INK,
        );
    }
    let rect = Rect::new(MARGIN, 1090, 520, 100);
    let spec = ButtonSpec::new(None, "Add books", ButtonStyle::Main);
    crate::ui::button(fonts, c, rect, &spec);
    hits.push(hit(rect.x, rect.y, rect.w, rect.h, Action::AddBooks));
    // Beside it, a normal button: after copying over USB, Look again
    // rescans the books folder (Add books would only start Wi-Fi).
    let again = ButtonSpec::new(None, "Look again", ButtonStyle::Normal);
    let aw = crate::ui::button_desired_width(fonts, &again, 100, "Look again").ceil() as i32;
    let arect = Rect::new(rect.x + rect.w + 28, 1090, aw, 100);
    crate::ui::button(fonts, c, arect, &again);
    hits.push(hit(arect.x, arect.y, arect.w, arect.h, Action::LookAgain));
}

pub fn draw(fonts: &mut Fonts, data: &HomeData) -> (Canvas, Vec<Hit>) {
    let mut c = new_page();
    paste(&mut c, scene_image(data.morning), 0, 0);
    let _ = SCENE_H;
    let mut hits = Vec::new();
    match &data.lead {
        None => first_run(fonts, &mut c, &mut hits),
        Some(lead) => lead_section(fonts, &mut c, &mut hits, lead),
    }
    shelf_section(&mut c, &mut hits, fonts, &data.also);
    bottom_row(fonts, &mut c, &mut hits);
    (c, hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::assert_hits;

    fn img(w: u32, h: u32) -> GrayImage {
        GrayImage {
            w,
            h,
            pixels: (0..w * h).map(|i| ((i % 251) + 40) as u8).collect(),
        }
    }

    fn lead(title: &str, cover: Option<GrayImage>) -> Lead {
        Lead {
            title: title.into(),
            author: "Lewis Carroll".into(),
            place: "Chapter Seven, page 8".into(),
            progress: 0.74,
            cover,
        }
    }

    fn book(i: usize, title: &str, cover: Option<GrayImage>) -> BookLine {
        BookLine {
            index: i,
            title: title.into(),
            author: String::new(),
            progress: 0.0,
            cover,
        }
    }

    fn data(lead: Option<Lead>, also: Vec<BookLine>) -> HomeData {
        HomeData {
            morning: false,
            lead,
            also,
            total_books: 6,
        }
    }

    fn px(c: &Canvas, x: u32, y: u32) -> u8 {
        c.pixels[(y * c.width + x) as usize]
    }

    fn check_common(c: &Canvas, hits: &[Hit], also_len: usize) {
        assert_hits(hits);
        // The bottom row: equal widths from x 40 at y 1734, h 100.
        let row: Vec<&Hit> = hits
            .iter()
            .filter(|h| h.rect.y == ROW_Y && h.rect.h == 100)
            .collect();
        assert_eq!(row.len(), 3, "bottom row: {hits:?}");
        assert_eq!(row[0].rect.x, 40);
        // Equal widths, allowing 1 px for edge rounding.
        assert!((row[0].rect.w - row[1].rect.w).abs() <= 1);
        assert!((row[1].rect.w - row[2].rect.w).abs() <= 1);
        assert_eq!(row[2].rect.x + row[2].rect.w, 1364);
        assert_eq!(row[0].action, Action::Close);
        // The shelf line is drawn full width at y 1662.
        assert!((40..1364).all(|x| px(c, x, SHELF_LINE_Y as u32 + 9) == 0));
        // Shelf books stand exactly on the line, inside the margins.
        let shelf: Vec<&Hit> = hits
            .iter()
            .filter(|h| matches!(h.action, Action::OpenBook(_)))
            .collect();
        assert_eq!(shelf.len(), also_len);
        for h in &shelf {
            assert_eq!(h.rect.y + h.rect.h, SHELF_LINE_Y, "{:?}", h.rect);
            assert!(
                h.rect.x >= MARGIN && h.rect.x + h.rect.w <= CONTENT_R,
                "shelf rect {h:?}"
            );
            assert!(h.rect.w <= SHELF_MAX_W as i32 && h.rect.h <= SHELF_MAX_H as i32);
        }
        for i in 1..shelf.len() {
            let (a, b) = (shelf[i - 1], shelf[i]);
            assert!(a.rect.x + a.rect.w <= b.rect.x, "shelf overlap");
            assert!(b.rect.x - (a.rect.x + a.rect.w) >= 20, "shelf gap");
        }
    }

    #[test]
    fn morning_hours_are_0600_to_1759() {
        for (h, want) in [
            (0, false),
            (5, false),
            (6, true),
            (12, true),
            (17, true),
            (18, false),
            (23, false),
        ] {
            assert_eq!(is_morning_hour(h), want, "hour {h}");
        }
    }

    #[test]
    fn scenes_are_full_width_and_different() {
        let m = scene_image(true);
        let n = scene_image(false);
        assert_eq!((m.w, m.h), (1404, 690));
        assert_eq!((n.w, n.h), (1404, 690));
        assert!(
            px(
                &Canvas {
                    width: m.w,
                    height: m.h,
                    pixels: m.pixels.clone()
                },
                30,
                30
            ) > 180,
            "morning sky is light"
        );
        let night_top: u8 = n.pixels[(30 * n.w + 30) as usize];
        assert!(night_top < 100, "night sky is dark, got {night_top}");
    }

    #[test]
    fn layouts_never_overlap_or_overflow() {
        let mut f = Fonts::new();
        let cases: Vec<(HomeData, usize)> = vec![
            // Tall cover, normal title.
            (
                data(
                    Some(lead(
                        "Alice’s Adventures in Wonderland",
                        Some(img(600, 900)),
                    )),
                    vec![
                        book(1, "Black Beauty", Some(img(300, 450))),
                        book(2, "Heidi", None),
                    ],
                ),
                2,
            ),
            // Wide cover.
            (
                data(
                    Some(lead("Bheema the Sleepyhead", Some(img(1400, 900)))),
                    vec![book(1, "Smile", Some(img(1200, 800)))],
                ),
                1,
            ),
            // Long title, no cover.
            (
                data(
                    Some(lead(
                        "Professional Cloud Architect Google Cloud Certification Guide",
                        None,
                    )),
                    vec![],
                ),
                0,
            ),
            // Hindi title, no cover on the shelf.
            (
                data(
                    Some(lead("गोदान", Some(img(500, 700)))),
                    vec![book(1, "पंचतंत्र", None)],
                ),
                1,
            ),
            // One book only.
            (data(Some(lead("हिंदी की कहानियाँ", None)), vec![]), 0),
            // No books at all (first run).
            (data(None, vec![]), 0),
            // Five shelf books that must shrink together.
            (
                data(
                    Some(lead("Emma", Some(img(400, 600)))),
                    (1..=5)
                        .map(|i| book(i, "A book", Some(img(300, 350))))
                        .collect(),
                ),
                5,
            ),
        ];
        for (d, n) in &cases {
            let (c, hits) = draw(&mut f, d);
            check_common(&c, &hits, *n);
            if let Some(lead) = &d.lead {
                let cont: Vec<&Hit> = hits
                    .iter()
                    .filter(|h| h.action == Action::ContinueBook)
                    .collect();
                assert_eq!(cont.len(), 1, "one lead touch area: {hits:?}");
                let lay = lead_layout(&mut f, lead);
                assert_eq!(lay.button.h, 116);
                // The touch area covers the drawn button and cover.
                let z = cont[0].rect;
                assert!(z.x <= lay.button.x && z.y <= lay.button.y);
                assert!(z.x + z.w >= lay.button.x + lay.button.w);
                assert!(z.y + z.h >= lay.button.y + lay.button.h);
                assert!(z.y <= lay.cover.y && z.y + z.h >= lay.cover.y + lay.cover.h);
                assert!(z.y + z.h <= 1226, "lead clears the shelf heading");
            }
        }
    }

    #[test]
    fn wide_cover_uses_the_wide_box_tall_cover_the_narrow_one() {
        let mut f = Fonts::new();
        let wide = lead_layout(&mut f, &lead("Wide", Some(img(1600, 900))));
        assert_eq!(wide.cover.w, 560);
        assert!(wide.cover.h <= 462);
        let tall = lead_layout(&mut f, &lead("Tall", Some(img(600, 1200))));
        assert!(tall.cover.w <= 420, "{}", tall.cover.w);
        assert_eq!(tall.cover.h, 462);
        let none = lead_layout(&mut f, &lead("None", None));
        assert_eq!((none.cover.w, none.cover.h), (GEN_W as i32, GEN_H as i32));
    }

    #[test]
    fn long_and_hindi_titles_shrink_and_cap_at_three_lines() {
        let mut f = Fonts::new();
        let long =
            "The Life and Strange Surprizing Adventures of Robinson Crusoe, Mariner, of York";
        let lay = lead_layout(&mut f, &lead(long, Some(img(600, 900))));
        assert!(lay.title.len() <= 3, "{:?}", lay.title);
        assert!(lay.title_size < 78.0, "shrunk to {}", lay.title_size);
        assert!(lay.title_size >= 54.0);
        let hindi = lead_layout(
            &mut f,
            &lead(
                "खिड़की की रोशनी और एक बहुत लंबा शीर्षक जो पंक्तियों से ज़्यादा होगा सच में",
                None,
            ),
        );
        assert!(hindi.title.len() <= 3);
        assert!(hindi.title_size >= 54.0);
        let short_hindi = lead_layout(&mut f, &lead("गोदान", None));
        assert_eq!(short_hindi.title_size, 120.0, "Hindi starts at 120");
        let latin = lead_layout(&mut f, &lead("Emma", None));
        assert_eq!(latin.title_size, 78.0);
    }

    #[test]
    fn generated_cover_has_arch_title_and_lotus() {
        let mut f = Fonts::new();
        let (c, hits) = draw(
            &mut f,
            &data(Some(lead("Certification Guide", None)), vec![]),
        );
        let _ = hits;
        let cover = lead_layout(&mut f, &lead("Certification Guide", None)).cover;
        assert_eq!(cover.h, GEN_H as i32);
        // Black frame corners, white arch inside.
        assert_eq!(px(&c, cover.x as u32 + 2, cover.y as u32 + 2), 0);
        let cx = (cover.x + cover.w / 2) as u32;
        assert_eq!(px(&c, cx, cover.y as u32 + 40), 255, "white arch top");
        // The lotus: ink strokes in the lower centre of the arch.
        let bottom = cover.y + cover.h;
        let ink = (bottom - 90..bottom - 25)
            .any(|y| (cx - 70..cx + 70).any(|x| px(&c, x, y as u32) == 0));
        assert!(ink, "lotus strokes");
    }

    #[test]
    fn generated_cover_never_breaks_a_word_that_can_fit() {
        let mut f = Fonts::new();
        // Shelf-size generated cover (220 wide): "Raincoat" must
        // stay whole — the size shrinks until it fits.
        let (size, lines) = generated_title(
            &mut f,
            "The Red Raincoat",
            220.0,
            220.0 * 0.82 * 0.76,
            320.0 * 0.82 * 0.45,
        );
        assert!(
            lines.iter().any(|l| l.contains("Raincoat")),
            "Raincoat split across lines: {lines:?} at size {size}"
        );
        let word_w = measure(&mut f, Face::SerifBold, size, "Raincoat");
        assert!(word_w <= 220.0 * 0.82 * 0.76, "{word_w} at size {size}");
        // Lead-size cover keeps a bigger size.
        let (big, _) = generated_title(
            &mut f,
            "The Red Raincoat",
            330.0,
            330.0 * 0.82 * 0.76,
            462.0 * 0.82 * 0.45,
        );
        assert!(big >= size, "lead {big} >= shelf {size}");
    }

    #[test]
    fn generated_cover_splits_only_at_cluster_boundaries() {
        let mut f = Fonts::new();
        // One very long Hindi word: even at 12 px it is wider than
        // the arch, so it must split — but never leaving a vowel
        // sign to start a line.
        let word = "दीयादीयादीयादीयादीयादीयादीयादीयादीयादीया";
        let (_size, lines) = generated_title(&mut f, word, 220.0, 140.0, 400.0);
        assert!(lines.len() > 1, "split at minimum size: {lines:?}");
        for l in &lines {
            let first = l.chars().next().unwrap_or(' ');
            assert!(
                !('\u{093a}'..='\u{094f}').contains(&first),
                "line starts with a vowel sign: {l:?}"
            );
        }
        // And the pieces reassemble to the word.
        assert_eq!(lines.concat().trim_end_matches('…'), word);
    }

    #[test]
    fn first_run_offers_close_all_books_and_add_books() {
        let mut f = Fonts::new();
        let (_, hits) = draw(&mut f, &data(None, vec![]));
        assert_hits(&hits);
        for a in [
            Action::Close,
            Action::AllBooks,
            Action::AddBooks,
            Action::LookAgain,
        ] {
            assert!(hits.iter().any(|h| h.action == a), "missing {a:?}");
        }
        assert!(!hits.iter().any(|h| h.action == Action::ContinueBook));
        assert!(!hits.iter().any(|h| matches!(h.action, Action::OpenBook(_))));
    }

    #[test]
    fn degenerate_input_does_not_panic() {
        let mut f = Fonts::new();
        let mut l = lead("", Some(img(1, 1)));
        l.author.clear();
        l.place.clear();
        l.progress = f32::NAN;
        let d = data(
            Some(l),
            vec![
                book(9, "", Some(img(1, 4000))),
                book(10, &"x".repeat(500), None),
            ],
        );
        let (_, hits) = draw(&mut f, &d);
        for h in &hits {
            assert!(
                h.rect.x >= 0
                    && h.rect.y >= 0
                    && h.rect.x + h.rect.w <= 1404
                    && h.rect.y + h.rect.h <= 1872,
                "{:?}",
                h.rect
            );
        }
    }
}

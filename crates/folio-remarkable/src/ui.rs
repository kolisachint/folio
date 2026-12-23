//! Screens and hit areas. Every screen is drawn onto a full-size
//! `Canvas` (1404x1872 on the device, smaller in tests) and returns the
//! rectangles its taps act on, so drawing and hit-testing cannot drift.
//!
//! Sizes are in pixels at 226 ppi. Text size in points is converted
//! here as `pt * 226 / 72` (never the Kindle's `pt_to_px`).
//!
//! Layout scales with the screen width so the same code draws the
//! small test screens, but on the real panel every touch target is at
//! least 80 px (~9 mm).

use folio_layout::{fit, wrap_lines, Canvas, Face, Family, Fonts, Settings};

use crate::library::LibEntry;
use crate::proto::{PHASE_CANCEL, PHASE_DOWN, PHASE_UP};

/// reMarkable 2 density.
pub const PPI: f32 = 226.0;
/// Points to pixels at [`PPI`].
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PPI / 72.0
}

/// Reader settings for a screen of `w` x `h` at `font_pt` points.
/// Margins are generous and centred: at the default 11 pt the measure
/// is about 65 characters. Our own footer band replaces the Kindle's
/// fixed 30 px `FOOTER_PX`.
pub fn reader_settings(w: u32, h: u32, font_pt: u32) -> Settings {
    let s = (w as f32 / 1404.0).clamp(0.25, 1.25);
    // v2 reading geometry: body 34 px at 11 pt (A-/A+ step the pt,
    // clamped to the spec's 28..49 px at full size), text starts at
    // y 120 and runs within 1580 px; the 1080 px measure itself is
    // set by the PageStyle in the reader (see Reader::rm_style).
    let size_px = (pt_to_px(font_pt as f32) * s).clamp(28.0 * s, 49.0 * s);
    Settings {
        size_px,
        margin_px: (162.0 * s).max(24.0) as u32,
        top_px: (120.0 * s).max(20.0) as u32,
        bottom_px: (172.0 * s).max(28.0) as u32,
        width: w,
        height: h,
        family: Family::Book,
        roomy: false,
        justify: true,
    }
}

/// Height of our reader footer band.
pub fn footer_h(w: u32) -> u32 {
    let s = (w as f32 / 1404.0).clamp(0.25, 1.0);
    (72.0 * s).max(28.0) as u32
}

/// Height of the top strip that shows the reader bar.
pub fn top_strip_h(w: u32) -> u32 {
    let s = (w as f32 / 1404.0).clamp(0.25, 1.0);
    (140.0 * s).max(48.0) as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// Scale factor for chrome sizes, 1.0 on the real panel.
fn scale(w: u32) -> f32 {
    (w as f32 / 1404.0).clamp(0.25, 1.25)
}

fn margin(w: u32) -> f32 {
    (104.0 * scale(w)).max(18.0)
}

// ---------------------------------------------------------------- taps

/// A tap: down and up within 24 px and 700 ms, from one finger.
/// A second finger down cancels the tap; PEN never reaches this.
#[derive(Debug, Default)]
pub struct TapTracker {
    active: Option<(i32, i32, i32, i32)>, // id, x, y, time_ms
    poisoned: bool,
}

impl TapTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one TOUCH message's fields. Returns the tap position
    /// `(x, y)` (the down point) when the up completes a tap.
    pub fn feed(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        time_ms: i32,
    ) -> Option<(i32, i32)> {
        match phase {
            PHASE_DOWN => {
                if self.active.is_some() {
                    // A second finger: ignore this tap entirely.
                    self.poisoned = true;
                } else {
                    self.active = Some((id, x, y, time_ms));
                    self.poisoned = false;
                }
                None
            }
            PHASE_UP => {
                let st = self.active.take();
                let poisoned = std::mem::replace(&mut self.poisoned, false);
                let (aid, ax, ay, at) = st?;
                if poisoned || aid != id {
                    return None;
                }
                let dt = time_ms.wrapping_sub(at);
                let dx = x.wrapping_sub(ax);
                let dy = y.wrapping_sub(ay);
                if !(0..=700).contains(&dt) {
                    return None;
                }
                if dx * dx + dy * dy > 24 * 24 {
                    return None;
                }
                Some((ax, ay))
            }
            PHASE_CANCEL => {
                self.active = None;
                self.poisoned = false;
                None
            }
            _ => None,
        }
    }

    pub fn reset(&mut self) {
        self.active = None;
        self.poisoned = false;
    }
}

// ---------------------------------------------------------------- library

#[derive(Debug, Clone)]
pub struct LibraryLayout {
    pub featured: Option<Rect>,
    /// (index into the entries slice, rect) for rows on this page.
    pub rows: Vec<(usize, Rect)>,
    pub prev: Option<Rect>,
    pub next: Option<Rect>,
    /// Leaves Folio and brings the stock screen back.
    pub close: Rect,
    pub rows_per_page: usize,
    pub page: usize,
    pub pages: usize,
}

/// Layout of the desk for `entries` (already sorted, featured first
/// entry excluded from `rows` but indices are into `entries`).
/// `featured` is the index of the last-opened book, if it is present.
pub fn library_layout(
    w: u32,
    h: u32,
    total: usize,
    featured: Option<usize>,
    page: usize,
) -> LibraryLayout {
    let s = scale(w);
    let mx = margin(w) as i32;
    let width = w as i32 - 2 * mx;
    let mut y = (150.0 * s).max(58.0) as i32; // below the header band
    let close_w = (220.0 * s) as i32;
    let close = Rect::new(
        mx + width - close_w,
        (16.0 * s) as i32,
        close_w,
        (88.0 * s) as i32,
    );
    let feat_rect = if featured.is_some() {
        let fh = (330.0 * s).max(120.0) as i32;
        let r = Rect::new(mx, y, width, fh);
        y += fh + (36.0 * s).max(10.0) as i32;
        Some(r)
    } else {
        None
    };
    let row_h = (112.0 * s).max(80.0) as i32;
    let gap = (10.0 * s).max(4.0) as i32;
    let footer_h = (110.0 * s).max(64.0) as i32;
    let avail = (h as i32 - y - footer_h).max(0);
    let rows_per_page = ((avail / (row_h + gap)).max(1)) as usize;
    let listed: Vec<usize> = (0..total).filter(|&i| Some(i) != featured).collect();
    let pages = if listed.is_empty() {
        1
    } else {
        listed.len().div_ceil(rows_per_page).max(1)
    };
    let page = page.min(pages - 1);
    let start = page * rows_per_page;
    let mut rows = Vec::new();
    for (k, &idx) in listed.iter().skip(start).take(rows_per_page).enumerate() {
        rows.push((
            idx,
            Rect::new(mx, y + k as i32 * (row_h + gap), width, row_h),
        ));
    }
    let (prev, next) = if pages > 1 {
        let bw = (width - (24.0 * s).max(8.0) as i32) / 2;
        let by = h as i32 - footer_h + (12.0 * s).max(6.0) as i32;
        let bh = (84.0 * s).max(48.0) as i32;
        (
            (page > 0).then_some(Rect::new(mx, by, bw, bh)),
            (page + 1 < pages).then_some(Rect::new(
                mx + bw + (24.0 * s).max(8.0) as i32,
                by,
                bw,
                bh,
            )),
        )
    } else {
        (None, None)
    };
    LibraryLayout {
        featured: feat_rect,
        rows,
        prev,
        next,
        close,
        rows_per_page,
        page,
        pages,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_lines(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    face: Face,
    size: f32,
    x: f32,
    baseline: f32,
    lines: &[String],
    lh: f32,
    ink: u8,
) {
    for (i, line) in lines.iter().enumerate() {
        fonts.draw_text_ink(canvas, face, size, x, baseline + i as f32 * lh, line, ink);
    }
}

/// Draws the desk. Returns hits. `books_label` names the folder for the
/// empty message (e.g. "/home/root/folio/books").
pub fn draw_library(
    fonts: &mut Fonts,
    w: u32,
    h: u32,
    entries: &[LibEntry],
    featured: Option<usize>,
    page: usize,
    books_label: &str,
) -> (Canvas, LibraryLayout) {
    let mut canvas = Canvas::new(w, h);
    let s = scale(w);
    let mx = margin(w);
    let content_w = w as f32 - 2.0 * mx;
    // Header.
    let title_size = (58.0 * s).max(20.0);
    fonts.draw_text(
        &mut canvas,
        Face::SansBold,
        title_size,
        mx,
        (80.0 * s).max(28.0),
        "Folio",
    );
    canvas.fill_rect(
        mx as i32,
        (118.0 * s).max(46.0) as i32,
        content_w as u32,
        3,
        0,
    );
    let layout = library_layout(w, h, entries.len(), featured, page);
    let c = layout.close;
    canvas.fill_rect(c.x, c.y, c.w as u32, 2, 0);
    canvas.fill_rect(c.x, c.y + c.h - 2, c.w as u32, 2, 0);
    canvas.fill_rect(c.x, c.y, 2, c.h as u32, 0);
    canvas.fill_rect(c.x + c.w - 2, c.y, 2, c.h as u32, 0);
    let csize = (40.0 * s).max(16.0);
    let tw = fonts.measure_text(Face::SansBold, csize, "Close");
    let (cx, cy) = c.centre();
    fonts.draw_text(
        &mut canvas,
        Face::SansBold,
        csize,
        cx as f32 - tw / 2.0,
        cy as f32 + csize * 0.35,
        "Close",
    );
    if entries.is_empty() {
        let size = (40.0 * s).max(18.0);
        let msg = "No books yet.";
        let lines = wrap_lines(fonts, Face::Sans, size, msg, content_w, 2);
        draw_text_lines(
            fonts,
            &mut canvas,
            Face::Sans,
            size,
            mx,
            (200.0 * s).max(70.0),
            &lines,
            size * 1.35,
            0,
        );
        let msg2 = format!(
            "Put EPUB, Markdown, text or PDF books in {books_label} and they will appear here."
        );
        let lines = wrap_lines(fonts, Face::Sans, size * 0.85, &msg2, content_w, 4);
        draw_text_lines(
            fonts,
            &mut canvas,
            Face::Sans,
            size * 0.85,
            mx,
            (300.0 * s).max(110.0),
            &lines,
            size * 0.85 * 1.35,
            90,
        );
        return (canvas, layout);
    }
    // Featured (last-opened) book, large.
    if let (Some(idx), Some(rect)) = (featured, layout.featured) {
        let e = &entries[idx];
        canvas.fill_rect(rect.x, rect.y, rect.w as u32, 3, 0);
        canvas.fill_rect(rect.x, rect.y + rect.h - 3, rect.w as u32, 3, 0);
        canvas.fill_rect(rect.x, rect.y, 3, rect.h as u32, 0);
        canvas.fill_rect(rect.x + rect.w - 3, rect.y, 3, rect.h as u32, 0);
        let tx = rect.x as f32 + 30.0 * s;
        let tw = rect.w as f32 - 60.0 * s;
        let mut y = rect.y as f32 + (64.0 * s).max(24.0);
        let cap = (34.0 * s).max(14.0);
        fonts.draw_text_ink(&mut canvas, Face::SansBold, cap, tx, y, "CONTINUE", 120);
        y += (52.0 * s).max(20.0);
        let tsize = (62.0 * s).max(24.0);
        let lines = wrap_lines(fonts, Face::SansBold, tsize, &e.title, tw, 2);
        draw_text_lines(
            fonts,
            &mut canvas,
            Face::SansBold,
            tsize,
            tx,
            y + tsize * 0.8,
            &lines,
            tsize * 1.2,
            0,
        );
        y += lines.len() as f32 * tsize * 1.2 + (14.0 * s).max(6.0);
        if let Some(author) = &e.author {
            let asize = (38.0 * s).max(16.0);
            let line = fit(fonts, Face::Sans, asize, author, tw);
            fonts.draw_text_ink(
                &mut canvas,
                Face::Sans,
                asize,
                tx,
                y + asize * 0.8,
                &line,
                60,
            );
            y += asize * 1.3;
        }
        let meta = grey_meta(&e.place_label, e.highlights);
        if !meta.is_empty() {
            let psize = (36.0 * s).max(15.0);
            let line = fit(fonts, Face::Sans, psize, &meta, tw);
            fonts.draw_text_ink(
                &mut canvas,
                Face::Sans,
                psize,
                tx,
                y + psize * 0.8,
                &line,
                110,
            );
        }
    }
    // The rest as a list.
    let rsize = (44.0 * s).max(18.0);
    let msize = (34.0 * s).max(14.0);
    for (idx, rect) in &layout.rows {
        let e = &entries[*idx];
        canvas.fill_rect(rect.x, rect.y + rect.h - 2, rect.w as u32, 2, 170);
        let tx = rect.x as f32 + 12.0 * s;
        let tw = rect.w as f32 - 24.0 * s;
        let lines = wrap_lines(fonts, Face::SansBold, rsize, &e.title, tw, 1);
        let mut y = rect.y as f32 + (rsize * 1.25).max(22.0);
        if let Some(first) = lines.first() {
            fonts.draw_text(&mut canvas, Face::SansBold, rsize, tx, y, first);
        }
        y += msize * 1.1;
        let mut meta = String::new();
        if let Some(author) = &e.author {
            meta.push_str(author);
        }
        let place_meta = grey_meta(&e.place_label, e.highlights);
        if !place_meta.is_empty() {
            if !meta.is_empty() {
                meta.push_str(" · ");
            }
            meta.push_str(&place_meta);
        }
        if rect.h as f32 > rsize * 1.9 && !meta.is_empty() {
            let line = fit(fonts, Face::Sans, msize, &meta, tw);
            fonts.draw_text_ink(&mut canvas, Face::Sans, msize, tx, y, &line, 110);
        }
    }
    // Paging buttons.
    let bsize = (40.0 * s).max(16.0);
    if let Some(rect) = layout.prev {
        button(fonts, &mut canvas, rect, "‹ Prev", bsize);
    }
    if let Some(rect) = layout.next {
        button(fonts, &mut canvas, rect, "Next ›", bsize);
    }
    (canvas, layout)
}

/// Grey-line text for a book: its place plus, when it has any, the
/// highlight count ("3 highlights" / "1 highlight").
pub fn grey_meta(place_label: &str, highlights: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !place_label.is_empty() {
        parts.push(place_label.to_string());
    }
    if highlights == 1 {
        parts.push("1 highlight".to_string());
    } else if highlights > 1 {
        parts.push(format!("{highlights} highlights"));
    }
    parts.join(" · ")
}

fn button(fonts: &mut Fonts, canvas: &mut Canvas, rect: Rect, label: &str, size: f32) {
    canvas.fill_rect(rect.x, rect.y, rect.w as u32, 2, 0);
    canvas.fill_rect(rect.x, rect.y + rect.h - 2, rect.w as u32, 2, 0);
    canvas.fill_rect(rect.x, rect.y, 2, rect.h as u32, 0);
    canvas.fill_rect(rect.x + rect.w - 2, rect.y, 2, rect.h as u32, 0);
    let tw = fonts.measure_text(Face::SansBold, size, label);
    let (cx, cy) = rect.centre();
    fonts.draw_text(
        canvas,
        Face::SansBold,
        size,
        cx as f32 - tw / 2.0,
        cy as f32 + size * 0.35,
        label,
    );
}

// ---------------------------------------------------------------- reader

#[derive(Debug, Clone, Copy)]
pub struct BarHits {
    pub strip: Rect,
    pub library: Rect,
    pub minus: Rect,
    pub plus: Rect,
}

pub fn bar_layout(w: u32, _h: u32) -> BarHits {
    let strip_h = top_strip_h(w) as i32;
    let strip = Rect::new(0, 0, w as i32, strip_h);
    let s = scale(w);
    let mx = margin(w) as i32;
    let inset = (18.0 * s).max(6.0) as i32;
    let bh = (strip_h - 2 * inset).max(32);
    let lib_w = (300.0 * s).max(90.0) as i32;
    let btn_w = (150.0 * s).max(64.0) as i32;
    BarHits {
        strip,
        library: Rect::new(mx, inset, lib_w, bh),
        plus: Rect::new(w as i32 - mx - btn_w, inset, btn_w, bh),
        minus: Rect::new(
            w as i32 - mx - 2 * btn_w - (16.0 * s).max(6.0) as i32,
            inset,
            btn_w,
            bh,
        ),
    }
}

/// Draws our own small footer: a rule with a progress fill, the chapter
/// on the left and the page on the right. (The layout crate's fixed
/// 30 px / 17 px footer is Kindle-sized, so it is not used here.)
pub fn draw_reader_footer(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    left: &str,
    right: &str,
    fraction: f32,
) {
    let s = scale(w);
    let fh = footer_h(w) as i32;
    let top = h as i32 - fh;
    let mx = margin(w);
    let size = (30.0 * s).max(13.0);
    canvas.fill_rect(0, top, w, 2, 150);
    let fill = (fraction.clamp(0.0, 1.0) * w as f32).round() as u32;
    canvas.fill_rect(0, top, fill, 3, 0);
    let baseline = h as f32 - (18.0 * s).max(7.0);
    let right_w = fonts.measure_text(Face::Sans, size, right);
    let room = (w as f32 - 2.0 * mx - right_w - 24.0 * s).max(0.0);
    let left = fit(fonts, Face::Sans, size, left, room);
    fonts.draw_text_ink(canvas, Face::Sans, size, mx, baseline, &left, 110);
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        size,
        w as f32 - mx - right_w,
        baseline,
        right,
        110,
    );
}

/// The reader bar drawn over the top strip: Library, minus, plus
/// and the title, white on black. Returns its hit areas.
pub fn draw_bar(fonts: &mut Fonts, canvas: &mut Canvas, w: u32, h: u32, title: &str) -> BarHits {
    draw_bar_labels(fonts, canvas, w, h, title, "A-", "A+")
}

/// The PDF reader bar: same strip and hits, but minus/plus are zoom.
pub fn draw_bar_pdf(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    title: &str,
) -> BarHits {
    draw_bar_labels(fonts, canvas, w, h, title, "-", "+")
}

fn draw_bar_labels(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    title: &str,
    minus: &str,
    plus: &str,
) -> BarHits {
    let hits = bar_layout(w, h);
    canvas.fill_rect(0, 0, w, hits.strip.h as u32, 0);
    let s = scale(w);
    let size = (40.0 * s).max(16.0);
    let button = |rect: Rect, label: &str, fonts: &mut Fonts, canvas: &mut Canvas| {
        canvas.fill_rect(rect.x, rect.y, rect.w as u32, 2, 255);
        canvas.fill_rect(rect.x, rect.y + rect.h - 2, rect.w as u32, 2, 255);
        canvas.fill_rect(rect.x, rect.y, 2, rect.h as u32, 255);
        canvas.fill_rect(rect.x + rect.w - 2, rect.y, 2, rect.h as u32, 255);
        let tw = fonts.measure_text(Face::SansBold, size, label);
        let (cx, cy) = rect.centre();
        fonts.draw_text_ink(
            canvas,
            Face::SansBold,
            size,
            cx as f32 - tw / 2.0,
            cy as f32 + size * 0.35,
            label,
            255,
        );
    };
    button(hits.library, "Library", fonts, canvas);
    button(hits.minus, minus, fonts, canvas);
    button(hits.plus, plus, fonts, canvas);
    let room = (hits.minus.x - (hits.library.x + hits.library.w)) as f32 - 32.0 * s;
    let t = fit(fonts, Face::SansBold, size, title, room.max(0.0));
    let tw = fonts.measure_text(Face::SansBold, size, &t);
    let cx = w as f32 / 2.0;
    fonts.draw_text_ink(
        canvas,
        Face::SansBold,
        size,
        cx - tw / 2.0,
        hits.strip.h as f32 / 2.0 + size * 0.35,
        &t,
        255,
    );
    let _ = h;
    hits
}

// ---------------------------------------------------------- remove bar

/// Hit areas of the highlight remove bar drawn at the foot of the
/// page (above our footer band): the bar and its Remove button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoveBarHits {
    pub bar: Rect,
    pub remove: Rect,
}

pub fn remove_bar_layout(w: u32, h: u32) -> RemoveBarHits {
    let s = scale(w);
    let bh = (150.0 * s).max(64.0) as i32;
    let by = h as i32 - footer_h(w) as i32 - bh;
    let mx = margin(w) as i32;
    let inset = (18.0 * s).max(8.0) as i32;
    let bw = (260.0 * s).max(110.0) as i32;
    RemoveBarHits {
        bar: Rect::new(0, by, w as i32, bh),
        remove: Rect::new(w as i32 - mx - bw, by + inset, bw, bh - 2 * inset),
    }
}

/// Undo button shown at the bottom right (above the footer band)
/// for a few seconds after a new highlight. Only taps inside this
/// box are taken; the rest of the page still turns pages.
pub fn undo_button_layout(w: u32, h: u32) -> Rect {
    let s = scale(w);
    let bh = (110.0 * s).max(64.0) as i32;
    let bw = (260.0 * s).max(120.0) as i32;
    let mx = margin(w) as i32;
    let by = h as i32 - footer_h(w) as i32 - bh - (16.0 * s).max(6.0) as i32;
    Rect::new(w as i32 - mx - bw, by, bw, bh)
}

/// Draws the Undo button and returns its hit box.
pub fn draw_undo_button(fonts: &mut Fonts, canvas: &mut Canvas, w: u32, h: u32) -> Rect {
    let r = undo_button_layout(w, h);
    canvas.fill_rect(r.x, r.y, r.w as u32, r.h as u32, 255);
    canvas.fill_rect(r.x, r.y, r.w as u32, 3, 0);
    canvas.fill_rect(r.x, r.y + r.h - 3, r.w as u32, 3, 0);
    canvas.fill_rect(r.x, r.y, 3, r.h as u32, 0);
    canvas.fill_rect(r.x + r.w - 3, r.y, 3, r.h as u32, 0);
    let s = scale(w);
    let size = (44.0 * s).max(16.0);
    let tw = fonts.measure_text(Face::SansBold, size, "Undo");
    let (cx, cy) = r.centre();
    fonts.draw_text(
        canvas,
        Face::SansBold,
        size,
        cx as f32 - tw / 2.0,
        cy as f32 + size * 0.35,
        "Undo",
    );
    r
}

/// The remove bar: black, with the highlight's quote on one line in
/// white and a white-outlined Remove button. Returns its hit areas.
pub fn draw_remove_bar(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    quote: &str,
) -> RemoveBarHits {
    let hits = remove_bar_layout(w, h);
    canvas.fill_rect(0, hits.bar.y, w, hits.bar.h as u32, 0);
    let s = scale(w);
    let size = (40.0 * s).max(16.0);
    let mx = margin(w);
    let room = (hits.remove.x as f32 - mx - 24.0 * s).max(0.0);
    let q = fit(fonts, Face::Sans, size, quote, room);
    let (bar_cx, bar_cy) = hits.bar.centre();
    let _ = bar_cx;
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        size,
        mx,
        bar_cy as f32 + size * 0.35,
        &q,
        255,
    );
    let r = hits.remove;
    canvas.fill_rect(r.x, r.y, r.w as u32, 2, 255);
    canvas.fill_rect(r.x, r.y + r.h - 2, r.w as u32, 2, 255);
    canvas.fill_rect(r.x, r.y, 2, r.h as u32, 255);
    canvas.fill_rect(r.x + r.w - 2, r.y, 2, r.h as u32, 255);
    let tw = fonts.measure_text(Face::SansBold, size, "Remove");
    let (cx, cy) = r.centre();
    fonts.draw_text_ink(
        canvas,
        Face::SansBold,
        size,
        cx as f32 - tw / 2.0,
        cy as f32 + size * 0.35,
        "Remove",
        255,
    );
    hits
}

// ---------------------------------------------------------------- error

/// A plain message screen; any tap dismisses it.
pub fn draw_error(fonts: &mut Fonts, w: u32, h: u32, message: &str) -> (Canvas, Rect) {
    let mut canvas = Canvas::new(w, h);
    let s = scale(w);
    let mx = margin(w);
    let size = (42.0 * s).max(18.0);
    let lines = wrap_lines(fonts, Face::Sans, size, message, w as f32 - 2.0 * mx, 8);
    draw_text_lines(
        fonts,
        &mut canvas,
        Face::Sans,
        size,
        mx,
        (240.0 * s).max(80.0),
        &lines,
        size * 1.35,
        0,
    );
    let hint = "Tap to go back to the library.";
    let hsize = (36.0 * s).max(15.0);
    let lines = wrap_lines(fonts, Face::Sans, hsize, hint, w as f32 - 2.0 * mx, 3);
    let gap = lines_hint_gap(message, fonts, size, w, mx);
    draw_text_lines(
        fonts,
        &mut canvas,
        Face::Sans,
        hsize,
        mx,
        (240.0 * s).max(80.0) + size * 1.35 * gap,
        &lines,
        hsize * 1.35,
        110,
    );
    (canvas, Rect::new(0, 0, w as i32, h as i32))
}

fn lines_hint_gap(message: &str, fonts: &mut Fonts, size: f32, w: u32, mx: f32) -> f32 {
    wrap_lines(fonts, Face::Sans, size, message, w as f32 - 2.0 * mx, 8).len() as f32 + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PHASE_DOWN, PHASE_MOVE, PHASE_UP};

    #[test]
    fn tap_within_24px_and_700ms() {
        let mut t = TapTracker::new();
        assert_eq!(t.feed(PHASE_DOWN, 1, 100, 100, 1000), None);
        assert_eq!(t.feed(PHASE_UP, 1, 110, 108, 1500), Some((100, 100)));
        // Too far.
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 130, 100, 100), None);
        // Exactly 24 px (15-... use 24,0) passes; 25 fails.
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 124, 100, 100), Some((100, 100)));
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 125, 100, 100), None);
    }

    #[test]
    fn tap_too_slow_or_cancelled_or_moved() {
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        t.feed(PHASE_MOVE, 1, 12, 12, 800);
        assert_eq!(t.feed(PHASE_UP, 1, 10, 10, 701), None, "over 700 ms");
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        assert_eq!(
            t.feed(PHASE_UP, 1, 10, 10, 700),
            Some((10, 10)),
            "700 ms passes"
        );
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        t.feed(PHASE_CANCEL, 1, 10, 10, 10);
        assert_eq!(t.feed(PHASE_UP, 1, 10, 10, 20), None);
        // Up without down, and a different finger's up.
        let mut t = TapTracker::new();
        assert_eq!(t.feed(PHASE_UP, 4, 10, 10, 0), None);
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        assert_eq!(t.feed(PHASE_UP, 2, 10, 10, 10), None);
    }

    #[test]
    fn second_finger_cancels_tap() {
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        t.feed(PHASE_DOWN, 2, 300, 300, 50);
        assert_eq!(t.feed(PHASE_UP, 2, 300, 300, 80), None, "second finger up");
        assert_eq!(
            t.feed(PHASE_UP, 1, 100, 100, 100),
            None,
            "first finger poisoned"
        );
        // A clean tap afterwards still works.
        t.feed(PHASE_DOWN, 1, 100, 100, 200);
        assert_eq!(t.feed(PHASE_UP, 1, 100, 100, 250), Some((100, 100)));
    }

    #[test]
    fn pt_conversion_is_226ppi() {
        assert!((pt_to_px(11.0) - 11.0 * 226.0 / 72.0).abs() < 0.01);
        assert!((pt_to_px(72.0) - 226.0).abs() < 0.01);
        // It is not the Kindle conversion.
        assert!((pt_to_px(11.0) - 11.0 * 167.0 / 72.0).abs() > 1.0);
    }

    #[test]
    fn reader_settings_centred_measure_about_65_chars_at_default() {
        let s = reader_settings(1404, 1872, 11);
        assert_eq!(s.width, 1404);
        assert_eq!(s.margin_px, 162);
        assert!(
            s.bottom_px > folio_layout::FOOTER_PX,
            "own footer band, not the Kindle 30px"
        );
        let mut fonts = Fonts::new();
        let sample = "The quick brown fox jumps over the lazy dog while the library keeps";
        let w = fonts.measure_text(Face::Serif, s.size_px, sample);
        let content = s.width as f32 - 2.0 * s.margin_px as f32;
        // ~65 chars measured against the content width, within a loose band.
        let chars = sample.chars().count() as f32 * content / w;
        assert!(
            (55.0..=80.0).contains(&chars),
            "about {chars} chars per line"
        );
    }

    #[test]
    fn library_layout_paging_and_min_targets() {
        let l = library_layout(1404, 1872, 100, Some(0), 0);
        assert!(l.featured.is_some());
        assert!(l.pages > 1);
        assert!(l.prev.is_none(), "no prev on first page");
        assert!(l.next.is_some());
        assert!(l.close.h >= 80 && l.close.w >= 80);
        assert!(l.close.y + l.close.h < l.featured.unwrap().y);
        for (_, r) in &l.rows {
            assert!(r.h >= 80, "row at least 80px: {r:?}");
            assert!(r.w >= 80);
        }
        // Every listed book appears exactly once across pages.
        let mut seen = Vec::new();
        for p in 0..l.pages {
            let lp = library_layout(1404, 1872, 100, Some(0), p);
            for (idx, _) in lp.rows {
                assert!(!seen.contains(&idx));
                seen.push(idx);
            }
        }
        assert_eq!(seen.len(), 99);
        // Small screens still lay out.
        let l = library_layout(700, 900, 3, None, 0);
        assert_eq!(l.rows.len(), 3);
    }

    #[test]
    fn bar_layout_buttons_are_big_and_inside_strip() {
        let b = bar_layout(1404, 1872);
        assert_eq!(b.strip.h, 140);
        for r in [b.library, b.minus, b.plus] {
            assert!(r.h >= 80, "{r:?}");
            assert!(r.w >= 80, "{r:?}");
            assert!(b.strip.contains(r.x, r.y));
            assert!(b.strip.contains(r.x + r.w - 1, r.y + r.h - 1));
        }
        assert!(b.library.x + b.library.w < b.minus.x);
        assert!(b.minus.x + b.minus.w < b.plus.x);
        let small = bar_layout(700, 900);
        assert!(small.plus.x + small.plus.w <= 700);
    }

    #[test]
    fn grey_meta_shows_highlight_count_only_when_nonzero() {
        assert_eq!(grey_meta("page 3/18", 0), "page 3/18");
        assert_eq!(grey_meta("page 3/18", 1), "page 3/18 · 1 highlight");
        assert_eq!(grey_meta("", 4), "4 highlights");
        assert_eq!(grey_meta("", 0), "");
    }

    #[test]
    fn remove_bar_sits_above_the_footer_with_a_big_button() {
        let b = remove_bar_layout(1404, 1872);
        assert!(b.remove.h >= 80 && b.remove.w >= 80, "{b:?}");
        assert_eq!(b.bar.y + b.bar.h, 1872 - footer_h(1404) as i32);
        assert!(b.bar.contains(b.remove.x, b.remove.y));
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(700, 900);
        let hits = draw_remove_bar(&mut fonts, &mut c, 700, 900, "a quoted passage here");
        let row = (hits.bar.y as u32 * 700) as usize;
        assert!(
            c.pixels[row..row + 700].iter().all(|&v| v == 0),
            "black bar"
        );
        assert!(c.pixels.contains(&255), "white quote/button ink");
    }

    fn entry(title: &str) -> LibEntry {
        LibEntry {
            rel: format!("{title}.txt"),
            title: title.to_string(),
            author: Some("Some Author".into()),
            opened: 0,
            place_label: "Chapter 1".into(),
            highlights: 0,
        }
    }

    #[test]
    fn library_and_reader_screens_draw_ink() {
        let mut fonts = Fonts::new();
        let entries = vec![entry("First Book"), entry("Second Book")];
        let (c, layout) = draw_library(&mut fonts, 700, 900, &entries, Some(0), 0, "/books");
        assert!(layout.featured.is_some());
        assert_eq!(layout.rows.len(), 1);
        assert!(c.pixels.iter().any(|&v| v < 128), "library has ink");
        // Empty library names the folder.
        let (c, _) = draw_library(&mut fonts, 700, 900, &[], None, 0, "/home/root/folio/books");
        assert!(c.pixels.iter().any(|&v| v < 128));
        // Bar draws white on black at the top.
        let mut c = Canvas::new(700, 900);
        let hits = draw_bar(&mut fonts, &mut c, 700, 900, "A Long Title Here");
        assert!(c.pixels[0..700].iter().all(|&v| v == 0), "black bar row 0");
        assert!(hits
            .strip
            .contains(hits.plus.centre().0, hits.plus.centre().1));
        // Footer draws ink in its band.
        let mut c = Canvas::new(700, 900);
        draw_reader_footer(&mut fonts, &mut c, 700, 900, "Chapter 1", "3 / 18", 0.4);
        let band = &c.pixels[(900 - 40) * 700..];
        assert!(band.iter().any(|&v| v < 128));
    }
}

//! The reading page as drawn to the v2 design (SPEC.md "Reading",
//! "Touch", "Marking", "Two pages" geometry, portrait only — the
//! spread is hidden until it lands). Pure drawing: layout breaks
//! come from `folio-layout` with the reMarkable `PageStyle`; this
//! module places the text box (centred, or shifted left when the
//! page has marks — only x changes), the ruled initial, margin
//! quotes, the progress line, the tools strip, the quote panel and
//! the Undo affordance, and returns their hit areas with the canvas.

use std::time::Instant;

use folio_layout::fonts::has_devanagari;
use folio_layout::{drop_initial, render, Canvas, Face, Fonts, PageTextLine, Settings};

use crate::app::{highlight_rects_for, Reader};
use crate::highlights::draw_bands;
use crate::icons;
use crate::ui::Rect;

pub const INK: u8 = 0;
pub const GRAY68: u8 = 68;
pub const RULE85: u8 = 85;
pub const ORNAMENT119: u8 = 119;

/// Scale factor for chrome sizes, 1.0 on the real panel.
fn scale(w: u32) -> f32 {
    (w as f32 / 1404.0).clamp(0.25, 1.25)
}

fn px(v: f32, s: f32) -> i32 {
    (v * s).round() as i32
}

/// Text box at full size: width 1080 always, y from 120, height 1580.
pub fn text_box(w: u32, h: u32, marked: bool) -> Rect {
    let s = scale(w);
    Rect::new(
        px(if marked { 56.0 } else { 162.0 }, s),
        px(120.0, s),
        px(1080.0, s),
        px(1580.0, s).min(h as i32),
    )
}

/// Top of the bottom strip (full size 1724).
pub fn strip_top(w: u32, h: u32) -> i32 {
    h as i32 - px(148.0, scale(w))
}

/// Rect of the progress line band (full size y 1796, x 162..1242).
pub fn progress_rect(w: u32, h: u32) -> (i32, i32, i32, i32) {
    let s = scale(w);
    (0, h as i32 - px(148.0, s), w as i32, px(148.0, s))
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

// ---------------------------------------------------------- progress

/// Progress line: 2 px gray, ink up to the end of this page, an ink
/// tick at each chapter start. `ticks` are 0..1 fractions.
pub fn draw_progress(canvas: &mut Canvas, w: u32, h: u32, frac_end: f32, ticks: &[f32]) {
    let s = scale(w);
    let y = h as i32 - px(76.0, s);
    let x0 = px(162.0, s);
    let x1 = px(1242.0, s);
    canvas.fill_rect(x0, y, (x1 - x0) as u32, px(2.0, s).max(1) as u32, RULE85);
    let ink_w = ((x1 - x0) as f32 * frac_end.clamp(0.0, 1.0)).round() as u32;
    canvas.fill_rect(x0, y - px(3.0, s), ink_w, px(8.0, s).max(1) as u32, INK);
    for &t in ticks {
        if t <= 0.0 || t >= 1.0 {
            continue;
        }
        let tx = x0 + ((x1 - x0) as f32 * t).round() as i32;
        canvas.fill_rect(
            tx - px(1.0, s),
            y - px(12.0, s),
            px(2.0, s).max(1) as u32,
            px(24.0, s) as u32,
            INK,
        );
    }
}

// ------------------------------------------------------------- initial

/// The ruled initial square: outer frame, inner frame, level lines
/// and the letter (bold, white halo first, then ink).
pub fn draw_initial(fonts: &mut Fonts, canvas: &mut Canvas, x: i32, y: i32, letter: char) {
    let s = scale(canvas.width);
    let sq = px(136.0, s);
    let t = px(4.0, s).max(1);
    canvas.fill_rect(x, y, sq as u32, sq as u32, 255);
    // Outer frame 4 px, inner frame 2 px at 7 px in.
    canvas.fill_rect(x, y, sq as u32, t as u32, INK);
    canvas.fill_rect(x, y + sq - t, sq as u32, t as u32, INK);
    canvas.fill_rect(x, y, t as u32, sq as u32, INK);
    canvas.fill_rect(x + sq - t, y, t as u32, sq as u32, INK);
    let inp = px(7.0, s);
    let it = px(2.0, s).max(1);
    let ix = x + inp;
    let iy = y + inp;
    let is = sq - 2 * inp;
    canvas.fill_rect(ix, iy, is as u32, it as u32, ORNAMENT119);
    canvas.fill_rect(ix, iy + is - it, is as u32, it as u32, ORNAMENT119);
    canvas.fill_rect(ix, iy, it as u32, is as u32, ORNAMENT119);
    canvas.fill_rect(ix + is - it, iy, it as u32, is as u32, ORNAMENT119);
    // Level lines every 8 px inside the inner frame.
    let step = px(8.0, s).max(2);
    let mut ly = iy + step;
    while ly < iy + is - it {
        canvas.fill_rect(ix + it, ly, (is - 2 * it) as u32, it as u32, ORNAMENT119);
        ly += step;
    }
    // Letter: bold at 0.76 of the square, centred, baseline at 0.77.
    let size = 0.76 * sq as f32;
    let text = letter.to_string();
    let tw = fonts.measure_text(Face::SerifBold, size, &text);
    let tx = x as f32 + (sq as f32 - tw) / 2.0;
    let base = y as f32 + 0.77 * sq as f32;
    let halo = px(7.0, s).max(1) as f32;
    for (dx, dy) in [
        (-halo, 0.0),
        (halo, 0.0),
        (0.0, -halo),
        (0.0, halo),
        (-halo * 0.7, -halo * 0.7),
        (halo * 0.7, -halo * 0.7),
        (-halo * 0.7, halo * 0.7),
        (halo * 0.7, halo * 0.7),
    ] {
        fonts.draw_text_ink(
            canvas,
            Face::SerifBold,
            size,
            tx + dx,
            base + dy,
            &text,
            255,
        );
    }
    fonts.draw_text_ink(canvas, Face::SerifBold, size, tx, base, &text, INK);
}

// -------------------------------------------------------- margin quotes

/// Margin quotes beside their lines: 5 px bar at x 1150, text at
/// x 1170, at most 4 lines, tops at least 176 px apart, nothing
/// starting at or below y 1600. `items` are (top_y, quote) sorted.
pub fn draw_margin_quotes(fonts: &mut Fonts, canvas: &mut Canvas, w: u32, items: &[(i32, String)]) {
    let s = scale(w);
    let size = 25.0 * s;
    let lh = 37.0 * s;
    let bar_x = px(1150.0, s);
    let text_x = px(1170.0, s) as f32;
    let max_w = (w as f32 - text_x - 20.0 * s).max(0.0);
    let mut last_top = i32::MIN / 2;
    for (top, quote) in items {
        let top = (*top).max(last_top + px(176.0, s));
        if top >= px(1600.0, s) {
            continue;
        }
        last_top = top;
        let face = if has_devanagari(quote) {
            Face::Serif
        } else {
            Face::SerifItalic
        };
        let lines = folio_layout::wrap_lines(fonts, face, size, quote, max_w, 4);
        let text_h = (lines.len() as f32 * lh).ceil() as i32;
        canvas.fill_rect(
            bar_x,
            top,
            px(5.0, s).max(1) as u32,
            text_h.max(px(37.0, s)) as u32,
            INK,
        );
        draw_text_lines(
            fonts,
            canvas,
            face,
            size,
            text_x,
            top as f32 + size * 1.1,
            &lines,
            lh,
            INK,
        );
    }
}

// ------------------------------------------------------------ tools strip

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolsHits {
    pub strip: Rect,
    pub home: Rect,
    pub contents: Rect,
    pub notes: Rect,
    pub minus: Rect,
    pub plus: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfToolsHits {
    pub strip: Rect,
    pub home: Rect,
    pub trim: Rect,
    pub minus: Rect,
    pub plus: Rect,
}

fn strip_bg(canvas: &mut Canvas, w: u32, h: u32) -> (f32, i32) {
    let s = scale(w);
    let top = strip_top(w, h);
    canvas.fill_rect(0, top, w, (h as i32 - top) as u32, 255);
    canvas.fill_rect(0, top, w, px(3.0, s).max(1) as u32, INK);
    (s, top)
}

fn tool_group(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    cx: i32,
    cy: i32,
    s: f32,
    label: &str,
    draw_icon: &dyn Fn(&mut Canvas, i32, i32, i32),
) -> Rect {
    let icon = px(40.0, s);
    let gap = px(12.0, s);
    let lsize = 28.0 * s;
    let lw = fonts.measure_text(Face::Sans, lsize, label);
    let total = icon + gap + lw as i32;
    let ix = cx - total / 2;
    draw_icon(canvas, ix, cy - icon / 2, icon);
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        lsize,
        (ix + icon + gap) as f32,
        cy as f32 + lsize * 0.35,
        label,
        INK,
    );
    Rect::new(ix, cy - icon / 2, total, icon)
}

/// The reading tools strip: info line (chapter left, page right),
/// then Home / Contents / Notes / A- / A+. Two pages is hidden
/// until the spread lands (item 6), so five groups share the row.
pub fn draw_tools(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    info_left: &str,
    info_right: &str,
) -> ToolsHits {
    let (s, top) = strip_bg(canvas, w, h);
    let isz = 25.0 * s;
    let ibase = top as f32 + px(33.0, s) as f32;
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        isz,
        px(64.0, s) as f32,
        ibase,
        info_left,
        GRAY68,
    );
    let rw = fonts.measure_text(Face::Sans, isz, info_right);
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        isz,
        px(1340.0, s) as f32 - rw,
        ibase,
        info_right,
        GRAY68,
    );
    let tools_y = h as i32 - px(104.0, s);
    let tools_h = px(100.0, s);
    let cy = tools_y + tools_h / 2;
    let x0 = px(40.0, s);
    let x1 = px(1364.0, s);
    let col = (x1 - x0) / 5;
    let centre = |i: i32| x0 + col * i + col / 2;
    let col_rect = |i: i32| Rect::new(x0 + col * i, tools_y, col, tools_h);
    tool_group(fonts, canvas, centre(0), cy, s, "Home", &|c, ix, iy, sz| {
        icons::home(c, ix, iy, sz, INK)
    });
    tool_group(
        fonts,
        canvas,
        centre(1),
        cy,
        s,
        "Contents",
        &|c, ix, iy, sz| icons::contents(c, ix, iy, sz, INK),
    );
    tool_group(
        fonts,
        canvas,
        centre(2),
        cy,
        s,
        "Notes",
        &|c, ix, iy, sz| icons::notes(c, ix, iy, sz, INK),
    );
    // A- / A+ as type, centred in their columns.
    let mut draw_a = |canvas: &mut Canvas, i: i32, label: &str, big: bool| {
        let size = if big { 40.0 * s } else { 28.0 * s };
        let face = if big { Face::Serif } else { Face::Sans };
        let tw = fonts.measure_text(face, size, label);
        fonts.draw_text_ink(
            canvas,
            face,
            size,
            centre(i) as f32 - tw / 2.0,
            cy as f32 + size * 0.35,
            label,
            INK,
        );
    };
    draw_a(canvas, 3, "A-", false);
    draw_a(canvas, 4, "A+", true);
    ToolsHits {
        strip: Rect::new(0, top, w as i32, h as i32 - top),
        home: col_rect(0),
        contents: col_rect(1),
        notes: col_rect(2),
        minus: col_rect(3),
        plus: col_rect(4),
    }
}

/// The PDF strip: Home / Show-or-Trim margins / page label / − /
/// level / +. No page map in this version.
pub fn draw_pdf_tools(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    trimmed: bool,
    page_label: &str,
    level_label: &str,
) -> PdfToolsHits {
    let (s, top) = strip_bg(canvas, w, h);
    let tools_y = top + px(26.0, s);
    let tools_h = px(100.0, s);
    let cy = tools_y + tools_h / 2;
    let x0 = px(40.0, s);
    let x1 = px(1364.0, s);
    let col = (x1 - x0) / 6;
    let centre = |i: i32| x0 + col * i + col / 2;
    let col_rect = |i: i32| Rect::new(x0 + col * i, tools_y, col, tools_h);
    tool_group(fonts, canvas, centre(0), cy, s, "Home", &|c, ix, iy, sz| {
        icons::home(c, ix, iy, sz, INK)
    });
    tool_group(
        fonts,
        canvas,
        centre(1),
        cy,
        s,
        if trimmed {
            "Show margins"
        } else {
            "Trim margins"
        },
        &|c, ix, iy, sz| icons::margins(c, ix, iy, sz, INK),
    );
    let lsize = 28.0 * s;
    let centre_text = |fonts: &mut Fonts, canvas: &mut Canvas, i: i32, text: &str| {
        let tw = fonts.measure_text(Face::Sans, lsize, text);
        fonts.draw_text_ink(
            canvas,
            Face::Sans,
            lsize,
            centre(i) as f32 - tw / 2.0,
            cy as f32 + lsize * 0.35,
            text,
            INK,
        );
    };
    centre_text(fonts, canvas, 2, page_label);
    let icon = px(40.0, s);
    icons::minus(canvas, centre(3) - icon / 2, cy - icon / 2, icon, INK);
    centre_text(fonts, canvas, 4, level_label);
    icons::plus(canvas, centre(5) - icon / 2, cy - icon / 2, icon, INK);
    PdfToolsHits {
        strip: Rect::new(0, top, w as i32, h as i32 - top),
        home: col_rect(0),
        trim: col_rect(1),
        minus: col_rect(3),
        plus: col_rect(5),
    }
}

// ------------------------------------------------------------ quote panel

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuotePanelHits {
    pub panel: Rect,
    pub remove: Rect,
    pub all_notes: Rect,
    pub done: Rect,
}

/// Quote panel from the bottom: quote (italic, ≤6 lines), page
/// label, then Remove / All notes / Done buttons.
pub fn draw_quote_panel(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    quote: &str,
    page_label: &str,
) -> QuotePanelHits {
    let s = scale(w);
    let pad_x = px(162.0, s);
    let content_w = (w as i32 - 2 * pad_x) as f32;
    let qsize = 38.0 * s;
    let qlh = 58.0 * s;
    let face = if has_devanagari(quote) {
        Face::Serif
    } else {
        Face::SerifItalic
    };
    let lines = folio_layout::wrap_lines(fonts, face, qsize, quote, content_w, 6);
    let q_h = (lines.len() as f32 * qlh).ceil() as i32;
    let page_h = px(42.0, s);
    let btn_h = px(100.0, s);
    let panel_h = px(36.0, s) + q_h + px(16.0, s) + page_h + px(24.0, s) + btn_h + px(40.0, s);
    let top = h as i32 - panel_h;
    canvas.fill_rect(0, top, w, panel_h as u32, 255);
    canvas.fill_rect(0, top, w, px(3.0, s).max(1) as u32, INK);
    let mut y = top + px(36.0, s);
    draw_text_lines(
        fonts,
        canvas,
        face,
        qsize,
        pad_x as f32,
        y as f32 + qsize * 1.05,
        &lines,
        qlh,
        INK,
    );
    y += q_h + px(16.0, s);
    if !page_label.is_empty() {
        fonts.draw_text_ink(
            canvas,
            Face::Serif,
            28.0 * s,
            pad_x as f32,
            y as f32 + 28.0 * s,
            page_label,
            GRAY68,
        );
    }
    y += page_h + px(24.0, s);
    let mut btn = |canvas: &mut Canvas, x: i32, bw: i32, label: &str, black: bool| {
        if black {
            canvas.fill_rect(x, y, bw as u32, btn_h as u32, INK);
        } else {
            canvas.fill_rect(x, y, bw as u32, btn_h as u32, 255);
            canvas.fill_rect(x, y, bw as u32, px(3.0, s).max(1) as u32, INK);
            canvas.fill_rect(
                x,
                y + btn_h - px(3.0, s).max(1),
                bw as u32,
                px(3.0, s).max(1) as u32,
                INK,
            );
            canvas.fill_rect(x, y, px(3.0, s).max(1) as u32, btn_h as u32, INK);
            canvas.fill_rect(
                x + bw - px(3.0, s).max(1),
                y,
                px(3.0, s).max(1) as u32,
                btn_h as u32,
                INK,
            );
        }
        let size = 34.0 * s;
        let tw = fonts.measure_text(Face::SansBold, size, label);
        fonts.draw_text_ink(
            canvas,
            Face::SansBold,
            size,
            x as f32 + (bw as f32 - tw) / 2.0,
            y as f32 + btn_h as f32 / 2.0 + size * 0.35,
            label,
            if black { 255 } else { INK },
        );
        Rect::new(x, y, bw, btn_h)
    };
    let remove = btn(canvas, pad_x, px(230.0, s), "Remove", false);
    let all_notes = btn(
        canvas,
        pad_x + px(254.0, s),
        px(270.0, s),
        "All notes",
        false,
    );
    let done_w = px(200.0, s);
    let done = btn(canvas, w as i32 - pad_x - done_w, done_w, "Done", true);
    QuotePanelHits {
        panel: Rect::new(0, top, w as i32, panel_h),
        remove,
        all_notes,
        done,
    }
}

/// Plain placeholder screen (Contents/Notes until the other
/// screens land). One clearly marked stand-in.
pub fn draw_placeholder(fonts: &mut Fonts, canvas: &mut Canvas, w: u32, h: u32, title: &str) {
    let s = scale(w);
    canvas.fill_rect(0, 0, w, h, 255);
    let tsize = 60.0 * s;
    fonts.draw_text_ink(
        canvas,
        Face::SansBold,
        tsize,
        px(112.0, s) as f32,
        px(156.0, s) as f32,
        title,
        INK,
    );
    let msize = 36.0 * s;
    let msg = "This screen is coming with the next set of screens.";
    let lines = folio_layout::wrap_lines(
        fonts,
        Face::Serif,
        msize,
        msg,
        (w as f32 - px(224.0, s) as f32).max(0.0),
        4,
    );
    draw_text_lines(
        fonts,
        canvas,
        Face::Serif,
        msize,
        px(112.0, s) as f32,
        px(260.0, s) as f32,
        &lines,
        msize * 1.5,
        GRAY68,
    );
}

// --------------------------------------------------------------- render

pub type RenderedReader = (
    Canvas,
    Option<ToolsHits>,
    Vec<PageTextLine>,
    Option<QuotePanelHits>,
);

/// Draws the current reader page: text (styled layout), highlight
/// bands, margin quotes, chapter opening + initial, progress (or
/// the tools strip), quote panel, and the Undo affordance.
pub fn render_reader(
    fonts: &mut Fonts,
    reader: &mut Reader,
    settings: &Settings,
) -> RenderedReader {
    let page = reader.page(fonts, settings);
    let lines = page.text_lines();
    let mut canvas = Canvas::new(settings.width, settings.height);
    render(fonts, &page, &mut canvas);
    let s = scale(settings.width);
    let marked = reader.marks_on_page;
    let tbox = text_box(settings.width, settings.height, marked);

    // Chapter opening: blank the layout heading lines and set the
    // name/title ourselves in the space they occupied.
    if reader.is_chapter_start_page() {
        if let Some((hbars, name, title)) = reader.chapter_opening() {
            let hlines: Vec<&PageTextLine> =
                lines.iter().filter(|l| hbars.contains(&l.block)).collect();
            if let (Some(first), Some(last)) = (hlines.first(), hlines.last()) {
                let y0 = first.y_top as i32 - px(6.0, s);
                // Blank through any title paragraph after the headings
                // (Alice: heading, then a title paragraph, then body).
                let _ = hbars;
                let y1 = reader
                    .first_para_text()
                    .and_then(|(pb, _)| {
                        lines.iter().find(|l| l.block == pb).map(|l| l.y_top as i32)
                    })
                    .unwrap_or((last.y_top + last.height).ceil() as i32 + px(6.0, s));
                canvas.fill_rect(tbox.x, y0, tbox.w as u32, (y1 - y0).max(0) as u32, 255);
                let mut y = y0 as f32;
                if !name.is_empty() {
                    let nsize = 30.0 * s;
                    fonts.draw_text_ink(
                        &mut canvas,
                        Face::Serif,
                        nsize,
                        tbox.x as f32,
                        y + nsize * 1.1,
                        &name,
                        GRAY68,
                    );
                    y += nsize * 1.5;
                }
                let tsize = 54.0 * s;
                fonts.draw_text_ink(
                    &mut canvas,
                    Face::Serif,
                    tsize,
                    tbox.x as f32,
                    y + tsize * 1.05,
                    &title,
                    INK,
                );
            }
        }
        // Ruled initial for a Latin first paragraph.
        if let Some((block, text)) = reader.first_para_text() {
            if let Some((letter, _)) = drop_initial(&text) {
                if let Some(line) = lines.iter().find(|l| l.block == block) {
                    draw_initial(
                        fonts,
                        &mut canvas,
                        tbox.x,
                        line.y_top as i32 + px(8.0, s),
                        letter,
                    );
                }
            }
        }
    }

    // Highlight bands + margin quotes.
    let bands = highlight_rects_for(fonts, reader, &lines);
    draw_bands(&mut canvas, &bands);
    if marked && !bands.is_empty() {
        let mut by_idx: Vec<(usize, i32)> = Vec::new();
        for (idx, r) in &bands {
            match by_idx.iter_mut().find(|(i, _)| i == idx) {
                Some((_, top)) => *top = (*top).min(r.y),
                None => by_idx.push((*idx, r.y)),
            }
        }
        by_idx.sort_by_key(|(_, top)| *top);
        let items: Vec<(i32, String)> = by_idx
            .iter()
            .filter_map(|(idx, top)| {
                reader
                    .highlights
                    .highlights
                    .get(*idx)
                    .map(|h| (*top, h.quote.clone()))
            })
            .collect();
        draw_margin_quotes(fonts, &mut canvas, settings.width, &items);
    }

    // Progress (hidden under the strip) or the strip itself.
    let mut tools_hits = None;
    if reader.bar_open {
        let (left, right) = reader.strip_info_lines();
        tools_hits = Some(draw_tools(
            fonts,
            &mut canvas,
            settings.width,
            settings.height,
            &left,
            &right,
        ));
    } else {
        draw_progress(
            &mut canvas,
            settings.width,
            settings.height,
            reader.progress_fraction(),
            &reader.tick_fractions(),
        );
    }

    // Quote panel replaces the old remove bar.
    let panel_hits = reader.remove_bar.as_ref().map(|(_, quote)| {
        draw_quote_panel(
            fonts,
            &mut canvas,
            settings.width,
            settings.height,
            quote,
            &reader.panel_page_label(),
        )
    });

    // Undo: in the margin at the new mark's top when there is room,
    // else bottom right. Never over the quote panel.
    if reader.remove_bar.is_none() && reader.undo_until.is_some_and(|t| Instant::now() < t) {
        let rect = undo_rect_for(reader, &bands, settings.width, settings.height);
        draw_undo(fonts, &mut canvas, rect);
        reader.undo_rect = Some(rect);
    } else {
        reader.undo_rect = None;
        if reader.undo_until.is_some_and(|t| Instant::now() >= t) {
            reader.undo_until = None;
        }
    }

    (canvas, tools_hits, lines, panel_hits)
}

fn undo_rect_for(reader: &Reader, bands: &[(usize, Rect)], w: u32, h: u32) -> Rect {
    let s = scale(w);
    if reader.marks_on_page {
        // Top of the most recently touched highlight on this page.
        let mut best: Option<(u64, i32)> = None;
        for (idx, r) in bands {
            if let Some(hl) = reader.highlights.highlights.get(*idx) {
                if best.is_none_or(|(t, _)| hl.touched_ms >= t) {
                    best = Some((hl.touched_ms, r.y));
                }
            }
        }
        if let Some((_, top)) = best {
            if top < px(1600.0, s) {
                return Rect::new(px(1168.0, s), top, px(200.0, s), px(100.0, s));
            }
        }
    }
    // Fallback: bottom right, right edge 1242, 24 px from the bottom.
    let bw = px(200.0, s);
    let bh = px(100.0, s);
    Rect::new(px(1242.0, s) - bw, h as i32 - px(24.0, s) - bh, bw, bh)
}

fn draw_undo(fonts: &mut Fonts, canvas: &mut Canvas, r: Rect) {
    let s = scale(canvas.width);
    canvas.fill_rect(r.x, r.y, r.w as u32, r.h as u32, 255);
    let t = px(3.0, s).max(1);
    canvas.fill_rect(r.x, r.y, r.w as u32, t as u32, INK);
    canvas.fill_rect(r.x, r.y + r.h - t, r.w as u32, t as u32, INK);
    canvas.fill_rect(r.x, r.y, t as u32, r.h as u32, INK);
    canvas.fill_rect(r.x + r.w - t, r.y, t as u32, r.h as u32, INK);
    let icon = px(40.0, s);
    let cy = r.y + r.h / 2;
    icons::undo(canvas, r.x + px(20.0, s), cy - icon / 2, icon, INK);
    let size = 34.0 * s;
    fonts.draw_text_ink(
        canvas,
        Face::SansBold,
        size,
        (r.x + px(72.0, s)) as f32,
        cy as f32 + size * 0.35,
        "Undo",
        INK,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_and_panel_hit_areas() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(1404, 1872);
        let hits = draw_tools(
            &mut fonts,
            &mut c,
            1404,
            1872,
            "Chapter Seven: A Mad Tea-Party",
            "Page 8 of 14",
        );
        assert_eq!(hits.strip.y, 1724);
        assert_eq!(hits.strip.h, 148);
        for r in [hits.home, hits.contents, hits.notes, hits.minus, hits.plus] {
            assert_eq!(r.y, 1768, "{r:?}");
            assert_eq!(r.h, 100);
            assert!(r.w >= 100);
        }
        assert!(hits.home.x < hits.contents.x && hits.contents.x < hits.notes.x);
        assert!(hits.notes.x < hits.minus.x && hits.minus.x < hits.plus.x);
        assert!(hits.plus.x + hits.plus.w <= 1364);

        let mut c = Canvas::new(1404, 1872);
        let p = draw_quote_panel(
            &mut fonts,
            &mut c,
            1404,
            1872,
            "a quoted passage here",
            "page 8",
        );
        assert_eq!(p.panel.y + p.panel.h, 1872, "panel anchored at bottom");
        assert!(
            p.remove.y == p.all_notes.y && p.all_notes.y == p.done.y,
            "buttons share a row"
        );
        assert!(p.remove.x < p.all_notes.x && p.all_notes.x < p.done.x);
        assert!(p.done.x + p.done.w <= 1404 - 162 + 1);

        let mut c = Canvas::new(1404, 1872);
        let pdf = draw_pdf_tools(&mut fonts, &mut c, 1404, 1872, true, "Page 1 of 3", "Fit");
        assert_eq!(pdf.strip.y, 1724);
        assert!(pdf.home.x < pdf.trim.x && pdf.trim.x < pdf.minus.x && pdf.minus.x < pdf.plus.x);
        assert_eq!(pdf.trim.y, 1750);
    }

    #[test]
    fn text_box_two_positions_same_measure() {
        let a = text_box(1404, 1872, false);
        let b = text_box(1404, 1872, true);
        assert_eq!((a.x, a.y, a.w, a.h), (162, 120, 1080, 1580));
        assert_eq!((b.x, b.w), (56, 1080), "only x changes");
    }
}

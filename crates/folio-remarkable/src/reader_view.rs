//! The reading page as drawn to the v2 design (SPEC.md "Reading",
//! "Touch", "Marking", "Two pages" geometry, portrait only — the
//! spread is in `spread`). Pure drawing: layout breaks and
//! the room for the chapter opening come from `folio-layout` with the reMarkable `PageStyle`; this
//! module places the text box (centred, or shifted left when the
//! page has marks — only x changes), the ruled initial, margin
//! quotes, the progress line, the tools strip, the quote panel and
//! the Undo affordance, and returns their hit areas with the canvas.

use folio_layout::fonts::has_devanagari;
use folio_layout::{drop_initial, render, Canvas, Face, Fonts, PageTextLine, Settings};

use crate::app::{highlight_rects_for, Reader};
use crate::highlights::draw_bands;
use crate::screens::Icon;
use crate::ui::{ButtonIcon, ButtonSpec, ButtonStyle, Rect, RowPiece};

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
/// tick at each chapter start. `ticks` are 0..1 fractions. Nothing is
/// drawn from x `stop` on (the Undo button's place), if given.
pub fn draw_progress(
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    frac_end: f32,
    ticks: &[f32],
    stop: Option<i32>,
) {
    let s = scale(w);
    let y = h as i32 - px(76.0, s);
    let x0 = px(162.0, s);
    let x1 = px(1242.0, s);
    let end = stop.unwrap_or(x1).clamp(x0, x1);
    canvas.fill_rect(x0, y, (end - x0) as u32, px(2.0, s).max(1) as u32, RULE85);
    let ink_w = ((x1 - x0) as f32 * frac_end.clamp(0.0, 1.0)).round() as i32;
    canvas.fill_rect(
        x0,
        y - px(3.0, s),
        ink_w.min(end - x0) as u32,
        px(8.0, s).max(1) as u32,
        INK,
    );
    for &t in ticks {
        if t <= 0.0 || t >= 1.0 {
            continue;
        }
        let tx = x0 + ((x1 - x0) as f32 * t).round() as i32;
        if tx >= end {
            continue;
        }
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
/// and the letter (bold, white halo first, then ink). `sq` is its side.
pub fn draw_initial(fonts: &mut Fonts, canvas: &mut Canvas, x: i32, y: i32, sq: i32, letter: char) {
    let s = scale(canvas.width);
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
    canvas.fill_rect(ix, iy, is as u32, it as u32, INK);
    canvas.fill_rect(ix, iy + is - it, is as u32, it as u32, INK);
    canvas.fill_rect(ix, iy, it as u32, is as u32, INK);
    canvas.fill_rect(ix + is - it, iy, it as u32, is as u32, INK);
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
/// starting at or below y 1600. `items` are (top_y, quote) from
/// [`margin_tops`]; an empty quote keeps its place and draws nothing.
/// Returns each item's touch area.
pub fn draw_margin_quotes(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    items: &[(i32, String)],
) -> Vec<Rect> {
    let s = scale(w);
    let size = 25.0 * s;
    let lh = 37.0 * s;
    let bar_x = px(1150.0, s);
    let text_x = px(1170.0, s) as f32;
    let max_w = (w as f32 - text_x - 20.0 * s).max(0.0);
    let mut areas = Vec::new();
    for (top, quote) in items {
        let top = *top;
        if quote.is_empty() {
            areas.push(Rect::new(bar_x, top, 0, 0));
            continue;
        }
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
        areas.push(Rect::new(
            bar_x,
            top,
            w as i32 - bar_x,
            text_h.max(px(100.0, s)),
        ));
    }
    areas
}

/// Tops of the margin notes for marks starting at `tops` (sorted): 176 px
/// apart at least; `None` when one would start below y 1600.
fn margin_tops(w: u32, tops: &[i32]) -> Vec<Option<i32>> {
    let s = scale(w);
    let mut last = i32::MIN / 2;
    tops.iter()
        .map(|&t| {
            let top = t.max(last + px(176.0, s));
            (top < px(1600.0, s)).then(|| {
                last = top;
                top
            })
        })
        .collect()
}

// ------------------------------------------------------------ tools strip

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolsHits {
    pub strip: Rect,
    pub home: Rect,
    pub contents: Rect,
    pub notes: Rect,
    /// "Two pages", or "One page" in the spread.
    pub pages: Option<Rect>,
    /// "Turn", in the spread only.
    pub turn: Option<Rect>,
    pub minus: Rect,
    pub plus: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfToolsHits {
    pub strip: Rect,
    pub home: Rect,
    pub trim: Rect,
    /// The page-map toggle, between Trim and the page label.
    pub map: Rect,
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

/// The reading tools strip: info line (chapter left, page right),
/// then Home / Contents / Notes / Two pages / A- / A+. The spread is
/// made for the real panel only; other sizes (tests) go without it.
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
    let rw = fonts.measure_text(Face::Sans, isz, info_right);
    let room = px(1340.0 - 64.0 - 40.0, s) as f32 - rw;
    let info_left = crate::screens::fit_line(fonts, Face::Sans, isz, info_left, room);
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        isz,
        px(64.0, s) as f32,
        ibase,
        &info_left,
        GRAY68,
    );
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
    let x0 = px(40.0, s);
    let x1 = px(1364.0, s);
    let two = (w, h) == (crate::spread::PORT_W, crate::spread::PORT_H);
    let scr = |i: Icon| Some(ButtonIcon::Screen(i));
    let mut pieces = vec![
        RowPiece::Button(ButtonSpec::new(
            scr(Icon::Home),
            "Home",
            ButtonStyle::Normal,
        )),
        RowPiece::Button(ButtonSpec::new(
            scr(Icon::List),
            "Contents",
            ButtonStyle::Normal,
        )),
        RowPiece::Button(ButtonSpec::new(
            scr(Icon::Pencil),
            "Notes",
            ButtonStyle::Normal,
        )),
    ];
    if two {
        pieces.push(RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::TwoPages),
            "Two pages",
            ButtonStyle::Normal,
        )));
    }
    // Value controls at the right: A- then A+.
    pieces.push(RowPiece::Button(ButtonSpec::new(
        None,
        "A\u{2212}",
        ButtonStyle::Normal,
    )));
    pieces.push(RowPiece::Button(ButtonSpec::new(
        None,
        "A+",
        ButtonStyle::Normal,
    )));
    let rects = crate::ui::draw_row(
        fonts,
        canvas,
        x0,
        tools_y,
        x1 - x0,
        tools_h,
        px(28.0, s),
        &pieces,
    );
    let a = if two { 4 } else { 3 };
    ToolsHits {
        strip: Rect::new(0, top, w as i32, h as i32 - top),
        home: rects[0],
        contents: rects[1],
        notes: rects[2],
        pages: two.then(|| rects[3]),
        turn: None,
        minus: rects[a],
        plus: rects[a + 1],
    }
}

/// The PDF strip: Home / Margins (Selected while margins are
/// shown) / Map (Selected while the page map is on) / page label /
/// − / level / +, the zoom controls together at the right. A zoom
/// button that can do nothing is drawn dashed and has no touch
/// area.
#[allow(clippy::too_many_arguments)]
pub fn draw_pdf_tools(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    w: u32,
    h: u32,
    trimmed: bool,
    map_on: bool,
    page_label: &str,
    level_label: &str,
    can_shrink: bool,
    can_grow: bool,
) -> PdfToolsHits {
    let (s, top) = strip_bg(canvas, w, h);
    let tools_y = top + px(10.0, s);
    let tools_h = px(100.0, s);
    let x0 = px(40.0, s);
    let x1 = px(1364.0, s);
    // One constant label in every state (fit or zoomed); Selected
    // while the margins are shown (not trimmed).
    let trim_style = if trimmed {
        ButtonStyle::Normal
    } else {
        ButtonStyle::Selected
    };
    let zoom_btn = |icon: ButtonIcon, on: bool| {
        RowPiece::Button(ButtonSpec::new(
            Some(icon),
            "",
            if on {
                ButtonStyle::Normal
            } else {
                ButtonStyle::Unavailable
            },
        ))
    };
    let pieces = vec![
        RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::Screen(Icon::Home)),
            "Home",
            ButtonStyle::Normal,
        )),
        RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::Margins),
            "Margins",
            trim_style,
        )),
        RowPiece::Button(ButtonSpec::new(
            Some(ButtonIcon::Map),
            "Map",
            if map_on {
                ButtonStyle::Selected
            } else {
                ButtonStyle::Normal
            },
        )),
        RowPiece::Label(page_label),
        zoom_btn(ButtonIcon::Minus, can_shrink),
        RowPiece::Label(level_label),
        zoom_btn(ButtonIcon::Plus, can_grow),
    ];
    let rects = crate::ui::draw_row(
        fonts,
        canvas,
        x0,
        tools_y,
        x1 - x0,
        tools_h,
        px(28.0, s),
        &pieces,
    );
    // An unavailable zoom button keeps its drawn (dashed) place but
    // has no touch area: a zero-size rect contains no tap.
    let off = |r: Rect, on: bool| {
        if on {
            r
        } else {
            Rect::new(r.x, r.y, 0, 0)
        }
    };
    PdfToolsHits {
        strip: Rect::new(0, top, w as i32, h as i32 - top),
        home: rects[0],
        trim: rects[1],
        map: rects[2],
        minus: off(rects[4], can_shrink),
        plus: off(rects[6], can_grow),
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
    let btn = |fonts: &mut Fonts, canvas: &mut Canvas, x: i32, bw: i32, label: &str, main: bool| {
        let spec = ButtonSpec::new(
            None,
            label,
            if main {
                ButtonStyle::Main
            } else {
                ButtonStyle::Normal
            },
        );
        crate::ui::button(fonts, canvas, Rect::new(x, y, bw, btn_h), &spec)
    };
    let remove = btn(fonts, canvas, pad_x, px(230.0, s), "Remove", false);
    let all_notes = btn(
        fonts,
        canvas,
        pad_x + px(254.0, s),
        px(270.0, s),
        "All notes",
        false,
    );
    let done_w = px(200.0, s);
    let done = btn(
        fonts,
        canvas,
        w as i32 - pad_x - done_w,
        done_w,
        "Done",
        true,
    );
    QuotePanelHits {
        panel: Rect::new(0, top, w as i32, panel_h),
        remove,
        all_notes,
        done,
    }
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
    if let Some(turn) = reader.spread {
        return render_spread(fonts, reader, settings, turn);
    }
    let page = reader.page(fonts, settings);
    let lines = page.text_lines();
    let mut canvas = Canvas::new(settings.width, settings.height);
    render(fonts, &page, &mut canvas);
    let s = scale(settings.width);
    let marked = reader.marks_on_page;
    let tbox = text_box(settings.width, settings.height, marked);

    // The chapter opening is part of the layout. Only a name that is not
    // in the text (it comes from the TOC) is drawn here, in the line the
    // layout kept free for it.
    if reader.is_chapter_start_page() {
        let style = reader.rm_style(settings, marked);
        let name = reader.opening_name().to_string();
        if !name.is_empty() {
            let size = settings.size_px * folio_layout::OPENING_NAME_EM;
            let name = folio_layout::fit(fonts, Face::Serif, size, &name, tbox.w as f32);
            let m = fonts.line_metrics(Face::Serif, size);
            let base = settings.top_px as f32
                + (style.opening_name_px - m.ascent - m.descent) / 2.0
                + m.ascent;
            fonts.draw_text_ink(
                &mut canvas,
                Face::Serif,
                size,
                tbox.x as f32,
                base.round(),
                &name,
                GRAY68,
            );
        }
        // Ruled initial for a Latin first paragraph.
        if let Some((block, text)) = reader.first_para_text() {
            if let Some((letter, skip)) = drop_initial(&text) {
                // Only where the layout left the letter out (a short
                // paragraph keeps it).
                let first = lines.iter().find(|l| l.block == block);
                if let Some(line) = first.filter(|l| l.spans[0].char == skip as u32) {
                    draw_initial(
                        fonts,
                        &mut canvas,
                        tbox.x,
                        line.y_top as i32 + px(8.0, s),
                        style.drop_indent_px as i32 - px(20.0, s),
                        letter,
                    );
                }
            }
        }
    }

    // Highlight bands.
    let bands = highlight_rects_for(fonts, reader, &lines);
    draw_bands(&mut canvas, &bands);
    // The marks on this page with the top of their first line.
    let mut marks: Vec<(usize, i32)> = Vec::new();
    for (idx, r) in &bands {
        match marks.iter_mut().find(|(i, _)| i == idx) {
            Some((_, top)) => *top = (*top).min(r.y),
            None => marks.push((*idx, r.y)),
        }
    }
    marks.sort_by_key(|(_, top)| *top);
    let tops: Vec<i32> = marks.iter().map(|&(_, t)| t).collect();
    let tops = margin_tops(settings.width, &tops);

    // Undo stands in for the new mark's margin note; without room (or
    // after Remove) it goes to the bottom right.
    let undo = reader.undo.as_ref().map(|u| u.mark);
    let undo_rect = match undo {
        Some(mark) if reader.remove_bar.is_none() && !reader.bar_open => {
            let top = marks
                .iter()
                .zip(&tops)
                .find(|((i, _), _)| Some(*i) == mark)
                .and_then(|(_, t)| *t);
            let (bw, bh) = (px(200.0, s), px(100.0, s));
            Some(match top {
                Some(t) => Rect::new(px(1168.0, s), t, bw, bh),
                None => Rect::new(
                    px(1242.0, s) - bw,
                    settings.height as i32 - px(24.0, s) - bh,
                    bw,
                    bh,
                ),
            })
        }
        _ => None,
    };
    reader.undo_rect = undo_rect;

    // Margin notes.
    let mut noted = Vec::new();
    let mut items = Vec::new();
    for (&(idx, _), top) in marks.iter().zip(&tops) {
        let Some(top) = *top else { continue };
        let hidden = undo_rect.is_some() && undo == Some(Some(idx));
        let quote = match reader.highlights.highlights.get(idx) {
            Some(h) if !hidden => h.quote.clone(),
            _ => String::new(),
        };
        noted.push(idx);
        items.push((top, quote));
    }
    let areas = draw_margin_quotes(fonts, &mut canvas, settings.width, &items);
    reader.note_rects = noted.into_iter().zip(areas).collect();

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
        let top = progress_rect(settings.width, settings.height).1;
        let stop = undo_rect
            .filter(|r| r.y + r.h > top)
            .map(|r| r.x - px(24.0, s));
        draw_progress(
            &mut canvas,
            settings.width,
            settings.height,
            reader.progress_fraction(),
            &reader.tick_fractions(),
            stop,
        );
    }

    // Quote panel.
    let panel_hits = reader.remove_bar.as_ref().map(|(idx, quote)| {
        draw_quote_panel(
            fonts,
            &mut canvas,
            settings.width,
            settings.height,
            quote,
            &reader.mark_page_label(*idx),
        )
    });
    if let Some(rect) = undo_rect {
        draw_undo(fonts, &mut canvas, rect);
    }

    (canvas, tools_hits, lines, panel_hits)
}

/// Draws the two pages of `reader` and turns them into the portrait
/// frame. The hit areas and text lines are in landscape pixels.
fn render_spread(
    fonts: &mut Fonts,
    reader: &mut Reader,
    settings: &Settings,
    turn: crate::spread::Turn,
) -> RenderedReader {
    use crate::spread::{draw, Overlay, Spread, SpreadGeometry};
    let (left, right) = reader.spread_pages(fonts, settings);
    let initial = reader
        .first_para_text()
        .and_then(|(b, t)| drop_initial(&t).map(|(c, skip)| (b, c, skip)));
    let ranges = crate::app::resolved_ranges(reader);
    let name = if reader.is_chapter_start_page() {
        reader.opening_name()
    } else {
        ""
    };
    let (info_left, info_right) = reader.strip_info_lines();
    let label;
    let overlay = if let Some((idx, quote)) = &reader.remove_bar {
        label = reader.mark_page_label(*idx);
        Overlay::Quote {
            quote,
            note: "",
            page_label: &label,
        }
    } else if reader.bar_open {
        Overlay::Tools {
            left: &info_left,
            right: &info_right,
        }
    } else if reader.undo.is_some() {
        Overlay::Undo
    } else {
        Overlay::None
    };
    let spread = Spread {
        size_px: crate::spread::column_settings(settings.size_px).size_px,
        left: &left,
        right: right.as_ref(),
        name,
        initial,
        marks: &ranges,
    };
    let (land, hits) = draw(
        fonts,
        &spread,
        reader.progress_fraction(),
        &reader.tick_fractions(),
        overlay,
    );
    reader.undo_rect = hits.undo;
    reader.note_rects.clear();
    let canvas = SpreadGeometry::new(turn).rotate_canvas(&land);
    (canvas, hits.tools, hits.lines, hits.panel)
}

fn draw_undo(fonts: &mut Fonts, canvas: &mut Canvas, r: Rect) {
    let spec = ButtonSpec::new(Some(ButtonIcon::Undo), "Undo", ButtonStyle::Normal);
    crate::ui::button(fonts, canvas, r, &spec);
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
        let pdf = draw_pdf_tools(
            &mut fonts,
            &mut c,
            1404,
            1872,
            true,
            true,
            "Page 1 of 3",
            "Fit",
            false,
            true,
        );
        assert_eq!(pdf.strip.y, 1724);
        assert!(
            pdf.home.x < pdf.trim.x
                && pdf.trim.x < pdf.map.x
                && pdf.map.x < pdf.minus.x
                && pdf.minus.x < pdf.plus.x
        );
        assert!(
            pdf.plus.x + pdf.plus.w <= 1364,
            "row fits the page: {pdf:?}"
        );
        assert_eq!(pdf.trim.y, 1734);
        assert_eq!(pdf.minus.w, 0, "unavailable zoom has no touch area");
        assert!(pdf.plus.w >= 100);
        // Margins shown (not trimmed): same rect, Selected bar.
        let mut c2 = Canvas::new(1404, 1872);
        let shown = draw_pdf_tools(
            &mut fonts,
            &mut c2,
            1404,
            1872,
            false,
            true,
            "Page 1 of 3",
            "2\u{d7}",
            true,
            true,
        );
        assert_eq!((shown.trim.x - pdf.trim.x).abs(), 0);
        assert!(
            (shown.trim.w - pdf.trim.w).abs() <= 2,
            "same button: {shown:?} vs {pdf:?}"
        );
        assert_eq!((shown.trim.y, shown.trim.h), (pdf.trim.y, pdf.trim.h));
        let bar_y = shown.trim.y + shown.trim.h * 3 / 4;
        let bar = (shown.trim.x..shown.trim.x + shown.trim.w)
            .any(|x| c2.pixels[(bar_y as u32 * 1404 + x as u32) as usize] == 0);
        assert!(bar, "selected bar under Margins while shown");
    }

    #[test]
    fn text_box_two_positions_same_measure() {
        let a = text_box(1404, 1872, false);
        let b = text_box(1404, 1872, true);
        assert_eq!((a.x, a.y, a.w, a.h), (162, 120, 1080, 1580));
        assert_eq!((b.x, b.w), (56, 1080), "only x changes");
    }
}

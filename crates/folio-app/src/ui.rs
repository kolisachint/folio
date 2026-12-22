//! Screen drawing for Folio (DESIGN §7.7). Pure drawing onto a `Canvas`.
//! All geometry comes from `zones`, so drawings and taps agree.
//!
//! The layout is the approved HTML demo, element by element: the same pixel
//! boxes, rules, button frames, label sizes and grey levels. Text is placed
//! by its baseline, computed from the demo's flex-centred line boxes (see
//! [`CAP_CENTRE`]).
//!
//! Full-screen draws clear the canvas to white and draw the sleep mark.
//! Modals clear the screen too (the demo's scrim), so the library does not
//! show through them.

use folio_layout::layout::fit;
use folio_layout::{Canvas, Face, Fonts};

use crate::icons::{self, Dir};
use crate::zones::{
    self, Geom, Key, DIALOG_MAX_LINES, DIALOG_W, LIB_ROW_H, PAD_CELL, SLEEP_CORNER,
};

const BLACK: u8 = 0;
const WHITE: u8 = 255;
/// Secondary text and disabled labels (#888).
const GREY: u8 = 136;
/// Meta text on a selected row (#ccc).
const LIGHT: u8 = 204;

/// Button labels (demo `.btn`).
const BUTTON_PX: f32 = 22.0;
/// Top-bar and card titles (demo `.tt`, `.ctitle`).
const TITLE_PX: f32 = 32.0;
/// Library row name (bold) and meta line.
const ROW_NAME_PX: f32 = 26.0;
const ROW_META_PX: f32 = 20.0;

/// Baseline offset for text centred on a line box: the baseline sits this
/// many pixels per font pixel below the centre of a `normal` line box
/// (ascent 1.069, descent 0.293).
const CAP_CENTRE: f32 = 0.388;
/// Line box height of Noto Sans at `normal` line height, per font pixel.
const LINE_NORMAL: f32 = 1.362;
/// Ascent of Noto Sans, per font pixel.
const ASCENT: f32 = 1.069;

/// One library row, already resolved for display.
pub struct LibraryRow {
    pub name: String,
    /// Meta line: "EPUB · 1.8 MB · 42%" or "Folder · 3 items".
    pub meta: String,
    pub is_folder: bool,
    pub selected: bool,
}

/// Everything the library screen shows besides the rows.
pub struct LibraryView<'a> {
    /// "Home" or "Home › Fiction", cut with an ellipsis to fit.
    pub title: &'a str,
    pub rows: &'a [LibraryRow],
    /// Enabled flags for the action row: Back, + Folder, Move, Delete.
    pub actions: [bool; 4],
    pub page: usize,
    pub pages: usize,
    /// A transient message. It replaces the page label until the next tap.
    pub toast: Option<&'a str>,
    /// True when the folder has nothing in it.
    pub empty: bool,
}

/// What the Upload screen shows.
pub enum UploadView {
    TurningOn,
    /// `received` holds the last names, oldest first; `total` counts every upload this session.
    Ready {
        url: String,
        received: Vec<String>,
        total: usize,
    },
    NoWifi,
    Error(String),
}

/// The screen geometry of a canvas: portrait 600 x 800 or landscape 800 x 600.
fn geom(c: &Canvas) -> Geom {
    Geom::new(c.width, c.height)
}

/// Fill a rectangle given as origin and size.
fn fill(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, v: u8) {
    c.fill_rect(x, y, w.max(0) as u32, h.max(0) as u32, v);
}

/// Baseline for text whose line box (height `lh`) starts at `top`.
fn line_baseline(top: f32, lh: f32, px: f32) -> f32 {
    top + (lh - LINE_NORMAL * px) / 2.0 + ASCENT * px
}

/// Draw a QR code for `data` centred in a `max_size` square at `(x, y)`.
/// The modules fill the square; the white page around it is the quiet zone.
/// Returns the side length of the drawn code, or `None` if it cannot be encoded.
fn draw_qr(c: &mut Canvas, x: i32, y: i32, max_size: i32, data: &str) -> Option<i32> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let modules = code.width() as i32;
    let module_size = (max_size / modules).max(1);
    let size = module_size * modules;
    let x0 = x + (max_size - size) / 2;
    let y0 = y + (max_size - size) / 2;
    fill(c, x0, y0, size, size, WHITE);
    for my in 0..modules {
        for mx in 0..modules {
            if code[(mx as usize, my as usize)] == qrcode::Color::Dark {
                let px = x0 + mx * module_size;
                let py = y0 + my * module_size;
                fill(c, px, py, module_size, module_size, BLACK);
            }
        }
    }
    Some(size)
}

/// Greedy word wrap. Each line is then fitted, so a single long word is truncated.
fn wrap(fonts: &mut Fonts, face: Face, px: f32, text: &str, max_w: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.is_empty() {
            cur.push_str(word);
            continue;
        }
        let cand = format!("{cur} {word}");
        if fonts.measure_text(face, px, &cand) <= max_w {
            cur = cand;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    let mut out = Vec::with_capacity(lines.len());
    for line in &lines {
        out.push(fit(fonts, face, px, line, max_w));
    }
    out
}

/// Wrap `text` into at most `max_lines` lines, ending the last kept line with
/// an ellipsis when more text was cut.
fn wrap_capped(
    fonts: &mut Fonts,
    face: Face,
    px: f32,
    text: &str,
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    let mut lines = wrap(fonts, face, px, text, max_w);
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let cut = format!("{last}…");
            *last = fit(fonts, face, px, &cut, max_w);
        }
    }
    lines
}

/// Text at `x` on `baseline`, in `ink` (0 black, 136 grey, 255 white on black).
#[allow(clippy::too_many_arguments)]
fn text(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    baseline: f32,
    s: &str,
    ink: u8,
) {
    fonts.draw_text_ink(c, face, px, x, baseline, s, ink);
}

/// Text centred on `cx`, on `baseline`.
#[allow(clippy::too_many_arguments)]
fn text_centred(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    cx: f32,
    baseline: f32,
    s: &str,
    ink: u8,
) {
    let tw = fonts.measure_text(face, px, s);
    fonts.draw_text_ink(c, face, px, cx - tw / 2.0, baseline, s, ink);
}

/// Several lines centred on `cx`, the first line's box starting at `top`.
#[allow(clippy::too_many_arguments)]
fn lines_centred(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    lh: f32,
    cx: f32,
    top: f32,
    lines: &[String],
    ink: u8,
) {
    for (i, line) in lines.iter().enumerate() {
        let baseline = line_baseline(top + i as f32 * lh, lh, px);
        text_centred(fonts, c, face, px, cx, baseline, line, ink);
    }
}

/// Moon icon in the 100x100 top-left sleep corner. Drawn on every full screen.
pub fn draw_sleep_mark(_fonts: &mut Fonts, c: &mut Canvas) {
    let cy = geom(c).corner_h() / 2;
    icons::draw_centred(c, &icons::moon(), SLEEP_CORNER / 2, cy, 48, BLACK);
}

/// Which sides of a frame are drawn.
#[derive(Clone, Copy)]
struct Sides {
    left: bool,
    right: bool,
}

/// A rectangle frame `t` pixels thick, drawn inside its edges. `dash` makes it
/// dashed, with dashes and gaps of that length. `left` drops the left side,
/// for a cell that shares its edge with the cell before it.
fn frame(
    c: &mut Canvas,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    t: i32,
    sides: Sides,
    dash: Option<i32>,
    v: u8,
) {
    let (w, h) = (x1 - x0, y1 - y0);
    match dash {
        None => {
            fill(c, x0, y0, w, t, v);
            fill(c, x0, y1 - t, w, t, v);
            if sides.right {
                fill(c, x1 - t, y0, t, h, v);
            }
            if sides.left {
                fill(c, x0, y0, t, h, v);
            }
        }
        Some(d) => {
            dash_run(c, (x0, y0), w, t, d, true, v);
            dash_run(c, (x0, y1 - t), w, t, d, true, v);
            if sides.right {
                dash_run(c, (x1 - t, y0), h, t, d, false, v);
            }
            if sides.left {
                dash_run(c, (x0, y0), h, t, d, false, v);
            }
        }
    }
}

/// One run of dashes `len` long along a side, starting at `(x, y)`.
fn dash_run(c: &mut Canvas, (x, y): (i32, i32), len: i32, t: i32, d: i32, horizontal: bool, v: u8) {
    let mut i = 0;
    while i < len {
        if (i / d) % 2 == 0 {
            let run = d.min(len - i);
            if horizontal {
                fill(c, x + i, y, run, t, v);
            } else {
                fill(c, x, y + i, t, run, v);
            }
        }
        i += d;
    }
}

/// Button states (demo `.btn`): normal, inverted (pressed or primary) and
/// disabled (grey label, dashed 2 px frame, so the layout stays put).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Normal,
    Inverted,
    Disabled,
}

/// One button: its box, label, state and optional 32 px icons.
struct Button<'a> {
    rect: (i32, i32, i32, i32),
    label: &'a str,
    px: f32,
    style: Style,
    lead: Option<icons::Icon>,
    trail: Option<icons::Icon>,
    /// No left border: the button shares its left edge with the one before.
    open_left: bool,
}

/// Draws a button: frame, then the icon and label centred as one row.
fn draw_button(fonts: &mut Fonts, c: &mut Canvas, b: Button) {
    let (x0, y0, x1, y1) = b.rect;
    let disabled = b.style == Style::Disabled;
    let t = if disabled { 2 } else { 4 };
    let (ink, paper) = match b.style {
        Style::Normal | Style::Disabled => (if disabled { GREY } else { BLACK }, WHITE),
        Style::Inverted => (WHITE, BLACK),
    };
    fill(c, x0, y0, x1 - x0, y1 - y0, paper);
    let sides = Sides {
        left: !b.open_left,
        right: true,
    };
    frame(c, b.rect, t, sides, disabled.then_some(3 * t), BLACK);

    // An 8 px gap separates the label from each icon; an icon-only button has none.
    let gap = if b.label.is_empty() { 0 } else { 8 };
    let inner_x0 = x0 + if b.open_left { 0 } else { t };
    let inner_w = x1 - t - inner_x0;
    let lead_w = if b.lead.is_some() { 32 + gap } else { 0 };
    let trail_w = if b.trail.is_some() { gap + 32 } else { 0 };
    let label_room = inner_w - lead_w - trail_w;
    let label = fit(
        fonts,
        Face::SansBold,
        b.px,
        b.label,
        label_room.max(0) as f32,
    );
    let label_w = fonts.measure_text(Face::SansBold, b.px, &label);
    let total = (lead_w as f32) + label_w + trail_w as f32;
    let cx = (inner_x0 + x1 - t) as f32 / 2.0;
    let cy = (y0 + y1) as f32 / 2.0;
    let mut x = cx - total / 2.0;
    if let Some(icon) = &b.lead {
        icons::draw(
            c,
            icon,
            x.round() as i32,
            (cy - 16.0).round() as i32,
            32,
            ink,
        );
        x += lead_w as f32;
    }
    text(
        fonts,
        c,
        Face::SansBold,
        b.px,
        x,
        cy + CAP_CENTRE * b.px,
        &label,
        ink,
    );
    x += label_w;
    if let Some(icon) = &b.trail {
        x += gap as f32;
        icons::draw(
            c,
            icon,
            x.round() as i32,
            (cy - 16.0).round() as i32,
            32,
            ink,
        );
    }
}

/// The sleep corner's moon is drawn last, so a screen never covers it.
fn scrim(c: &mut Canvas) {
    let (w, h) = (c.width as i32, c.height as i32);
    fill(c, 0, 0, w, h, WHITE);
}

/// The library screen (demo `viewFM`).
pub fn draw_library(fonts: &mut Fonts, c: &mut Canvas, view: &LibraryView) {
    let g = geom(c);
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);

    // Top bar: moon, path, rotate, Wi-Fi Upload and Exit, with the 4 px rule at y 96.
    draw_sleep_mark(fonts, c);
    // The bar's buttons fill it less 8 px (portrait) or 4 px (landscape).
    let bar_h = g.lib_top_h();
    let pad = if g.landscape() { 4 } else { 8 };
    let (by0, by1) = (pad, bar_h - 4 - pad);
    let title_w = (g.lib_rotate_x() - 8 - 116) as f32;
    let title = fit(fonts, Face::SansBold, TITLE_PX, view.title, title_w);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        116.0,
        line_baseline(0.0, (bar_h - 4) as f32, TITLE_PX),
        &title,
        BLACK,
    );
    // The rotate button shows the orientation a tap switches to.
    let rx = g.lib_rotate_x();
    draw_button(
        fonts,
        c,
        Button {
            rect: (rx + 8, by0, rx + 92, by1),
            label: "",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: Some(icons::rotate(!g.landscape())),
            trail: None,
            open_left: false,
        },
    );
    let wx = g.lib_wifi_x();
    draw_button(
        fonts,
        c,
        Button {
            rect: (wx + 8, by0, wx + 92, by1),
            label: "",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: Some(icons::wifi(false)),
            trail: None,
            open_left: false,
        },
    );
    let ex = g.lib_exit_x();
    draw_button(
        fonts,
        c,
        Button {
            rect: (ex + 8, by0, ex + 92, by1),
            label: "Exit",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: None,
            trail: None,
            open_left: false,
        },
    );
    fill(c, 0, bar_h - 4, w, 4, BLACK);

    // Action row: four cells (150 px in portrait) sharing their edges, y 104 to 184.
    let action_w = g.lib_action_w();
    let (action_top, action_bottom) = g.lib_action_y();
    let actions = [
        ("Back", Some(icons::chevron(Dir::Left))),
        ("Folder", Some(icons::plus())),
        ("Move", None),
        ("Delete", None),
    ];
    for (i, (label, lead)) in actions.into_iter().enumerate() {
        let x0 = i as i32 * action_w;
        // The last cell runs to the right edge.
        let x1 = if i == 3 { w } else { x0 + action_w };
        let style = if view.actions[i] {
            Style::Normal
        } else {
            Style::Disabled
        };
        draw_button(
            fonts,
            c,
            Button {
                rect: (x0, action_top, x1, action_bottom),
                label,
                px: BUTTON_PX,
                style,
                lead,
                trail: None,
                open_left: i > 0,
            },
        );
    }
    fill(c, 0, action_bottom, w, 4, BLACK);

    // List: rows of 100 px (5 in portrait, 3 in landscape).
    if view.empty {
        frame(
            c,
            (40, 230, w - 40, 450),
            4,
            Sides {
                left: true,
                right: true,
            },
            Some(12),
            BLACK,
        );
        let lines = wrap(
            fonts,
            Face::SansBold,
            ROW_NAME_PX,
            "This folder is empty — upload books over Wi-Fi",
            (w - 128) as f32,
        );
        lines_centred(
            fonts,
            c,
            Face::SansBold,
            ROW_NAME_PX,
            34.0,
            g.cx() as f32,
            340.0 - lines.len() as f32 * 17.0,
            &lines,
            BLACK,
        );
    }
    for (i, row) in view.rows.iter().take(g.lib_rows()).enumerate() {
        let top = g.lib_list_top() + i as i32 * g.lib_row_h();
        draw_row(fonts, c, row, top, g.lib_row_h());
    }
    let nav_top = g.lib_nav_top();
    fill(c, 0, nav_top - 4, w, 4, BLACK);

    // Bottom nav: Prev, page label or toast, Next (thirds, 108 px tall).
    let (mid_x, right_x) = g.lib_nav_split();
    let nav_cy = (nav_top + h) as f32 / 2.0;
    let prev_on = view.page > 0;
    let next_on = view.page + 1 < view.pages.max(1);
    draw_button(
        fonts,
        c,
        Button {
            rect: (0, nav_top, mid_x, h),
            label: "Prev",
            px: BUTTON_PX,
            style: if prev_on {
                Style::Normal
            } else {
                Style::Disabled
            },
            lead: Some(icons::chevron(Dir::Left)),
            trail: None,
            open_left: false,
        },
    );
    frame(
        c,
        (mid_x, nav_top, right_x, h),
        4,
        Sides {
            left: false,
            right: true,
        },
        None,
        BLACK,
    );
    draw_button(
        fonts,
        c,
        Button {
            rect: (right_x, nav_top, w, h),
            label: "Next",
            px: BUTTON_PX,
            style: if next_on {
                Style::Normal
            } else {
                Style::Disabled
            },
            lead: None,
            trail: Some(icons::chevron(Dir::Right)),
            open_left: true,
        },
    );
    match view.toast {
        Some(msg) => {
            let max_w = (right_x - mid_x - 20) as f32;
            // Three lines fit the 108 px portrait row, two the landscape one.
            let max_lines = if g.landscape() { 2 } else { DIALOG_MAX_LINES };
            let lines = wrap_capped(fonts, Face::SansBold, 20.0, msg, max_w, max_lines);
            lines_centred(
                fonts,
                c,
                Face::SansBold,
                20.0,
                24.0,
                g.cx() as f32,
                nav_cy - lines.len() as f32 * 12.0,
                &lines,
                BLACK,
            );
        }
        None => {
            let label = format!("Page {} / {}", view.page + 1, view.pages.max(1));
            text_centred(
                fonts,
                c,
                Face::SansBold,
                24.0,
                g.cx() as f32,
                nav_cy + CAP_CENTRE * 24.0,
                &label,
                BLACK,
            );
        }
    }
}

/// One library row at `top` (demo `.lrow`): a 48 px select box, the icon,
/// the name and the meta line. A selected row is inverted.
fn draw_row(fonts: &mut Fonts, c: &mut Canvas, row: &LibraryRow, top: i32, row_h: i32) {
    let w = c.width as i32;
    let (ink, paper) = if row.selected {
        (WHITE, BLACK)
    } else {
        (BLACK, WHITE)
    };
    fill(c, 0, top, w, row_h, paper);
    if !row.selected {
        fill(c, 0, top + row_h - 4, w, 4, BLACK);
    }

    // Select box: 48 px at (26, 24) in the row, 4 px frame, filled when selected.
    // Laid out for 100 px rows; shorter rows keep it centred.
    let dy = (row_h - LIB_ROW_H) / 2;
    let box_rect = (26, top + 24 + dy, 74, top + 72 + dy);
    fill(
        c,
        26,
        top + 24 + dy,
        48,
        48,
        if row.selected { WHITE } else { paper },
    );
    frame(
        c,
        box_rect,
        4,
        Sides {
            left: true,
            right: true,
        },
        None,
        ink,
    );

    let icon = if row.is_folder {
        icons::folder()
    } else {
        icons::book()
    };
    icons::draw(c, &icon, 116, top + 28 + dy, 40, ink);

    let text_w = (w - 192) as f32;
    let name = fit(fonts, Face::SansBold, ROW_NAME_PX, &row.name, text_w);
    text(
        fonts,
        c,
        Face::SansBold,
        ROW_NAME_PX,
        176.0,
        (top + 43 + dy) as f32,
        &name,
        ink,
    );
    let meta = fit(fonts, Face::Sans, ROW_META_PX, &row.meta, text_w);
    let meta_ink = if row.selected { LIGHT } else { GREY };
    text(
        fonts,
        c,
        Face::Sans,
        ROW_META_PX,
        176.0,
        (top + 75 + dy) as f32,
        &meta,
        meta_ink,
    );
}

/// Splits a destination label ("Home › Fiction › Classics") into its name
/// (the last part) and its indent level. Top-level folders, and Home itself,
/// are level 0 (the demo indents only the levels below a top-level folder).
fn split_label(label: &str) -> (&str, usize) {
    let parts: Vec<&str> = label.split(" › ").collect();
    (
        parts.last().copied().unwrap_or(label),
        parts.len().saturating_sub(2),
    )
}

/// Number of lines the delete dialog shows for `body`, between 1 and 3.
pub fn delete_message_lines(fonts: &mut Fonts, body: &str) -> usize {
    wrap(fonts, Face::SansBold, 28.0, body, (DIALOG_W - 48) as f32)
        .len()
        .clamp(1, DIALOG_MAX_LINES)
}

/// Delete confirmation (demo `viewDel`). `body` is the question.
pub fn draw_delete_confirm(fonts: &mut Fonts, c: &mut Canvas, body: &str) {
    scrim(c);
    let geo = geom(c);
    let (x0, x1) = geo.dialog_x();
    let y0 = geo.dialog_y0();
    let cx = (x0 + x1) as f32 / 2.0;
    let lines = delete_message_lines(fonts, body);
    let g = zones::dialog_geom(geo, lines);
    fill(c, x0, y0, x1 - x0, g.y1 - y0, WHITE);
    // Title bar: black, 80 px, "Delete" in white.
    fill(c, x0 + 4, y0 + 4, x1 - x0 - 8, 80, BLACK);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        (x0 + 28) as f32,
        line_baseline((y0 + 4) as f32, 80.0, TITLE_PX),
        "Delete",
        WHITE,
    );

    // Message: 28 px bold, 38 px lines, centred, below 40 px of padding.
    let wrapped = wrap(fonts, Face::SansBold, 28.0, body, (DIALOG_W - 48) as f32);
    let top = (y0 + 84 + 40) as f32;
    for (i, line) in wrapped.iter().take(lines).enumerate() {
        let baseline = line_baseline(top + i as f32 * 38.0, 38.0, 28.0);
        text_centred(fonts, c, Face::SansBold, 28.0, cx, baseline, line, BLACK);
    }

    // Buttons: a rule, [Cancel] with its right edge rule, [Delete] inverted.
    fill(c, x0 + 4, g.btn_y0 - 4, x1 - x0 - 8, 4, BLACK);
    let cy = (g.btn_y0 + g.btn_y1) as f32 / 2.0;
    text_centred(
        fonts,
        c,
        Face::SansBold,
        26.0,
        (x0 + 130) as f32,
        cy + CAP_CENTRE * 26.0,
        "Cancel",
        BLACK,
    );
    fill(c, x0 + 256, g.btn_y0, 4, 96, BLACK);
    fill(c, x0 + 260, g.btn_y0, 256, 96, BLACK);
    text_centred(
        fonts,
        c,
        Face::SansBold,
        26.0,
        (x0 + 388) as f32,
        cy + CAP_CENTRE * 26.0,
        "Delete",
        WHITE,
    );
    frame(
        c,
        (x0, y0, x1, g.y1),
        4,
        Sides {
            left: true,
            right: true,
        },
        None,
        BLACK,
    );
}

/// Move-to picker (demo `viewMove`). `labels` are the destinations on this
/// page, `pages` the total page count.
pub fn draw_move_picker(
    fonts: &mut Fonts,
    c: &mut Canvas,
    labels: &[String],
    page: usize,
    pages: usize,
) {
    scrim(c);
    let geo = geom(c);
    let paged = pages > 1;
    let g = zones::move_geom(geo, labels.len(), paged);
    let (x0, x1) = geo.dialog_x();
    let cx = (x0 + x1) as f32 / 2.0;
    let rule_w = x1 - x0 - 8;
    fill(c, x0, g.top, x1 - x0, g.bottom - g.top, WHITE);
    // Title bar: "Move to", 80 px.
    fill(c, x0 + 4, g.top + 4, x1 - x0 - 8, 80, BLACK);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        (x0 + 28) as f32,
        line_baseline((g.top + 4) as f32, 80.0, TITLE_PX),
        "Move to",
        WHITE,
    );

    if labels.is_empty() {
        let cy = g.rows_top as f32 + 38.0;
        text_centred(
            fonts,
            c,
            Face::SansBold,
            BUTTON_PX,
            cx,
            cy + CAP_CENTRE * BUTTON_PX,
            "No other folder to move to",
            GREY,
        );
        fill(c, x0 + 4, g.rows_top + 76, rule_w, 4, BLACK);
    }
    for (i, label) in labels.iter().enumerate() {
        let top = g.rows_top + i as i32 * 80;
        let (name, depth) = split_label(label);
        let name_x = (x0 + 24) as f32 + 24.0 * depth as f32;
        let max_w = (x1 - 20) as f32 - name_x;
        let name = fit(fonts, Face::SansBold, 26.0, name, max_w);
        let path = fit(fonts, Face::Sans, ROW_META_PX, label, max_w);
        text(
            fonts,
            c,
            Face::SansBold,
            26.0,
            name_x,
            top as f32 + 34.5,
            &name,
            BLACK,
        );
        text(
            fonts,
            c,
            Face::Sans,
            ROW_META_PX,
            name_x,
            top as f32 + 63.5,
            &path,
            GREY,
        );
        fill(c, x0 + 4, top + 76, rule_w, 4, BLACK);
    }

    if paged {
        let cy = g.nav_top as f32 + 38.0;
        let prev_on = page > 0;
        let next_on = page + 1 < pages;
        let ink_of = |on: bool| if on { BLACK } else { GREY };
        fill(c, x0 + 4, g.nav_top, 100, 76, WHITE);
        icons::draw_centred(
            c,
            &icons::chevron(Dir::Left),
            x0 + 54,
            cy as i32,
            32,
            ink_of(prev_on),
        );
        let page_label = format!("Page {} / {}", page + 1, pages);
        text_centred(
            fonts,
            c,
            Face::SansBold,
            BUTTON_PX,
            cx,
            cy + CAP_CENTRE * BUTTON_PX,
            &page_label,
            BLACK,
        );
        fill(c, x1 - 104, g.nav_top, 100, 76, WHITE);
        icons::draw_centred(
            c,
            &icons::chevron(Dir::Right),
            x1 - 54,
            cy as i32,
            32,
            ink_of(next_on),
        );
        fill(c, x0 + 4, g.nav_top + 76, rule_w, 4, BLACK);
    }
    let cy = g.cancel_top as f32 + 50.0;
    text_centred(
        fonts,
        c,
        Face::SansBold,
        26.0,
        cx,
        cy + CAP_CENTRE * 26.0,
        "Cancel",
        BLACK,
    );
    frame(
        c,
        (x0, g.top, x1, g.bottom),
        4,
        Sides {
            left: true,
            right: true,
        },
        None,
        BLACK,
    );
}

/// Hint under the name field, shown until an error replaces it.
pub const NEW_FOLDER_HINT: &str = "Up to 40 characters.";

/// New folder screen (demo `viewNew`): the name field, a message line, and the
/// on-screen keyboard.
pub fn draw_new_folder(
    fonts: &mut Fonts,
    c: &mut Canvas,
    name: &str,
    numeric: bool,
    error: Option<&str>,
) {
    scrim(c);
    let g = geom(c);
    let (x0, x1) = g.dialog_x();
    let (y0, y1) = g.newfolder_y();
    // Offsets from the portrait card at (40, 110).
    let (dx, dy) = (x0 - 40, y0 - 110);
    let (fx, fy) = (dx as f32, dy as f32);
    fill(c, x0, y0, x1 - x0, y1 - y0, WHITE);
    frame(
        c,
        (x0, y0, x1, y1),
        4,
        Sides {
            left: true,
            right: true,
        },
        None,
        BLACK,
    );
    fill(c, x0 + 4, y0 + 4, x1 - x0 - 8, 80, BLACK);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        68.0 + fx,
        line_baseline((y0 + 4) as f32, 80.0, TITLE_PX),
        "New folder",
        WHITE,
    );
    text(
        fonts,
        c,
        Face::SansBold,
        20.0,
        68.0 + fx,
        235.0 + fy,
        "Folder name",
        GREY,
    );

    // Field: 4 px frame at (68, 249), 464 x 72, the name and a cursor bar.
    frame(
        c,
        (68 + dx, 249 + dy, 532 + dx, 321 + dy),
        4,
        Sides {
            left: true,
            right: true,
        },
        None,
        BLACK,
    );
    let shown = fit(fonts, Face::SansBold, TITLE_PX, name, 420.0);
    let tw = fonts.measure_text(Face::SansBold, TITLE_PX, &shown);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        88.0 + fx,
        297.0 + fy,
        &shown,
        BLACK,
    );
    fill(c, 88 + dx + tw as i32 + 2, 267 + dy, 3, 36, BLACK);

    // Hint: grey, or bold black for an error.
    match error {
        Some(msg) => {
            let m = fit(fonts, Face::SansBold, 20.0, msg, 464.0);
            text(
                fonts,
                c,
                Face::SansBold,
                20.0,
                68.0 + fx,
                356.0 + fy,
                &m,
                BLACK,
            );
        }
        None => text(
            fonts,
            c,
            Face::Sans,
            20.0,
            68.0 + fx,
            356.0 + fy,
            NEW_FOLDER_HINT,
            GREY,
        ),
    }

    // Keyboard: a 4 px rule, then 4 rows (80 px, 70 in landscape).
    let (kb_top, row_h) = (g.kb_top(), g.kb_row_h());
    fill(c, 0, kb_top - 4, g.w, 4, BLACK);
    fill(c, 0, kb_top, g.w, g.h - kb_top, WHITE);
    for (r, row) in zones::keyboard(g, numeric).iter().enumerate() {
        let top = kb_top + r as i32 * row_h;
        for spec in row {
            let (x, cw) = (spec.x, spec.w);
            // Create is the primary key.
            let inverted = spec.key == Key::Create;
            let paper = if inverted { BLACK } else { WHITE };
            let ink = if inverted { WHITE } else { BLACK };
            fill(c, x, top, cw, row_h, paper);
            frame(
                c,
                (x, top, x + cw, top + row_h),
                2,
                Sides {
                    left: true,
                    right: true,
                },
                None,
                BLACK,
            );
            key_label(fonts, c, spec.key, numeric, (x, top, cw, row_h), ink);
        }
    }
}

/// The label of one keyboard key, centred in its cell.
#[allow(clippy::too_many_arguments)]
fn key_label(
    fonts: &mut Fonts,
    c: &mut Canvas,
    key: Key,
    numeric: bool,
    (x, top, cw, row_h): (i32, i32, i32, i32),
    ink: u8,
) {
    let cx = x as f32 + cw as f32 / 2.0;
    let cy = top as f32 + row_h as f32 / 2.0;
    let word = |s: &str, c: &mut Canvas, fonts: &mut Fonts| {
        text_centred(
            fonts,
            c,
            Face::SansBold,
            20.0,
            cx,
            cy + CAP_CENTRE * 20.0,
            s,
            ink,
        );
    };
    match key {
        // Labels are lowercase; the typed case is set in keyboard.rs.
        Key::Char(ch) => {
            let s = ch.to_ascii_lowercase().to_string();
            text_centred(
                fonts,
                c,
                Face::SansBold,
                28.0,
                cx,
                cy + CAP_CENTRE * 28.0,
                &s,
                ink,
            );
        }
        Key::Back => icons::draw_centred(c, &icons::backspace(), cx as i32, cy as i32, 32, ink),
        Key::Space => word("space", c, fonts),
        Key::Toggle => word(if numeric { "ABC" } else { "123" }, c, fonts),
        Key::Cancel => word("Cancel", c, fonts),
        Key::Create => word("Create", c, fonts),
        Key::Shift => {}
    }
}

/// What the reader menu shows.
pub struct ReaderMenu<'a> {
    /// Book title for the title strip.
    pub title: &'a str,
    /// "Size 4/8" or "Zoom 150%".
    pub status: &'a str,
    /// PDF: the right buttons say Zoom− and Zoom+, and the panel buttons
    /// say Prev page and Next page.
    pub pdf: bool,
    /// Shows the 3x3 pan pad (PDF zoomed past 100%).
    pub pad: bool,
    /// "Page 12 of 240 · 5%".
    pub progress: &'a str,
    /// Progress bar fill, 0 to 1.
    pub fraction: f32,
    /// Previous and next chapter (or page) are available.
    pub prev_on: bool,
    pub next_on: bool,
    /// Smaller text or lower zoom is available (Aa− or Zoom−).
    pub minus_on: bool,
    /// Larger text or higher zoom is available (Aa+ or Zoom+).
    pub plus_on: bool,
    /// Canvas row where the first fully visible page line starts. The band
    /// from under the title strip down to it is blanked, so the line the
    /// strip cuts through shows no partial glyphs. At or below the strip's
    /// rule, nothing is blanked.
    pub text_top: u32,
}

/// Canvas row just below the reader menu's title strip and its rule.
pub const MENU_BAR_BOTTOM: u32 = 150;

/// The reader's menu (demo `viewReader`, menu shown). Drawn over the page.
pub fn draw_reader_menu(fonts: &mut Fonts, c: &mut Canvas, m: &ReaderMenu) {
    let g = geom(c);
    let w = c.width as i32;
    let h = c.height as i32;
    let (wifi_x, minus_x, plus_x) = g.reader_bar_x();
    // Top bar: Moon, Library, Wi-Fi, Aa- / Zoom-, Aa+ / Zoom+, 96 px and a rule.
    fill(c, 0, 0, w, 96, WHITE);
    fill(c, 0, 96, w, 4, BLACK);
    draw_sleep_mark(fonts, c);
    draw_button(
        fonts,
        c,
        Button {
            rect: (108, 8, wifi_x - 8, 92),
            label: "Library",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: Some(icons::chevron(Dir::Left)),
            trail: None,
            open_left: false,
        },
    );
    draw_button(
        fonts,
        c,
        Button {
            rect: (wifi_x + 8, 8, wifi_x + 92, 92),
            label: "",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: Some(icons::wifi(false)),
            trail: None,
            open_left: false,
        },
    );
    let (minus, plus, px) = if m.pdf {
        ("Zoom\u{2212}", "Zoom+", 20.0)
    } else {
        ("Aa\u{2212}", "Aa+", BUTTON_PX)
    };
    let style_of = |on: bool| if on { Style::Normal } else { Style::Disabled };
    draw_button(
        fonts,
        c,
        Button {
            rect: (minus_x + 8, 8, minus_x + 92, 92),
            label: minus,
            px,
            style: style_of(m.minus_on),
            lead: None,
            trail: None,
            open_left: false,
        },
    );
    draw_button(
        fonts,
        c,
        Button {
            rect: (plus_x + 8, 8, plus_x + 92, 92),
            label: plus,
            px,
            style: style_of(m.plus_on),
            lead: None,
            trail: None,
            open_left: false,
        },
    );

    // Title strip: the book title on the left, size or zoom on the right, bold.
    fill(c, 0, 100, w, 46, WHITE);
    fill(c, 0, 146, w, 4, BLACK);
    if m.text_top > MENU_BAR_BOTTOM {
        let h = (m.text_top - MENU_BAR_BOTTOM) as i32;
        fill(c, 0, MENU_BAR_BOTTOM as i32, w, h, WHITE);
    }
    let status_w = fonts.measure_text(Face::SansBold, BUTTON_PX, m.status);
    let title = fit(
        fonts,
        Face::SansBold,
        BUTTON_PX,
        m.title,
        ((w - 200) as f32).min((w - 80) as f32 - status_w - 16.0),
    );
    text(
        fonts,
        c,
        Face::SansBold,
        BUTTON_PX,
        40.0,
        131.0,
        &title,
        BLACK,
    );
    text(
        fonts,
        c,
        Face::SansBold,
        BUTTON_PX,
        (w - 40) as f32 - status_w,
        131.0,
        m.status,
        BLACK,
    );

    // Bottom panel: progress, and chapter (or page) buttons, or the pan pad.
    let panel_top = if m.pad {
        g.reader_pad_panel_top()
    } else {
        g.reader_panel_top()
    };
    fill(c, 0, panel_top, w, h - panel_top, WHITE);
    fill(c, 0, panel_top, w, 4, BLACK);
    let info = fit(
        fonts,
        Face::SansBold,
        BUTTON_PX,
        m.progress,
        (w - 80) as f32,
    );
    let (bar_top, info_x, info_base) = if m.pad {
        (panel_top + 6, 40.0, (panel_top + 43) as f32)
    } else {
        (panel_top + 50, 40.0, (panel_top + 34) as f32)
    };
    if m.pad {
        // Centred above the pan pad.
        text_centred(
            fonts,
            c,
            Face::SansBold,
            BUTTON_PX,
            g.cx() as f32,
            info_base,
            &info,
            BLACK,
        );
    } else {
        text(
            fonts,
            c,
            Face::SansBold,
            BUTTON_PX,
            info_x,
            info_base,
            &info,
            BLACK,
        );
    }
    // Progress bar: 2 px frame, filled from the left.
    frame(
        c,
        (40, bar_top, w - 40, bar_top + 10),
        2,
        Sides {
            left: true,
            right: true,
        },
        None,
        BLACK,
    );
    let inner = (w - 84) as f32 * m.fraction.clamp(0.0, 1.0);
    fill(c, 42, bar_top + 2, inner.round() as i32, 6, BLACK);

    if m.pad {
        draw_pan_pad(fonts, c);
        return;
    }
    let (btn_top, btn_bottom) = g.reader_btn_y();
    let mid = g.cx();
    let (prev, next) = if m.pdf {
        ("Prev page", "Next page")
    } else {
        ("Prev chapter", "Next chapter")
    };
    draw_button(
        fonts,
        c,
        Button {
            rect: (20, btn_top + 2, mid - 10, btn_bottom - 2),
            label: prev,
            px: BUTTON_PX,
            style: style_of(m.prev_on),
            lead: Some(icons::chevron(Dir::Left)),
            trail: None,
            open_left: false,
        },
    );
    draw_button(
        fonts,
        c,
        Button {
            rect: (mid + 10, btn_top + 2, w - 20, btn_bottom - 2),
            label: next,
            px: BUTTON_PX,
            style: style_of(m.next_on),
            lead: None,
            trail: Some(icons::chevron(Dir::Right)),
            open_left: false,
        },
    );
}

/// The 3x3 pan pad (demo `.dpad`): four arrow buttons around a centre "Fit".
/// The corners are empty.
fn draw_pan_pad(fonts: &mut Fonts, c: &mut Canvas) {
    let (pad_x0, pad_y0) = geom(c).pad_origin();
    // (column, row, arrow) for each button; the centre is Fit.
    let arrows = [
        (1, 0, Dir::Up),
        (0, 1, Dir::Left),
        (2, 1, Dir::Right),
        (1, 2, Dir::Down),
    ];
    for (col, row, dir) in arrows {
        let (x0, y0) = (pad_x0 + col * PAD_CELL, pad_y0 + row * PAD_CELL);
        fill(c, x0, y0, PAD_CELL, PAD_CELL, WHITE);
        frame(
            c,
            (x0, y0, x0 + PAD_CELL, y0 + PAD_CELL),
            4,
            Sides {
                left: true,
                right: true,
            },
            None,
            BLACK,
        );
        icons::draw_centred(
            c,
            &icons::chevron(dir),
            x0 + PAD_CELL / 2,
            y0 + PAD_CELL / 2,
            44,
            BLACK,
        );
    }
    // Centre: inverted "Fit", which resets the zoom.
    let (x0, y0) = (pad_x0 + PAD_CELL, pad_y0 + PAD_CELL);
    fill(c, x0, y0, PAD_CELL, PAD_CELL, BLACK);
    frame(
        c,
        (x0, y0, x0 + PAD_CELL, y0 + PAD_CELL),
        4,
        Sides {
            left: true,
            right: true,
        },
        None,
        BLACK,
    );
    let cy = (y0 + PAD_CELL / 2) as f32;
    text_centred(
        fonts,
        c,
        Face::SansBold,
        20.0,
        (x0 + PAD_CELL / 2) as f32,
        cy + CAP_CENTRE * 20.0,
        "Fit",
        WHITE,
    );
}

pub fn draw_upload(fonts: &mut Fonts, c: &mut Canvas, state: &UploadView) {
    let g = geom(c);
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        116.0,
        line_baseline(0.0, 96.0, TITLE_PX),
        "Wi-Fi Upload",
        BLACK,
    );
    let done_x = g.upload_done_x();
    draw_button(
        fonts,
        c,
        Button {
            rect: (done_x + 8, 8, w - 8, 92),
            label: "Done",
            px: BUTTON_PX,
            style: Style::Inverted,
            lead: None,
            trail: None,
            open_left: false,
        },
    );
    fill(c, 0, 96, w, 4, BLACK);

    // The messages are laid out for the portrait height and centred.
    let cx = g.cx() as f32;
    let dy = g.dy() as f32;
    match state {
        UploadView::TurningOn => {
            icons::draw(c, &icons::wifi(true), g.cx() - 75, 344 + g.dy(), 150, BLACK);
            text_centred(
                fonts,
                c,
                Face::SansBold,
                TITLE_PX,
                cx,
                548.0 + dy,
                "Turning on Wi-Fi…",
                BLACK,
            );
        }
        UploadView::NoWifi => {
            text_centred(
                fonts,
                c,
                Face::SansBold,
                TITLE_PX,
                cx,
                375.0 + dy,
                "No Wi-Fi connection",
                BLACK,
            );
            text_centred(
                fonts,
                c,
                Face::SansBold,
                BUTTON_PX,
                cx,
                428.0 + dy,
                "Connect in Kindle settings first",
                GREY,
            );
            retry_button(fonts, c);
        }
        UploadView::Error(msg) => {
            text_centred(
                fonts,
                c,
                Face::SansBold,
                TITLE_PX,
                cx,
                375.0 + dy,
                "Upload server did not start",
                BLACK,
            );
            let sub = fit(fonts, Face::SansBold, BUTTON_PX, msg, (w - 80) as f32);
            text_centred(
                fonts,
                c,
                Face::SansBold,
                BUTTON_PX,
                cx,
                428.0 + dy,
                &sub,
                GREY,
            );
            retry_button(fonts, c);
        }
        UploadView::Ready {
            url,
            received,
            total,
        } => {
            // Portrait: the QR code above the steps. Landscape: the QR code
            // on the left, the steps in a column on its right.
            let (qr, col_x, col_w, top) = if g.landscape() {
                ((40, 140, 300), 380, w - 380 - 30, 168)
            } else {
                ((150, 140, 300), 40, w - 80, 478)
            };
            draw_qr(c, qr.0, qr.1, qr.2, url);
            // Step 1 wraps onto a second line in the narrow landscape column.
            let step1 = wrap_capped(
                fonts,
                Face::SansBold,
                24.0,
                "1. Join the same Wi-Fi as your phone",
                col_w as f32,
                2,
            );
            for (i, line) in step1.iter().enumerate() {
                text(
                    fonts,
                    c,
                    Face::SansBold,
                    24.0,
                    col_x as f32,
                    (top + 34 * i as i32) as f32,
                    line,
                    BLACK,
                );
            }
            let top = top + 34 * (step1.len() as i32 - 1).max(0);
            text(
                fonts,
                c,
                Face::SansBold,
                24.0,
                col_x as f32,
                (top + 34) as f32,
                "2. Scan the code or open",
                BLACK,
            );
            // URL in a 4 px dashed box, 420 x 64 in portrait, shrunk until it fits.
            let (bx0, bx1) = if g.landscape() {
                (col_x, col_x + col_w)
            } else {
                (90, 510)
            };
            let by = top + 50;
            frame(
                c,
                (bx0, by, bx1, by + 64),
                4,
                Sides {
                    left: true,
                    right: true,
                },
                Some(12),
                BLACK,
            );
            let room = (bx1 - bx0 - 24) as f32;
            let mut px = 26.0;
            while px > 18.0 && fonts.measure_text(Face::SansBold, px, url) > room {
                px -= 1.0;
            }
            text_centred(
                fonts,
                c,
                Face::SansBold,
                px,
                (bx0 + bx1) as f32 / 2.0,
                (by + 32) as f32 + CAP_CENTRE * px,
                url,
                BLACK,
            );
            let books = if *total == 1 { "book" } else { "books" };
            text(
                fonts,
                c,
                Face::SansBold,
                BUTTON_PX,
                col_x as f32,
                (top + 153) as f32,
                &format!("Received this session: {total} {books}"),
                BLACK,
            );
            // The last three names, newest first.
            let names_top = (top + 189) as f32;
            if received.is_empty() {
                text(
                    fonts,
                    c,
                    Face::Sans,
                    ROW_META_PX,
                    col_x as f32,
                    names_top,
                    "No books yet",
                    GREY,
                );
            }
            for (i, name) in received.iter().rev().take(3).enumerate() {
                let line = fit(fonts, Face::Sans, ROW_META_PX, name, col_w as f32);
                text(
                    fonts,
                    c,
                    Face::Sans,
                    ROW_META_PX,
                    col_x as f32,
                    names_top + i as f32 * 28.0,
                    &line,
                    GREY,
                );
            }
        }
    }
}

/// [Retry] under the Wi-Fi messages (240 x 100, centred).
fn retry_button(fonts: &mut Fonts, c: &mut Canvas) {
    draw_button(
        fonts,
        c,
        Button {
            rect: geom(c).upload_retry(),
            label: "Retry",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: None,
            trail: None,
            open_left: false,
        },
    );
}

/// The sleep frame (demo `viewSleep`): white, the "Folio" wordmark, a moon,
/// and "Tap anywhere to wake". Folio soft-sleeps here; it does not suspend.
pub fn draw_sleep(fonts: &mut Fonts, c: &mut Canvas) {
    let w = c.width as i32;
    let h = c.height as i32;
    let dy = geom(c).dy();
    fill(c, 0, 0, w, h, WHITE);
    // Wordmark: 96 px bold with 2 px letter spacing, centred.
    let word = "Folio";
    let advances: Vec<f32> = word
        .chars()
        .map(|ch| fonts.measure_text(Face::SansBold, 96.0, &ch.to_string()))
        .collect();
    let total: f32 = advances.iter().sum::<f32>() + 2.0 * word.chars().count() as f32;
    let mut x = w as f32 / 2.0 - total / 2.0;
    for (ch, adv) in word.chars().zip(&advances) {
        text(
            fonts,
            c,
            Face::SansBold,
            96.0,
            x,
            (335 + dy) as f32,
            &ch.to_string(),
            BLACK,
        );
        x += adv + 2.0;
    }
    icons::draw(c, &icons::moon(), w / 2 - 55, 378 + dy, 110, BLACK);
    text_centred(
        fonts,
        c,
        Face::SansBold,
        24.0,
        centre_x(w),
        (542 + dy) as f32,
        "Tap anywhere to wake",
        GREY,
    );
}

/// Horizontal centre of a `w`-wide screen.
fn centre_x(w: i32) -> f32 {
    w as f32 / 2.0
}

/// Shown while the Mac has the drive (DESIGN §7.9, USB drive mode).
pub const USB_CONNECTED_TEXT: &str = "USB connected. Eject on the Mac to continue.";

pub fn draw_message(fonts: &mut Fonts, c: &mut Canvas, text_in: &str) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    let lines = wrap(fonts, Face::Sans, 30.0, text_in, (w - 40) as f32);
    let lines: Vec<String> = lines.into_iter().take(8).collect();
    let lh = 30.0 * 1.45;
    let top = h as f32 / 2.0 - lines.len() as f32 * lh / 2.0;
    lines_centred(
        fonts,
        c,
        Face::Sans,
        30.0,
        lh,
        centre_x(w),
        top,
        &lines,
        BLACK,
    );
}

/// Shown as Folio leaves, for any reason, so the user sees the app is
/// returning control to the stock Kindle UI.
pub fn draw_exit(fonts: &mut Fonts, c: &mut Canvas) {
    draw_message(fonts, c, "Returning to Kindle…");
}

/// End of book (demo `viewEOB`): "The End", the file name, and [Library].
pub fn draw_end_of_book(fonts: &mut Fonts, c: &mut Canvas, title: &str) {
    let g = geom(c);
    let w = c.width as i32;
    let h = c.height as i32;
    let dy = g.dy();
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    text_centred(
        fonts,
        c,
        Face::SansBold,
        80.0,
        centre_x(w),
        (394 + dy) as f32,
        "The End",
        BLACK,
    );
    let shown = fit(fonts, Face::SansBold, BUTTON_PX, title, (w - 80) as f32);
    text_centred(
        fonts,
        c,
        Face::SansBold,
        BUTTON_PX,
        centre_x(w),
        (448 + dy) as f32,
        &shown,
        GREY,
    );
    draw_button(
        fonts,
        c,
        Button {
            rect: g.end_button(),
            label: "Library",
            px: BUTTON_PX,
            style: Style::Normal,
            lead: Some(icons::chevron(Dir::Left)),
            trail: None,
            open_left: false,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::naming::NameError;

    fn blank() -> Canvas {
        let mut c = Canvas::new(600, 800);
        c.fill(WHITE);
        c
    }

    fn has_ink(c: &Canvas) -> bool {
        c.pixels.iter().any(|&p| p < 128)
    }

    fn px(c: &Canvas, x: i32, y: i32) -> u8 {
        c.pixels[(y as u32 * c.width + x as u32) as usize]
    }

    fn long_title() -> String {
        "A very long title that keeps going ".repeat(10)[..200].to_string()
    }

    fn rows(n: usize) -> Vec<LibraryRow> {
        (0..n)
            .map(|i| LibraryRow {
                name: format!("Book {i}"),
                meta: if i % 2 == 0 {
                    "EPUB · 1.8 MB · 42%".into()
                } else {
                    "Folder · 3 items".into()
                },
                is_folder: i % 2 == 1,
                selected: i == 2,
            })
            .collect()
    }

    fn view<'a>(
        rows: &'a [LibraryRow],
        page: usize,
        pages: usize,
        toast: Option<&'a str>,
    ) -> LibraryView<'a> {
        LibraryView {
            title: "Home › Fiction",
            rows,
            actions: [true, true, false, false],
            page,
            pages,
            toast,
            empty: rows.is_empty(),
        }
    }

    fn reader_menu<'a>(pdf: bool, pad: bool) -> ReaderMenu<'a> {
        ReaderMenu {
            title: "A very long title that keeps going and going and going",
            status: "Zoom 150%",
            pdf,
            pad,
            progress: "Page 12 of 240 · 5%",
            fraction: 0.05,
            prev_on: true,
            next_on: false,
            minus_on: true,
            plus_on: true,
            text_top: 0,
        }
    }

    #[test]
    fn library_has_ink_and_handles_edge_cases() {
        let mut fonts = Fonts::new();
        let long = long_title();
        let rows_long = vec![LibraryRow {
            name: long.clone(),
            meta: long.clone(),
            is_folder: false,
            selected: true,
        }];
        let cases: Vec<(Vec<LibraryRow>, Option<&str>)> = vec![
            (vec![], None),
            (vec![], Some("")),
            (rows(5), Some("Removed Book 1")),
            (rows_long, None),
        ];
        for (r, toast) in &cases {
            for (page, pages) in [(0, 0), (0, 1), (1, 3), (2, 3)] {
                let mut c = blank();
                draw_library(&mut fonts, &mut c, &view(r, page, pages, *toast));
                assert!(has_ink(&c));
            }
        }
    }

    #[test]
    fn reader_menu_has_ink_in_all_modes() {
        let mut fonts = Fonts::new();
        for (pdf, pad) in [(false, false), (true, false), (true, true)] {
            let mut c = blank();
            draw_reader_menu(&mut fonts, &mut c, &reader_menu(pdf, pad));
            assert!(has_ink(&c));
        }
    }

    #[test]
    fn upload_has_ink_in_every_state() {
        let mut fonts = Fonts::new();
        let states = [
            UploadView::TurningOn,
            UploadView::NoWifi,
            UploadView::Error(String::new()),
            UploadView::Error(long_title()),
            UploadView::Ready {
                url: "http://192.168.100.100:8080".into(),
                received: vec![],
                total: 0,
            },
            UploadView::Ready {
                url: format!("http://{}:8080", "1".repeat(200)),
                received: (0..3).map(|i| format!("file{i}.epub")).collect(),
                total: 7,
            },
        ];
        for s in &states {
            let mut c = blank();
            draw_upload(&mut fonts, &mut c, s);
            assert!(has_ink(&c));
        }
    }

    #[test]
    fn modals_have_ink() {
        let mut fonts = Fonts::new();
        let long = long_title();
        for q in ["Delete “Moby Dick”?", "", long.as_str()] {
            let mut c = blank();
            draw_delete_confirm(&mut fonts, &mut c, q);
            assert!(has_ink(&c));
        }
        let labels: Vec<String> = (0..5).map(|i| format!("Home › Folder {i}")).collect();
        for (page, pages) in [(0, 1), (1, 3)] {
            let mut c = blank();
            draw_move_picker(&mut fonts, &mut c, &labels, page, pages);
            assert!(has_ink(&c));
        }
        let real_errors: Vec<Option<String>> = [
            NameError::Empty,
            NameError::Invalid,
            NameError::LeadingDot,
            NameError::Reserved,
            NameError::TooLong,
            NameError::TooMany,
        ]
        .into_iter()
        .map(|e| Some(e.to_string()))
        .collect();
        for numeric in [false, true] {
            for err in std::iter::once(None).chain(real_errors.clone()) {
                let mut c = blank();
                draw_new_folder(&mut fonts, &mut c, "New folder", numeric, err.as_deref());
                assert!(has_ink(&c));
                let mut c = blank();
                draw_new_folder(&mut fonts, &mut c, "Notes", numeric, err.as_deref());
                assert!(has_ink(&c));
            }
        }
    }

    #[test]
    fn new_folder_hint_and_real_errors_fit_the_hint_line() {
        let mut fonts = Fonts::new();
        const HINT_MAX_W: f32 = 464.0;
        let hint_w = fonts.measure_text(Face::Sans, 20.0, NEW_FOLDER_HINT);
        assert!(
            hint_w <= HINT_MAX_W,
            "the hint is {hint_w} px wide, over {HINT_MAX_W}"
        );

        // Draw every real NameError string in the hint line: it must be
        // drawn, and nothing may spill past the line's right edge.
        for err in [
            NameError::Empty,
            NameError::Invalid,
            NameError::LeadingDot,
            NameError::Reserved,
            NameError::TooLong,
            NameError::TooMany,
        ] {
            let msg = err.to_string();
            let w = fonts.measure_text(Face::SansBold, 20.0, &msg);
            assert!(w <= HINT_MAX_W, "{msg:?} is {w} px wide");
            let mut c = blank();
            draw_new_folder(&mut fonts, &mut c, "Notes", false, Some(&msg));
            let mut ink = 0;
            for y in 325..380 {
                for x in 60..550 {
                    if px(&c, x, y) < 128 {
                        ink += 1;
                        assert!(x < 533, "{msg:?} draws past the hint line at {x},{y}");
                    }
                }
            }
            assert!(ink > 0, "{msg:?} is drawn in the hint line");
        }

        // With no error the hint itself is drawn in the same line.
        let mut c = blank();
        draw_new_folder(&mut fonts, &mut c, "New folder", false, None);
        let mut ink = 0;
        for y in 325..380 {
            for x in 60..550 {
                if px(&c, x, y) < 200 {
                    ink += 1;
                }
            }
        }
        assert!(ink > 0, "the hint line has text");
    }

    #[test]
    fn sleep_has_ink() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_sleep(&mut fonts, &mut c);
        assert!(has_ink(&c));
    }

    #[test]
    fn message_and_end_have_ink() {
        let mut fonts = Fonts::new();
        for text in [
            "",
            "Opening…",
            "USB connected. Eject on the Mac to continue.",
        ] {
            let mut c = blank();
            draw_message(&mut fonts, &mut c, text);
            assert!(has_ink(&c) || text.is_empty());
        }
        let mut c = blank();
        draw_end_of_book(&mut fonts, &mut c, "");
        assert!(has_ink(&c));
        let mut c = blank();
        draw_end_of_book(&mut fonts, &mut c, &long_title());
        assert!(has_ink(&c));
    }

    #[test]
    fn sleep_mark_has_ink_only_in_corner() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_sleep_mark(&mut fonts, &mut c);
        assert!(has_ink(&c));
        for y in 0..800 {
            for x in 0..600 {
                if px(&c, x, y) < 128 {
                    assert!(x < SLEEP_CORNER && y < SLEEP_CORNER, "ink at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn library_action_buttons_have_borders_at_zone_edges() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_library(&mut fonts, &mut c, &view(&rows(5), 0, 1, None));
        // Back is enabled: a solid 4 px frame. Move is disabled: a dashed 2 px frame.
        assert_eq!(px(&c, 1, 140), BLACK, "Back's left edge");
        assert_eq!(px(&c, 3, 140), BLACK);
        assert_eq!(
            px(&c, 149, 150),
            BLACK,
            "Back's right edge, shared with Folder"
        );
        // Top bar rule at y 96 to 100, the action row's rule at 184 to 188.
        assert_eq!(px(&c, 300, 97), BLACK);
        assert_eq!(px(&c, 300, 185), BLACK);
    }

    #[test]
    fn selected_row_is_inverted() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_library(&mut fonts, &mut c, &view(&rows(5), 0, 1, None));
        // Row 2 is selected: top = 188 + 2 * 100 = 388. Its body is black.
        assert_eq!(px(&c, 590, 400), BLACK);
        assert_eq!(px(&c, 590, 300), WHITE);
    }

    #[test]
    fn select_box_is_filled_when_selected() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_library(&mut fonts, &mut c, &view(&rows(5), 0, 1, None));
        // Row 2's select box is at x 26..74, y 412..460: solid white on the black row.
        assert_eq!(px(&c, 50, 430), WHITE);
        // Row 0 is not selected: its box has a black frame and a white inside.
        assert_eq!(px(&c, 26, 214), BLACK);
        assert_eq!(px(&c, 50, 230), WHITE);
    }

    #[test]
    fn delete_card_borders_match_zones() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_delete_confirm(&mut fonts, &mut c, "Delete “Book 1”?");
        let g = zones::dialog_geom(Geom::PORTRAIT, 1);
        assert_eq!(px(&c, zones::DIALOG_X0, 400), BLACK);
        assert_eq!(px(&c, zones::DIALOG_X1 - 1, 400), BLACK);
        assert_eq!(px(&c, 300, zones::DIALOG_Y0), BLACK);
        assert_eq!(px(&c, 300, g.y1 - 1), BLACK);
        let mid = (g.btn_y0 + g.btn_y1) / 2;
        assert_eq!(px(&c, 296, mid), BLACK, "Cancel's right edge");
        assert_eq!(px(&c, 556 - 1, mid), BLACK, "Delete is inverted");
    }

    #[test]
    fn reader_menu_top_bar_borders_match_zones() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        let m = ReaderMenu {
            title: "Dune",
            status: "Size 4/8",
            pdf: false,
            pad: false,
            progress: "",
            fraction: 0.0,
            prev_on: false,
            next_on: false,
            minus_on: true,
            plus_on: true,
            text_top: 0,
        };
        draw_reader_menu(&mut fonts, &mut c, &m);
        // Rule under the top bar, and the Library button's left edge at x 108.
        assert_eq!(px(&c, 300, 98), BLACK);
        assert_eq!(px(&c, 109, 50), BLACK);
    }

    #[test]
    fn reader_menu_blanks_the_line_the_bar_cuts() {
        // A line whose glyphs straddle the strip's rule (rows 140 to 170),
        // as the page shows under the menu, and the first full line at 170.
        let cut_line = |c: &mut Canvas| fill(c, 40, 140, 520, 30, BLACK);
        let menu = |text_top: u32| ReaderMenu {
            title: "Dune",
            status: "Size 4/8",
            pdf: false,
            pad: false,
            progress: "",
            fraction: 0.0,
            prev_on: false,
            next_on: false,
            minus_on: true,
            plus_on: true,
            text_top,
        };
        let mut fonts = Fonts::new();

        // Without the fix the cut line shows below the rule.
        let mut c = blank();
        cut_line(&mut c);
        draw_reader_menu(&mut fonts, &mut c, &menu(0));
        assert_eq!(px(&c, 100, 152), BLACK, "the partial glyphs show");

        // With the first full line at 170, the band 150 to 170 is white and
        // the rule at 146 to 150 is kept.
        let mut c = blank();
        cut_line(&mut c);
        draw_reader_menu(&mut fonts, &mut c, &menu(170));
        for y in MENU_BAR_BOTTOM as i32..170 {
            assert_eq!(px(&c, 100, y), WHITE, "row {y} is blank");
            assert_eq!(px(&c, 500, y), WHITE, "row {y} is blank");
        }
        assert_eq!(px(&c, 300, 148), BLACK, "the rule stays");
        assert_eq!(px(&c, 300, 120), WHITE, "the strip stays white");
    }

    #[test]
    fn toast_is_capped_at_three_lines_with_an_ellipsis() {
        let mut fonts = Fonts::new();
        let name = format!("{}.epub", "book ".repeat(23));
        assert_eq!(name.len(), 120);
        let msg = format!("Uploaded {name}");
        let lines = wrap_capped(
            &mut fonts,
            Face::SansBold,
            20.0,
            &msg,
            180.0,
            DIALOG_MAX_LINES,
        );
        assert_eq!(lines.len(), DIALOG_MAX_LINES);
        assert!(lines.last().unwrap().ends_with('…'));
        for line in &lines {
            assert!(fonts.measure_text(Face::SansBold, 20.0, line) <= 180.0);
        }
    }

    #[test]
    fn long_toast_stays_inside_the_toast_cell() {
        let mut fonts = Fonts::new();
        let name = format!("{}.epub", "book ".repeat(23));
        let msg = format!("Uploaded {name}");
        let mut plain = blank();
        draw_library(&mut fonts, &mut plain, &view(&rows(5), 0, 1, None));
        let mut toast = blank();
        draw_library(&mut fonts, &mut toast, &view(&rows(5), 0, 1, Some(&msg)));
        let mut changed = 0;
        for y in 0..800 {
            for x in 0..600 {
                if px(&plain, x, y) != px(&toast, x, y) {
                    changed += 1;
                    assert!(
                        (200..400).contains(&x) && (692..800).contains(&y),
                        "toast ink at {x},{y} is outside its cell"
                    );
                }
            }
        }
        assert!(changed > 0, "the toast drew something");
    }

    #[test]
    fn delete_message_lines_is_clamped() {
        let mut fonts = Fonts::new();
        assert_eq!(delete_message_lines(&mut fonts, ""), 1);
        assert_eq!(
            delete_message_lines(&mut fonts, &long_title().repeat(4)),
            DIALOG_MAX_LINES
        );
    }

    /// Writes every screen as a PGM to /tmp/folio-ui/. Run with `--ignored`.
    #[test]
    #[ignore]
    fn write_all_screens_as_pgm() {
        let dir = std::path::Path::new("/tmp/folio-ui");
        std::fs::create_dir_all(dir).unwrap();
        let mut fonts = Fonts::new();
        let mut shots: Vec<(&str, Canvas)> = Vec::new();

        let mut c = blank();
        draw_library(&mut fonts, &mut c, &view(&[], 0, 1, None));
        shots.push(("library_empty", c));

        let mut c = blank();
        let mut r = rows(5);
        r[1].name = long_title();
        draw_library(&mut fonts, &mut c, &view(&r, 1, 3, Some("Removed Book 1")));
        shots.push(("library_rows", c));

        let mut c = blank();
        draw_reader_menu(&mut fonts, &mut c, &reader_menu(false, false));
        shots.push(("reader_menu", c));

        let mut c = blank();
        draw_library(&mut fonts, &mut c, &view(&rows(5), 0, 1, None));
        draw_delete_confirm(&mut fonts, &mut c, "Delete “Book 0”?");
        shots.push(("confirm", c));

        let states = [
            ("upload_turning_on", UploadView::TurningOn),
            ("upload_no_wifi", UploadView::NoWifi),
            (
                "upload_error",
                UploadView::Error("Can't open book.epub: file is damaged.".into()),
            ),
            (
                "upload_ready",
                UploadView::Ready {
                    url: "http://192.168.100.100:8080".into(),
                    received: (1..=3).map(|i| format!("file{i}.epub")).collect(),
                    total: 6,
                },
            ),
        ];
        for (name, s) in &states {
            let mut c = blank();
            draw_upload(&mut fonts, &mut c, s);
            shots.push((*name, c));
        }

        let mut c = blank();
        draw_sleep(&mut fonts, &mut c);
        shots.push(("sleep", c));

        let mut c = blank();
        draw_message(
            &mut fonts,
            &mut c,
            "USB connected. Eject on the Mac to continue.",
        );
        shots.push(("message", c));

        let mut c = blank();
        draw_end_of_book(&mut fonts, &mut c, "Dune");
        shots.push(("end_of_book", c));

        for (name, c) in &shots {
            std::fs::write(dir.join(format!("{name}.pgm")), c.to_pgm()).unwrap();
        }
        assert_eq!(shots.len(), 10);
    }

    #[test]
    fn every_screen_draws_on_the_landscape_canvas() {
        let mut fonts = Fonts::new();
        let land = || {
            let mut c = Canvas::new(800, 600);
            c.fill(WHITE);
            c
        };
        let mut c = land();
        draw_library(
            &mut fonts,
            &mut c,
            &view(&rows(3), 1, 3, Some("Removed Book 1")),
        );
        assert!(has_ink(&c));
        let mut c = land();
        draw_library(&mut fonts, &mut c, &view(&[], 0, 1, None));
        assert!(has_ink(&c));
        for (pdf, pad) in [(false, false), (true, false), (true, true)] {
            let mut c = land();
            draw_reader_menu(&mut fonts, &mut c, &reader_menu(pdf, pad));
            assert!(has_ink(&c));
        }
        let mut c = land();
        draw_delete_confirm(&mut fonts, &mut c, &long_title());
        assert!(has_ink(&c));
        let labels: Vec<String> = (0..4).map(|i| format!("Home › Folder {i}")).collect();
        let mut c = land();
        draw_move_picker(&mut fonts, &mut c, &labels, 1, 3);
        assert!(has_ink(&c));
        let mut c = land();
        draw_new_folder(&mut fonts, &mut c, "Notes", true, Some("Too long"));
        assert!(has_ink(&c));
        for s in [
            UploadView::TurningOn,
            UploadView::NoWifi,
            UploadView::Error(long_title()),
            UploadView::Ready {
                url: "http://192.168.100.100:8080".into(),
                received: (0..3).map(|i| format!("file{i}.epub")).collect(),
                total: 3,
            },
        ] {
            let mut c = land();
            draw_upload(&mut fonts, &mut c, &s);
            assert!(has_ink(&c));
        }
        let mut c = land();
        draw_sleep(&mut fonts, &mut c);
        assert!(has_ink(&c));
        let mut c = land();
        draw_end_of_book(&mut fonts, &mut c, "Dune");
        assert!(has_ink(&c));
        let mut c = land();
        draw_exit(&mut fonts, &mut c);
        assert!(has_ink(&c));
    }

    #[test]
    fn landscape_upload_steps_stay_in_their_column() {
        let mut fonts = Fonts::new();
        let mut c = Canvas::new(800, 600);
        c.fill(WHITE);
        let s = UploadView::Ready {
            url: "http://192.168.100.100:8080".into(),
            received: vec![long_title()],
            total: 1,
        };
        draw_upload(&mut fonts, &mut c, &s);
        // Nothing past the column's right edge (x 770), below the top bar.
        for y in 100..600 {
            for x in 772..800 {
                assert_eq!(px(&c, x, y), WHITE, "ink at {x},{y}");
            }
        }
    }
}

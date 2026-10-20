//! Screen drawing for Folio (DESIGN §7.7). Pure drawing onto a `Canvas`.
//! All geometry comes from `zones`, so drawings and taps agree.
//!
//! Full-screen draws clear the canvas to white and draw the sleep mark.
//! Overlays (the reader menu, the modals) draw on top of what is there.

use folio_layout::{Canvas, Face, Fonts};

use crate::icons;
use crate::keyboard;
use crate::zones::{
    keyboard, Key, DIALOG_BTN_Y0, DIALOG_BTN_Y1, DIALOG_CANCEL_X0, DIALOG_CANCEL_X1, DIALOG_OK_X0,
    DIALOG_OK_X1, DIALOG_X0, DIALOG_X1, DIALOG_Y0, DIALOG_Y1, END_BUTTON_X0, END_BUTTON_X1,
    END_BUTTON_Y0, END_BUTTON_Y1, KB_ROW_H, KB_TOP, LIB_ACTION_W, LIB_LIST_TOP, LIB_ROWS_PER_PAGE,
    LIB_ROW_H, LIB_TOP_H, MOVE_CANCEL_BOTTOM, MOVE_CANCEL_TOP, MOVE_NAV_TOP, MOVE_ROWS_TOP,
    MOVE_ROW_H, MOVE_Y0, MOVE_Y1, NEWFOLDER_Y0, NEWFOLDER_Y1, PAD_CELL, PAD_X0, PAD_Y0,
    READER_BAR_H, READER_BTN_BOTTOM, READER_BTN_TOP, READER_PAD_PANEL_TOP, READER_PANEL_TOP,
    SLEEP_CORNER, UPLOAD_DONE_X, UPLOAD_RETRY_X0, UPLOAD_RETRY_X1, UPLOAD_RETRY_Y0,
    UPLOAD_RETRY_Y1,
};

const BLACK: u8 = 0;
const WHITE: u8 = 255;

/// Body text (hints, questions, errors).
const BODY_PX: f32 = 30.0;
/// Button labels.
const BUTTON_PX: f32 = 28.0;
/// Library row name (SerifBold), per the spec.
const ROW_NAME_PX: f32 = 26.0;
/// Library row meta line (Sans), per the spec.
const ROW_META_PX: f32 = 20.0;
/// Toast text in the nav row.
const TOAST_PX: f32 = 22.0;
/// Library row author and progress (Sans).
/// Space between wrapped lines, as a multiple of the font size.
const LINE_GAP: f32 = 1.45;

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
    /// `received` holds the last names; `total` counts every upload this session.
    Ready {
        url: String,
        received: Vec<String>,
        total: usize,
    },
    NoWifi,
    Error(String),
}

/// Fill a rectangle given as origin and size.
fn fill(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, v: u8) {
    c.fill_rect(x, y, w.max(0) as u32, h.max(0) as u32, v);
}

/// Draw a QR code for `data` centred in a `max_size` square at `(x, y)`.
/// Returns the side length of the drawn code (including the 4-module quiet
/// zone), or `None` if the data cannot be encoded.
fn draw_qr(c: &mut Canvas, x: i32, y: i32, max_size: i32, data: &str) -> Option<i32> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let modules = code.width() as i32;
    let total = modules + 8; // 4-module quiet zone on each side
    let module_size = (max_size / total).max(3);
    let size = module_size * total;
    let x0 = x + (max_size - size) / 2;
    let y0 = y + (max_size - size) / 2;

    // Quiet zone and background.
    fill(c, x0, y0, size, size, WHITE);
    let offset = 4 * module_size;
    for my in 0..modules {
        for mx in 0..modules {
            if code[(mx as usize, my as usize)] == qrcode::Color::Dark {
                let px = x0 + offset + mx * module_size;
                let py = y0 + offset + my * module_size;
                fill(c, px, py, module_size, module_size, BLACK);
            }
        }
    }
    Some(size)
}

/// Truncate `text` with "…" so it fits within `max_w` at the given size.
fn fit(fonts: &mut Fonts, face: Face, px: f32, text: &str, max_w: f32) -> String {
    if fonts.measure_text(face, px, text) <= max_w {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.pop().is_some() {
        let kept: String = chars.iter().collect();
        let cand = format!("{}…", kept.trim_end());
        if fonts.measure_text(face, px, &cand) <= max_w {
            return cand;
        }
    }
    "…".to_string()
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

/// Draw wrapped text, centred on the screen, around `mid_y`. Keeps at most `max_lines` lines.
fn centred_block(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    mid_y: f32,
    text: &str,
    max_lines: usize,
) {
    let w = c.width as f32;
    let mut lines = wrap(fonts, face, px, text, w - 40.0);
    lines.truncate(max_lines);
    let lh = px * LINE_GAP;
    let top = mid_y - lines.len() as f32 * lh / 2.0;
    for (i, line) in lines.iter().enumerate() {
        let tw = fonts.measure_text(face, px, line);
        let baseline = top + i as f32 * lh + px * 0.8;
        fonts.draw_text(c, face, px, (w - tw) / 2.0, baseline, line);
    }
}

/// Draw wrapped text from a left edge (`x`) and top baseline. Returns the y below the last line.
fn text_block(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    (x, baseline): (f32, f32),
    text: &str,
    max_w: f32,
) -> f32 {
    let lh = px * LINE_GAP;
    let lines = wrap(fonts, face, px, text, max_w);
    for (i, line) in lines.iter().enumerate() {
        fonts.draw_text(c, face, px, x, baseline + i as f32 * lh, line);
    }
    baseline + lines.len() as f32 * lh
}

/// Moon icon in the 100x100 top-left sleep corner. Drawn on every full screen.
pub fn draw_sleep_mark(_fonts: &mut Fonts, c: &mut Canvas) {
    let half = SLEEP_CORNER / 2;
    icons::moon(c, half, half, 26, BLACK);
}

/// Text in white on black (for selected rows and filled buttons).
///
/// `Fonts::draw_text` only darkens, so the text is drawn black on a white
/// scratch canvas and the result is copied across as light ink.
fn ink_text(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    baseline: f32,
    text: &str,
) {
    let tw = fonts.measure_text(face, px, text).ceil().max(1.0) as u32 + 8;
    let th = (px * 2.0).ceil() as u32;
    let ox = x.floor() as i32 - 4;
    let oy = (baseline - px * 1.5).floor() as i32;
    let mut tmp = Canvas::new(tw, th);
    tmp.fill(WHITE);
    fonts.draw_text(
        &mut tmp,
        face,
        px,
        x - ox as f32,
        baseline - oy as f32,
        text,
    );
    for yy in 0..th as i32 {
        for xx in 0..tw as i32 {
            let ink = WHITE - tmp.pixels[(yy as u32 * tw + xx as u32) as usize];
            let (dx, dy) = (ox + xx, oy + yy);
            if ink > 0 && dx >= 0 && dy >= 0 && dx < c.width as i32 && dy < c.height as i32 {
                let idx = (dy as u32 * c.width + dx as u32) as usize;
                c.pixels[idx] = c.pixels[idx].max(ink);
            }
        }
    }
}

/// Button states for the library and dialogs (spec: Disabled, Inverted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// White, 4 px black border, black label.
    Normal,
    /// Black fill, white label.
    Inverted,
    /// Grey label, 2 px dashed grey border. Keeps the layout stable.
    Disabled,
}

const GREY: u8 = 136;

/// A button in the spec style. `y1 - y0` must be at least 80.
fn chrome_btn(
    fonts: &mut Fonts,
    c: &mut Canvas,
    rect: (i32, i32, i32, i32),
    label: &str,
    style: Style,
) {
    chrome_btn_px(fonts, c, rect, label, style, BUTTON_PX);
}

/// [`chrome_btn`] with a label size, for narrow cells such as the reader's bar.
fn chrome_btn_px(
    fonts: &mut Fonts,
    c: &mut Canvas,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    label: &str,
    style: Style,
    px: f32,
) {
    let w = x1 - x0;
    let h = y1 - y0;
    match style {
        Style::Normal => {
            fill(c, x0, y0, w, h, WHITE);
            icons::outline(c, x0, y0, w, h, 4, BLACK);
        }
        Style::Inverted => {
            fill(c, x0, y0, w, h, BLACK);
        }
        Style::Disabled => {
            fill(c, x0, y0, w, h, WHITE);
            icons::dashed_outline(c, (x0, y0, w, h), 2, 8, GREY);
        }
    }
    let label = fit(fonts, Face::SansBold, px, label, (w - 8) as f32);
    let tw = fonts.measure_text(Face::SansBold, px, &label);
    let x = x0 as f32 + (w as f32 - tw) / 2.0;
    let baseline = y0 as f32 + (h as f32 + px * 0.72) / 2.0;
    match style {
        Style::Inverted => ink_text(fonts, c, Face::SansBold, px, x, baseline, &label),
        Style::Normal => {
            fonts.draw_text(c, Face::SansBold, px, x, baseline, &label);
        }
        Style::Disabled => {
            fonts.draw_text(c, Face::SansBold, px, x, baseline, &label);
        }
    }
}

/// The library screen (spec: Library / file manager).
pub fn draw_library(fonts: &mut Fonts, c: &mut Canvas, view: &LibraryView) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);

    // Top bar: moon, path, Wi-Fi Upload icon, Exit.
    draw_sleep_mark(fonts, c);
    let title = fit(fonts, Face::SansBold, 32.0, view.title, 280.0);
    fonts.draw_text(c, Face::SansBold, 32.0, 116.0, 62.0, &title);
    icons::wifi(c, 450, 66, 52, BLACK);
    icons::exit(c, 550, 36, 36, BLACK);
    centred_title(fonts, c, 550, 84, 20.0, "Exit");
    fill(c, 0, LIB_TOP_H, w, 4, BLACK);

    // Action row: Back, + Folder, Move, Delete.
    let labels = ["Back", "+ Folder", "Move", "Delete"];
    for (i, label) in labels.iter().enumerate() {
        let x0 = i as i32 * LIB_ACTION_W;
        let style = if view.actions[i] {
            Style::Normal
        } else {
            Style::Disabled
        };
        chrome_btn(
            fonts,
            c,
            (x0 + 4, 108, x0 + LIB_ACTION_W - 4, 180),
            label,
            style,
        );
    }
    fill(c, 0, 184, w, 4, BLACK);

    // List: 5 rows of 100 px.
    if view.empty {
        dashed_message(
            fonts,
            c,
            (40, 260, 560, 420),
            "This folder is empty. Upload books over Wi-Fi.",
        );
    }
    for (i, row) in view.rows.iter().take(LIB_ROWS_PER_PAGE).enumerate() {
        draw_row(fonts, c, row, LIB_LIST_TOP + i as i32 * LIB_ROW_H);
    }
    fill(c, 0, 688, w, 4, BLACK);

    // Bottom nav: Prev, page label or toast, Next.
    let prev_on = view.page > 0;
    let next_on = view.page + 1 < view.pages.max(1);
    chrome_btn(
        fonts,
        c,
        (8, 700, 192, 792),
        "Prev",
        if prev_on {
            Style::Normal
        } else {
            Style::Disabled
        },
    );
    icons::chevron(c, 26, 746, 22, true, if prev_on { BLACK } else { GREY });
    chrome_btn(
        fonts,
        c,
        (408, 700, 592, 792),
        "Next",
        if next_on {
            Style::Normal
        } else {
            Style::Disabled
        },
    );
    icons::chevron(c, 574, 746, 22, false, if next_on { BLACK } else { GREY });
    match view.toast {
        Some(msg) => {
            let lines = wrap(fonts, Face::SansBold, TOAST_PX, msg, 184.0);
            for (i, line) in lines.iter().take(2).enumerate() {
                let tw = fonts.measure_text(Face::SansBold, TOAST_PX, line);
                let baseline = 735.0 + i as f32 * TOAST_PX * LINE_GAP
                    - if lines.len() > 1 { 10.0 } else { 0.0 };
                fonts.draw_text(
                    c,
                    Face::SansBold,
                    TOAST_PX,
                    300.0 - tw / 2.0,
                    baseline,
                    line,
                );
            }
        }
        None => {
            let label = format!("Page {} / {}", view.page + 1, view.pages.max(1));
            centred_title(fonts, c, 300, 750, BODY_PX, &label);
        }
    }
}

/// One library row at `top`: select box, icon, name and meta line.
fn draw_row(fonts: &mut Fonts, c: &mut Canvas, row: &LibraryRow, top: i32) {
    let w = c.width as i32;
    let (ink, paper) = if row.selected {
        (WHITE, BLACK)
    } else {
        (BLACK, WHITE)
    };
    if row.selected {
        fill(c, 0, top, w, LIB_ROW_H, BLACK);
    }
    // Select box: 48x48, 4 px border, filled when selected.
    fill(
        c,
        26,
        top + 26,
        48,
        48,
        if row.selected { WHITE } else { paper },
    );
    icons::outline(c, 26, top + 26, 48, 48, 4, ink);
    // Icon at x 116.
    if row.is_folder {
        icons::folder(c, 116, top + 30, 44, 40, ink);
    } else {
        icons::book(c, 120, top + 24, 36, 52, ink);
    }
    let name = fit(
        fonts,
        Face::SansBold,
        ROW_NAME_PX,
        &row.name,
        (w - 176 - 16) as f32,
    );
    let meta = fit(
        fonts,
        Face::Sans,
        ROW_META_PX,
        &row.meta,
        (w - 176 - 16) as f32,
    );
    if row.selected {
        ink_text(
            fonts,
            c,
            Face::SansBold,
            ROW_NAME_PX,
            176.0,
            top as f32 + 46.0,
            &name,
        );
        ink_text(
            fonts,
            c,
            Face::Sans,
            ROW_META_PX,
            176.0,
            top as f32 + 80.0,
            &meta,
        );
    } else {
        fonts.draw_text(
            c,
            Face::SansBold,
            ROW_NAME_PX,
            176.0,
            top as f32 + 46.0,
            &name,
        );
        fonts.draw_text(c, Face::Sans, ROW_META_PX, 176.0, top as f32 + 80.0, &meta);
    }
    if !row.selected {
        fill(c, 0, top + LIB_ROW_H - 2, w, 2, BLACK);
    }
}

/// Text centred on `cx` with its baseline at `baseline`.
fn centred_label(fonts: &mut Fonts, c: &mut Canvas, cx: i32, baseline: i32, px: f32, text: &str) {
    let tw = fonts.measure_text(Face::Sans, px, text);
    fonts.draw_text(
        c,
        Face::Sans,
        px,
        cx as f32 - tw / 2.0,
        baseline as f32,
        text,
    );
}

/// [`centred_label`] in Sans Bold: titles, the page label and button labels.
fn centred_title(fonts: &mut Fonts, c: &mut Canvas, cx: i32, baseline: i32, px: f32, text: &str) {
    let tw = fonts.measure_text(Face::SansBold, px, text);
    fonts.draw_text(
        c,
        Face::SansBold,
        px,
        cx as f32 - tw / 2.0,
        baseline as f32,
        text,
    );
}

/// A dashed box with one or two centred lines of text.
fn dashed_message(
    fonts: &mut Fonts,
    c: &mut Canvas,
    (x0, y0, x1, y1): (i32, i32, i32, i32),
    text: &str,
) {
    icons::dashed_outline(c, (x0, y0, x1 - x0, y1 - y0), 4, 12, BLACK);
    let lines = wrap(fonts, Face::Sans, BODY_PX, text, (x1 - x0 - 48) as f32);
    let mid = (y0 + y1) as f32 / 2.0;
    let top = mid - lines.len() as f32 * BODY_PX * LINE_GAP / 2.0;
    for (i, line) in lines.iter().enumerate() {
        let tw = fonts.measure_text(Face::Sans, BODY_PX, line);
        let baseline = top + i as f32 * BODY_PX * LINE_GAP + BODY_PX * 0.8;
        fonts.draw_text(
            c,
            Face::Sans,
            BODY_PX,
            (c.width as f32 - tw) / 2.0,
            baseline,
            line,
        );
    }
}

/// Modal title bar: black, with white SerifBold text.
fn modal_title(fonts: &mut Fonts, c: &mut Canvas, x0: i32, x1: i32, y0: i32, y1: i32, title: &str) {
    fill(c, x0, y0, x1 - x0, y1 - y0, BLACK);
    ink_text(
        fonts,
        c,
        Face::SansBold,
        32.0,
        x0 as f32 + 24.0,
        (y0 + y1) as f32 / 2.0 + 11.0,
        title,
    );
}

/// Card with a white fill and a 4 px black border.
fn card(c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32) {
    fill(c, x0, y0, x1 - x0, y1 - y0, WHITE);
    icons::outline(c, x0, y0, x1 - x0, y1 - y0, 4, BLACK);
}

/// Delete confirmation (spec: Modals, Confirm Delete). `body` is the question.
pub fn draw_delete_confirm(fonts: &mut Fonts, c: &mut Canvas, body: &str) {
    card(c, DIALOG_X0, DIALOG_Y0, DIALOG_X1, DIALOG_Y1);
    modal_title(
        fonts,
        c,
        DIALOG_X0,
        DIALOG_X1,
        DIALOG_Y0,
        DIALOG_Y0 + 80,
        "Delete",
    );
    let max_w = (DIALOG_X1 - DIALOG_X0 - 48) as f32;
    let mut lines = wrap(fonts, Face::Sans, BODY_PX, body, max_w);
    lines.truncate(3);
    for (i, line) in lines.iter().enumerate() {
        fonts.draw_text(
            c,
            Face::Sans,
            BODY_PX,
            (DIALOG_X0 + 24) as f32,
            (DIALOG_Y0 + 130) as f32 + i as f32 * BODY_PX * LINE_GAP,
            line,
        );
    }
    chrome_btn(
        fonts,
        c,
        (
            DIALOG_CANCEL_X0,
            DIALOG_BTN_Y0,
            DIALOG_CANCEL_X1,
            DIALOG_BTN_Y1,
        ),
        "Cancel",
        Style::Normal,
    );
    chrome_btn(
        fonts,
        c,
        (DIALOG_OK_X0, DIALOG_BTN_Y0, DIALOG_OK_X1, DIALOG_BTN_Y1),
        "Delete",
        Style::Inverted,
    );
}

/// Move-to picker (spec: Modals, Move to). `labels` are the destinations on
/// this page, `pages` the total page count.
pub fn draw_move_picker(
    fonts: &mut Fonts,
    c: &mut Canvas,
    labels: &[String],
    page: usize,
    pages: usize,
) {
    card(c, DIALOG_X0, MOVE_Y0, DIALOG_X1, MOVE_Y1);
    modal_title(
        fonts,
        c,
        DIALOG_X0,
        DIALOG_X1,
        MOVE_Y0,
        MOVE_Y0 + 80,
        "Move to",
    );
    for (i, label) in labels.iter().enumerate() {
        let top = MOVE_ROWS_TOP + i as i32 * MOVE_ROW_H;
        icons::folder(c, 64, top + 26, 32, 28, BLACK);
        let text = fit(
            fonts,
            Face::SansBold,
            BODY_PX,
            label,
            (DIALOG_X1 - 130) as f32,
        );
        fonts.draw_text(c, Face::SansBold, BODY_PX, 116.0, top as f32 + 50.0, &text);
        fill(
            c,
            DIALOG_X0 + 4,
            top + MOVE_ROW_H - 2,
            DIALOG_X1 - DIALOG_X0 - 8,
            2,
            GREY,
        );
    }
    if pages > 1 {
        chrome_btn(
            fonts,
            c,
            (
                DIALOG_CANCEL_X0,
                MOVE_NAV_TOP + 10,
                DIALOG_CANCEL_X1,
                MOVE_NAV_TOP + 70,
            ),
            "Prev",
            if page > 0 {
                Style::Normal
            } else {
                Style::Disabled
            },
        );
        chrome_btn(
            fonts,
            c,
            (
                DIALOG_OK_X0,
                MOVE_NAV_TOP + 10,
                DIALOG_OK_X1,
                MOVE_NAV_TOP + 70,
            ),
            "Next",
            if page + 1 < pages {
                Style::Normal
            } else {
                Style::Disabled
            },
        );
    }
    chrome_btn(
        fonts,
        c,
        (
            DIALOG_CANCEL_X0,
            MOVE_CANCEL_TOP,
            DIALOG_OK_X1,
            MOVE_CANCEL_BOTTOM,
        ),
        "Cancel",
        Style::Normal,
    );
}

/// New folder screen (spec: Modals, New folder): the name field, a message
/// line, and the on-screen keyboard.
pub fn draw_new_folder(
    fonts: &mut Fonts,
    c: &mut Canvas,
    name: &str,
    numeric: bool,
    shift: bool,
    error: Option<&str>,
) {
    let w = c.width as i32;
    card(c, DIALOG_X0, NEWFOLDER_Y0, DIALOG_X1, NEWFOLDER_Y1);
    modal_title(
        fonts,
        c,
        DIALOG_X0,
        DIALOG_X1,
        NEWFOLDER_Y0,
        NEWFOLDER_Y0 + 80,
        "New folder",
    );
    // Field: 4 px border, text and a cursor bar.
    icons::outline(c, 60, 140, 480, 80, 4, BLACK);
    let shown = fit(fonts, Face::Sans, 30.0, name, 420.0);
    let tw = fonts.measure_text(Face::Sans, 30.0, &shown);
    fonts.draw_text(c, Face::Sans, 30.0, 80.0, 192.0, &shown);
    fill(c, 80 + tw as i32 + 4, 160, 4, 40, BLACK);
    if let Some(msg) = error {
        let m = fit(fonts, Face::Sans, BODY_PX, msg, (w - 80) as f32);
        fonts.draw_text(c, Face::Sans, BODY_PX, 60.0, 286.0, &m);
    }

    // Keyboard, 4 rows of 80 px.
    for (r, row) in keyboard(numeric).iter().enumerate() {
        let top = KB_TOP + r as i32 * KB_ROW_H;
        for spec in row {
            let (x, cw) = (spec.x, spec.w);
            // Create is the primary key and Shift is inverted while it is on.
            let inverted = spec.key == Key::Create || (spec.key == Key::Shift && shift);
            fill(c, x, top, cw, KB_ROW_H, BLACK);
            fill(
                c,
                x + 2,
                top + 2,
                cw - 4,
                KB_ROW_H - 4,
                if inverted { BLACK } else { WHITE },
            );
            let (label, px): (String, f32) = match spec.key {
                // Caps show the case the next letter will be typed in.
                Key::Char(ch) => (keyboard::letter_for(ch, name, shift).to_string(), 30.0),
                Key::Shift => ("Shift".to_string(), 22.0),
                Key::Back => ("Del".to_string(), 22.0),
                Key::Space => ("Space".to_string(), 22.0),
                Key::Toggle => (if numeric { "ABC" } else { "123" }.to_string(), 22.0),
                Key::Cancel => ("Cancel".to_string(), 22.0),
                Key::Create => ("Create".to_string(), 22.0),
            };
            let tw = fonts.measure_text(Face::SansBold, px, &label);
            let base = top as f32 + KB_ROW_H as f32 / 2.0 + px * 0.36;
            let x_text = x as f32 + (cw as f32 - tw) / 2.0;
            if inverted {
                ink_text(fonts, c, Face::SansBold, px, x_text, base, &label);
            } else {
                fonts.draw_text(c, Face::SansBold, px, x_text, base, &label);
            }
        }
    }
}

/// What the reader menu shows.
pub struct ReaderMenu<'a> {
    /// Book title for the title strip.
    pub title: &'a str,
    /// "Size 4/8" or "Zoom 150%".
    pub status: &'a str,
    /// PDF: the right buttons say Zoom- and Zoom+, and the panel buttons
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
}

/// The reader's menu (spec: Reader, menu shown). Drawn over the page.
pub fn draw_reader_menu(fonts: &mut Fonts, c: &mut Canvas, m: &ReaderMenu) {
    let w = c.width as i32;
    // Top bar: Moon, Library, Wi-Fi, Aa- / Zoom-, Aa+ / Zoom+.
    fill(c, 0, 0, w, READER_BAR_H, WHITE);
    draw_sleep_mark(fonts, c);
    chrome_btn(fonts, c, (104, 4, 296, 96), "Library", Style::Normal);
    icons::chevron(c, 132, 50, 24, true, BLACK);
    icons::wifi(c, 350, 70, 48, BLACK);
    let (minus, plus) = if m.pdf {
        ("Zoom-", "Zoom+")
    } else {
        ("Aa-", "Aa+")
    };
    chrome_btn_px(fonts, c, (404, 4, 496, 96), minus, Style::Normal, 22.0);
    chrome_btn_px(fonts, c, (504, 4, 596, 96), plus, Style::Normal, 22.0);
    fill(c, 0, READER_BAR_H - 4, w, 4, BLACK);

    // Title strip: book title on the left, size or zoom on the right.
    fill(c, 0, READER_BAR_H, w, 50, WHITE);
    let status_w = fonts.measure_text(Face::Sans, 22.0, m.status);
    let title = fit(
        fonts,
        Face::SansBold,
        26.0,
        m.title,
        560.0 - 40.0 - status_w - 20.0,
    );
    fonts.draw_text(c, Face::SansBold, 26.0, 40.0, 138.0, &title);
    fonts.draw_text(c, Face::Sans, 22.0, 560.0 - status_w, 138.0, m.status);
    fill(c, 0, 150, w, 4, BLACK);

    // Bottom panel: progress and chapter (or page) buttons, or the pan pad.
    let panel_top = if m.pad {
        READER_PAD_PANEL_TOP
    } else {
        READER_PANEL_TOP
    };
    fill(c, 0, panel_top, w, 800 - panel_top, WHITE);
    fill(c, 0, panel_top, w, 4, BLACK);
    let progress = fit(fonts, Face::SansBold, 22.0, m.progress, 520.0);
    fonts.draw_text(
        c,
        Face::SansBold,
        22.0,
        40.0,
        panel_top as f32 + 26.0,
        &progress,
    );
    // Progress bar: under the text, above the pad when the pad is shown.
    let bar_top = if m.pad {
        panel_top + 32
    } else {
        panel_top + 46
    };
    let (bx0, bx1, by0, by1) = (40, 560, bar_top, bar_top + 12);
    icons::outline(c, bx0, by0, bx1 - bx0, by1 - by0, 2, BLACK);
    let fill_w = ((bx1 - bx0 - 4) as f32 * m.fraction.clamp(0.0, 1.0)).round() as i32;
    fill(c, bx0 + 2, by0 + 2, fill_w, by1 - by0 - 4, BLACK);

    if m.pad {
        draw_pan_pad(fonts, c);
    } else {
        let (prev, next) = if m.pdf {
            ("Prev page", "Next page")
        } else {
            ("Prev chapter", "Next chapter")
        };
        chrome_btn(
            fonts,
            c,
            (8, READER_BTN_TOP, 292, READER_BTN_BOTTOM),
            prev,
            if m.prev_on {
                Style::Normal
            } else {
                Style::Disabled
            },
        );
        chrome_btn(
            fonts,
            c,
            (308, READER_BTN_TOP, 592, READER_BTN_BOTTOM),
            next,
            if m.next_on {
                Style::Normal
            } else {
                Style::Disabled
            },
        );
    }
}

/// The 3x3 pan pad: eight arrows and a centre "Fit" cell.
fn draw_pan_pad(fonts: &mut Fonts, c: &mut Canvas) {
    use crate::icons::Dir;
    let (x0, y0, cell) = (PAD_X0, PAD_Y0, PAD_CELL);
    // (column, row, arrow) for each outer cell.
    let arrows = [
        (0, 0, Dir::Left),
        (1, 0, Dir::Up),
        (2, 0, Dir::Up),
        (0, 1, Dir::Left),
        (2, 1, Dir::Right),
        (0, 2, Dir::Down),
        (1, 2, Dir::Down),
        (2, 2, Dir::Right),
    ];
    icons::outline(c, x0, y0, 3 * cell, 3 * cell, 4, BLACK);
    for col in 1..3 {
        fill(c, x0 + col * cell - 2, y0, 4, 3 * cell, BLACK);
    }
    for row in 1..3 {
        fill(c, x0, y0 + row * cell - 2, 3 * cell, 4, BLACK);
    }
    for (col, row, dir) in arrows {
        let cx = x0 + col * cell + cell / 2;
        let cy = y0 + row * cell + cell / 2;
        icons::arrow(c, cx, cy, 36, dir, BLACK);
    }
    let cx = x0 + cell + cell / 2;
    let cy = y0 + cell + cell / 2;
    let fit_w = fonts.measure_text(Face::SansBold, 22.0, "Fit");
    fonts.draw_text(
        c,
        Face::SansBold,
        22.0,
        cx as f32 - fit_w / 2.0,
        cy as f32 + 8.0,
        "Fit",
    );
}

pub fn draw_upload(fonts: &mut Fonts, c: &mut Canvas, state: &UploadView) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    fonts.draw_text(c, Face::SansBold, 32.0, 120.0, 62.0, "Wi-Fi Upload");
    chrome_btn(
        fonts,
        c,
        (UPLOAD_DONE_X + 4, 4, w - 4, LIB_TOP_H - 4),
        "Done",
        Style::Inverted,
    );
    fill(c, 0, LIB_TOP_H, w, 4, BLACK);

    let max_w = (w - 40) as f32;
    match state {
        UploadView::TurningOn => {
            icons::wifi(c, 300, 390, 120, BLACK);
            centred_label(fonts, c, 300, 480, 30.0, "Turning on Wi-Fi…");
        }
        UploadView::NoWifi => {
            centred_title(fonts, c, 300, 300, 32.0, "No Wi-Fi connection");
            centred_label(fonts, c, 300, 350, 26.0, "Connect in Kindle settings first");
            chrome_btn(
                fonts,
                c,
                (
                    UPLOAD_RETRY_X0,
                    UPLOAD_RETRY_Y0,
                    UPLOAD_RETRY_X1,
                    UPLOAD_RETRY_Y1,
                ),
                "Retry",
                Style::Normal,
            );
        }
        UploadView::Error(msg) => {
            text_block(fonts, c, Face::Sans, 26.0, (40.0, 300.0), msg, max_w);
            chrome_btn(
                fonts,
                c,
                (
                    UPLOAD_RETRY_X0,
                    UPLOAD_RETRY_Y0,
                    UPLOAD_RETRY_X1,
                    UPLOAD_RETRY_Y1,
                ),
                "Retry",
                Style::Normal,
            );
        }
        UploadView::Ready {
            url,
            received,
            total,
        } => {
            // QR code, 300 x 300, at y 140.
            draw_qr(c, 150, 140, 300, url);
            text_block(
                fonts,
                c,
                Face::Sans,
                26.0,
                (40.0, 490.0),
                "1. Join the same Wi-Fi as your phone",
                max_w,
            );
            text_block(
                fonts,
                c,
                Face::Sans,
                26.0,
                (40.0, 540.0),
                "2. Scan the code or open",
                max_w,
            );
            // URL in a 4 px dashed box, shrunk until it fits on one line.
            icons::dashed_outline(c, (40, 560, 520, 60), 4, 10, BLACK);
            let mut px = 28.0;
            while px > 18.0 && fonts.measure_text(Face::SansBold, px, url) > 480.0 {
                px -= 1.0;
            }
            let uw = fonts.measure_text(Face::SansBold, px, url);
            fonts.draw_text(c, Face::SansBold, px, 300.0 - uw / 2.0, 600.0, url);
            let books = if *total == 1 { "book" } else { "books" };
            text_block(
                fonts,
                c,
                Face::Sans,
                22.0,
                (40.0, 670.0),
                &format!("Received this session: {total} {books}"),
                max_w,
            );
            let start = received.len().saturating_sub(3);
            for (i, name) in received[start..].iter().enumerate() {
                let line = fit(fonts, Face::Sans, 22.0, name, max_w);
                fonts.draw_text(c, Face::Sans, 22.0, 40.0, 710.0 + i as f32 * 30.0, &line);
            }
        }
    }
}

/// The sleep frame (spec: Sleep screen, DESIGN §7.9): white, "Sleeping", a moon
/// and "Tap anywhere to wake". Folio soft-sleeps here; it does not suspend.
pub fn draw_sleep(fonts: &mut Fonts, c: &mut Canvas) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    centred_title(fonts, c, w / 2, 300, 64.0, "Sleeping");
    icons::moon(c, w / 2, 400, 60, BLACK);
    centred_label(fonts, c, w / 2, 560, BODY_PX, "Tap anywhere to wake");
}

pub fn draw_message(fonts: &mut Fonts, c: &mut Canvas, text: &str) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    centred_block(fonts, c, Face::Sans, BODY_PX, h as f32 / 2.0, text, 8);
}

/// End of book (spec: EndOfBook): "The End", the title, and [Library].
pub fn draw_end_of_book(fonts: &mut Fonts, c: &mut Canvas, title: &str) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    centred_title(fonts, c, w / 2, 330, 56.0, "The End");
    let shown = fit(fonts, Face::SansBold, 30.0, title, (w - 80) as f32);
    centred_title(fonts, c, w / 2, 400, 30.0, &shown);
    chrome_btn(
        fonts,
        c,
        (END_BUTTON_X0, END_BUTTON_Y0, END_BUTTON_X1, END_BUTTON_Y1),
        "Library",
        Style::Normal,
    );
    icons::chevron(
        c,
        END_BUTTON_X0 + 34,
        (END_BUTTON_Y0 + END_BUTTON_Y1) / 2,
        24,
        true,
        BLACK,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let m = ReaderMenu {
                title: "A very long title that keeps going and going and going",
                status: "Zoom 150%",
                pdf,
                pad,
                progress: "Page 12 of 240 · 5%",
                fraction: 0.05,
                prev_on: true,
                next_on: false,
            };
            draw_reader_menu(&mut fonts, &mut c, &m);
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
        let labels: Vec<String> = (0..5).map(|i| format!("Folder {i}")).collect();
        for (page, pages) in [(0, 1), (1, 3)] {
            let mut c = blank();
            draw_move_picker(&mut fonts, &mut c, &labels, page, pages);
            assert!(has_ink(&c));
        }
        for numeric in [false, true] {
            for err in [None, Some("Use letters, digits, spaces and . - _ ( )")] {
                let mut c = blank();
                draw_new_folder(&mut fonts, &mut c, "New folder", numeric, false, err);
                assert!(has_ink(&c));
                let mut c = blank();
                draw_new_folder(&mut fonts, &mut c, "Notes", numeric, true, err);
                assert!(has_ink(&c));
            }
        }
    }

    #[test]
    fn sleep_has_ink() {
        let mut fonts = Fonts::new();
        let long = long_title();
        let mut c = blank();
        draw_sleep(&mut fonts, &mut c);
        assert!(has_ink(&c));
        let _ = long;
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
        // The Move button (enabled = false) is dashed; Back (enabled) is solid.
        // Back: solid 4 px border on its left edge at x 4.
        assert_eq!(px(&c, 4, 140), BLACK);
        assert_eq!(px(&c, 7, 140), BLACK);
        // Rule lines at y 100 and y 184.
        assert_eq!(px(&c, 300, 101), BLACK);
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
        // Row 2 select box sits at x 26..74, y 388+26..388+74. Its inner fill is white on a black row.
        assert_eq!(px(&c, 50, 414), WHITE);
        // Row 0 is not selected: its box inner is white on white, and its outline is black.
        assert_eq!(px(&c, 26, 214), BLACK);
    }

    #[test]
    fn delete_card_borders_match_zones() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_delete_confirm(&mut fonts, &mut c, "Delete “Book 1”?");
        assert_eq!(px(&c, DIALOG_X0, 400), BLACK);
        assert_eq!(px(&c, DIALOG_X1 - 1, 400), BLACK);
        assert_eq!(px(&c, 300, DIALOG_Y0), BLACK);
        assert_eq!(px(&c, 300, DIALOG_Y1 - 1), BLACK);
        let mid = (DIALOG_BTN_Y0 + DIALOG_BTN_Y1) / 2;
        assert_eq!(px(&c, DIALOG_CANCEL_X0, mid), BLACK);
        assert_eq!(px(&c, DIALOG_OK_X1 - 1, mid), BLACK);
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
        };
        draw_reader_menu(&mut fonts, &mut c, &m);
        // Rule under the top bar, and the Library button's left edge at x 104.
        assert_eq!(px(&c, 300, 98), BLACK);
        assert_eq!(px(&c, 104, 50), BLACK);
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

        // A rendered page under the reader bar.
        let mut c = blank();
        for i in 0..14 {
            let line = "Some body text on the page, set in a serif face for reading.";
            fonts.draw_text(
                &mut c,
                Face::Serif,
                30.0,
                20.0,
                120.0 + i as f32 * 46.0,
                line,
            );
        }
        let m = ReaderMenu {
            title: "Dune",
            status: "Size 4/8",
            pdf: false,
            pad: false,
            progress: "Page 12 of 240 · 5%",
            fraction: 0.05,
            prev_on: true,
            next_on: true,
        };
        draw_reader_menu(&mut fonts, &mut c, &m);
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
        assert_eq!(shots.len(), 12);
    }
}

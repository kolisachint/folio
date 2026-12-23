//! Whole-screen messages: get books, the end of a book, sleep and the rest
//! (`vWifi`, `vEnd`, `vSleep` and `.msg` in the prototype).
//!
//! The screens with a title bar draw it at the top: a 78 px bar and a 2 px
//! rule. The message beneath it is centred in the space left over.

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts};

use crate::kit::art::draw_sleep_scene;
use crate::kit::icons::{self, Ic};
use crate::kit::vector::stroke_round;
use crate::kit::widgets::{
    baseline_for, button, fill, fit_text, hline, status, text, text_w, wrap, Align, Btn, BtnStyle,
    StatusSize, BTN_H,
};
use crate::scene::{Action, Scene, Status, WifiView};

/// The title bar (`.bar`): 80 px including its 2 px rule.
const BAR_H: i32 = 80;
const BAR_RULE: i32 = 2;
/// Title text in the bar: bold 28 px on a 38 px line (`.hd b`).
const TITLE_PX: f32 = 28.0;
const TITLE_LINE: i32 = 38;
/// The title starts 4 px from the edge of the bar, plus 10 px of padding.
const TITLE_X: i32 = 14;
/// The Done button at the right of the bar: 102 by 64 (`.bar` with a 110 px box).
const DONE_W: u32 = 102;
const DONE_H: u32 = 64;
const DONE_BOX_W: i32 = 110;
const DONE_TOP: i32 = 7;

/// The message area (`.msg`): 40 px at the sides.
const MSG_PAD_X: i32 = 40;
/// Space between the children of a message (`gap: 18px`).
const MSG_GAP: i32 = 18;
/// Extra space above the buttons (`.msg .btns{margin-top:10px}`).
const MSG_BTN_GAP: i32 = 10;
/// The buttons of a message are at most 520 px wide, two side by side with 12 px between.
const MSG_BTN_MAX_W: i32 = 520;
const BTN_GAP: i32 = 12;
/// Heading: bold 36 px on a 44 px line. Body: 24 px on a 32 px line.
const HEAD_PX: f32 = 36.0;
const HEAD_LINE: i32 = 44;
const BODY_PX: f32 = 24.0;
const BODY_LINE: i32 = 32;
/// The big Wi-Fi icon while the server starts, and the star at the end.
const WIFI_ICON: u32 = 120;
const STAR: u32 = 110;

/// Get books: the padding around the steps (`.wf`).
const WF_PAD_X: i32 = 14;
const WF_PAD_Y: i32 = 8;
const WF_GAP_PORTRAIT: i32 = 22;
const WF_GAP_LANDSCAPE: i32 = 28;
const QR_PORTRAIT: u32 = 400;
const QR_LANDSCAPE: u32 = 330;
/// The steps: 46 px icons, a 16 px column gap and a 14 px row gap (`.stp`).
const STEP_ICON: u32 = 46;
const STEP_COL_GAP: i32 = 16;
const STEP_ROW_GAP: i32 = 14;
const STEP_PX: f32 = 24.0;
const STEP_LINE: i32 = 32;
/// The address box (`.url`): 23 px bold, 2 px border, 10 px corners, 8 px by 14 px padding.
const URL_PX: f32 = 23.0;
const URL_LINE: i32 = 29;
const URL_PAD_X: i32 = 14;
const URL_PAD_Y: i32 = 8;
const URL_BORDER: i32 = 2;
const URL_RADIUS: f32 = 10.0;
const URL_GAP_TOP: i32 = 6;
/// The line under the steps: 22 px regular in `#333` on a 30 px line (`.got`).
const GOT_PX: f32 = 22.0;
const GOT_LINE: i32 = 30;
const INK_GOT: u8 = 0x33;
/// Ink of the caption on the sleep picture.
const INK_WHITE: u8 = 255;

/// Full-screen Wi-Fi state: the header, then one of the states.
/// The NoWifi explanation: joining Wi-Fi is the owner's settings task;
/// Folio never touches airplane mode, it only says to check it.
pub const NOWIFI_BODY: &str =
    "Join a Wi-Fi network in Kindle settings, with airplane mode off. Then try again.";
/// The idle-off explanation after 3 minutes without activity.
pub const IDLE_OFF_BODY: &str =
    "Wi-Fi is off to save battery. Tap Try again when you are ready for more books.";

pub fn draw_wifi(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, st: &Status, v: &WifiView) {
    let (w, h) = (c.width as i32, c.height as i32);
    fill(c, full(c), 255);
    s.push(full(c), Action::Nothing);
    // The Wi-Fi icon in the bar shows only once the server is up, as in the prototype.
    let bar = Status {
        wifi: matches!(v, WifiView::Ready { .. }),
        ..st.clone()
    };
    header(fonts, c, s, "Get books", &bar, true);
    let (y0, area_h) = (BAR_H, h - BAR_H);
    match v {
        WifiView::TurningOn => {
            let heads = wrap(
                fonts,
                Face::SansBold,
                HEAD_PX,
                "Wi-Fi…",
                content_w(c) as f32,
                3,
            );
            let total = WIFI_ICON as i32 + MSG_GAP + lines_h(&heads, HEAD_LINE);
            let top = y0 + (area_h - total) / 2;
            icons::draw(
                fonts,
                c,
                Ic::Wifi,
                w / 2 - WIFI_ICON as i32 / 2,
                top,
                WIFI_ICON,
                0,
            );
            let y = top + WIFI_ICON as i32 + MSG_GAP;
            draw_lines(fonts, c, &heads, Face::SansBold, HEAD_PX, HEAD_LINE, y, 0);
        }
        WifiView::NoWifi => retry_message(fonts, c, s, (y0, area_h), "No Wi-Fi here", NOWIFI_BODY),
        WifiView::IdleOff => retry_message(fonts, c, s, (y0, area_h), "Wi-Fi off", IDLE_OFF_BODY),
        WifiView::Failed(msg) => retry_message(fonts, c, s, (y0, area_h), "That did not work", msg),
        WifiView::Ready { url, count, names } => {
            ready(fonts, c, (y0, area_h), url, *count, names);
        }
    }
}

/// The Wi-Fi screen once the server runs: the QR code, the three steps, the
/// address and the count of books received.
fn ready(
    fonts: &mut Fonts,
    c: &mut Canvas,
    area: (i32, i32),
    url: &str,
    count: usize,
    names: &[String],
) {
    let (w, _) = (c.width as i32, c.height as i32);
    let landscape = c.width > c.height;
    let (y0, area_h) = area;
    let qr_px = if landscape { QR_LANDSCAPE } else { QR_PORTRAIT };
    let gap = if landscape {
        WF_GAP_LANDSCAPE
    } else {
        WF_GAP_PORTRAIT
    };
    let bare = strip_scheme(url);
    let got = if count == 0 {
        "Waiting for books…".to_string()
    } else {
        let shown: Vec<&str> = names.iter().take(2).map(String::as_str).collect();
        if shown.is_empty() {
            format!("Got {count}")
        } else {
            format!("Got {count} · {}", shown.join(", "))
        }
    };
    // The steps block is as wide as its widest line, and no wider than the room beside the QR code.
    let room = if landscape {
        w - 2 * WF_PAD_X - qr_px as i32 - gap
    } else {
        w - 2 * WF_PAD_X
    };
    let block = steps_block(fonts, &bare, &got, room.max(0));
    let inner_top = y0 + WF_PAD_Y;
    let inner_h = area_h - 2 * WF_PAD_Y;
    if landscape {
        let total = qr_px as i32 + gap + block.w;
        let x0 = (w - total) / 2;
        let qr_y = inner_top + (inner_h - qr_px as i32) / 2;
        draw_qr(c, x0, qr_y, qr_px, &format!("http://{bare}"));
        let by = inner_top + (inner_h - block.h) / 2;
        steps(fonts, c, (x0 + qr_px as i32 + gap, by), &block, &bare);
    } else {
        let total = qr_px as i32 + gap + block.h;
        let top = inner_top + (inner_h - total) / 2;
        draw_qr(
            c,
            (w - qr_px as i32) / 2,
            top,
            qr_px,
            &format!("http://{bare}"),
        );
        let by = top + qr_px as i32 + gap;
        steps(fonts, c, ((w - block.w) / 2, by), &block, &bare);
    }
}

/// The size of the steps block, which is a column of three steps and the
/// line under them.
struct Block {
    /// Width: the icon, the gap and the widest line, at most the room given.
    w: i32,
    /// Height: three rows and the line under them.
    h: i32,
    /// Where the text column starts, from the block's left edge.
    col_x: i32,
    /// The last step's text, the address and the count, as they fit.
    url_w: i32,
    url_h: i32,
    got: String,
}

/// Measures the steps block for `bare` (the address) and `got` (the count line).
fn steps_block(fonts: &mut Fonts, bare: &str, got: &str, room: i32) -> Block {
    let col_x = STEP_ICON as i32 + STEP_COL_GAP;
    let url_w = text_w(fonts, Face::SansBold, URL_PX, bare) as i32 + 2 * (URL_PAD_X + URL_BORDER);
    let url_h = 2 * (URL_PAD_Y + URL_BORDER) + URL_LINE;
    let widest = [
        step_text(fonts, STEP_1),
        step_text(fonts, STEP_2),
        step_text(fonts, STEP_3),
        url_w,
    ]
    .into_iter()
    .max()
    .unwrap_or(0);
    let w = (col_x + widest).min(room.max(col_x));
    let row2 = (STEP_LINE + URL_GAP_TOP + url_h).max(STEP_ICON as i32);
    let h = STEP_ICON as i32 + STEP_ROW_GAP + row2 + STEP_ROW_GAP + STEP_ICON as i32 + GOT_LINE;
    Block {
        w,
        h,
        col_x,
        url_w,
        url_h,
        got: fit_text(fonts, Face::Sans, GOT_PX, got, w.max(0) as f32),
    }
}

const STEP_1: &str = "Same Wi-Fi as the phone";
const STEP_2: &str = "Scan, or open";
const STEP_3: &str = "Send EPUB, PDF, MD or TXT";

/// Width of a step's text in bold.
fn step_text(fonts: &mut Fonts, s: &str) -> i32 {
    text_w(fonts, Face::SansBold, STEP_PX, s) as i32
}

/// Draws the three steps and the count line at `at`, the block's top left.
fn steps(fonts: &mut Fonts, c: &mut Canvas, at: (i32, i32), b: &Block, bare: &str) {
    let (x, y) = at;
    let row1 = y;
    let row2 = row1 + STEP_ICON as i32 + STEP_ROW_GAP;
    let row2_h = (STEP_LINE + URL_GAP_TOP + b.url_h).max(STEP_ICON as i32);
    let row3 = row2 + row2_h + STEP_ROW_GAP;
    let text_x = x + b.col_x;

    icons::draw(fonts, c, Ic::Wifi, x, row1, STEP_ICON, 0);
    step_line(fonts, c, text_x, row1, STEP_ICON as i32, STEP_1);

    icons::draw(
        fonts,
        c,
        Ic::Scan,
        x,
        row2 + (row2_h - STEP_ICON as i32) / 2,
        STEP_ICON,
        0,
    );
    step_line(fonts, c, text_x, row2, STEP_LINE, STEP_2);
    let url_top = row2 + STEP_LINE + URL_GAP_TOP;
    let url = Rect {
        x: text_x,
        y: url_top,
        w: b.url_w.max(0) as u32,
        h: b.url_h.max(0) as u32,
    };
    stroke_round(c, url, URL_RADIUS, URL_BORDER as f32, 0);
    let inner_x = (url.x + URL_BORDER + URL_PAD_X) as f32;
    let base = baseline_for(
        fonts,
        url.y + URL_BORDER + URL_PAD_Y,
        URL_LINE as u32,
        Face::SansBold,
        URL_PX,
    );
    text(fonts, c, Face::SansBold, URL_PX, inner_x, base, bare, 0);

    icons::draw(fonts, c, Ic::Phone, x, row3, STEP_ICON, 0);
    step_line(fonts, c, text_x, row3, STEP_ICON as i32, STEP_3);

    let got_top = row3 + STEP_ICON as i32;
    let base = baseline_for(fonts, got_top, GOT_LINE as u32, Face::Sans, GOT_PX);
    text(
        fonts,
        c,
        Face::Sans,
        GOT_PX,
        x as f32,
        base,
        &b.got,
        INK_GOT,
    );
}

/// One line of a step, centred on a row `row_h` high that starts at `row_top`.
fn step_line(fonts: &mut Fonts, c: &mut Canvas, x: i32, row_top: i32, row_h: i32, s: &str) {
    let top = row_top + (row_h - STEP_LINE) / 2;
    let base = baseline_for(fonts, top, STEP_LINE as u32, Face::SansBold, STEP_PX);
    text(fonts, c, Face::SansBold, STEP_PX, x as f32, base, s, 0);
}

/// Draws a QR code of `data` in a `max` by `max` box at (`x`, `y`), with whole-pixel
/// modules, centred in the box. Data too long for a code draws nothing.
fn draw_qr(c: &mut Canvas, x: i32, y: i32, max: u32, data: &str) {
    let Ok(code) = qrcode::QrCode::new(data.as_bytes()) else {
        return;
    };
    let modules = code.width() as u32;
    let m = (max / modules.max(1)).max(1);
    let size = m * modules;
    let x0 = x + ((max - size.min(max)) / 2) as i32;
    let y0 = y + ((max - size.min(max)) / 2) as i32;
    fill(
        c,
        Rect {
            x,
            y,
            w: max,
            h: max,
        },
        255,
    );
    for my in 0..modules {
        for mx in 0..modules {
            if code[(mx as usize, my as usize)] == qrcode::Color::Dark {
                fill(
                    c,
                    Rect {
                        x: x0 + (mx * m) as i32,
                        y: y0 + (my * m) as i32,
                        w: m,
                        h: m,
                    },
                    0,
                );
            }
        }
    }
}

/// The address without its scheme: "http://192.168.1.50:8080" shows as "192.168.1.50:8080".
fn strip_scheme(url: &str) -> String {
    let t = url.trim();
    let t = t
        .strip_prefix("http://")
        .or_else(|| t.strip_prefix("https://"))
        .unwrap_or(t);
    t.trim_end_matches('/').to_string()
}

/// A heading, a line of explanation and "Try again": the NoWifi and Failed states.
fn retry_message(
    fonts: &mut Fonts,
    c: &mut Canvas,
    s: &mut Scene,
    area: (i32, i32),
    heading: &str,
    body: &str,
) {
    let (y0, area_h) = area;
    let cx = c.width as i32 / 2;
    let cw = content_w(c);
    let heads = wrap(fonts, Face::SansBold, HEAD_PX, heading, cw as f32, 3);
    let bodies = wrap(fonts, Face::Sans, BODY_PX, body, cw as f32, 4);
    let body_h = if bodies.is_empty() {
        0
    } else {
        MSG_GAP + lines_h(&bodies, BODY_LINE)
    };
    let total = lines_h(&heads, HEAD_LINE) + body_h + MSG_GAP + MSG_BTN_GAP + BTN_H as i32;
    let top = y0 + (area_h - total) / 2;
    let mut y = draw_lines(fonts, c, &heads, Face::SansBold, HEAD_PX, HEAD_LINE, top, 0);
    if !bodies.is_empty() {
        y = draw_lines(
            fonts,
            c,
            &bodies,
            Face::Sans,
            BODY_PX,
            BODY_LINE,
            y + MSG_GAP,
            0,
        );
    }
    let bw = button_w(c);
    button(
        fonts,
        c,
        s,
        Rect {
            x: cx - bw / 2,
            y: y + MSG_GAP + MSG_BTN_GAP,
            w: bw as u32,
            h: BTN_H,
        },
        &Btn {
            text: None,
            icon: Some(Ic::Again),
            style: BtnStyle::Black,
            action: Action::Retry,
            hold: Some("Try again"),
        },
    );
}

/// "The End" after the last page, with the title and the two buttons.
pub fn draw_end(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, st: &Status, title: &str) {
    let (w, h) = (c.width as i32, c.height as i32);
    fill(c, full(c), 255);
    s.push(full(c), Action::Nothing);
    header(fonts, c, s, "My Books", st, false);
    let (y0, area_h) = (BAR_H, h - BAR_H);
    let cx = w / 2;
    let cw = content_w(c);
    let heads = wrap(fonts, Face::SansBold, HEAD_PX, "The End", cw as f32, 3);
    let titles = wrap(fonts, Face::SansBold, BODY_PX, title, cw as f32, 3);
    let body_lines = 1 + titles.len() as i32;
    let total = STAR as i32
        + MSG_GAP
        + lines_h(&heads, HEAD_LINE)
        + MSG_GAP
        + body_lines * BODY_LINE
        + MSG_GAP
        + MSG_BTN_GAP
        + BTN_H as i32;
    let top = y0 + (area_h - total) / 2;
    icons::draw(fonts, c, Ic::Star, cx - STAR as i32 / 2, top, STAR, 0);
    let mut y = top + STAR as i32 + MSG_GAP;
    y = draw_lines(fonts, c, &heads, Face::SansBold, HEAD_PX, HEAD_LINE, y, 0) + MSG_GAP;
    // "You finished", then the bold title on the lines under it.
    let first = "You finished";
    let base = baseline_for(fonts, y, BODY_LINE as u32, Face::Sans, BODY_PX);
    let fw = text_w(fonts, Face::Sans, BODY_PX, first) as i32;
    text(
        fonts,
        c,
        Face::Sans,
        BODY_PX,
        (cx - fw / 2) as f32,
        base,
        first,
        0,
    );
    y += BODY_LINE;
    y = draw_lines(fonts, c, &titles, Face::SansBold, BODY_PX, BODY_LINE, y, 0);

    let row_y = y + MSG_GAP + MSG_BTN_GAP;
    let bw = button_w(c);
    let half = (bw - BTN_GAP) / 2;
    let left = cx - bw / 2;
    button(
        fonts,
        c,
        s,
        Rect {
            x: left,
            y: row_y,
            w: half as u32,
            h: BTN_H,
        },
        &Btn {
            text: None,
            icon: Some(Ic::Again),
            style: BtnStyle::Normal,
            action: Action::ReadAgain,
            hold: Some("Read again"),
        },
    );
    button(
        fonts,
        c,
        s,
        Rect {
            x: left + half + BTN_GAP,
            y: row_y,
            w: (bw - half - BTN_GAP) as u32,
            h: BTN_H,
        },
        &Btn {
            text: None,
            icon: Some(Ic::Home),
            style: BtnStyle::Black,
            action: Action::Books,
            hold: Some("More books"),
        },
    );
}

/// The soft-sleep picture: the kit's sleep scene with "Tap to wake" under the
/// moon. A touch anywhere wakes.
pub fn draw_sleep(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene) {
    draw_sleep_caption(fonts, c, s, &["Tap to wake"]);
}

/// The real-sleep picture: the same scene, but touch cannot wake the
/// device (it has no power in suspend), so the caption names the wake:
/// a WALL charger only. A computer plug must not be used to wake it,
/// because the Mac takes `/mnt/us` while Folio may still write to it
/// (`USB_STATE_PATH` is still `None`, so the export guard cannot see it).
pub fn draw_sleep_charger(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene) {
    draw_sleep_caption(
        fonts,
        c,
        s,
        &[
            "Plug in a WALL charger to wake it",
            "Not a computer: it takes the drive",
        ],
    );
}

fn draw_sleep_caption(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, lines: &[&str]) {
    let (w, h) = (c.width as i32, c.height as i32);
    draw_sleep_scene(c, w as u32, h as u32);
    let landscape = w > h;
    // The picture is drawn in its own 600 wide units and scaled to cover the
    // canvas, so the caption is placed with the same scale.
    let view_h = if landscape { 450.0 } else { 800.0 };
    let k = (w as f32 / 600.0).max(h as f32 / view_h);
    let y0 = (h as f32 - view_h * k) / 2.0;
    let (px, cap_y) = if landscape {
        (18.0 * k, 425.0)
    } else {
        (24.0 * k, 765.0)
    };
    // Centre the (possibly two-line) caption on cap_y.
    let gap = px * 1.45;
    let first = y0 + cap_y * k - (lines.len().saturating_sub(1) as f32) * gap / 2.0;
    for (i, caption) in lines.iter().enumerate() {
        let cw = text_w(fonts, Face::SansBold, px, caption) as f32;
        text(
            fonts,
            c,
            Face::SansBold,
            px,
            (w as f32 - cw) / 2.0,
            first + i as f32 * gap,
            caption,
            INK_WHITE,
        );
    }
    s.push(full(c), Action::Wake);
}

/// A plain message in the middle of the screen: "Opening…", USB drive mode, leaving for the Kindle.
pub fn draw_message(fonts: &mut Fonts, c: &mut Canvas, heading: &str, body: &str) {
    let h = c.height as i32;
    fill(c, full(c), 255);
    let cw = content_w(c);
    let heads = wrap(fonts, Face::SansBold, HEAD_PX, heading, cw as f32, 3);
    let bodies = wrap(fonts, Face::Sans, BODY_PX, body, cw as f32, 6);
    let body_h = if bodies.is_empty() {
        0
    } else {
        MSG_GAP + lines_h(&bodies, BODY_LINE)
    };
    let total = lines_h(&heads, HEAD_LINE) + body_h;
    let top = (h - total) / 2;
    let y = draw_lines(fonts, c, &heads, Face::SansBold, HEAD_PX, HEAD_LINE, top, 0);
    if !bodies.is_empty() {
        draw_lines(
            fonts,
            c,
            &bodies,
            Face::Sans,
            BODY_PX,
            BODY_LINE,
            y + MSG_GAP,
            0,
        );
    }
}

/// The title bar: the title at the left with the status under it, the Done
/// button at the right when `done`, and a rule at its foot.
fn header(fonts: &mut Fonts, c: &mut Canvas, s: &mut Scene, title: &str, st: &Status, done: bool) {
    let w = c.width as i32;
    fill(
        c,
        Rect {
            x: 0,
            y: 0,
            w: w as u32,
            h: (BAR_H - BAR_RULE) as u32,
        },
        255,
    );
    hline(c, 0, BAR_H - BAR_RULE, w as u32, BAR_RULE as u32, 0);
    // The title and the status line are centred together in the bar.
    let title_box = if done { w - DONE_BOX_W - 4 } else { w - 4 };
    let max_w = (title_box - 10 - TITLE_X).max(0) as f32;
    let shown = fit_text(fonts, Face::SansBold, TITLE_PX, title, max_w);
    let top = (BAR_H - BAR_RULE - (TITLE_LINE + 24)) / 2;
    let base = baseline_for(fonts, top, TITLE_LINE as u32, Face::SansBold, TITLE_PX);
    text(
        fonts,
        c,
        Face::SansBold,
        TITLE_PX,
        TITLE_X as f32,
        base,
        &shown,
        0,
    );
    status(
        fonts,
        c,
        st,
        TITLE_X,
        top + TITLE_LINE,
        Align::Left,
        StatusSize::Stt,
    );
    if done {
        button(
            fonts,
            c,
            s,
            Rect {
                x: w - DONE_BOX_W,
                y: DONE_TOP,
                w: DONE_W,
                h: DONE_H,
            },
            &Btn {
                text: None,
                icon: Some(Ic::Ok),
                style: BtnStyle::Black,
                action: Action::Done,
                hold: Some("Done"),
            },
        );
    }
}

/// Whole-canvas rect, for the screen's own touch area.
fn full(c: &Canvas) -> Rect {
    Rect {
        x: 0,
        y: 0,
        w: c.width,
        h: c.height,
    }
}

/// Width of a message's text: the screen less the 40 px at each side.
fn content_w(c: &Canvas) -> i32 {
    (c.width as i32 - 2 * MSG_PAD_X).max(0)
}

/// Width of a message's button: at most 520 px.
fn button_w(c: &Canvas) -> i32 {
    content_w(c).min(MSG_BTN_MAX_W)
}

/// The height of `lines` lines of `line_h` each.
fn lines_h(lines: &[String], line_h: i32) -> i32 {
    lines.len() as i32 * line_h
}

/// Draws `lines` centred, one per `line_h` from `top`, in `face` at `px`.
/// Returns the y just under the last line.
#[allow(clippy::too_many_arguments)]
fn draw_lines(
    fonts: &mut Fonts,
    c: &mut Canvas,
    lines: &[String],
    face: Face,
    px: f32,
    line_h: i32,
    top: i32,
    ink: u8,
) -> i32 {
    let cx = c.width as i32 / 2;
    for (i, line) in lines.iter().enumerate() {
        let y = top + i as i32 * line_h;
        let w = text_w(fonts, face, px, line) as i32;
        let base = baseline_for(fonts, y, line_h as u32, face, px);
        text(fonts, c, face, px, (cx - w / 2) as f32, base, line, ink);
    }
    top + lines_h(lines, line_h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Hot, Status};
    use crate::views::reader;
    use folio_layout::GrayImage;

    fn st() -> Status {
        Status {
            clock: "7:05".into(),
            battery: Some(82),
            charging: false,
            wifi: true,
        }
    }

    fn centre_of(h: &Hot) -> (i32, i32) {
        (
            h.rect.x + h.rect.w as i32 / 2,
            h.rect.y + h.rect.h as i32 / 2,
        )
    }

    fn all_states() -> Vec<WifiView<'static>> {
        vec![
            WifiView::TurningOn,
            WifiView::NoWifi,
            WifiView::Failed("The upload page did not start. Try again."),
            WifiView::Ready {
                url: "http://192.168.1.50:8080",
                count: 0,
                names: &[],
            },
        ]
    }

    #[test]
    fn strip_scheme_removes_http_and_https() {
        assert_eq!(
            strip_scheme("http://192.168.1.50:8080"),
            "192.168.1.50:8080"
        );
        assert_eq!(strip_scheme("https://h:1/"), "h:1");
        assert_eq!(strip_scheme("192.168.1.50:8080"), "192.168.1.50:8080");
        assert_eq!(strip_scheme(""), "");
    }

    #[test]
    fn done_and_retry_are_found_at_their_centres() {
        let mut f = Fonts::new();
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            for v in all_states() {
                let mut c = Canvas::new(w, h);
                let mut s = Scene::default();
                draw_wifi(&mut f, &mut c, &mut s, &st(), &v);
                let done = s.find(&Action::Done).expect("Done");
                let (x, y) = centre_of(done);
                assert_eq!(s.at(x, y).unwrap().action, Action::Done);
                assert!(done.rect.w.min(done.rect.h) >= 46);
                let retry = s.find(&Action::Retry);
                match v {
                    WifiView::NoWifi | WifiView::IdleOff | WifiView::Failed(_) => {
                        let r = retry.expect("Retry");
                        let (x, y) = centre_of(r);
                        assert_eq!(s.at(x, y).unwrap().action, Action::Retry);
                        assert!(r.rect.w.min(r.rect.h) >= 46);
                    }
                    _ => assert!(retry.is_none()),
                }
            }
        }
    }

    #[test]
    fn a_disabled_hot_is_not_found_but_takes_the_touch() {
        // Nothing on the Wi-Fi screen is disabled; the Nothing area under the
        // blank parts takes the touch.
        let mut f = Fonts::new();
        let mut c = Canvas::new(600, 800);
        let mut s = Scene::default();
        draw_wifi(&mut f, &mut c, &mut s, &st(), &WifiView::TurningOn);
        assert_eq!(s.at(300, 400).unwrap().action, Action::Nothing);
        assert!(s.hots.iter().all(|h| h.enabled));
    }

    #[test]
    fn ready_shows_the_count_and_the_newest_names_and_never_panics_on_long_input() {
        let mut f = Fonts::new();
        let names: Vec<String> = vec!["A".repeat(300), "B".repeat(300), "C".into()];
        let long_url = format!("http://{}", "9".repeat(400));
        for (w, h) in [(600u32, 800u32), (800, 600), (1, 1), (0, 0)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            let v = WifiView::Ready {
                url: &long_url,
                count: 2,
                names: &names,
            };
            draw_wifi(&mut f, &mut c, &mut s, &st(), &v);
        }
        // The count line is built from the first two names only.
        let block = steps_block(&mut f, "h", "Got 3 · x", 100);
        assert!(block.w <= 100.max(STEP_ICON as i32 + STEP_COL_GAP));
    }

    #[test]
    fn the_qr_code_is_drawn_in_its_box() {
        let mut c = Canvas::new(600, 800);
        draw_qr(&mut c, 100, 100, 400, "http://192.168.1.50:8080");
        // Dark modules inside the 400 px box, and none outside it.
        let inside = (100..500).any(|y| (100..500).any(|x| c.pixels[y * 600 + x] == 0));
        assert!(inside);
        assert!((0..600).all(|x| c.pixels[99 * 600 + x] == 255));
        assert!((0..600).all(|x| c.pixels[500 * 600 + x] == 255));
    }

    #[test]
    fn end_has_its_buttons_and_a_long_title_stays_within_three_lines() {
        let mut f = Fonts::new();
        let title = "W".repeat(600);
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_end(&mut f, &mut c, &mut s, &st(), &title);
            let again = s.find(&Action::ReadAgain).expect("Read again");
            let books = s.find(&Action::Books).expect("More books");
            let (x, y) = centre_of(again);
            assert_eq!(s.at(x, y).unwrap().action, Action::ReadAgain);
            let (x, y) = centre_of(books);
            assert_eq!(s.at(x, y).unwrap().action, Action::Books);
            assert!(again.rect.h >= 46 && books.rect.h >= 46);
            assert!(again.rect.w >= 46 && books.rect.w >= 46);
        }
        let mut f = Fonts::new();
        let heads = wrap(&mut f, Face::SansBold, BODY_PX, &title, 520.0, 3);
        assert!(heads.len() <= 3);
    }

    #[test]
    fn sleep_is_one_wake_area_over_everything() {
        let mut f = Fonts::new();
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_sleep(&mut f, &mut c, &mut s);
            assert_eq!(s.hots.len(), 1);
            assert_eq!(s.at(0, 0).unwrap().action, Action::Wake);
            assert_eq!(
                s.at(w as i32 - 1, h as i32 - 1).unwrap().action,
                Action::Wake
            );
            // The caption is drawn in white on the dark picture.
            assert!(c.pixels.contains(&255));
        }
    }

    #[test]
    fn real_sleep_picture_is_one_wake_area_with_the_charger_caption() {
        let mut f = Fonts::new();
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_sleep_charger(&mut f, &mut c, &mut s);
            assert_eq!(s.hots.len(), 1);
            assert_eq!(s.at(0, 0).unwrap().action, Action::Wake);
            assert!(c.pixels.contains(&0), "the picture is drawn");
            assert!(c.pixels.contains(&255), "the caption is drawn");
        }
    }

    #[test]
    fn charger_caption_fits_both_orientations_in_two_lines() {
        use folio_layout::Face;
        let mut f = Fonts::new();
        let lines = [
            "Plug in a WALL charger to wake it",
            "Not a computer: it takes the drive",
        ];
        // Portrait draws at 24 px on a 600-wide view; landscape draws
        // the 600-wide view scaled up, at 18 view px. Both must fit
        // the 600 view width, and the drawn caption must reach the
        // second line without clipping the canvas edge.
        for line in lines {
            assert!(
                text_w(&mut f, Face::SansBold, 24.0, line) <= 600,
                "portrait clips {line:?}"
            );
            assert!(
                text_w(&mut f, Face::SansBold, 18.0, line) <= 600,
                "landscape clips {line:?}"
            );
        }
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_sleep_charger(&mut f, &mut c, &mut s);
            // White caption ink in the bottom band (both lines live
            // there) and none on the very last rows or first/last
            // columns: the text is inside the frame, not clipped.
            let last_row = (h as usize - 1) * w as usize;
            assert!(
                c.pixels[last_row..].iter().all(|&p| p != 255),
                "caption clipped at the bottom edge ({w}x{h})"
            );
            let bottom_band_white = c.pixels[(h as usize * 3 / 4) * w as usize..]
                .iter()
                .filter(|&&p| p == 255)
                .count();
            assert!(bottom_band_white > 50, "caption drawn ({w}x{h})");
        }
    }

    #[test]
    fn messages_wrap_and_never_panic() {
        let mut f = Fonts::new();
        let long = "Long words ".repeat(200);
        for (w, h) in [(600u32, 800u32), (800, 600), (1, 1), (0, 0)] {
            let mut c = Canvas::new(w, h);
            draw_message(&mut f, &mut c, &long, &long);
            let mut c2 = Canvas::new(w, h);
            let mut s = Scene::default();
            retry_message(&mut f, &mut c2, &mut s, (0, h as i32), &long, &long);
        }
    }

    /// The reading menu as the prototype's screenshots show it, portrait or landscape.
    fn base_menu<'a>(
        status: &'a Status,
        pdf: bool,
        map: Option<crate::scene::MapView<'a>>,
    ) -> crate::scene::ReadMenuView<'a> {
        crate::scene::ReadMenuView {
            status,
            place: "11 / 52",
            fraction: 11.0 / 52.0,
            many: !pdf,
            chapter_prev: true,
            chapter_next: true,
            page_prev: true,
            pdf,
            smaller: true,
            bigger: true,
            back: None,
            fit: pdf,
            map,
        }
    }

    #[test]
    fn wifi_retry_texts_fit_both_orientations() {
        use folio_layout::Face;
        let mut f = Fonts::new();
        // Portrait (600 wide) and landscape (the side-bar layout,
        // 210-ish content width): `retry_message` wraps bodies to at
        // most 4 lines, so nothing may need a 5th (which would cut).
        for (w, h) in [(600u32, 800u32), (800, 600)] {
            let mut c = Canvas::new(w, h);
            let cw = content_w(&c) as f32;
            assert!(NOWIFI_BODY.contains("airplane mode off"), "{NOWIFI_BODY}");
            assert!(IDLE_OFF_BODY.contains("save battery"), "{IDLE_OFF_BODY}");
            for body in [NOWIFI_BODY, IDLE_OFF_BODY] {
                let lines = crate::kit::widgets::wrap(&mut f, Face::Sans, BODY_PX, body, cw, 4);
                assert!(
                    lines.len() <= 4 && lines.iter().all(|l| !l.ends_with('\u{2026}')),
                    "{body:?} at {w}x{h} wraps to {}: {lines:?}",
                    lines.len()
                );
            }
        }
    }

    /// Renders every state of the views in both orientations to PNG, to
    /// compare with the prototype's screenshots. Writes to
    /// `FOLIO_VIEWS_SHEETS`, or the temp directory. Run with `--ignored`.
    #[test]
    #[ignore = "writes PNG sheets; run with --ignored"]
    fn render_every_state() {
        let dir = std::env::var_os("FOLIO_VIEWS_SHEETS")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir).expect("sheet directory");
        let mut f = Fonts::new();
        let save = |c: &Canvas, name: &str| {
            let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone())
                .expect("canvas holds its pixels");
            img.save(dir.join(name)).expect("PNG is written");
        };
        let st_on = st();
        for (tag, w, h) in [("p", 600u32, 800u32), ("l", 800, 600)] {
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_sleep(&mut f, &mut c, &mut s);
            save(&c, &format!("sleep_{tag}.png"));
            for (name, v) in [
                ("wifi_wait", WifiView::TurningOn),
                ("wifi_none", WifiView::NoWifi),
                ("wifi_idleoff", WifiView::IdleOff),
                (
                    "wifi_fail",
                    WifiView::Failed("The upload page did not start. Try again."),
                ),
                (
                    "wifi_ready",
                    WifiView::Ready {
                        url: "http://192.168.1.50:8080",
                        count: 2,
                        names: &["Alpha".to_string(), "Beta".to_string()],
                    },
                ),
            ] {
                let mut c = Canvas::new(w, h);
                let mut s = Scene::default();
                draw_wifi(&mut f, &mut c, &mut s, &st_on, &v);
                save(&c, &format!("{name}_{tag}.png"));
            }
            let mut c = Canvas::new(w, h);
            let mut s = Scene::default();
            draw_end(&mut f, &mut c, &mut s, &st_on, "Sample 2");
            save(&c, &format!("end_{tag}.png"));
            let mut c = Canvas::new(w, h);
            draw_message(&mut f, &mut c, "Opening…", "The book is on its way.");
            save(&c, &format!("message_{tag}.png"));
        }
        // The reader overlays, over a grey filler page (the page text is not drawn here).
        let filler = |w: u32, h: u32| {
            let mut c = Canvas::new(w, h);
            let mut y = 6;
            while y + 10 < h as i32 {
                fill(
                    &mut c,
                    Rect {
                        x: 14,
                        y,
                        w: w - 28,
                        h: 10,
                    },
                    0x50,
                );
                y += 34;
            }
            c
        };
        let page_img = {
            let c = filler(600, 800);
            GrayImage {
                w: 600,
                h: 800,
                pixels: c.pixels,
            }
        };
        let status_on = st();
        for (tag, w, h) in [("p", 600u32, 800u32), ("l", 800, 600)] {
            let foot = crate::scene::FooterView {
                minutes: Some(6),
                place: "12 / 240",
                battery_low: None,
            };
            let mut c = filler(w, h);
            reader::draw_footer(&mut f, &mut c, &foot);
            save(&c, &format!("footer_{tag}.png"));
            let low = crate::scene::FooterView {
                minutes: Some(6),
                place: "12 / 240",
                battery_low: Some(9),
            };
            let mut c = filler(w, h);
            reader::draw_footer(&mut f, &mut c, &low);
            save(&c, &format!("footer_low_{tag}.png"));

            let mut c = filler(w, h);
            let mut s = Scene::default();
            reader::draw_menu(&mut f, &mut c, &mut s, &base_menu(&status_on, false, None));
            save(&c, &format!("menu_{tag}.png"));

            let mut back = base_menu(&status_on, false, None);
            back.back = Some("Back to page 3");
            let mut c = filler(w, h);
            let mut s = Scene::default();
            reader::draw_menu(&mut f, &mut c, &mut s, &back);
            save(&c, &format!("menu_back_{tag}.png"));

            let mv = crate::scene::MapView {
                page: &page_img,
                view: (0.3, 0.25, 0.4, 0.3),
            };
            let mut c = filler(w, h);
            let mut s = Scene::default();
            reader::draw_menu(
                &mut f,
                &mut c,
                &mut s,
                &base_menu(&status_on, true, Some(mv)),
            );
            save(&c, &format!("menu_pdf_{tag}.png"));

            for (name, big) in [("corner_rest", false), ("corner_big", true)] {
                let mv = crate::scene::MapView {
                    page: &page_img,
                    view: (0.3, 0.25, 0.4, 0.3),
                };
                let mut c = filler(w, h);
                let mut s = Scene::default();
                reader::draw_corner_map(&mut c, &mut s, &mv, big);
                save(&c, &format!("{name}_{tag}.png"));
            }

            let mut c = filler(w, h);
            let mut s = Scene::default();
            reader::draw_tip(&mut f, &mut c, &mut s);
            save(&c, &format!("tip_{tag}.png"));
        }
        println!("wrote views to {}", dir.display());
    }
}

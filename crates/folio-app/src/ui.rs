//! Screen drawing for Folio (DESIGN §7.7). Pure drawing onto a `Canvas`.
//! All geometry comes from `zones`, so drawings and taps agree.
//!
//! Full-screen draws clear the canvas to white and draw the sleep mark.
//! Overlays (`draw_reader_bar`, `draw_confirm`) draw on top of what is there.

use folio_layout::{Canvas, Face, Fonts};

use crate::zones::{
    BAR_H, DIALOG_BTN_Y0, DIALOG_BTN_Y1, DIALOG_CANCEL_X0, DIALOG_CANCEL_X1, DIALOG_REMOVE_X0,
    DIALOG_REMOVE_X1, DIALOG_X0, DIALOG_X1, DIALOG_Y0, DIALOG_Y1, LIB_BAR_LEFT, LIB_BAR_SPLIT,
    LIB_MSG_TOP, LIB_NAV_TOP, LIB_ROWS_PER_PAGE, LIB_ROW_H, READER_THIRD_1, READER_THIRD_2,
    SCREEN_W, SLEEP_CORNER,
};

const BLACK: u8 = 0;
const WHITE: u8 = 255;

/// Body text (hints, questions, errors).
const BODY_PX: f32 = 30.0;
/// Button labels.
const BUTTON_PX: f32 = 28.0;
/// Library row title (SerifBold).
const ROW_TITLE_PX: f32 = 30.0;
/// Library row author and progress (Sans).
const ROW_SUB_PX: f32 = 24.0;
/// Library message line.
const MSG_PX: f32 = 26.0;
/// Sleep mark "zz".
const MARK_PX: f32 = 20.0;
/// Space between wrapped lines, as a multiple of the font size.
const LINE_GAP: f32 = 1.45;

/// One library row, already resolved for display.
pub struct LibraryRow {
    pub title: String,
    pub author: Option<String>,
    pub progress: String,
}

/// What the Upload screen shows.
pub enum UploadView {
    TurningOn,
    Ready { url: String, received: Vec<String> },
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

/// Draw a button: 2 px black border, white fill, centred Sans label.
/// The rectangle is `x0..x1` by `y0..y1`, with `y1 - y0 >= 80`.
fn button(fonts: &mut Fonts, c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, label: &str) {
    fill(c, x0, y0, x1 - x0, y1 - y0, BLACK);
    fill(c, x0 + 2, y0 + 2, x1 - x0 - 4, y1 - y0 - 4, WHITE);
    let label = fit(fonts, Face::Sans, BUTTON_PX, label, (x1 - x0 - 16) as f32);
    let tw = fonts.measure_text(Face::Sans, BUTTON_PX, &label);
    let x = x0 as f32 + ((x1 - x0) as f32 - tw) / 2.0;
    // Centre the text box (height ~ ascent) vertically inside the button.
    let baseline = y0 as f32 + ((y1 - y0) as f32 + BUTTON_PX * 0.72) / 2.0;
    fonts.draw_text(c, Face::Sans, BUTTON_PX, x, baseline, &label);
}

/// Draw one line of text centred on the screen width.
fn centred(fonts: &mut Fonts, c: &mut Canvas, face: Face, px: f32, baseline: f32, text: &str) {
    let w = c.width as f32;
    let tw = fonts.measure_text(face, px, text);
    fonts.draw_text(c, face, px, (w - tw) / 2.0, baseline, text);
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

/// Small "zz" in the 100x100 top-left sleep corner. Drawn on every full screen.
pub fn draw_sleep_mark(fonts: &mut Fonts, c: &mut Canvas) {
    let tw = fonts.measure_text(Face::Sans, MARK_PX, "zz");
    let x = (SLEEP_CORNER as f32 - tw) / 2.0;
    fonts.draw_text(c, Face::Sans, MARK_PX, x, 24.0, "zz");
}

pub fn draw_library(
    fonts: &mut Fonts,
    c: &mut Canvas,
    rows: &[LibraryRow],
    page: usize,
    pages: usize,
    message: Option<&str>,
) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);

    // Bar: sleep mark and name in the corner, then the two buttons.
    draw_sleep_mark(fonts, c);
    button(fonts, c, LIB_BAR_LEFT, 0, LIB_BAR_SPLIT, BAR_H, "Upload");
    button(fonts, c, LIB_BAR_SPLIT, 0, w, BAR_H, "Exit to Kindle");
    fill(c, 0, BAR_H - 2, w, 2, BLACK);

    if rows.is_empty() {
        text_block(
            fonts,
            c,
            Face::Sans,
            BODY_PX,
            (20.0, BAR_H as f32 + 120.0),
            "No books yet. Tap Upload to add files from your phone.",
            (w - 40) as f32,
        );
    }

    // Rows: title, then author on the left and progress on the right.
    for (i, row) in rows.iter().take(LIB_ROWS_PER_PAGE).enumerate() {
        let top = BAR_H + i as i32 * LIB_ROW_H;
        let title = fit(
            fonts,
            Face::SerifBold,
            ROW_TITLE_PX,
            &row.title,
            (w - 40) as f32,
        );
        fonts.draw_text(
            c,
            Face::SerifBold,
            ROW_TITLE_PX,
            20.0,
            top as f32 + 42.0,
            &title,
        );

        let prog_w = fonts.measure_text(Face::Sans, ROW_SUB_PX, &row.progress);
        let prog_x = (w - 20) as f32 - prog_w;
        if let Some(author) = &row.author {
            let a = fit(fonts, Face::Sans, ROW_SUB_PX, author, prog_x - 40.0);
            fonts.draw_text(c, Face::Sans, ROW_SUB_PX, 20.0, top as f32 + 76.0, &a);
        }
        fonts.draw_text(
            c,
            Face::Sans,
            ROW_SUB_PX,
            prog_x,
            top as f32 + 76.0,
            &row.progress,
        );
        fill(c, 0, top + LIB_ROW_H - 2, w, 2, BLACK);
    }

    // Message line.
    if let Some(msg) = message {
        let m = fit(fonts, Face::Sans, MSG_PX, msg, (w - 40) as f32);
        fonts.draw_text(c, Face::Sans, MSG_PX, 20.0, LIB_MSG_TOP as f32 + 28.0, &m);
    }

    // Nav row: buttons only when they apply, page count in the middle.
    let pages = pages.max(1);
    let nav_y0 = LIB_NAV_TOP + 20;
    let nav_y1 = nav_y0 + 80;
    if page > 0 {
        button(fonts, c, 20, nav_y0, 240, nav_y1, "< Prev page");
    }
    if page + 1 < pages {
        button(fonts, c, 360, nav_y0, 580, nav_y1, "Next page >");
    }
    let label = format!("{}/{}", page + 1, pages);
    centred(fonts, c, Face::Sans, BODY_PX, nav_y0 as f32 + 50.0, &label);
}

pub fn draw_reader_bar(fonts: &mut Fonts, c: &mut Canvas) {
    let w = c.width as i32;
    fill(c, 0, 0, w, BAR_H, WHITE);
    button(fonts, c, 0, 0, READER_THIRD_1, BAR_H, "Library");
    button(fonts, c, READER_THIRD_1, 0, READER_THIRD_2, BAR_H, "Upload");
    button(fonts, c, READER_THIRD_2, 0, w, BAR_H, "Sleep");
    fill(c, 0, BAR_H - 2, w, 2, BLACK);
    draw_sleep_mark(fonts, c);
}

pub fn draw_upload(fonts: &mut Fonts, c: &mut Canvas, state: &UploadView) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    button(fonts, c, LIB_BAR_LEFT, 0, LIB_BAR_SPLIT, BAR_H, "Library");
    fill(c, 0, BAR_H - 2, w, 2, BLACK);
    draw_sleep_mark(fonts, c);

    let max_w = (w - 40) as f32;
    fonts.draw_text(c, Face::SerifBold, 40.0, 20.0, 150.0, "Upload");

    match state {
        UploadView::TurningOn => {
            text_block(
                fonts,
                c,
                Face::Sans,
                BODY_PX,
                (20.0, 240.0),
                "Turning on Wi-Fi…",
                max_w,
            );
        }
        UploadView::NoWifi => {
            text_block(
                fonts,
                c,
                Face::Sans,
                BODY_PX,
                (20.0, 240.0),
                "No Wi-Fi. Check [wifi] in config.toml",
                max_w,
            );
        }
        UploadView::Error(msg) => {
            text_block(fonts, c, Face::Sans, BODY_PX, (20.0, 240.0), msg, max_w);
        }
        UploadView::Ready { url, received } => {
            // Shrink the URL until it fits on one line, so it is never cut.
            let mut px = 40.0;
            while px > 28.0 && fonts.measure_text(Face::SerifBold, px, url) > max_w {
                px -= 2.0;
            }
            fonts.draw_text(c, Face::SerifBold, px, 20.0, 190.0, url);

            // QR code for the URL, centred on the screen below the URL.
            let qr_top = 230;
            let qr_max = 280;
            let qr_left = (SCREEN_W - qr_max) / 2;
            let qr_size = draw_qr(c, qr_left, qr_top, qr_max, url).unwrap_or(0);

            let prompt_y = if qr_size > 0 {
                qr_top + qr_size + 30
            } else {
                310
            };
            text_block(
                fonts,
                c,
                Face::Sans,
                BODY_PX,
                (20.0, prompt_y as f32),
                "Scan with your phone (same Wi-Fi).",
                max_w,
            );
            let start = received.len().saturating_sub(5);
            for (i, name) in received[start..].iter().enumerate() {
                let line = fit(
                    fonts,
                    Face::Sans,
                    BODY_PX,
                    &format!("Received {name}"),
                    max_w,
                );
                fonts.draw_text(c, Face::Sans, BODY_PX, 20.0, 600.0 + i as f32 * 40.0, &line);
            }
        }
    }
}

pub fn draw_confirm(fonts: &mut Fonts, c: &mut Canvas, question: &str) {
    // Box with a 3 px black border and white fill.
    fill(
        c,
        DIALOG_X0,
        DIALOG_Y0,
        DIALOG_X1 - DIALOG_X0,
        DIALOG_Y1 - DIALOG_Y0,
        BLACK,
    );
    fill(
        c,
        DIALOG_X0 + 3,
        DIALOG_Y0 + 3,
        DIALOG_X1 - DIALOG_X0 - 6,
        DIALOG_Y1 - DIALOG_Y0 - 6,
        WHITE,
    );

    // Question: at most 2 lines. The rest is truncated.
    let max_w = (DIALOG_X1 - DIALOG_X0 - 40) as f32;
    let mut lines = wrap(fonts, Face::Sans, BODY_PX, question, max_w);
    if lines.len() > 2 {
        let rest = lines[1..].join(" ");
        lines.truncate(1);
        lines.push(fit(fonts, Face::Sans, BODY_PX, &rest, max_w));
    }
    for (i, line) in lines.iter().enumerate() {
        let baseline = DIALOG_Y0 as f32 + 60.0 + i as f32 * BODY_PX * LINE_GAP;
        fonts.draw_text(
            c,
            Face::Sans,
            BODY_PX,
            (DIALOG_X0 + 20) as f32,
            baseline,
            line,
        );
    }

    button(
        fonts,
        c,
        DIALOG_CANCEL_X0,
        DIALOG_BTN_Y0,
        DIALOG_CANCEL_X1,
        DIALOG_BTN_Y1,
        "Cancel",
    );
    button(
        fonts,
        c,
        DIALOG_REMOVE_X0,
        DIALOG_BTN_Y0,
        DIALOG_REMOVE_X1,
        DIALOG_BTN_Y1,
        "Remove",
    );
}

pub fn draw_sleep(fonts: &mut Fonts, c: &mut Canvas, title: Option<&str>, cable_wake: bool) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    centred_block(
        fonts,
        c,
        Face::SerifBold,
        48.0,
        340.0,
        title.unwrap_or("Folio"),
        4,
    );
    let line = if cable_wake {
        "Sleeping. Plug in cable to wake."
    } else {
        "Sleeping. Tap to continue."
    };
    centred(fonts, c, Face::Sans, BODY_PX, 540.0, line);
}

pub fn draw_message(fonts: &mut Fonts, c: &mut Canvas, text: &str) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    centred_block(fonts, c, Face::Sans, BODY_PX, h as f32 / 2.0, text, 8);
}

pub fn draw_end_of_book(fonts: &mut Fonts, c: &mut Canvas, title: &str) {
    let w = c.width as i32;
    let h = c.height as i32;
    fill(c, 0, 0, w, h, WHITE);
    draw_sleep_mark(fonts, c);
    centred_block(fonts, c, Face::SerifBold, 40.0, 340.0, title, 4);
    centred(fonts, c, Face::Sans, BODY_PX, 540.0, "End of book");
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
                title: format!("Book {i}"),
                author: if i % 2 == 0 {
                    Some("Some Author".into())
                } else {
                    None
                },
                progress: if i % 2 == 0 {
                    "Ch 3/12".into()
                } else {
                    "Not started".into()
                },
            })
            .collect()
    }

    #[test]
    fn library_has_ink_and_handles_edge_cases() {
        let mut fonts = Fonts::new();
        let cases: Vec<(Vec<LibraryRow>, Option<&str>)> = vec![
            (vec![], None),
            (vec![], Some("")),
            (rows(5), Some("Removed Book 1")),
            (
                vec![LibraryRow {
                    title: long_title(),
                    author: Some(long_title()),
                    progress: "42%".into(),
                }],
                None,
            ),
        ];
        for (r, msg) in &cases {
            for (page, pages) in [(0, 0), (0, 1), (1, 3), (2, 3)] {
                let mut c = blank();
                draw_library(&mut fonts, &mut c, r, page, pages, *msg);
                assert!(has_ink(&c));
            }
        }
    }

    #[test]
    fn reader_bar_has_ink() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_reader_bar(&mut fonts, &mut c);
        assert!(has_ink(&c));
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
            },
            UploadView::Ready {
                url: format!("http://{}:8080", "1".repeat(200)),
                received: (0..7).map(|i| format!("file{i}.epub")).collect(),
            },
        ];
        for s in &states {
            let mut c = blank();
            draw_upload(&mut fonts, &mut c, s);
            assert!(has_ink(&c));
        }
    }

    #[test]
    fn confirm_has_ink() {
        let mut fonts = Fonts::new();
        let long = long_title();
        for q in ["Remove Book?", "", long.as_str()] {
            let mut c = blank();
            draw_confirm(&mut fonts, &mut c, q);
            assert!(has_ink(&c));
        }
    }

    #[test]
    fn sleep_has_ink() {
        let mut fonts = Fonts::new();
        let long = long_title();
        for title in [None, Some(""), Some("Dune"), Some(long.as_str())] {
            for cable in [true, false] {
                let mut c = blank();
                draw_sleep(&mut fonts, &mut c, title, cable);
                assert!(has_ink(&c));
            }
        }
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
    fn library_button_borders_match_zones() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_library(&mut fonts, &mut c, &rows(5), 0, 1, None);
        // [Upload] x 100..350, [Exit to Kindle] x 350..600, y 0..80.
        assert_eq!(px(&c, LIB_BAR_LEFT, 40), BLACK);
        assert_eq!(px(&c, LIB_BAR_SPLIT - 1, 40), BLACK);
        assert_eq!(px(&c, LIB_BAR_SPLIT, 40), BLACK);
        assert_eq!(px(&c, 599, 40), BLACK);
        // Left of the bar is the sleep corner, with no border.
        assert_eq!(px(&c, LIB_BAR_LEFT - 1, 40), WHITE);
    }

    #[test]
    fn reader_bar_borders_match_zones() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_reader_bar(&mut fonts, &mut c);
        assert_eq!(px(&c, READER_THIRD_1, 40), BLACK);
        assert_eq!(px(&c, READER_THIRD_1 - 1, 40), BLACK);
        assert_eq!(px(&c, READER_THIRD_2, 40), BLACK);
        assert_eq!(px(&c, READER_THIRD_2 - 1, 40), BLACK);
    }

    #[test]
    fn dialog_borders_match_zones() {
        let mut fonts = Fonts::new();
        let mut c = blank();
        draw_confirm(&mut fonts, &mut c, "Remove Book 1?");
        // Box edges.
        assert_eq!(px(&c, DIALOG_X0, 400), BLACK);
        assert_eq!(px(&c, DIALOG_X1 - 1, 400), BLACK);
        assert_eq!(px(&c, 300, DIALOG_Y0), BLACK);
        assert_eq!(px(&c, 300, DIALOG_Y1 - 1), BLACK);
        // [Cancel] and [Remove] edges.
        let mid = (DIALOG_BTN_Y0 + DIALOG_BTN_Y1) / 2;
        assert_eq!(px(&c, DIALOG_CANCEL_X0, mid), BLACK);
        assert_eq!(px(&c, DIALOG_CANCEL_X1 - 1, mid), BLACK);
        assert_eq!(px(&c, DIALOG_REMOVE_X0, mid), BLACK);
        assert_eq!(px(&c, DIALOG_REMOVE_X1 - 1, mid), BLACK);
        assert_eq!(px(&c, DIALOG_REMOVE_X0 + 10, DIALOG_BTN_Y0), BLACK);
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
        draw_library(&mut fonts, &mut c, &[], 0, 1, None);
        shots.push(("library_empty", c));

        let mut c = blank();
        let mut r = rows(5);
        r[1].title = long_title();
        draw_library(&mut fonts, &mut c, &r, 1, 3, Some("Removed Book 1"));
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
        draw_reader_bar(&mut fonts, &mut c);
        draw_sleep_mark(&mut fonts, &mut c);
        shots.push(("reader_bar", c));

        let mut c = blank();
        draw_library(&mut fonts, &mut c, &rows(5), 0, 1, None);
        draw_confirm(&mut fonts, &mut c, "Remove Book 0?");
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
                    received: (1..=6).map(|i| format!("file{i}.epub")).collect(),
                },
            ),
        ];
        for (name, s) in &states {
            let mut c = blank();
            draw_upload(&mut fonts, &mut c, s);
            shots.push((*name, c));
        }

        let mut c = blank();
        draw_sleep(&mut fonts, &mut c, Some("Dune"), true);
        shots.push(("sleep_cable", c));

        let mut c = blank();
        draw_sleep(&mut fonts, &mut c, None, false);
        shots.push(("sleep_tap", c));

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

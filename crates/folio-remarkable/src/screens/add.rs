//! Add books (SPEC "Add books"): the postcard with the QR code and the
//! address, and the books that just arrived.

use folio_layout::{Canvas, Face, Fonts};
use qrcode::bits::Bits;
use qrcode::{Color, EcLevel, QrCode, Version};

use super::{
    bottom_strip, fit_line, fit_title, hit, measure, new_page, text, text_mid, Action, Hit, Icon,
    StripItem, INK, PAPER, RULE, SECOND,
};
use crate::draw::{self, P};

pub const ROWS_PER_PAGE: usize = 5;

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Card {
    Starting,
    Open {
        url: String,
        address: String,
        code: String,
    },
    NoWifi,
    NoSpace,
    /// Ten minutes without anything.
    Closed,
    /// Anything else that stopped it, in the server's words.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Receiving(u8),
    Arrived {
        author: String,
        /// "Hindi, Stories"; empty for no shelf.
        shelf: String,
    },
    Refused(String),
}

/// One file. `index` goes back in [`Action::OpenArrived`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArrivedRow {
    pub index: usize,
    pub title: String,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddData {
    pub card: Card,
    /// The rows of this page, newest first.
    pub rows: Vec<ArrivedRow>,
    pub page: usize,
    pub pages: usize,
}

const LEFT: f32 = 112.0;
const WIDTH: f32 = 1180.0;
const LIST_Y: f32 = 1050.0;
const ROW_H: f32 = 128.0;
/// The QR code's square, and the white kept around it, in modules.
/// SPEC says x 176, but the card's inner line would be 50 px away then;
/// the code needs 4 modules, 64 px.
pub const QR_X: i32 = 190;
pub const QR_Y: i32 = 328;
pub const QR_PX: i32 = 464;
const DIVIDER_X: f32 = 720.0;

/// The modules of a QR code (true is black), row by row, and its width.
/// Version 4, level M, bytes, as SPEC says: the real address (the longest
/// one plus the key) needs version 4, which is 33 modules and fits the
/// 464 px square at 14 px a module. A text too long for version 4 gets
/// the smallest larger version it needs. `None` for text no code can hold.
pub fn qr_modules(text: &str) -> Option<(Vec<bool>, usize)> {
    let exact = || {
        let mut bits = Bits::new(Version::Normal(4));
        bits.push_byte_data(text.as_bytes()).ok()?;
        bits.push_terminator(EcLevel::M).ok()?;
        QrCode::with_bits(bits, EcLevel::M).ok()
    };
    let code = exact().or_else(|| QrCode::with_error_correction_level(text, EcLevel::M).ok())?;
    let dark = code.to_colors().iter().map(|&c| c == Color::Dark).collect();
    Some((dark, code.width()))
}

fn draw_qr(c: &mut Canvas, url: &str) {
    let Some((dark, n)) = qr_modules(url) else {
        return;
    };
    // Whole pixels only; what is left over goes around the code.
    let m = (QR_PX / n as i32).max(1);
    let off = (QR_PX - m * n as i32) / 2;
    for (i, _) in dark.iter().enumerate().filter(|(_, d)| **d) {
        let (x, y) = ((i % n) as i32, (i / n) as i32);
        c.fill_rect(
            QR_X + off + x * m,
            QR_Y + off + y * m,
            m as u32,
            m as u32,
            INK,
        );
    }
}

pub fn draw(fonts: &mut Fonts, data: &AddData) -> (Canvas, Vec<Hit>) {
    let mut c = new_page();
    let mut hits = Vec::new();
    let serif = Face::Serif;
    text(
        fonts,
        &mut c,
        Face::SerifBold,
        74.0,
        LEFT,
        64.0,
        88.0,
        "Send books here",
        INK,
    );
    draw::rect_outline(&mut c, 114.0, 252.0, 1176.0, 616.0, 4.0, INK);
    draw::rect_outline(&mut c, 125.0, 263.0, 1154.0, 594.0, 2.0, INK);
    stamp(&mut c, 1016.0, 292.0);
    card(fonts, &mut c, &mut hits, &data.card);
    text(
        fonts,
        &mut c,
        serif,
        28.0,
        LEFT,
        882.0,
        42.0,
        "Books can be sent only while this page is open.",
        SECOND,
    );
    draw::rect_fill(&mut c, LEFT, 950.0, WIDTH, 3.0, INK);
    text(
        fonts,
        &mut c,
        Face::SerifBold,
        52.0,
        LEFT,
        966.0,
        70.0,
        "Just arrived",
        INK,
    );
    if data.rows.is_empty() {
        let help = match data.card {
            Card::Open { .. } | Card::Starting => {
                "Nothing yet. Each book you send will appear here. Tap it to start reading."
            }
            _ => "Nothing yet.",
        };
        super::block(
            fonts,
            &mut c,
            serif,
            36.0,
            LEFT,
            LIST_Y + 10.0,
            54.0,
            900.0,
            3,
            help,
            INK,
        );
    }
    for (i, r) in data.rows.iter().take(ROWS_PER_PAGE).enumerate() {
        row(fonts, &mut c, &mut hits, r, LIST_Y + ROW_H * i as f32);
    }
    // Home far left, then Done (back), then tools, then the pager.
    let mut items = vec![
        StripItem::tool(Icon::Home, "Home", Some(Action::Home)),
        StripItem::tool(Icon::Check, "Done", Some(Action::AddDone)),
        StripItem::tool(Icon::Shelf, "All books", Some(Action::AllBooks)).with_short("Books"),
    ];
    if data.pages > 1 {
        let prev = (data.page > 0).then_some(Action::PrevPage);
        let next = (data.page + 1 < data.pages).then_some(Action::NextPage);
        items.push(StripItem::tool(Icon::ChevronLeft, "Previous", prev).with_short("Prev"));
        items.push(StripItem::Label(format!(
            "{} of {}",
            data.page + 1,
            data.pages
        )));
        items.push(StripItem::tool(Icon::ChevronRight, "Next", next).with_icon_after());
    }
    hits.extend(bottom_strip(fonts, &mut c, &items));
    (c, hits)
}

fn card(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, card: &Card) {
    let serif = Face::Serif;
    let (head, body, button) = match card {
        Card::Open { url, address, code } => {
            text(
                fonts,
                c,
                Face::SerifItalic,
                36.0,
                LEFT,
                164.0,
                52.0,
                "Scan with your phone. It must be on the same Wi-Fi.",
                INK,
            );
            draw_qr(c, url);
            draw::rect_fill(c, DIVIDER_X, 296.0, 2.0, 528.0, INK);
            let lines = [
                ("On your phone, open".to_string(), 34.0, 520.0),
                (address.clone(), 43.0, 622.0),
                (format!("Code {code}"), 43.0, 724.0),
            ];
            for (s, px, y) in lines {
                let s = fit_line(fonts, serif, px, &s, 500.0);
                text(fonts, c, serif, px, 750.0, y, 80.0, &s, INK);
                draw::rect_fill(c, 750.0, y + 82.0, 500.0, 2.0, RULE);
            }
            return;
        }
        Card::Starting => ("Getting ready…", "This takes a few seconds.", None),
        Card::NoWifi => (
            "No Wi-Fi",
            "Turn it on in reMarkable’s own settings, then come back.",
            Some("Try again"),
        ),
        Card::NoSpace => (
            "No space left",
            "Remove something from the tablet, then try again. Books that arrived are safe.",
            Some("Try again"),
        ),
        Card::Closed => (
            "This page is closed",
            "Nothing came for 10 minutes, so Folio stopped listening. Books that arrived are safe.",
            Some("Open again"),
        ),
        Card::Failed(why) => (
            "Folio cannot receive books",
            why.as_str(),
            Some("Try again"),
        ),
    };
    let top = if button.is_some() { 380.0 } else { 470.0 };
    text(fonts, c, Face::SerifBold, 52.0, 176.0, top, 70.0, head, INK);
    let n = super::block(
        fonts,
        c,
        serif,
        36.0,
        176.0,
        top + 82.0,
        54.0,
        800.0,
        4,
        body,
        INK,
    );
    if let Some(label) = button {
        let y = top + 82.0 + n as f32 * 54.0 + 40.0;
        let r = black_button(fonts, c, 176.0, y, label);
        hits.push(hit(176, y as i32, r as i32, 100, Action::Retry));
    }
}

/// The shared main-action button (solid black), 100 high. Returns
/// its width: the label at the button size plus padding each side.
pub fn black_button(fonts: &mut Fonts, c: &mut Canvas, x: f32, y: f32, label: &str) -> f32 {
    let spec = crate::ui::ButtonSpec::new(None, label, crate::ui::ButtonStyle::Main);
    let w = crate::ui::button_desired_width(fonts, &spec, 100, label).ceil();
    crate::ui::button(
        fonts,
        c,
        crate::ui::Rect::new(x.round() as i32, y.round() as i32, w as i32, 100),
        &spec,
    );
    w
}

fn row(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, r: &ArrivedRow, top: f32) {
    let status = match &r.what {
        What::Receiving(p) => format!("{p}%"),
        What::Arrived { .. } => "New".to_string(),
        What::Refused(_) => "Not added".to_string(),
    };
    let sw = measure(fonts, Face::Serif, 29.0, &status);
    let room = WIDTH - sw - 40.0;
    let title = fit_title(fonts, Face::Serif, 40.0, &r.title, room);
    let y = top + 14.0;
    text(fonts, c, Face::Serif, 40.0, LEFT, y, 56.0, &title, INK);
    text_mid(
        fonts,
        c,
        Face::Serif,
        29.0,
        LEFT + WIDTH - sw,
        top + 63.0,
        &status,
        INK,
    );
    let mut parts: Vec<(&str, Face)> = Vec::new();
    match &r.what {
        What::Receiving(p) => {
            draw::rect_fill(c, LEFT, top + 88.0, WIDTH, 2.0, RULE);
            let w = WIDTH * f32::from((*p).min(100)) / 100.0;
            draw::rect_fill(c, LEFT, top + 85.0, w, 8.0, INK);
        }
        What::Refused(why) => parts.push((why, Face::SerifItalic)),
        What::Arrived { author, shelf } => {
            if !author.is_empty() {
                parts.push((author, Face::SerifItalic));
            }
            if !shelf.is_empty() {
                let on = if author.is_empty() {
                    "on shelf "
                } else {
                    ", on shelf "
                };
                parts.push((on, Face::Serif));
                parts.push((shelf, Face::SerifItalic));
            }
        }
    }
    let mut x = LEFT;
    for (s, face) in parts {
        let left = LEFT + room - x;
        if left < 60.0 {
            break;
        }
        let full = measure(fonts, face, 29.0, s);
        let cut;
        let s = if full > left {
            cut = fit_line(fonts, face, 29.0, s, left);
            &cut
        } else {
            s
        };
        x += text(fonts, c, face, 29.0, x, y + 56.0, 44.0, s, SECOND);
    }
    draw::rect_fill(c, LEFT, top + ROW_H - 2.0, WIDTH, 2.0, RULE);
    if matches!(r.what, What::Arrived { .. }) {
        hits.push(hit(
            LEFT as i32,
            top as i32,
            WIDTH as i32,
            ROW_H as i32,
            Action::OpenArrived(r.index),
        ));
    }
}

/// The stamp, 234x186: an edge with half-round bites, and a small open
/// book on gray.
fn stamp(c: &mut Canvas, ox: f32, oy: f32) {
    let p = |x: f32, y: f32| (ox + x, oy + y);
    // Bites go inward: 6 px in radius, 4 px apart.
    let mut edge: Vec<P> = vec![(3.0, 3.0)];
    for (n, dx, dy) in [
        (14, 1.0, 0.0),
        (11, 0.0, 1.0),
        (14, -1.0, 0.0),
        (11, 0.0, -1.0),
    ] {
        for _ in 0..n {
            let (x, y) = edge[edge.len() - 1];
            let (mx, my) = (x + 10.0 * dx, y + 10.0 * dy);
            for k in 0..=8 {
                let a = std::f32::consts::PI * k as f32 / 8.0;
                let (along, inward) = (-6.0 * a.cos(), 6.0 * a.sin());
                edge.push((mx + along * dx - inward * dy, my + along * dy + inward * dx));
            }
        }
        let (x, y) = edge[edge.len() - 1];
        edge.push((x + 4.0 * dx, y + 4.0 * dy));
    }
    let edge: Vec<P> = edge.into_iter().map(|(x, y)| p(x, y)).collect();
    draw::polyline(c, &edge, 3.0, INK);
    draw::rect_fill(c, ox + 22.0, oy + 22.0, 190.0, 142.0, 221);
    draw::rect_outline(c, ox + 22.0, oy + 22.0, 190.0, 142.0, 2.0, INK);
    let mut shape = |pts: &[P], fill: u8, width: f32| {
        let mut v: Vec<P> = pts.iter().map(|&(x, y)| p(x, y)).collect();
        draw::polygon_fill(c, &v, fill);
        v.push(v[0]);
        draw::polyline(c, &v, width, INK);
    };
    shape(
        &[
            (36.0, 58.0),
            (198.0, 58.0),
            (198.0, 146.0),
            (126.0, 146.0),
            (117.0, 150.0),
            (108.0, 146.0),
            (36.0, 146.0),
        ],
        34,
        3.0,
    );
    shape(
        &[
            (42.0, 54.0),
            (192.0, 54.0),
            (192.0, 140.0),
            (126.0, 140.0),
            (117.0, 145.0),
            (108.0, 140.0),
            (42.0, 140.0),
        ],
        PAPER,
        2.0,
    );
    let mut pages: Vec<P> = Vec::new();
    for seg in [
        [(50.0, 44.0), (74.0, 38.0), (102.0, 38.0), (117.0, 50.0)],
        [(117.0, 50.0), (132.0, 38.0), (160.0, 38.0), (184.0, 44.0)],
        [
            (184.0, 130.0),
            (160.0, 125.0),
            (132.0, 126.0),
            (117.0, 138.0),
        ],
        [(117.0, 138.0), (102.0, 126.0), (74.0, 125.0), (50.0, 130.0)],
    ] {
        pages.extend(draw::cubic_part(seg, 0.0, 1.0));
    }
    pages.dedup();
    shape(&pages, PAPER, 3.0);
    draw::line(c, p(117.0, 50.0), p(117.0, 138.0), 3.0, INK);
    for (i, y) in [62.0, 74.0, 86.0, 98.0, 110.0].into_iter().enumerate() {
        let end = if i == 4 { 92.0 } else { 104.0 };
        draw::line(c, p(62.0, y), p(end, y), 2.0, RULE);
        if i < 4 {
            let end = if i == 3 { 160.0 } else { 172.0 };
            draw::line(c, p(130.0, y), p(end, y), 2.0, RULE);
        }
    }
    let ribbon = [
        p(123.0, 134.0),
        p(123.0, 160.0),
        p(129.0, 154.0),
        p(135.0, 160.0),
        p(135.0, 130.0),
    ];
    draw::polygon_fill(c, &ribbon, RULE);
    let mut line = ribbon.to_vec();
    line.push(ribbon[0]);
    draw::polyline(c, &line, 2.0, INK);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::{assert_hits, PAGE_W};

    /// Reads a version 4-M byte-mode code from its modules: format bits,
    /// mask, the zigzag, then the bytes. No error correction: the drawing
    /// must be perfect.
    fn decode(dark: &dyn Fn(usize, usize) -> bool) -> String {
        const N: usize = 33;
        let mut format = 0u32;
        for i in 0..5 {
            format = format << 1 | u32::from(dark(8, i));
        }
        format ^= 0b10101;
        assert_eq!(format >> 3, 0b00, "level M");
        let mask = format & 7;
        let flip = |r: usize, c: usize| match mask {
            0 => (r + c).is_multiple_of(2),
            1 => r.is_multiple_of(2),
            2 => c.is_multiple_of(3),
            3 => (r + c).is_multiple_of(3),
            4 => (r / 2 + c / 3).is_multiple_of(2),
            5 => (r * c) % 2 + (r * c) % 3 == 0,
            6 => ((r * c) % 2 + (r * c) % 3).is_multiple_of(2),
            _ => ((r + c) % 2 + (r * c) % 3).is_multiple_of(2),
        };
        let reserved = |r: usize, c: usize| {
            (r < 9 && c < 9)
                || (r < 9 && c >= N - 8)
                || (r >= N - 8 && c < 9)
                || r == 6
                || c == 6
                // The one alignment pattern away from the finders, at
                // (26, 26); the corner ones would sit on a finder.
                || ((24..29).contains(&r) && (24..29).contains(&c))
        };
        let mut bits = Vec::new();
        let mut up = true;
        let mut col = N as i32 - 1;
        while col > 0 {
            if col == 6 {
                col = 5;
            }
            for i in 0..N {
                let r = if up { N - 1 - i } else { i };
                for c in [col as usize, col as usize - 1] {
                    if !reserved(r, c) {
                        bits.push(dark(r, c) ^ flip(r, c));
                    }
                }
            }
            up = !up;
            col -= 2;
        }
        // Version 4-M carries its 64 data codewords in two interleaved
        // blocks of 32; unshuffle them before reading.
        let words: Vec<u8> = bits
            .chunks(8)
            .take(64)
            .map(|w| w.iter().fold(0u8, |v, &b| v << 1 | u8::from(b)))
            .collect();
        let data: Vec<bool> = words
            .iter()
            .step_by(2)
            .chain(words.iter().skip(1).step_by(2))
            .flat_map(|w| (0..8).rev().map(move |i| (w >> i) & 1 == 1))
            .collect();
        let take = |at: usize, n: usize| {
            data[at..at + n]
                .iter()
                .fold(0usize, |v, &b| v << 1 | usize::from(b))
        };
        assert_eq!(take(0, 4), 0b0100, "byte mode");
        let len = take(4, 8);
        let bytes = (0..len).map(|i| take(12 + 8 * i, 8) as u8).collect();
        String::from_utf8(bytes).unwrap()
    }

    fn open(address: &str) -> Card {
        Card::Open {
            // The real address: the key is 22 letters.
            url: format!("http://{address}/?k=1234567890abcdefghijkl"),
            address: address.into(),
            code: "4821".into(),
        }
    }

    fn data(card: Card, rows: Vec<ArrivedRow>) -> AddData {
        AddData {
            card,
            rows,
            page: 0,
            pages: 1,
        }
    }

    #[test]
    fn the_drawn_code_decodes_to_the_url_with_white_around_it() {
        for address in ["192.0.2.24:8080", "255.255.255.255:65535", "10.0.0.1:80"] {
            let (c, _) = draw(&mut Fonts::new(), &data(open(address), vec![]));
            let at = |x: i32, y: i32| c.pixels[(y * PAGE_W as i32 + x) as usize];
            // 33 modules at 14 px fill 462 of the 464 px square; the
            // spare pixel goes on each side.
            let dark = |r: usize, col: usize| {
                let (x, y) = (QR_X + 1 + col as i32 * 14, QR_Y + 1 + r as i32 * 14);
                let v = at(x, y);
                assert!(v == 0 || v == 255);
                for (dx, dy) in [(13, 0), (0, 13), (13, 13), (7, 7)] {
                    assert_eq!(at(x + dx, y + dy), v, "whole pixels");
                }
                v == 0
            };
            assert_eq!(
                decode(&dark),
                format!("http://{address}/?k=1234567890abcdefghijkl")
            );
            for y in QR_Y - 64..QR_Y + QR_PX + 64 {
                for x in QR_X - 64..QR_X + QR_PX + 64 {
                    let inside =
                        (QR_X..QR_X + QR_PX).contains(&x) && (QR_Y..QR_Y + QR_PX).contains(&y);
                    assert!(inside || at(x, y) == 255, "quiet zone at {x},{y}");
                }
            }
        }
        // Text too long for version 4 still gets a code.
        assert!(qr_modules(&"x".repeat(200)).is_some_and(|(d, n)| d.len() == n * n && n > 33));
        // The version is chosen by length: a short text is version 4 too
        // (33 modules), never a smaller code at a bigger module size.
        assert_eq!(
            qr_modules("http://10.0.0.1:80/?k=abc").map(|(_, n)| n),
            Some(33)
        );
        assert!(qr_modules(&"x".repeat(9000)).is_none());
    }

    #[test]
    fn the_longest_address_fits_its_line() {
        let mut f = Fonts::new();
        assert!(measure(&mut f, Face::Serif, 43.0, "255.255.255.255:65535") <= 500.0);
    }

    #[test]
    fn every_state_has_valid_touch_areas() {
        let mut f = Fonts::new();
        let rows: Vec<ArrivedRow> = [
            What::Receiving(60),
            What::Refused("This file is damaged or locked".into()),
            What::Arrived {
                author: "प्रेमचंद".into(),
                shelf: "Hindi, Stories".into(),
            },
            What::Arrived {
                author: "A very long name ".repeat(12),
                shelf: "मराठी, गोष्टी".into(),
            },
            What::Arrived {
                author: String::new(),
                shelf: String::new(),
            },
        ]
        .into_iter()
        .enumerate()
        .map(|(index, what)| ArrivedRow {
            index,
            title: "श्यामची आई ".repeat(1 + index * 8),
            what,
        })
        .collect();
        for (card, retry) in [
            (Card::Starting, false),
            (open("192.0.2.24:8080"), false),
            (Card::NoWifi, true),
            (Card::NoSpace, true),
            (Card::Closed, true),
            (Card::Failed("The port is in use. ".repeat(20)), true),
        ] {
            let mut d = data(card, rows.clone());
            (d.page, d.pages) = (1, 3);
            let (_, hits) = draw(&mut f, &d);
            assert_hits(&hits);
            let has = |a: &Action| hits.iter().any(|h| h.action == *a);
            assert_eq!(has(&Action::Retry), retry);
            assert!(has(&Action::AddDone) && has(&Action::AllBooks));
            assert!(has(&Action::NextPage) && has(&Action::PrevPage));
            assert!(!has(&Action::OpenArrived(0)) && !has(&Action::OpenArrived(1)));
            assert!(has(&Action::OpenArrived(2)) && has(&Action::OpenArrived(4)));
        }
    }
}

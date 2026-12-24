//! Add books: the postcard with the QR code and the address, and the books
//! that just arrived, lying on the table.

use folio_layout::{Canvas, Face, Fonts};

use super::covers::{seed, spine, BookFace};
use super::home::BASE;
use super::{bottom_bar, Act as All, Drawn, Hits, Rect, Screen};
use crate::kit::path::{fill, stroke, At, Path, Stroke};
use crate::kit::shapes::{dashed, outline};
use crate::kit::text::{self, cut, measure, one, text, text_mid, text_right};
use crate::kit::{self, block, qr, Button, Icon, INK, PAPER, SECOND, W};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// "Try again", "Open again".
    Retry,
}

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Card {
    #[default]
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

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// Percent received.
    Receiving(u8),
    Arrived(BookFace),
    Refused(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// The file's name, as sent.
    pub name: String,
    pub what: What,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AddData {
    pub card: Card,
    /// Newest first; at most [`SHOWN`] are drawn.
    pub items: Vec<Item>,
}

/// Books that fit on the table.
pub const SHOWN: usize = 5;
/// The QR code's square: 33 modules of 14 px, with the 4 white modules a
/// phone needs around it inside the card.
pub const QR_X: i32 = 190;
pub const QR_Y: i32 = 313;
pub const QR_PX: i32 = 462;

pub fn draw(f: &mut Fonts, d: &AddData) -> Drawn {
    let mut canvas = kit::page();
    let c = &mut canvas;
    let mut hits = Hits::new();
    text(
        f,
        c,
        Face::SerifBold,
        74.0,
        112.0,
        56.0,
        88.0,
        "Send books here",
        INK,
    );
    if matches!(d.card, Card::Open { .. }) {
        let s = "Scan with your phone. It must be on the same Wi-Fi.";
        text(f, c, Face::SerifItalic, 36.0, 112.0, 152.0, 52.0, s, INK);
    }
    outline(c, Rect::new(112, 234, 1180, 620), 5, INK);
    outline(c, Rect::new(126, 248, 1152, 592), 2, INK);
    stamp(c, 1016.0, 278.0);
    card(f, c, &mut hits, &d.card);
    let s = "Books can be sent only while this page is open.";
    text(f, c, Face::Sans, 27.0, 112.0, 872.0, 40.0, s, SECOND);

    let got = d
        .items
        .iter()
        .filter(|i| matches!(i.what, What::Arrived(_)))
        .count();
    let coming = d.items.iter().any(|i| matches!(i.what, What::Receiving(_)));
    let head = match (got, coming) {
        (1.., _) => "Just arrived",
        (0, true) => "Arriving",
        _ => "Nothing yet",
    };
    text(f, c, Face::SerifBold, 52.0, 112.0, 950.0, 70.0, head, INK);
    let right = match (d.items.len().saturating_sub(SHOWN), got) {
        (0, 0) => String::new(),
        (0, 1) => "1 book".to_string(),
        (0, n) => format!("{n} books"),
        (more, _) => format!("and {more} more in All books"),
    };
    text_right(f, c, Face::Sans, 29.0, 1292.0, 958.0, 60.0, &right, INK);
    if d.items.is_empty() {
        let s = "Each book you send lands on the table below. Tap it to start reading.";
        text::block(
            f,
            c,
            Face::Serif,
            36.0,
            112.0,
            1036.0,
            54.0,
            900.0,
            3,
            s,
            INK,
        );
    }
    let shown = &d.items[..d.items.len().min(SHOWN)];
    let mut y = BASE - shown.len() as i32 * 108;
    for it in shown {
        let title = match &it.what {
            What::Arrived(b) => &b.title,
            _ => &it.name,
        };
        let k = seed(title);
        let w = 1040 + (k % 5) as i32 * 38;
        let r = Rect::new(702 - w / 2 + ((k % 7) as i32 - 3) * 8, y, w, 108);
        y += 108;
        match &it.what {
            What::Arrived(b) => {
                spine(f, c, r, b, "Tap to read");
                hits.add(r, All::Open(b.rel.clone()));
            }
            What::Refused(why) => {
                block(c, r, PAPER);
                dashed(c, r, 5.0, 18.0, 12.0, INK);
                label(f, c, r, &it.name, why, INK);
            }
            What::Receiving(p) => receiving(f, c, r, &it.name, *p),
        }
    }
    bottom_bar(f, c, &mut hits, Some(Screen::Add));
    Drawn { canvas, hits }
}

/// A book on its way: black as far as it has come.
fn receiving(f: &mut Fonts, c: &mut Canvas, r: Rect, name: &str, p: u8) {
    let s = format!("{p}%");
    let mut dark = Canvas::new(c.width, r.h as u32);
    let own = Rect::new(r.x, 0, r.w, r.h);
    block(&mut dark, own, INK);
    label(f, &mut dark, own, name, &s, PAPER);
    block(c, r, PAPER);
    label(f, c, r, name, &s, INK);
    let done = r.w * i32::from(p.min(100)) / 100;
    let w = c.width as usize;
    let (x0, x1) = (r.x as usize, (r.x + done) as usize);
    for row in 0..r.h as usize {
        let to = (r.y as usize + row) * w;
        c.pixels[to + x0..to + x1].copy_from_slice(&dark.pixels[row * w + x0..row * w + x1]);
    }
    let (x, y) = (r.x as f32 + 2.5, r.y as f32 + 2.5);
    let p = Path::rounded(x, y, r.w as f32 - 5.0, r.h as f32 - 5.0, 7.0);
    stroke(c, &p, Stroke::round(5.0), INK);
}

fn label(f: &mut Fonts, c: &mut Canvas, r: Rect, name: &str, right: &str, ink: u8) {
    let cy = r.y as f32 + r.h as f32 / 2.0;
    let right = cut(f, Face::Sans, 29.0, right, 560.0);
    let end = r.right() as f32 - 60.0;
    text_right(f, c, Face::Sans, 29.0, end, cy - 30.0, 60.0, &right, ink);
    let w = r.w as f32 - 164.0 - measure(f, Face::Sans, 29.0, &right);
    let name = cut(f, Face::SerifBold, 38.0, name, w);
    text_mid(
        f,
        c,
        Face::SerifBold,
        38.0,
        r.x as f32 + 74.0,
        cy,
        &name,
        ink,
    );
}

fn card(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, card: &Card) {
    let (head, body, again) = match card {
        Card::Open { url, address, code } => {
            qr::draw(c, url, QR_X, QR_Y, QR_PX);
            block(c, Rect::new(706, 282, 2, 526), INK);
            let code = format!("Code {code}");
            let rows = [
                ("On your phone, open", 34.0, 500.0),
                (address.as_str(), 44.0, 602.0),
                (code.as_str(), 44.0, 704.0),
            ];
            for (s, px, y) in rows {
                one(f, c, Face::Serif, px, 750.0, y, 82.0, 500.0, s, INK);
                block(c, Rect::new(750, y as i32 + 84, 500, 2), 0x55);
            }
            return;
        }
        Card::Starting => ("Getting ready…", "This takes a few seconds.", ""),
        Card::NoWifi => (
            "No Wi-Fi",
            "Turn it on in reMarkable’s own settings, then come back.",
            "Try again",
        ),
        Card::NoSpace => (
            "No space left",
            "Remove something from the tablet, then try again. Books that arrived are safe.",
            "Try again",
        ),
        Card::Closed => (
            "This page went to sleep",
            "Nothing came for 10 minutes, so Folio stopped listening. Books that arrived are safe.",
            "Open again",
        ),
        Card::Failed(why) => ("Something went wrong", why.as_str(), "Try again"),
    };
    let y = if again.is_empty() { 440.0 } else { 350.0 };
    text(f, c, Face::SerifBold, 56.0, 176.0, y, 74.0, head, INK);
    let n = text::block(
        f,
        c,
        Face::Serif,
        37.0,
        176.0,
        y + 86.0,
        56.0,
        780.0,
        4,
        body,
        INK,
    );
    if !again.is_empty() {
        let y = y as i32 + 126 + n as i32 * 56;
        let b = Button::new(again).icon(Icon::Again).main();
        hits.add(b.draw(f, c, 176, y), All::Add(Act::Retry));
    }
}

/// The postage stamp with the open book.
fn stamp(c: &mut Canvas, x: f32, y: f32) {
    let teeth = |n: usize, a: i32, b: i32| {
        format!("l{} {}a6 6 0 0 0 {} {}", 4 * a, 4 * b, 12 * a, 12 * b).repeat(n)
            + &format!("l{} {}", 4 * a, 4 * b)
    };
    let edge = format!(
        "M3 3{}{}{}{}z",
        teeth(14, 1, 0),
        teeth(11, 0, 1),
        teeth(14, -1, 0),
        teeth(11, 0, -1)
    );
    let at = At::new(1.0, x, y);
    let mut shape = |d: &str, ink: Option<u8>, line: f32| {
        let p = Path::parse(d, at);
        if let Some(v) = ink {
            fill(c, &p, v);
        }
        if line > 0.0 {
            stroke(c, &p, Stroke::round(line), INK);
        }
    };
    shape(&edge, Some(PAPER), 3.0);
    shape("M22 22H212V164H22Z", Some(0xdd), 2.0);
    shape("M36 58H198V146H126Q117 151 108 146H36Z", Some(0x22), 3.0);
    shape("M42 54H192V140H126L117 145 108 140H42Z", Some(PAPER), 3.0);
    let leaves = "M117 62Q86 44 50 52V132Q86 124 117 138Q148 124 184 132V52Q148 44 117 62Z";
    shape(leaves, Some(PAPER), 3.0);
    shape("M117 62V138", None, 3.0);
    let text = "M62 72h40M62 86h40M62 100h40M132 72h40M132 86h40M132 100h40";
    shape(text, None, 4.0);
    debug_assert!(x + 234.0 < W as f32);
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    fn open() -> Card {
        Card::Open {
            url: "http://192.0.2.24:8080/#4821".into(),
            address: "192.0.2.24:8080".into(),
            code: "4821".into(),
        }
    }

    fn arrived(i: usize) -> Item {
        Item {
            name: format!("{i}.epub"),
            what: What::Arrived(BookFace {
                rel: format!("{i}.epub"),
                title: ["Heidi", "ईदगाह"][i % 2].into(),
                author: String::new(),
                image: None,
            }),
        }
    }

    #[test]
    fn only_arrived_books_can_be_tapped() {
        let mut f = Fonts::new();
        let mut items: Vec<Item> = (0..2).map(arrived).collect();
        items.push(Item {
            name: "damaged.epub".into(),
            what: What::Refused("This file is damaged or locked".into()),
        });
        items.push(Item {
            name: "Heidi.epub".into(),
            what: What::Receiving(60),
        });
        let out = draw(
            &mut f,
            &AddData {
                card: open(),
                items,
            },
        );
        assert_hits(&out.hits);
        // Two books and the bar.
        assert_eq!(out.hits.0.len(), 5);
    }

    #[test]
    fn a_card_that_stopped_offers_to_open_again() {
        let mut f = Fonts::new();
        for card in [
            Card::NoWifi,
            Card::NoSpace,
            Card::Closed,
            Card::Failed("The port is in use".into()),
        ] {
            let items = (0..7).map(arrived).collect();
            let out = draw(&mut f, &AddData { card, items });
            assert_hits(&out.hits);
            assert!(out.hits.of(&All::Add(Act::Retry)).is_some());
        }
        let out = draw(&mut f, &AddData::default());
        assert!(out.hits.of(&All::Add(Act::Retry)).is_none());
    }
}

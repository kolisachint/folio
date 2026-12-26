//! Add books: the postcard with the QR code and the address, and the books
//! that just arrived, lying on the table.

use folio_layout::{Canvas, Face, Fonts};

use super::covers::BookFace;
use super::{bottom_bar, Act as All, Drawn, Hits, Rect, Screen};
use crate::art::{card_frame, draw_arrival, lay_arrivals, stamp, Arrival};
use crate::kit::text::{self, one, text, text_right};
use crate::kit::{self, block, qr, Button, Icon, INK, SECOND};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// "Try again", "Open again".
    Retry,
    TurnOnWifi,
}

/// What the card shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Card {
    #[default]
    Starting,
    /// Waiting for Wi-Fi to come up.
    Waking,
    Open {
        url: String,
        address: String,
        code: String,
    },
    NoWifi,
    /// The owner had it off: Folio asks before it turns it on.
    WifiOff,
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

impl Item {
    fn arrival(&self) -> Arrival<'_> {
        let name = self.name.as_str();
        match &self.what {
            What::Arrived(b) => Arrival::Here(b.noted("Tap to read")),
            What::Receiving(p) => Arrival::Coming {
                name,
                percent: u32::from(*p),
            },
            What::Refused(why) => Arrival::Refused { name, why },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AddData {
    pub card: Card,
    /// Newest first; at most [`SHOWN`] are drawn.
    pub items: Vec<Item>,
}

impl AddData {
    fn pile(&self) -> Vec<Arrival<'_>> {
        self.items.iter().take(SHOWN).map(Item::arrival).collect()
    }

    /// Where the newest one lies.
    pub fn top(&self) -> Option<Rect> {
        lay_arrivals(&self.pile()).first().copied()
    }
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
    card_frame(c, Rect::new(112, 234, 1180, 620));
    stamp(c, 1016, 278);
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
    text_right(f, c, Face::Sans, 29.0, 1292.0, 964.0, 60.0, &right, INK);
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
    let shown = d.pile();
    for ((a, r), it) in shown.iter().zip(lay_arrivals(&shown)).zip(&d.items) {
        draw_arrival(c, f, a, r);
        if let What::Arrived(b) = &it.what {
            hits.add(r, All::Open(b.rel.clone()));
        }
    }
    bottom_bar(f, c, &mut hits, Some(Screen::Add));
    Drawn { canvas, hits }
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
        Card::Waking => ("Getting ready…", "Turning Wi-Fi on…", ""),
        Card::WifiOff => (
            "Wi-Fi is off",
            "Folio can turn it on while this page is open.",
            "Turn on Wi-Fi",
        ),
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
        let act = match card {
            Card::WifiOff => Act::TurnOnWifi,
            _ => Act::Retry,
        };
        hits.add(b.draw(f, c, 176, y), All::Add(act));
    }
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
                ..Default::default()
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
        assert_eq!(out.hits.0.len(), 6);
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
        for (card, asks) in [(Card::Waking, false), (Card::WifiOff, true)] {
            let items = Vec::new();
            let out = draw(&mut f, &AddData { card, items });
            assert_hits(&out.hits);
            assert_eq!(out.hits.of(&All::Add(Act::TurnOnWifi)).is_some(), asks);
            assert!(out.hits.of(&All::Add(Act::Retry)).is_none());
        }
    }
}

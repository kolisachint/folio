//! Export: what goes into the PDF, a look at its pages, and the way to the
//! phone.

use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::add::Card;
use super::{bottom_bar, Act as All, Drawn, Hits, Rect};
use crate::kit::shapes::{dashed, outline};
use crate::kit::text::{self, measure, one, text, text_centre};
use crate::kit::{self, block, icon, qr, seg, Button, Icon, INK, RULE, SECOND};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Back to the worksheet.
    Back,
    AnswersOnly(bool),
    /// "Gray, so the writing stands out".
    GrayPrint(bool),
    /// "Try again" when the phone cannot reach the tablet.
    Retry,
    TurnOnWifi,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExportData {
    pub answers_only: bool,
    pub gray_print: bool,
    /// Up to five pages with their names; `more` are not shown. A page that
    /// is not drawn yet is white.
    pub pages: Vec<(Option<GrayImage>, String)>,
    pub more: usize,
    /// The address, as on Add books.
    pub card: Card,
    /// The page being made, and how many there are.
    pub progress: Option<(usize, usize)>,
    pub sent: bool,
}

/// Largest size of a small page.
pub const THUMB: (i32, i32) = (226, 320);

pub fn draw(f: &mut Fonts, d: &ExportData) -> Drawn {
    let mut canvas = kit::page();
    let c = &mut canvas;
    let mut hits = Hits::new();
    let r = Button::new("Worksheet").icon(Icon::Left).draw(f, c, 80, 44);
    hits.add(r, All::Export(Act::Back));
    let x = r.right() as f32 + 30.0;
    text(f, c, Face::SerifBold, 60.0, x, 46.0, 100.0, "Export", INK);

    let row = |f: &mut Fonts, c: &mut Canvas, y: i32, label: &str, items: [&str; 2], on: bool| {
        text(f, c, Face::Sans, 30.0, 80.0, y as f32, 114.0, label, INK);
        block(c, Rect::new(80, y + 114, 1244, 2), RULE);
        seg(
            f,
            c,
            316,
            y + 4,
            &items.map(|s| (s, Face::Sans)),
            Some(usize::from(on)),
            false,
        )
    };
    let items = ["Questions and answers", "Answer pages only"];
    for (i, r) in row(f, c, 180, "Pages", items, d.answers_only)
        .into_iter()
        .enumerate()
    {
        hits.add(r, All::Export(Act::AnswersOnly(i == 1)));
    }
    let items = ["Black", "Gray, so the writing stands out"];
    for (i, r) in row(f, c, 296, "Printed text", items, d.gray_print)
        .into_iter()
        .enumerate()
    {
        hits.add(r, All::Export(Act::GrayPrint(i == 1)));
    }
    // All as high as the highest, so that nothing moves when they appear.
    let (w, most) = THUMB;
    let sizes = d.pages.iter().filter_map(|p| p.0.as_ref());
    let h = sizes.map(|i| i.h as i32).max().unwrap_or(293).min(most);
    let at = |i: usize| Rect::new(80 + (i as f32 * (w as f32 + 28.5)) as i32, 462, w, h);
    for (i, (img, name)) in d.pages.iter().enumerate() {
        let r = at(i);
        outline(c, r.grow(3), 3, INK);
        if let Some(img) = img {
            paste(c, r, img);
        }
        let cx = r.x as f32 + w as f32 / 2.0;
        text_centre(
            f,
            c,
            Face::Sans,
            27.0,
            cx,
            (r.bottom() + 6) as f32,
            50.0,
            name,
            INK,
        );
    }
    if d.more > 0 {
        let r = at(d.pages.len());
        dashed(c, r, 3.0, 9.0, 9.0, INK);
        let cx = r.x as f32 + w as f32 / 2.0;
        let s = format!("{} more", d.more);
        text_centre(
            f,
            c,
            Face::SansBold,
            34.0,
            cx,
            r.y as f32,
            h as f32,
            &s,
            INK,
        );
    }
    if d.pages.is_empty() {
        let s = "There are no answer pages yet. Choose “Questions and answers”.";
        text::block(
            f,
            c,
            Face::Serif,
            36.0,
            80.0,
            462.0,
            54.0,
            1244.0,
            2,
            s,
            INK,
        );
    }
    outline(c, Rect::new(80, 880, 1244, 620), 5, INK);
    outline(c, Rect::new(94, 894, 1216, 592), 2, INK);
    phone(f, c, &mut hits, d);
    let s = match d.card {
        // There is no PDF.
        Card::NoSpace | Card::Failed(_) => "The worksheet you were sent stays as it was, so it can be used again.",
        _ => "The PDF is also in the exported folder, for a USB cable. The worksheet you were sent stays as it was, so it can be used again.",
    };
    note(f, c, s, "exported");
    bottom_bar(f, c, &mut hits, None);
    Drawn { canvas, hits }
}

fn phone(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, d: &ExportData) {
    if d.pages.is_empty() {
        return;
    }
    let Card::Open { url, address, code } = &d.card else {
        let at = d.progress.map(|(n, all)| format!("Page {n} of {all}."));
        let (head, body) = match &d.card {
            Card::Starting => (
                "Getting ready…",
                at.as_deref().unwrap_or("This takes a few seconds."),
            ),
            Card::Waking => ("Getting ready…", "Turning Wi-Fi on…"),
            Card::WifiOff => (
                "Wi-Fi is off",
                "Folio can turn it on while this page is open.",
            ),
            Card::NoWifi => (
                "No Wi-Fi",
                "Turn it on in reMarkable’s own settings, then come back.",
            ),
            Card::Failed(why) => ("Something went wrong", why.as_str()),
            _ => (
                "This page went to sleep",
                "Nothing came for 10 minutes, so Folio stopped listening.",
            ),
        };
        text(f, c, Face::SerifBold, 56.0, 176.0, 990.0, 74.0, head, INK);
        let n = text::block(
            f,
            c,
            Face::Serif,
            37.0,
            176.0,
            1076.0,
            56.0,
            980.0,
            3,
            body,
            INK,
        );
        if !matches!(d.card, Card::Starting | Card::Waking) {
            let (label, act) = match d.card {
                Card::WifiOff => ("Turn on Wi-Fi", Act::TurnOnWifi),
                _ => ("Try again", Act::Retry),
            };
            let b = Button::new(label).icon(Icon::Again).main();
            let r = b.draw(f, c, 176, 1116 + n as i32 * 56);
            hits.add(r, All::Export(act));
        }
        return;
    };
    qr::draw(c, url, 158, 959, 462);
    let (x, w) = (680.0, 590.0);
    if d.sent {
        icon(c, Icon::Check, x, 940.0, 120.0, INK);
        text(
            f,
            c,
            Face::SerifBold,
            52.0,
            x,
            1080.0,
            68.0,
            "It is on your phone",
            INK,
        );
        let s = "Share it or print it from there. Scan again to send it to another phone.";
        text::block(f, c, Face::Serif, 34.0, x, 1164.0, 52.0, w, 4, s, INK);
        return;
    }
    text(
        f,
        c,
        Face::SerifBold,
        46.0,
        x,
        940.0,
        62.0,
        "Scan with your phone",
        INK,
    );
    let s = "The finished PDF opens there. Share it or print it.";
    let n = text::block(f, c, Face::Serif, 33.0, x, 1012.0, 50.0, w, 3, s, INK);
    let mut y = 1012.0 + n as f32 * 50.0 + 24.0;
    text(
        f,
        c,
        Face::Sans,
        27.0,
        x,
        y,
        42.0,
        "Without the camera, open",
        SECOND,
    );
    y += 42.0;
    for s in [address.clone(), format!("Code {code}")] {
        one(f, c, Face::Serif, 40.0, x, y, 78.0, w, &s, INK);
        block(c, Rect::new(x as i32, y as i32 + 78, w as i32, 2), 0x55);
        y += 80.0;
    }
    let s = "Phone and tablet must be on the same Wi-Fi.";
    text::block(f, c, Face::Sans, 27.0, x, y + 20.0, 42.0, w, 2, s, SECOND);
}

/// The note under the card, with one word of it in bold.
fn note(f: &mut Fonts, c: &mut Canvas, s: &str, bold: &str) {
    let (mut x, mut y) = (80.0, 1530.0);
    let space = measure(f, Face::Serif, 33.0, " ");
    for word in s.split(' ') {
        let face = match word == bold {
            true => Face::SerifBold,
            false => Face::Serif,
        };
        let w = measure(f, face, 33.0, word);
        if x > 80.0 && x + w > 1324.0 {
            (x, y) = (80.0, y + 52.0);
        }
        text(f, c, face, 33.0, x, y, 52.0, word, INK);
        x += w + space;
    }
}

fn paste(c: &mut Canvas, r: Rect, img: &GrayImage) {
    let n = img.w.min(r.w as u32) as usize;
    let r = Rect::new(r.x + (r.w - n as i32) / 2, r.y, r.w, r.h);
    for y in 0..img.h.min(r.h as u32) as usize {
        let from = y * img.w as usize;
        let to = (r.y as usize + y) * c.width as usize + r.x as usize;
        c.pixels[to..to + n].copy_from_slice(&img.pixels[from..from + n]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    #[test]
    fn every_state_draws() {
        let mut f = Fonts::new();
        let open = Card::Open {
            url: "http://192.0.2.24:8080/out#4821".into(),
            address: "192.0.2.24:8080/out".into(),
            code: "4821".into(),
        };
        let img = GrayImage {
            w: 226,
            h: 293,
            pixels: vec![200; 226 * 293],
        };
        for (card, sent) in [
            (open.clone(), false),
            (open, true),
            (Card::NoWifi, false),
            (Card::WifiOff, false),
            (Card::Waking, false),
        ] {
            let retry = card == Card::NoWifi;
            let asks = card == Card::WifiOff;
            let d = ExportData {
                pages: vec![(Some(img.clone()), "Question 1".into()); 4],
                more: 3,
                card,
                sent,
                ..Default::default()
            };
            let out = draw(&mut f, &d);
            assert_hits(&out.hits);
            assert_eq!(out.hits.of(&All::Export(Act::Retry)).is_some(), retry);
            assert_eq!(out.hits.of(&All::Export(Act::TurnOnWifi)).is_some(), asks);
        }
        assert_hits(&draw(&mut f, &ExportData::default()).hits);
    }
}

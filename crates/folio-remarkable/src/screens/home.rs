//! Home: the book you are reading, large, and up to five others in a pile.

use folio_layout::{Face, Fonts};

use super::covers::{cover, pile, sky, spine, BookFace, Tod};
use super::{bottom_bar, Act, Drawn, Hits, Rect, Screen};
use crate::kit::shapes::{dashed, leaves};
use crate::kit::text::{self, one, text};
use crate::kit::{self, icon, Button, Icon, INK, SECOND, W};

/// Where the pile stands: the top of the bottom bar.
pub const BASE: i32 = 1736;
/// Books in the pile.
pub const OTHERS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    New,
    /// The place, as read: "Chapter Seven · page 41 / 84".
    Reading(String),
    Finished,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lead {
    pub book: BookFace,
    pub state: State,
    pub share: f32,
    /// A PDF with writing on it: "Continue writing".
    pub written: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Other {
    pub book: BookFace,
    /// 0 (a story) to 4 (a thick novel).
    pub thick: f32,
    /// Arrived and not opened yet: "New".
    pub fresh: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeData {
    /// "Thursday 24 December".
    pub date: String,
    /// Percent; `None` when it cannot be read.
    pub battery: Option<u8>,
    pub tod: Tod,
    /// `None`: no books yet.
    pub lead: Option<Lead>,
    pub others: Vec<Other>,
}

pub fn draw(f: &mut Fonts, d: &HomeData) -> Drawn {
    let mut c = kit::page();
    let mut hits = Hits::new();
    let top = match d.lead {
        Some(_) => d.date.as_str(),
        None => "Welcome to Folio",
    };
    text(f, &mut c, Face::Sans, 29.0, 64.0, 52.0, 44.0, top, SECOND);
    if let (Some(n), Some(_)) = (d.battery, &d.lead) {
        let s = format!("Battery {n}%");
        text(f, &mut c, Face::Sans, 29.0, 64.0, 96.0, 44.0, &s, SECOND);
    }
    let close = Button::new("Close Folio").icon(Icon::Exit).quiet();
    hits.add(close.draw_right(f, &mut c, W - 44, 36), Act::CloseFolio);
    match &d.lead {
        Some(lead) => table(f, &mut c, &mut hits, d, lead),
        None => first_run(f, &mut c, &mut hits, d.tod),
    }
    bottom_bar(f, &mut c, &mut hits, Some(Screen::Home));
    Drawn { canvas: c, hits }
}

fn table(f: &mut Fonts, c: &mut folio_layout::Canvas, hits: &mut Hits, d: &HomeData, lead: &Lead) {
    let lying: Vec<(&str, f32)> = d
        .others
        .iter()
        .take(OTHERS)
        .map(|o| (o.book.title.as_str(), o.thick))
        .collect();
    let places = pile(&lying, BASE, 540.0);
    let many = places.len() > 2;
    let top = places.first().map_or(BASE, |r| r.y);
    let h = (top - if many { 486 } else { 600 }).clamp(640, 960);
    let w = (h as f32 / 1.4).round() as i32;
    let r = Rect::new(if many { 150 } else { 110 }, top - h, w, h);
    let tx = r.right() + 64;
    let tw = W - 64 - tx;
    let cx = r.x + w * 44 / 100;
    sky(c, cx, r.y + 34, 330.min(r.y - 130).min(tx - cx - 24), d.tod);
    let rel = lead.book.rel.clone();
    let act = match lead.state {
        State::Finished => Act::Restart(rel.clone()),
        _ => Act::Open(rel.clone()),
    };
    cover(f, c, r, &lead.book);
    hits.book(r, Act::Open(rel.clone()), &rel);

    // Title in the largest size that fits, and the author.
    let deva = folio_layout::fonts::has_devanagari(&lead.book.title);
    let (sizes, max, k): (&[f32], usize, f32) = if deva {
        (&[88.0, 80.0, 70.0, 60.0, 52.0], 3, 1.34)
    } else {
        (&[70.0, 64.0, 58.0, 52.0, 47.0], 4, 1.1)
    };
    let (px, ls) = text::fit_size(f, Face::SerifBold, sizes, &lead.book.title, tw as f32, max);
    let mut y = r.y as f32 + 6.0;
    for l in &ls {
        text(f, c, Face::SerifBold, px, tx as f32, y, px * k, l, INK);
        y += px * k;
    }
    let (x, w) = (tx as f32, tw as f32);
    let author = &lead.book.author;
    one(
        f,
        c,
        Face::SerifItalic,
        36.0,
        x,
        y + 10.0,
        56.0,
        w,
        author,
        INK,
    );

    let y = r.bottom() - 276;
    let (place, share, label) = match &lead.state {
        State::Finished => ("Finished", 1.0, "Read again"),
        State::New => ("New", lead.share, "Start reading"),
        State::Reading(s) if lead.written => (s.as_str(), lead.share, "Continue writing"),
        State::Reading(s) => (s.as_str(), lead.share, "Continue"),
    };
    one(f, c, Face::Sans, 28.0, x, y as f32, 42.0, w, place, INK);
    leaves(c, tx, y + 58, tw, share);
    let go = Button::new(label).main().high(116).px(36.0).wide(tw);
    hits.add(go.draw(f, c, tx, y + 136), act);

    for (o, r) in d.others.iter().zip(&places) {
        spine(f, c, *r, &o.book, if o.fresh { "New" } else { "" });
        hits.book(*r, Act::Open(o.book.rel.clone()), &o.book.rel);
    }
    if places.is_empty() {
        let s = "Your other books will lie here in a pile.";
        let y = r.y as f32 - 150.0;
        text::block(f, c, Face::Serif, 32.0, x, y, 46.0, w, 3, s, INK);
    }
}

fn first_run(f: &mut Fonts, c: &mut folio_layout::Canvas, hits: &mut Hits, tod: Tod) {
    sky(c, 426, 994, 300, tod);
    let r = Rect::new(164, 1016, 516, 720);
    kit::block(c, r, kit::PAPER);
    dashed(c, r.grow(-1), 6.0, 22.0, 16.0, INK);
    icon(c, Icon::Plus, 346.0, 1296.0, 154.0, INK);
    let x = 760.0;
    let s = "Your first book goes here";
    let n = text::block(
        f,
        c,
        Face::SerifBold,
        80.0,
        x,
        600.0,
        92.0,
        590.0,
        3,
        s,
        INK,
    );
    let mut y = 600.0 + n as f32 * 92.0 + 30.0;
    let s = "Send it from your phone over Wi-Fi. Folio reads EPUB, PDF, Markdown and text files.";
    let n = text::block(f, c, Face::Serif, 36.0, x, y, 54.0, 590.0, 5, s, INK);
    y += n as f32 * 54.0 + 44.0;
    let add = Button::new("Add books").icon(Icon::Plus).main();
    hits.add(add.draw(f, c, 760, y as i32), Act::Go(Screen::Add));
    y += 104.0 + 70.0;
    kit::block(c, Rect::new(760, y as i32, 590, 4), INK);
    y += 32.0;
    let s = "Or copy files into the books folder with a USB cable. Then come back here.";
    let n = text::block(f, c, Face::Serif, 32.0, x, y, 48.0, 590.0, 4, s, INK);
    y += n as f32 * 48.0 + 28.0;
    let look = Button::new("Look again").icon(Icon::Again);
    hits.add(look.draw(f, c, 760, y as i32), Act::Go(Screen::Home));
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    fn book(t: &str) -> BookFace {
        BookFace {
            rel: format!("{t}.epub"),
            title: t.into(),
            author: "Lewis Carroll".into(),
            image: None,
        }
    }

    #[test]
    fn every_book_on_the_table_can_be_tapped() {
        let mut f = Fonts::new();
        for n in 0..=5 {
            for state in [
                State::New,
                State::Finished,
                State::Reading("page 3 / 9".into()),
            ] {
                let d = HomeData {
                    lead: Some(Lead {
                        book: book("Alice’s Adventures in Wonderland"),
                        state: state.clone(),
                        share: 0.4,
                        written: false,
                    }),
                    others: (0..n)
                        .map(|i| Other {
                            book: book(["Emma", "ईदगाह", "Tides", "मनू बाबा", "Time"][i]),
                            thick: i as f32,
                            fresh: i == 0,
                        })
                        .collect(),
                    ..Default::default()
                };
                let out = draw(&mut f, &d);
                assert_hits(&out.hits);
                assert_eq!(
                    out.hits.0.iter().filter(|h| h.hold.is_some()).count(),
                    n + 1
                );
                let again = Act::Restart("Alice’s Adventures in Wonderland.epub".into());
                assert_eq!(out.hits.of(&again).is_some(), state == State::Finished);
            }
        }
    }

    #[test]
    fn without_books_it_says_how_to_add_one() {
        let out = draw(&mut Fonts::new(), &HomeData::default());
        assert_hits(&out.hits);
        // The button and the place in the bar.
        let adds = out.hits.0.iter().filter(|h| h.act == Act::Go(Screen::Add));
        assert_eq!(adds.count(), 2);
    }
}

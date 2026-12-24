//! Home: the book you are reading, large, and up to five others in a pile.

use folio_layout::{Canvas, Face, Fonts};

use super::covers::BookFace;
use super::{bottom_bar, Act, Drawn, Hits, Rect, Screen};
use crate::art::{
    first_book_card, home_geo, home_scene, ArtBook, DayPart, FIRST_CARD, FIRST_SKY, PILE_MAX,
};
use crate::kit::shapes::leaves;
use crate::kit::text::{self, one, text};
use crate::kit::{self, Button, Icon, INK, SECOND, W};

/// Books in the pile.
pub const OTHERS: usize = PILE_MAX;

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
    /// Arrived and not opened yet: "New".
    pub fresh: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeData {
    /// "Thursday 24 December".
    pub date: String,
    /// Percent; `None` when it cannot be read.
    pub battery: Option<u8>,
    pub tod: DayPart,
    /// How far the sky has risen, up to 1.
    pub sky: f32,
    /// `None`: no books yet.
    pub lead: Option<Lead>,
    pub others: Vec<Other>,
}

impl HomeData {
    fn pile(&self) -> Vec<ArtBook<'_>> {
        let l = self.others.iter().take(OTHERS);
        l.map(|o| match o.fresh {
            true => o.book.noted("New"),
            false => o.book.art(),
        })
        .collect()
    }
}

/// Where the sky is, to draw it alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    /// Centre and radius.
    pub disc: (f32, f32, f32),
    /// What stands in front of it: the cover, or the empty card.
    pub front: Rect,
    pub part: DayPart,
}

pub fn sky_of(d: &HomeData) -> Sky {
    let (disc, front) = match d.lead {
        Some(_) => {
            let geo = home_geo(&d.pile());
            (geo.sky, geo.cover)
        }
        None => (FIRST_SKY, FIRST_CARD),
    };
    Sky {
        disc,
        front,
        part: d.tod,
    }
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
        None => first_run(f, &mut c, &mut hits, d),
    }
    bottom_bar(f, &mut c, &mut hits, Some(Screen::Home));
    Drawn { canvas: c, hits }
}

fn table(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, d: &HomeData, lead: &Lead) {
    let others = d.pile();
    let geo = home_geo(&others);
    home_scene(c, f, &geo, &lead.book.art(), &others, d.tod, d.sky);
    let (r, tx, tw) = (geo.cover, geo.text_x, geo.text_w);
    let rel = lead.book.rel.clone();
    let act = match lead.state {
        State::Finished => Act::Restart(rel.clone()),
        _ => Act::Open(rel.clone()),
    };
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

    for (o, r) in d.others.iter().zip(&geo.pile) {
        hits.book(*r, Act::Open(o.book.rel.clone()), &o.book.rel);
    }
    if geo.pile.is_empty() {
        let s = "Your other books will lie here in a pile.";
        let y = r.y as f32 - 150.0;
        text::block(f, c, Face::Serif, 32.0, x, y, 46.0, w, 3, s, INK);
    }
}

fn first_run(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, d: &HomeData) {
    first_book_card(c, d.tod, d.sky);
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
    let s = "Send it from your phone over Wi‑Fi. Folio reads EPUB, PDF, Markdown and text files.";
    let n = text::block(f, c, Face::Serif, 36.0, x, y, 54.0, 590.0, 5, s, INK);
    y += n as f32 * 54.0 + 44.0;
    let add = Button::new("Add books").icon(Icon::Plus).main();
    hits.add(add.draw(f, c, 760, y as i32), Act::Go(Screen::Add));
    y += 104.0 + 70.0;
    kit::block(c, Rect::new(760, y as i32, 590, 4), INK);
    y += 32.0;
    let s = "Or copy files into the books folder with a USB cable. Then come back here.";
    y = marked(f, c, x, y, 590.0, s, "books") + 28.0;
    let look = Button::new("Look again").icon(Icon::Again);
    hits.add(look.draw(f, c, 760, y as i32), Act::Go(Screen::Home));
}

/// A paragraph of 32 px, lines of 48, with one word bold. Returns where it
/// ends.
fn marked(f: &mut Fonts, c: &mut Canvas, x: f32, top: f32, w: f32, s: &str, bold: &str) -> f32 {
    let space = f.measure_text(Face::Serif, 32.0, " ");
    let (mut at, mut y) = (0.0, top);
    for word in s.split(' ') {
        let face = if word == bold {
            Face::SerifBold
        } else {
            Face::Serif
        };
        let n = f.measure_text(face, 32.0, word);
        if at > 0.0 && at + n > w {
            (at, y) = (0.0, y + 48.0);
        }
        text(f, c, face, 32.0, x + at, y, 48.0, word, INK);
        at += n + space;
    }
    y + 48.0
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
            thick: 3.0,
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

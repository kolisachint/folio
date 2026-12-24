//! "The End": after the last page of a book.

use folio_layout::{Face, Fonts};

use super::covers::{cover, sky, BookFace, Tod};
use super::{bottom_bar, Act, Drawn, Hits, Rect, Screen, Tab};
use crate::kit::text::{cut, text_centre};
use crate::kit::{self, Button, Icon, INK, SECOND};

#[derive(Debug, Clone, PartialEq)]
pub struct EndData {
    pub book: BookFace,
    /// Hindi or Marathi: "समाप्त".
    pub deva: bool,
    pub highlights: usize,
}

/// "Last page" and "See highlights" are [`super::read::Act`]s.
pub fn draw(f: &mut Fonts, d: &EndData) -> Drawn {
    let mut c = kit::page();
    let mut hits = Hits::new();
    sky(&mut c, 702, 550, 396, Tod::Evening);
    cover(f, &mut c, Rect::new(467, 330, 470, 658), &d.book);
    let s = if d.deva {
        "समाप्त"
    } else {
        "The End"
    };
    text_centre(
        f,
        &mut c,
        Face::SerifBold,
        120.0,
        702.0,
        1060.0,
        150.0,
        s,
        INK,
    );
    let s = cut(f, Face::Serif, 44.0, &d.book.title, 1180.0);
    text_centre(f, &mut c, Face::Serif, 44.0, 702.0, 1216.0, 66.0, &s, INK);
    let s = match d.highlights {
        0 => "You can always come back to it.".to_string(),
        1 => "You kept 1 highlight.".to_string(),
        n => format!("You kept {n} highlights."),
    };
    text_centre(f, &mut c, Face::Sans, 30.0, 702.0, 1292.0, 48.0, &s, SECOND);
    let rel = d.book.rel.clone();
    let third = if d.highlights > 0 {
        (
            Icon::Highlight,
            "See highlights",
            Act::Menu(Tab::Highlights),
        )
    } else {
        (Icon::Books, "All books", Act::Go(Screen::Books))
    };
    let four = [
        (Icon::Left, "Last page", Act::Go(Screen::Read)),
        third,
        (Icon::Again, "Read again", Act::Restart(rel)),
        (Icon::Home, "Choose another", Act::Go(Screen::Home)),
    ];
    for (i, (kind, label, act)) in four.into_iter().enumerate() {
        let i = i as i32;
        let mut b = Button::new(label).icon(kind).wide(436);
        if i == 3 {
            b = b.main();
        }
        hits.add(
            b.draw(f, &mut c, 252 + i % 2 * 464, 1410 + i / 2 * 132),
            act,
        );
    }
    bottom_bar(f, &mut c, &mut hits, None);
    Drawn { canvas: c, hits }
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    #[test]
    fn highlights_take_the_place_of_all_books() {
        for n in [0, 1, 7] {
            let d = EndData {
                book: BookFace {
                    rel: "a.epub".into(),
                    title: "मनू बाबा".into(),
                    ..Default::default()
                },
                deva: true,
                highlights: n,
            };
            let out = draw(&mut Fonts::new(), &d);
            assert_hits(&out.hits);
            assert_eq!(out.hits.of(&Act::Menu(Tab::Highlights)).is_some(), n > 0);
        }
    }
}

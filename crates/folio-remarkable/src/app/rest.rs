//! Rest, "Folio is closed" and The End.

use std::io;

use super::App;
use crate::art::store::END;
use crate::link::Link;
use crate::screens::covers::BookFace;
use crate::screens::{end, rest, Drawn, Hits, Screen};

#[derive(Default)]
pub(super) struct Rest {
    /// The screen to go back to.
    from: Option<Screen>,
}

impl<L: Link> App<L> {
    pub(super) fn enter_rest(&mut self, from: Screen) {
        self.rest.from = Some(from);
        // Folio may have started in a book and not looked at the others.
        if self.lib.entries.is_empty() {
            self.rescan();
        }
        self.lib.want_home(&self.root, &self.state);
    }

    /// A tap while resting: back to where you were.
    pub(super) fn wake(&mut self) -> io::Result<()> {
        match self.rest.from.take() {
            Some(Screen::Rest) | None => self.go(Screen::Home),
            Some(s) => self.go(s),
        }
    }

    pub(super) fn draw_rest(&mut self) -> Drawn {
        let all = self.lib.lead(&self.state).into_iter();
        let all = all.chain(self.lib.others(&self.state));
        let l: Vec<BookFace> = all.map(|i| self.lib.face(i, None)).collect();
        Drawn {
            canvas: rest::rest(&mut self.fonts, &l),
            hits: Hits::new(),
        }
    }

    pub(super) fn draw_closed(&mut self) -> Drawn {
        Drawn {
            canvas: rest::closed(&mut self.fonts),
            hits: Hits::new(),
        }
    }

    /// After the last page: the book is finished.
    pub(super) fn enter_end(&mut self) {
        if let Some(rel) = self.rel() {
            self.state.book_mut(&rel).finished = true;
            self.dirty = true;
            self.save_now();
            if self.lib.entries.is_empty() {
                self.rescan();
            }
            self.lib.want(&self.root, vec![(rel, END)]);
        }
    }

    pub(super) fn draw_end(&mut self) -> Drawn {
        let rel = self.rel().unwrap_or_default();
        let book = match self.lib.index(&rel) {
            Some(i) => self.lib.face(i, Some(END)),
            None => BookFace {
                title: self
                    .text()
                    .map(|r| r.book.title.clone())
                    .unwrap_or_default(),
                rel,
                ..Default::default()
            },
        };
        let d = end::EndData {
            book,
            deva: self.text().is_some_and(|r| r.devanagari()),
            highlights: self.text().map_or(0, |r| r.highlights.highlights.len()),
        };
        end::draw(&mut self.fonts, &d)
    }
}

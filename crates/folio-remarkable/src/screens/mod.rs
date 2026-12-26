//! What every screen and sheet looks like: pure functions from data to a
//! picture and its touch areas. They know nothing about the app; `app/`
//! gathers the data and acts on [`Act`].
//!
//! All sizes are those of the 1404 x 1872 page of the prototype.

use folio_layout::Canvas;

pub use crate::kit::text::{fit_title, title_lines};
pub use crate::kit::Rect;

pub mod add;
pub mod books;
pub mod covers;
pub mod end;
pub mod export;
pub mod games;
pub mod home;
pub mod pdf;
pub mod read;
pub mod rest;
pub mod submenu;
pub mod write;

/// The whole-page screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Books,
    /// The list of games.
    Games,
    /// One game.
    Play,
    Add,
    /// The open book or PDF, also while writing on it.
    Read,
    Export,
    /// "The End".
    End,
    /// The book is resting. A tap goes on.
    Rest,
    /// "Folio is closed": the last picture before Folio quits.
    Closed,
}

/// The five submenus of the reader's bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    /// "Pages" in a PDF.
    Contents,
    Bookmarks,
    Highlights,
    Text,
}

/// What a touch area does. What only one area needs is in that area's
/// own `Act`; the rest is here.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Go(Screen),
    /// Opens a book by its path in `books/`.
    Open(String),
    /// Opens it at its first page.
    Restart(String),
    /// "Rest" in the bar.
    Rest,
    CloseFolio,
    /// Shuts the sheet; the page is as it was.
    Shut,
    /// Opens a submenu, or goes back to the tools when it is open.
    Menu(Tab),
    /// The ribbon: keeps the page, or lets it go.
    Mark,
    Books(books::Act),
    Add(add::Act),
    Read(read::Act),
    Menus(submenu::Act),
    Pdf(pdf::Act),
    Write(write::Act),
    Export(export::Act),
    Games(games::Act),
}

/// A touch area.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub rect: Rect,
    pub act: Act,
    /// What holding a finger there does.
    pub hold: Option<Act>,
}

/// The touch areas of a picture, in the order they were added; the first
/// that holds the finger counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits(pub Vec<Hit>);

impl Hits {
    pub fn iter(&self) -> std::slice::Iter<'_, Hit> {
        self.0.iter()
    }

    pub fn new() -> Hits {
        Hits::default()
    }
    pub fn add(&mut self, rect: Rect, act: Act) {
        self.0.push(Hit {
            rect,
            act,
            hold: None,
        });
    }
    /// A place that may have no button now (Previous on the first page).
    pub fn opt(&mut self, rect: Option<Rect>, act: Act) {
        if let Some(r) = rect {
            self.add(r, act);
        }
    }
    /// A book: a tap opens it, a finger held there asks what to do.
    pub fn book(&mut self, rect: Rect, act: Act, rel: &str) {
        self.0.push(Hit {
            rect,
            act,
            hold: Some(Act::Books(books::Act::Hold(rel.to_string()))),
        });
    }
    pub fn at(&self, x: i32, y: i32) -> Option<&Hit> {
        self.0.iter().find(|h| h.rect.contains(x, y))
    }
    /// The place of an act, for tests and the screenshot walk.
    pub fn of(&self, act: &Act) -> Option<Rect> {
        self.0.iter().find(|h| h.act == *act).map(|h| h.rect)
    }
}

/// A whole page and its touch areas.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub canvas: Canvas,
    pub hits: Hits,
}

/// Adds the four places of the bottom bar.
pub(crate) fn bottom_bar(
    f: &mut folio_layout::Fonts,
    c: &mut Canvas,
    hits: &mut Hits,
    open: Option<Screen>,
) {
    let places = [Screen::Home, Screen::Books, Screen::Games, Screen::Add];
    let on = places.iter().position(|p| Some(*p) == open);
    for (r, p) in crate::kit::bottom_bar(f, c, on).into_iter().zip(places) {
        hits.add(r, Act::Go(p));
    }
}

/// Test helper: every touch area is big enough and on the page, and no two
/// overlap.
#[cfg(test)]
pub fn assert_hits(hits: &Hits) {
    for h in &hits.0 {
        let r = h.rect;
        assert!(r.h >= 72 && r.w >= 72, "too small: {r:?} {:?}", h.act);
        assert!(r.x >= 0 && r.y >= 0, "off the page: {r:?}");
        assert!(
            r.right() <= crate::kit::W && r.bottom() <= crate::kit::H,
            "off the page: {r:?} {:?}",
            h.act
        );
    }
    for (i, a) in hits.0.iter().enumerate() {
        for b in &hits.0[i + 1..] {
            let (p, q) = (a.rect, b.rect);
            let apart =
                p.right() <= q.x || q.right() <= p.x || p.bottom() <= q.y || q.bottom() <= p.y;
            assert!(apart, "overlap: {p:?} {:?}, {q:?} {:?}", a.act, b.act);
        }
    }
}

//! The contract between the app state machine and the v6 views.
//!
//! A view draws a screen into a `Canvas` and records, in a [`Scene`], every
//! rectangle that can be touched and what it does. The app keeps the scene of
//! the frame on screen and looks taps up in it, so the picture and the touch
//! zones can never disagree. The design is
//! `docs/design/prototype/folio-v6.html`; names here follow its `data-a` names.

use std::sync::Arc;

use folio_hal::Rect;
use folio_layout::GrayImage;

use crate::keyboard::Key;

/// Tapping above this line on a bare page opens the reading menu (`TOPZ`).
pub const READ_TOP_ZONE: i32 = 110;
/// The left part of a bare page that goes back, in percent of the width (`LEFTZ`).
pub const READ_LEFT_PCT: i32 = 30;
/// Books and folders on one library page, in both orientations.
pub const TILES_PER_PAGE: usize = 6;
/// Width of the reading menu panel in landscape, border included.
pub const RAIL_W: i32 = 264;
/// Width of a side sheet in landscape, border included (the letters sheet is `RAIL_W`).
pub const SHEET_W: i32 = 430;
/// Height of the bar at the top of the portrait reading menu.
pub const MENU_TOP_H: i32 = 60;

/// What a touch does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Takes the touch and does nothing (the blank part of a sheet or panel).
    Nothing,
    // Library
    /// Open the item at this index of the whole folder listing.
    Tile(usize),
    /// Open the book in the "keep reading" card.
    KeepReading,
    Up,
    /// Turn the screen: portrait to landscape and back.
    Turn,
    Wifi,
    Menu,
    /// The Kids lock button. A tap tells how to unlock; a 3 s hold unlocks.
    Lock,
    LibPrev,
    LibNext,
    /// Leave "move or delete" mode.
    PickOff,
    // Sheets
    /// Close the sheet (also the area beside or above it).
    Close,
    NewFolder,
    /// Start "move or delete" mode.
    PickOn,
    KidsOn,
    KidsOk,
    Exit,
    ItemOpen,
    ItemMove,
    ItemDelete,
    DeleteOk,
    /// Move to the destination at this index of the whole list.
    MoveTo(usize),
    SheetPrev,
    SheetNext,
    Key(Key),
    MakeFolder,
    /// Reading letters: 0 book, 1 clear, 2 kids.
    Font(usize),
    /// Line spacing: true is wide.
    Roomy(bool),
    /// Go to the chapter at this index of the whole contents list.
    Goto(usize),
    // Reading menu
    Books,
    ChapterPrev,
    ChapterNext,
    ReadPrev,
    ReadNext,
    /// The progress slider. The app turns the x position in the hot area's
    /// rectangle into a place in the book.
    Slide,
    Smaller,
    Bigger,
    JumpBack,
    Fit,
    Letters,
    Toc,
    /// The small picture of the whole page, for a zoomed PDF.
    Map,
    TipOff,
    // Everywhere
    Sleep,
    Wake,
    // Get books, and the end of a book
    Done,
    Retry,
    ReadAgain,
}

/// One touchable rectangle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hot {
    pub rect: Rect,
    pub action: Action,
    /// Shown in a bubble while the finger holds an icon ("Hold an icon to see its name").
    pub label: Option<String>,
    /// A greyed-out button still takes the touch, so nothing behind it reacts.
    pub enabled: bool,
}

/// The touchable parts of one frame. Later entries lie on top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scene {
    pub hots: Vec<Hot>,
}

impl Scene {
    pub fn push(&mut self, rect: Rect, action: Action) {
        self.hots.push(Hot {
            rect,
            action,
            label: None,
            enabled: true,
        });
    }

    /// An icon button: `label` is its name.
    pub fn push_icon(&mut self, rect: Rect, action: Action, label: &str, enabled: bool) {
        self.hots.push(Hot {
            rect,
            action,
            label: Some(label.to_string()),
            enabled,
        });
    }

    /// The topmost hot area at a point, enabled or not.
    pub fn at(&self, x: i32, y: i32) -> Option<&Hot> {
        self.hots.iter().rev().find(|h| h.rect.contains(x, y))
    }

    /// The first enabled hot area with this action (for tests).
    pub fn find(&self, action: &Action) -> Option<&Hot> {
        self.hots.iter().find(|h| h.enabled && h.action == *action)
    }
}

/// Clock, battery and Wi-Fi, at the right of the reading menu and under the title elsewhere.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// "7:05", or empty when the clock is unknown.
    pub clock: String,
    /// `None` hides the battery.
    pub battery: Option<u8>,
    pub charging: bool,
    pub wifi: bool,
}

/// The picture on a tile.
#[derive(Debug, Clone, PartialEq)]
pub enum Cover {
    /// A folder: the number of books in it, and up to two of their covers.
    Folder { count: usize, minis: Vec<Cover> },
    /// A real cover, any size; it is scaled to fill the 3:4 frame.
    Image(Arc<GrayImage>),
    /// One of the four drawn covers, 0..=3, for a book with no picture.
    Art(u8),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub title: String,
    pub cover: Cover,
    /// 0 hides the progress bar.
    pub pct: u8,
    pub finished: bool,
}

/// The library.
pub struct HomeView<'a> {
    /// "My Books" at the root, else the folder's name.
    pub title: &'a str,
    pub root: bool,
    /// Replaces the title until the next touch.
    pub toast: Option<&'a str>,
    pub status: &'a Status,
    /// The book in the "keep reading" card.
    pub keep: Option<&'a Tile>,
    /// The tiles of this page only.
    pub tiles: &'a [Tile],
    /// Listing index of `tiles[0]`.
    pub first: usize,
    pub page: usize,
    pub pages: usize,
    /// "Move or delete" mode.
    pub pick: bool,
    pub kids: bool,
}

/// A sheet drawn over the library or the reader.
pub enum SheetView<'a> {
    Menu,
    Item {
        title: &'a str,
    },
    /// All destinations; the sheet shows the ones on `page`.
    Move {
        targets: &'a [String],
        page: usize,
    },
    Delete {
        title: &'a str,
        /// Books inside, for a folder.
        inside: usize,
    },
    Kids,
    /// All chapters; `current` is marked.
    Toc {
        chapters: &'a [String],
        current: Option<usize>,
        page: usize,
    },
    Letters {
        font: usize,
        roomy: bool,
    },
    NewFolder {
        name: &'a str,
        /// The digits and signs page is shown.
        numeric: bool,
        /// Letters are shown, and typed, as capitals.
        upper: bool,
        error: Option<&'a str>,
    },
}

/// The line under a page of text.
pub struct FooterView<'a> {
    /// Reading time left in the chapter. `None` leaves the minutes out (a PDF,
    /// or a page with no words), so the footer never says "0 min".
    pub minutes: Option<u32>,
    /// "12 / 240".
    pub place: &'a str,
    /// Set when the battery is at 10% or less and not charging.
    pub battery_low: Option<u8>,
}

/// The small picture of a whole PDF page with a frame around the part on screen.
pub struct MapView<'a> {
    pub page: &'a GrayImage,
    /// Part on screen: x, y, w, h as fractions (0..=1) of the page.
    pub view: (f32, f32, f32, f32),
}

/// The reading menu.
pub struct ReadMenuView<'a> {
    pub status: &'a Status,
    /// "12 / 240".
    pub place: &'a str,
    pub fraction: f32,
    /// The book has more than one chapter: chapter arrows and contents are shown.
    pub many: bool,
    pub chapter_prev: bool,
    pub chapter_next: bool,
    pub page_prev: bool,
    pub pdf: bool,
    pub smaller: bool,
    pub bigger: bool,
    /// "Back to page 12" while there is a place to go back to.
    pub back: Option<&'a str>,
    /// PDF only: the Full page button is available.
    pub fit: bool,
    pub map: Option<MapView<'a>>,
}

/// The "Get books" screen.
pub enum WifiView<'a> {
    TurningOn,
    NoWifi,
    /// Wi-Fi turned itself off after 3 minutes without activity.
    IdleOff,
    Failed(&'a str),
    Ready {
        url: &'a str,
        /// Books received since the screen opened.
        count: usize,
        /// Newest first; at most two are shown.
        names: &'a [String],
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    #[test]
    fn the_last_pushed_area_wins() {
        let mut s = Scene::default();
        s.push(r(0, 0, 600, 800), Action::Close);
        s.push(r(0, 400, 600, 400), Action::Nothing);
        s.push_icon(r(10, 410, 80, 80), Action::Sleep, "Sleep", true);
        assert_eq!(s.at(20, 420).unwrap().action, Action::Sleep);
        assert_eq!(s.at(300, 700).unwrap().action, Action::Nothing);
        assert_eq!(s.at(300, 100).unwrap().action, Action::Close);
        assert!(s.at(700, 100).is_none());
    }

    #[test]
    fn a_disabled_button_takes_the_touch_but_is_not_found() {
        let mut s = Scene::default();
        s.push(r(0, 0, 600, 800), Action::Nothing);
        s.push_icon(r(0, 0, 80, 80), Action::Bigger, "Bigger", false);
        assert!(!s.at(5, 5).unwrap().enabled);
        assert!(s.find(&Action::Bigger).is_none());
    }
}

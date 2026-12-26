//! Fingers and the pen: from messages to what they mean on the screen.
//!
//! A finger gives a tap, a book held for a moment, a move over the page, a
//! drag along the scrub line or the page edge, or a pinch. While a PDF page
//! is read or written on, its own reader takes the raw messages instead
//! (see `pdf`). The pen marks words in a book and writes on a PDF; on
//! everything else it taps like a finger.

use std::io;
use std::time::{Duration, Instant};

use super::zones::{self, Move};
use super::{App, Sheet};
use crate::gesture::{Gesture, GestureRecognizer, PhaseKind};
use crate::kit::shapes::{edge_share, scrub_share};
use crate::kit::{H, W};
use crate::link::Link;
use crate::proto::{PHASE_CANCEL, PHASE_DOWN, PHASE_UP};
use crate::screens::{books, submenu, Act, Hit, Screen, Tab};

/// A finger resting this long on a book asks what to do with it.
const HOLD: Duration = Duration::from_millis(600);
/// The pen counts as still within this distance.
const PEN_TAP: i32 = 24;

#[derive(Default)]
pub(super) struct Touch {
    gestures: GestureRecognizer,
    /// Where and when the finger went down, until it moves or lifts.
    press: Option<(i32, i32, Instant)>,
    drag: Option<Drag>,
    pub(super) pen_down: Option<(i32, i32)>,
}

/// What a finger that keeps moving holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drag {
    /// The page, or a sheet: it acts when the finger lifts.
    Page,
    /// The scrub line in the tools.
    Scrub,
    /// The page edge.
    Edge,
}

impl Touch {
    pub(super) fn reset(&mut self) {
        *self = Touch::default();
    }
    pub(super) fn is_active(&self) -> bool {
        self.gestures.is_active()
    }
}

impl<L: Link> App<L> {
    /// A place on the real panel as a place on the page.
    fn on_page(&self, x: i32, y: i32) -> (i32, i32) {
        let (w, h) = self.panel;
        (x * W / w.max(1) as i32, y * H / h.max(1) as i32)
    }

    /// One TOUCH message.
    pub fn on_touch(&mut self, phase: i32, id: i32, x: i32, y: i32, ms: i64) -> io::Result<()> {
        self.last_input = Some(self.now());
        // A new finger ends a sweep at once: the clean page, then the
        // finger acts on it. The rest of a gesture already under way
        // (a move, a lift, a cancel) does not cut it short.
        if phase == PHASE_DOWN {
            self.finish_sweep()?;
        }
        let (x, y) = self.on_page(x, y);
        // A finger on the board of a game is the game's.
        if self.play_contact(Some(id), phase, x, y)? {
            return Ok(());
        }
        if self.reading() && self.pdf().is_some() {
            return self.pdf_touch(phase, id, x, y, ms);
        }
        if phase == PHASE_DOWN {
            let first = !self.touch.is_active();
            self.touch.press = first.then(|| (x, y, self.now()));
            match first {
                true => self.press_down(x, y)?,
                false => self.unpress()?,
            }
        } else if phase == PHASE_CANCEL {
            self.touch.press = None;
        } else {
            // A finger held long enough counts even if it lifts before the
            // idle work looks.
            self.poll_hold()?;
        }
        for g in self.touch.gestures.feed(phase, id, x, y, ms) {
            match g {
                Gesture::Tap { x, y, .. } => {
                    self.touch.press = None;
                    self.on_tap(x, y)?;
                }
                Gesture::Drag { from, delta, phase } => self.on_drag(from, delta, phase)?,
                Gesture::Swipe { dx, dy, .. } => {
                    // A swipe is reported in place of the end of its drag.
                    let from = (x - dx, y - dy);
                    self.on_drag(from, (dx, dy), PhaseKind::End)?;
                }
                Gesture::Pinch { scale, phase, .. } => {
                    self.touch.press = None;
                    self.end_float(false)?;
                    self.on_pinch(scale, phase)?;
                }
                Gesture::Cancelled => {
                    self.touch.press = None;
                    self.touch.drag = None;
                    // A pinch under way showed only its size bubble (the
                    // size lands on lift): take the bubble away with
                    // this one redraw, or there is nothing to redraw.
                    let pinched = self.read.pinch.take().is_some();
                    if pinched {
                        self.bubble = None;
                    }
                    self.end_float(false)?;
                    if pinched {
                        self.update_sheet()?;
                    }
                }
            }
        }
        if phase == PHASE_UP {
            self.touch.press = None;
        }
        if matches!(phase, PHASE_UP | PHASE_CANCEL) {
            self.unpress()?;
        }
        Ok(())
    }

    /// Opens the sheet of a book once a finger has rested on it.
    pub(super) fn poll_hold(&mut self) -> io::Result<()> {
        let Some((x, y, at)) = self.touch.press else {
            return Ok(());
        };
        if self.now().saturating_duration_since(at) < HOLD {
            return Ok(());
        }
        self.touch.press = None;
        let Some(act) = self.hit(x, y).and_then(|h| h.hold) else {
            return Ok(());
        };
        // The finger is still down: its lifting means nothing any more.
        self.touch.reset();
        self.act(act)
    }

    /// The touch area under a point: of the sheet when there is one.
    pub(super) fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let hits = match self.sheet {
            Some(_) => &self.sheet_hits,
            None => &self.base_hits,
        };
        hits.at(x, y).cloned()
    }

    /// A tap at a place on the page.
    pub fn on_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        if let Some(h) = self.hit(x, y) {
            self.motion.from = (h.hold.is_some() && self.sheet.is_none()).then_some(h.rect);
            if h.act == Act::Menus(submenu::Act::Scrub) {
                // A tap: no knob step first, the lift's picture is the
                // only one.
                self.note_scrub(scrub_share(x));
                return self.end_float(true);
            }
            return self.act(h.act);
        }
        if self.sheet.is_some() {
            return if y < self.sheet_top {
                self.shut()
            } else {
                Ok(())
            };
        }
        match self.screen {
            Screen::Rest => self.wake(),
            Screen::Read if self.read.tip => Ok(()),
            Screen::Read => match self.pdf().is_some() {
                true => self.pdf_tap(x, y),
                false => self.read_tap(x, y),
            },
            _ => Ok(()),
        }
    }

    fn on_drag(&mut self, from: (i32, i32), by: (i32, i32), phase: PhaseKind) -> io::Result<()> {
        self.unpress()?;
        self.touch.press = None;
        let (x, y) = (from.0 + by.0, from.1 + by.1);
        let what = *self.touch.drag.get_or_insert_with(|| {
            let on_scrub = matches!(self.sheet, Some(Sheet::Tools))
                && self.sheet_hits.at(from.0, from.1).map(|h| &h.act)
                    == Some(&Act::Menus(submenu::Act::Scrub));
            if on_scrub {
                Drag::Scrub
            } else if self.screen == Screen::Read
                && self.sheet.is_none()
                && matches!(self.open, Some(super::OpenBook::Text(_)))
                && !self.read.tip
                && zones::on_edge(from, by)
            {
                Drag::Edge
            } else {
                Drag::Page
            }
        });
        let end = phase == PhaseKind::End;
        if end {
            self.touch.drag = None;
        }
        match what {
            // The last move is noted, not presented: the lift's one
            // picture supersedes a knob step at the same place.
            Drag::Scrub if end => self.note_scrub(scrub_share(x)),
            Drag::Scrub => self.scrub_to(scrub_share(x))?,
            Drag::Edge if end => self.note_scrub(edge_share(y)),
            Drag::Edge => self.scrub_to(edge_share(y))?,
            Drag::Page if end => {
                return match zones::move_of(from, by) {
                    Some(m) => self.on_move(m),
                    None => Ok(()),
                }
            }
            Drag::Page => return Ok(()),
        }
        if end {
            self.end_float(true)?;
        }
        Ok(())
    }

    /// A finger drawn over the screen has lifted.
    pub(super) fn on_move(&mut self, m: Move) -> io::Result<()> {
        let by = if m == Move::Next { 1 } else { -1 };
        match (&self.sheet, m) {
            (Some(_), Move::Down { .. }) => self.shut(),
            (Some(Sheet::Menu(Tab::Contents | Tab::Bookmarks | Tab::Highlights)), Move::Next)
            | (Some(Sheet::Menu(Tab::Contents | Tab::Bookmarks | Tab::Highlights)), Move::Back) => {
                self.menu_act(submenu::Act::Page(by))
            }
            (Some(_), _) => Ok(()),
            (None, Move::Next | Move::Back) if self.screen == Screen::Books => {
                self.books_act(books::Act::Turn(by))
            }
            (None, _) if !self.reading() || self.write.on => Ok(()),
            (None, Move::Next | Move::Back) => self.turn(m == Move::Next),
            (None, Move::Down { top: true }) => self.go(Screen::Home),
            (None, Move::Up { bottom: true }) => self.open_tools(),
            _ => Ok(()),
        }
    }

    /// One turn, in whichever kind of book is open.
    pub(super) fn turn(&mut self, forward: bool) -> io::Result<()> {
        match self.pdf().is_some() {
            true => self.pdf_turn(forward),
            false => self.read_turn(forward),
        }
    }

    // ------------------------------------------------------------------ pen

    /// The small map of the page is under a point, and can be seen.
    fn on_map(&mut self, x: i32, y: i32) -> bool {
        let there = self.pdf().is_some_and(|r| r.map_holds(x, y));
        there && {
            let seen = self.seen_panes();
            self.pdf_parts().is_some_and(|(r, _)| r.panes() == seen)
        }
    }

    /// One PEN message, whole pixels (an older shell, or a test).
    pub fn on_pen(&mut self, phase: i32, x: i32, y: i32, pressure: i32, ms: i32) -> io::Result<()> {
        self.on_pen_sub(phase, x, y, pressure, ms, 0, 0)
    }

    #[allow(clippy::too_many_arguments)] // a wire message's fields, as they arrive
    /// One PEN message. `fx`/`fy` are the place in 1/256 pixel when the
    /// shell sends sub-pixel places (HELLO flag), else 0: the whole
    /// pixels in `x`/`y` are the place then, as they always were.
    pub fn on_pen_sub(
        &mut self,
        phase: i32,
        x: i32,
        y: i32,
        _pressure: i32,
        ms: i32,
        fx: i32,
        fy: i32,
    ) -> io::Result<()> {
        self.last_input = Some(self.now());
        if phase == PHASE_DOWN {
            self.finish_sweep()?;
        }
        let (x, y) = self.on_page(x, y);
        // The sub-pixel place, on the same scaling as `on_page`.
        let sub = (fx != 0 || fy != 0).then(|| {
            let (w, h) = self.panel;
            (
                fx as f32 / 256.0 * W as f32 / w.max(1) as f32,
                fy as f32 / 256.0 * H as f32 / h.max(1) as f32,
            )
        });
        let ms = ms.max(0) as u64;
        // The pen marks what is seen.
        self.settle()?;
        // On the board of a game the pen is a finger.
        if self.play_contact(None, phase, x, y)? {
            self.touch.pen_down = None;
            return Ok(());
        }
        let on_page = self.reading() && self.pdf().is_some_and(|r| !r.is_picture_book());
        if on_page {
            // The bar, the buttons and the map are for tapping; the rest is
            // paper.
            let paper =
                self.touch.pen_down.is_none() && self.hit(x, y).is_none() && !self.on_map(x, y);
            if paper || self.write_pen_busy() {
                return self.write_pen(phase, x, y, ms as i64, sub);
            }
            self.ink_at(x, y);
        } else if self.reading() && self.pdf().is_none() {
            let on_button = !self.pen.is_active() && self.hit(x, y).is_some();
            if self.touch.pen_down.is_none() && !(on_button && phase == PHASE_DOWN) {
                return self.read_pen(phase, x, y, ms);
            }
        }
        if self.pdf().is_some_and(|r| r.is_touched()) {
            // A hand on a PDF page, or a pinch under way.
            self.touch.pen_down = None;
            return Ok(());
        }
        // Elsewhere the pen taps.
        match phase {
            PHASE_DOWN => {
                self.pen.reset();
                self.touch.pen_down = Some((x, y));
                self.press_down(x, y)?;
            }
            PHASE_UP => {
                if let Some((x0, y0)) = self.touch.pen_down.take() {
                    if (x - x0).abs() <= PEN_TAP && (y - y0).abs() <= PEN_TAP {
                        self.on_tap(x0, y0)?;
                    }
                }
                self.unpress()?;
                if on_page {
                    // Its live ink over a button goes.
                    return self.clear_ink();
                }
            }
            PHASE_CANCEL => {
                self.touch.pen_down = None;
                self.unpress()?;
            }
            _ => {}
        }
        Ok(())
    }
}

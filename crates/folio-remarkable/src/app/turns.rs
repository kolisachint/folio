//! How a turned page comes on the panel: turns made faster than the panel
//! can follow, and the Sweep.
//!
//! Quick taps. While a page is being drawn more taps can wait in the
//! socket. A turn with more input waiting behind it is made but not drawn:
//! at most [`MOST_UNDRAWN`] of them, then further turns are dropped, and
//! only the page where they end is drawn. So no tap is lost, and nobody
//! ends up ten pages on.
//!
//! Sweep. A black bar crosses the page and the new page stands behind it:
//! a few small updates in the fast mode, each sent when the panel is done
//! with the one before, and the clean page at the end. Anything else that
//! is drawn ends it.

use std::io;
use std::time::{Duration, Instant};

use folio_layout::Canvas;

use super::App;
use crate::kit::{self, Rect, H, W};
use crate::link::Link;
use crate::proto::{MODE_ANIMATION, MODE_CONTENT, MODE_FULL};
use crate::state::Turn;

const MOST_UNDRAWN: u8 = 2;
/// Steps of the bar over the page, and its width.
const STEPS: i32 = 5;
const BAR: i32 = 14;
/// Turns closer together than this do not sweep.
const QUICK: Duration = Duration::from_millis(900);

#[derive(Default)]
pub(super) struct Turns {
    /// Turns made and not drawn, and whether the page is cleaned when it
    /// is.
    undrawn: u8,
    clean: bool,
    /// Touches that waited behind a turn were aimed at the page before it:
    /// they turn, and touch nothing on the new page.
    rushed: bool,
    last: Option<Instant>,
    sweep: Option<Sweep>,
}

struct Sweep {
    old: Canvas,
    new: Canvas,
    forward: bool,
    step: i32,
    mode: i32,
}

impl Turns {
    /// The page on the panel is not the page the reader is at.
    pub(super) fn behind(&self) -> bool {
        self.undrawn > 0
    }
    /// Everything is drawn.
    pub(super) fn drawn(&mut self) {
        self.undrawn = 0;
        self.clean = false;
        self.sweep = None;
    }
    pub(super) fn sweeping(&self) -> bool {
        self.sweep.is_some()
    }
    pub(super) fn end_sweep(&mut self) {
        self.sweep = None;
    }
    /// No more turns are taken before the page is drawn.
    pub(super) fn full(&self) -> bool {
        self.undrawn >= MOST_UNDRAWN
    }
    pub(super) fn rushed(&self) -> bool {
        self.rushed
    }
    pub(super) fn calm(&mut self) {
        self.rushed = false;
    }
}

impl<L: Link> App<L> {
    /// Brings the page a turn led to on the panel. `clean`: with a full
    /// refresh.
    pub(super) fn show_turn(&mut self, forward: bool, clean: bool) -> io::Result<()> {
        let now = self.now();
        let quick = self
            .turns
            .last
            .replace(now)
            .is_some_and(|t| now.saturating_duration_since(t) < QUICK);
        self.turns.clean |= clean;
        if self.presenter.link.poll_ready() {
            self.turns.undrawn += 1;
            self.turns.rushed = true;
            return Ok(());
        }
        let mode = match self.turns.clean {
            true => MODE_FULL,
            false => MODE_CONTENT,
        };
        let old = self.shown.clone();
        let sweeps = self.state.set.turn == Turn::Sweep && !quick && !self.turns.behind();
        let (true, Some(old)) = (sweeps, old) else {
            self.show(mode)?;
            // Taps that came while it was drawn.
            self.turns.rushed = self.presenter.link.poll_ready();
            return Ok(());
        };
        self.stale = false;
        self.draw_base();
        let new = self.compose();
        self.turns.sweep = Some(Sweep {
            old,
            new,
            forward,
            step: 0,
            mode,
        });
        self.sync_ink();
        self.sweep_on()
    }

    /// Draws the page of turns that were made and not drawn.
    pub(super) fn settle(&mut self) -> io::Result<()> {
        if self.turns.behind() {
            let mode = match self.turns.clean {
                true => MODE_FULL,
                false => MODE_CONTENT,
            };
            return self.show(mode);
        }
        Ok(())
    }

    /// The next step of a sweep, once the panel is done with the last one.
    pub(super) fn sweep_on(&mut self) -> io::Result<()> {
        if self.turns.sweep.is_none() || self.presenter.has_outstanding() {
            return Ok(());
        }
        let Some(mut s) = self.turns.sweep.take() else {
            return Ok(());
        };
        s.step += 1;
        // Somebody touches the screen: no more show.
        if s.step >= STEPS || self.presenter.link.poll_ready() {
            return self.present(s.new, None, s.mode);
        }
        let (c, dirty) = step(&s);
        self.present(
            c,
            Some((dirty.x, dirty.y, dirty.w, dirty.h)),
            MODE_ANIMATION,
        )?;
        self.turns.sweep = Some(s);
        Ok(())
    }
}

/// The picture at a step, and the part that differs from the step before.
fn step(s: &Sweep) -> (Canvas, Rect) {
    // How far the bar has come, from the side it starts at.
    let at = |step: i32| W * step / STEPS;
    let (from, to) = (at(s.step - 1), at(s.step));
    let mut c = s.old.clone();
    let (x0, x1, bar) = match s.forward {
        true => (W - to, W, W - to),
        false => (0, to, to - BAR),
    };
    for y in 0..H as usize {
        let row = y * W as usize;
        let part = row + x0 as usize..row + x1 as usize;
        c.pixels[part.clone()].copy_from_slice(&s.new.pixels[part]);
    }
    kit::block(&mut c, Rect::new(bar, 0, BAR, H), kit::INK);
    let dirty = match s.forward {
        true => Rect::new(W - to, 0, (to - from + BAR).min(to), H),
        false => Rect::new((from - BAR).max(0), 0, to - (from - BAR).max(0), H),
    };
    (c, dirty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_shows_all_that_changed() {
        for forward in [true, false] {
            let (old, mut new) = (kit::page(), kit::page());
            kit::block(&mut new, Rect::new(0, 0, W, H), 100);
            let mut s = Sweep {
                old: old.clone(),
                new,
                forward,
                step: 0,
                mode: MODE_CONTENT,
            };
            let mut before = old;
            for i in 1..STEPS {
                s.step = i;
                let (c, dirty) = step(&s);
                let (x, y, w, h) = super::super::diff_rect(&before, &c).unwrap();
                assert_eq!(Rect::new(x, y, w, h), dirty, "step {i}, {forward}");
                before = c;
            }
        }
    }
}

//! How a turned page comes on the panel: turns made faster than the panel
//! can follow, and the Sweep.
//!
//! Quick taps. While a page is being drawn more taps can wait in the
//! socket. A turn with more input waiting behind it is made but not drawn:
//! at most [`MOST_UNDRAWN`] of them, then further turns are dropped, and
//! only the page where they end is drawn. So no tap is lost, and nobody
//! ends up ten pages on.
//!
//! Sweep. A black bar crosses the page and the new page stands behind it.
//! PRESENTED only means the shell copied a step, not that the panel has
//! shown it, so steps are paced by the clock ([`STEP`]) and not by
//! PRESENTED alone: two strips in the animation mode, then the clean
//! page. The picture the panel has is changed in place strip by strip
//! and presented by reference, so a step copies only its strip into the
//! frame and clones nothing. A step that is late skips the ones before
//! it instead of queueing them, and a finger ends the sweep at once
//! with the clean page. Anything else that is drawn ends it too.

use std::io;
use std::time::{Duration, Instant};

use folio_layout::Canvas;

use super::{App, STEP};
use crate::kit::{self, Rect, H, W};
use crate::link::Link;
use crate::proto::{MODE_ANIMATION, MODE_CONTENT, MODE_FULL};
use crate::state::Turn;

const MOST_UNDRAWN: u8 = 2;
/// Boundaries of the bar over the page: two strips are shown in the fast
/// mode, the third is the clean page itself. Its width.
const STEPS: i64 = 3;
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
    new: Canvas,
    forward: bool,
    /// Strips already shown.
    step: i64,
    mode: i32,
    /// When the sweep began; its steps are due by the clock from here.
    since: Instant,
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
    /// When the next strip, or the clean page, of a sweep is due.
    pub(super) fn sweep_due(&self) -> Option<Instant> {
        self.sweep.as_ref().map(|s| s.since + STEP * s.step as u32)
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

/// The strip a sweep has reached after `elapsed`: one strip at once, one
/// every [`STEP`], and the last boundary is the clean page. A sweep that
/// falls behind jumps straight to the strip that is due.
fn due_step(elapsed: Duration) -> i64 {
    (elapsed.as_millis() / STEP.as_millis() as u128 + 1).min(STEPS as u128) as i64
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
        let sweeps = self.state.set.turn == Turn::Sweep
            && !quick
            && !self.turns.behind()
            && self.shown.is_some();
        if !sweeps {
            self.show(mode)?;
            // Taps that came while it was drawn.
            self.turns.rushed = self.presenter.link.poll_ready();
            return Ok(());
        }
        self.stale = false;
        self.draw_base();
        let new = self.compose();
        self.turns.sweep = Some(Sweep {
            new,
            forward,
            step: 0,
            mode,
            since: now,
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

    /// The next step of a sweep that is due, once the panel is done with
    /// the last one. Only the clock ends it this way: a new finger or
    /// pen down ends it at once (`finish_sweep`, from `touch`), and
    /// other input waiting — another finger's lift, a cancel — does
    /// not cut a step short.
    pub(super) fn sweep_on(&mut self) -> io::Result<()> {
        if self.turns.sweep.is_none() || self.presenter.has_outstanding() {
            return Ok(());
        }
        let Some(mut s) = self.turns.sweep.take() else {
            return Ok(());
        };
        let due = due_step(self.now().saturating_duration_since(s.since));
        if due >= STEPS {
            return self.present(s.new, None, s.mode);
        }
        if due <= s.step {
            self.turns.sweep = Some(s);
            return Ok(());
        }
        // Change the picture on the panel in place, up to the strip that
        // is due; the answer to this step is not awaited before the
        // clock allows the next.
        let from = W * s.step as i32 / STEPS as i32;
        let to = W * due as i32 / STEPS as i32;
        let dirty = match self.shown.as_mut() {
            Some(c) => apply(c, &s.new, s.forward, from, to),
            None => {
                self.turns.sweep = Some(s);
                return Ok(());
            }
        };
        s.step = due;
        self.turns.sweep = Some(s);
        self.present_shown(dirty, MODE_ANIMATION)
    }

    /// A finger came: the clean page at once, whatever was shown of the
    /// sweep. The finger then acts on the page it is at.
    pub(super) fn finish_sweep(&mut self) -> io::Result<()> {
        match self.turns.sweep.take() {
            Some(s) => self.present(s.new, None, s.mode),
            None => Ok(()),
        }
    }
}

/// Reveals the new page on `c` up to `to` px from the side it starts at
/// (`from` was revealed before), and draws the bar at its edge. Returns
/// the part that changed: the new strip, and the bar's old place.
fn apply(c: &mut Canvas, new: &Canvas, forward: bool, from: i32, to: i32) -> Rect {
    let (x0, x1, bar) = match forward {
        true => (W - to, W, W - to),
        false => (0, to, to - BAR),
    };
    for y in 0..H as usize {
        let row = y * W as usize;
        let part = row + x0 as usize..row + x1 as usize;
        c.pixels[part.clone()].copy_from_slice(&new.pixels[part]);
    }
    kit::block(c, Rect::new(bar, 0, BAR, H), kit::INK);
    match forward {
        true => Rect::new(W - to, 0, (to - from + BAR).min(to), H),
        false => Rect::new((from - BAR).max(0), 0, to - (from - BAR).max(0), H),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_shows_all_that_changed() {
        for forward in [true, false] {
            let old = kit::page();
            let mut new = kit::page();
            kit::block(&mut new, Rect::new(0, 0, W, H), 100);
            let mut c = old.clone();
            let mut before = old;
            let mut step = 0;
            while step < STEPS - 1 {
                let (from, to) = (
                    W * step as i32 / STEPS as i32,
                    W * (step + 1) as i32 / STEPS as i32,
                );
                let dirty = apply(&mut c, &new, forward, from, to);
                let (x, y, w, h) = super::super::diff_rect(&before, &c).unwrap();
                assert_eq!(Rect::new(x, y, w, h), dirty, "step {step}, {forward}");
                before = c.clone();
                step += 1;
            }
        }
    }

    #[test]
    fn a_late_sweep_skips_the_steps_before_it() {
        // Due by the clock, not by PRESENTED: one strip for each STEP,
        // the clean page at the last boundary, and a long pause jumps
        // straight there.
        assert_eq!(due_step(Duration::ZERO), 1);
        assert_eq!(due_step(STEP / 2), 1);
        assert_eq!(due_step(STEP), 2);
        assert_eq!(due_step(STEP * 2), STEPS);
        assert_eq!(due_step(Duration::from_secs(60)), STEPS);
        // Skipping a strip still reveals everything behind it.
        let mut new = kit::page();
        kit::block(&mut new, Rect::new(0, 0, W, H), 100);
        let mut c = kit::page();
        let dirty = apply(&mut c, &new, true, 0, W * 2 / STEPS as i32);
        assert_eq!(dirty.w, W * 2 / STEPS as i32);
        for x in W - dirty.w + BAR..W {
            assert_eq!(c.pixels[x as usize], 100, "revealed at {x}");
        }
        assert_eq!(c.pixels[0], 255, "the rest is still the old page");
        assert_eq!(
            c.pixels[(W - dirty.w) as usize],
            0,
            "the bar is at the edge"
        );
    }
}

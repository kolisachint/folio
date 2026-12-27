//! Rest, "Folio is closed", The End, and sleep.
//!
//! Sleep (SLEEP, ASLEEP, WAKE) leaves `screen`, the sheet and the book as
//! they are: the rest picture is only laid on the panel, and WAKE draws
//! what was there again. While asleep nothing is touched, drawn or worked
//! on.

use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Duration;

use super::App;
use crate::art::store::END;
use crate::link::Link;
use crate::proto::{Msg, ASLEEP, MODE_FULL, PHASE_CANCEL};
use crate::screens::covers::BookFace;
use crate::screens::{end, rest, Drawn, Hits, Screen};

#[derive(Default)]
pub(super) struct Rest {
    /// The screen to go back to.
    from: Option<Screen>,
    /// Set from SLEEP to WAKE.
    asleep: Option<Asleep>,
}

struct Asleep {
    /// SLEEP field 0.
    reason: i32,
    /// ASLEEP 1 was sent.
    told: bool,
    /// How long the page had been up, so the sleep is not reading time.
    read_for: Duration,
}

impl Rest {
    pub(super) fn asleep(&self) -> bool {
        self.asleep.is_some()
    }
    /// SLEEP was taken and is not answered yet.
    pub(super) fn owes_answer(&self) -> bool {
        self.asleep.as_ref().is_some_and(|a| !a.told)
    }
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

    /// SLEEP. ASLEEP 0 when something must go on; else all is saved, the
    /// rest picture presented, and [`App::tell_asleep`] answers once it is
    /// on the panel.
    pub(super) fn sleep(&mut self, reason: i32) -> io::Result<()> {
        if let Some(a) = &self.rest.asleep {
            return match a.told {
                true => self.answer_sleep(true),
                false => Ok(()),
            };
        }
        // What `tell_active` calls work of the phone's.
        let phone = self.add.session.is_some() || self.export.is_serving() || self.export_busy();
        if phone || self.closing.is_some() {
            return self.answer_sleep(false);
        }
        self.paper_sleeps();
        match catch_unwind(AssertUnwindSafe(|| self.fall_asleep(reason))) {
            Ok(Ok(())) => self.tell_asleep(),
            Ok(Err(e)) => {
                self.rest.asleep = None;
                self.answer_sleep(false)?;
                Err(e)
            }
            Err(_) => {
                eprintln!("folio-remarkable: internal error going to sleep");
                self.rest.asleep = None;
                self.answer_sleep(false)?;
                self.redraw_woken()
            }
        }
    }

    pub(super) fn answer_sleep(&mut self, yes: bool) -> io::Result<()> {
        let mut m = Msg::new(ASLEEP);
        m.f[0] = i32::from(yes);
        self.presenter.link.send_msg(&m)
    }

    /// ASLEEP 1, once the rest picture is on the panel.
    pub(super) fn tell_asleep(&mut self) -> io::Result<()> {
        if self.presenter.has_outstanding() {
            return Ok(());
        }
        let Some(a) = self.rest.asleep.as_mut().filter(|a| !a.told) else {
            return Ok(());
        };
        a.told = true;
        let reason = a.reason.to_string();
        self.battery.note("sleep", &reason);
        self.answer_sleep(true)
    }

    fn fall_asleep(&mut self, reason: i32) -> io::Result<()> {
        // What is half done under a finger or the pen ends here.
        self.flush_taps();
        if self.write_pen_busy() {
            // The stroke on the paper is kept.
            self.write_pen(PHASE_CANCEL, 0, 0, 0, None)?;
        }
        if self.pen.is_active() {
            self.read_pen(PHASE_CANCEL, 0, 0, 0)?;
        }
        if self.read.pinch.take().is_some() {
            self.bubble = None;
        }
        self.end_float(false)?;
        self.unpress()?;
        self.cancel_contact();
        self.touch.reset();
        self.pen.reset();
        self.pen_since = None;
        if let Some((r, _)) = self.pdf_parts() {
            r.reset_gesture();
        }
        self.drop_motion();
        self.save_before_slow();
        self.save_now();
        self.keep_counts();
        self.flush_ink();
        if self.lib.entries.is_empty() {
            self.rescan();
        }
        let canvas = self.rest_picture(rest::POWER);
        // No live ink and no buttons on this picture.
        self.presenter.link.send_msg(&Msg::ink_off())?;
        self.sync_touch(&[]);
        self.rest.asleep = Some(Asleep {
            reason,
            told: false,
            read_for: self.now().saturating_duration_since(self.read.since),
        });
        self.present(canvas, None, MODE_FULL)
    }

    /// WAKE: what was up, drawn again. `slept` is in seconds.
    pub(super) fn wake_up(&mut self, slept: i32) -> io::Result<()> {
        let Some(a) = self.rest.asleep.take() else {
            return Ok(());
        };
        self.battery.note("wake", &slept.max(0).to_string());
        let now = self.now();
        self.read.since = now.checked_sub(a.read_for).unwrap_or(now);
        self.redraw_woken()
    }

    fn redraw_woken(&mut self) -> io::Result<()> {
        catch_unwind(AssertUnwindSafe(|| self.show(MODE_FULL))).unwrap_or_else(|_| {
            eprintln!("folio-remarkable: internal error on waking; showing Home");
            self.after_panic()
        })
    }

    fn rest_picture(&mut self, words: &str) -> folio_layout::Canvas {
        let all = self.lib.lead(&self.state).into_iter();
        let all = all.chain(self.lib.others(&self.state));
        let l: Vec<BookFace> = all.map(|i| self.lib.face(i, None)).collect();
        rest::rest(&mut self.fonts, &l, words)
    }

    pub(super) fn draw_rest(&mut self) -> Drawn {
        Drawn {
            canvas: self.rest_picture(rest::TAP),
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

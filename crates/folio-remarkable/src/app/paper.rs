//! When the newspaper is fetched: on a tap on its Refresh, and once a day of
//! its own accord. Wi-Fi is on only for the errand.
//!
//! - Of its own accord: only for an owner who has Wi-Fi on, on Home or in the
//!   paper itself, with the battery at [`BATTERY_MIN`] or more; after a day
//!   without luck again only after [`AGAIN_S`].
//! - Everything else goes first: sleep, Add books, Export and the end of Folio
//!   stop an errand, and the old paper stays. It never holds off the sleep.

use std::io;
use std::time::{Duration, Instant};

use super::{App, OpenBook};
use crate::link::Link;
use crate::paper::{tidy, Conf, Errand, Kept, Outcome, ERRAND};
use crate::screens::Screen;
use crate::state::Place;
use crate::wifi::{Reach, ADDRESS_WAIT};

const BATTERY_MIN: u8 = 20;
/// Seconds between errands of its own accord on a day that has no paper yet.
const AGAIN_S: i64 = 3 * 3600;
/// How often it is thought about.
const LOOK_EVERY: Duration = Duration::from_secs(20);
/// Longest the sleep waits for the radio to go off.
const RADIO_OFF_WAIT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Paper {
    conf: Option<Conf>,
    kept: Kept,
    now: Option<Going>,
    /// The paper that is open is not the one in `books/` any more.
    old_open: bool,
    /// When it was last thought about.
    looked: Option<Instant>,
}

struct Going {
    /// By a tap: every end of it is told.
    asked: bool,
    /// `None`: Wi-Fi is not up yet.
    errand: Option<Errand>,
}

fn day_and_secs() -> Option<(i64, i64)> {
    let t = crate::device::local_now()?;
    let day = i64::from(t.year) * 10_000 + i64::from(t.month) * 100 + i64::from(t.day);
    Some((day, crate::device::now_secs()))
}

impl Paper {
    #[cfg(test)]
    pub(super) fn is_going(&self) -> bool {
        self.now.is_some()
    }
}

impl<L: Link> App<L> {
    /// Folio starts: what the last run left, and whether there is a newspaper.
    pub(super) fn start_paper(&mut self) {
        tidy(&self.root);
        self.paper = Paper {
            conf: Conf::load(&self.root),
            kept: Kept::load(&self.root),
            ..Paper::default()
        };
    }

    /// A tap on Refresh in the PDF that is open.
    pub(super) fn paper_refresh(&mut self) -> io::Result<()> {
        // It may have come over USB while Folio ran.
        self.paper.conf = Conf::load(&self.root);
        let ours = self.paper.conf.as_ref().map(|c| &c.file) == self.rel().as_ref();
        if !ours || self.rel().is_none() {
            return self.say("Refresh works once the computer has sent the paper", 3000);
        }
        if self.paper.old_open {
            return self.show_new_paper();
        }
        if let Some(g) = &mut self.paper.now {
            g.asked = true;
        } else {
            self.paper.now = Some(Going {
                asked: true,
                errand: None,
            });
        }
        // The tap is the owner's leave to turn Wi-Fi on.
        self.wifi.ask();
        let longest = ADDRESS_WAIT + ERRAND + Duration::from_secs(5);
        self.say("Getting the news…", longest.as_millis() as u64)
    }

    /// Ends the errand, if there is one; Wi-Fi goes off.
    pub(super) fn stop_paper(&mut self) {
        if self.paper.now.take().is_some() {
            self.bubble = None;
            self.wifi.leave();
        }
    }

    /// Sleep comes now: the errand ends and the radio is off first, if that
    /// takes no longer than [`RADIO_OFF_WAIT`].
    pub(super) fn paper_sleeps(&mut self) {
        if self.paper.now.is_some() {
            self.stop_paper();
            self.wifi.off_within(RADIO_OFF_WAIT);
        }
    }

    fn paper_due(&self) -> bool {
        let Some(c) = &self.paper.conf else {
            return false;
        };
        let in_paper = self.screen == Screen::Read && self.rel().as_ref() == Some(&c.file);
        if !(self.screen == Screen::Home || in_paper)
            || self.write.on
            || self.sheet.is_some()
            || self.closing.is_some()
            || !self.wifi.owner_has_it_on()
        {
            return false;
        }
        let Some((day, secs)) = day_and_secs() else {
            return false;
        };
        let k = &self.paper.kept;
        // A clock that went back does not put it off for ever.
        let waited = secs < k.tried || secs - k.tried >= AGAIN_S;
        k.day != day && waited && crate::device::battery_percent().is_none_or(|b| b >= BATTERY_MIN)
    }

    pub(super) fn paper_idle(&mut self) -> io::Result<()> {
        if self.paper.conf.is_none() && self.paper.now.is_none() {
            return Ok(());
        }
        if matches!(self.screen, Screen::Add | Screen::Export | Screen::Closed) {
            // Those have Wi-Fi for themselves.
            self.stop_paper();
            return Ok(());
        }
        if self.paper.now.is_none() {
            let now = self.now();
            let soon = |t: Instant| now.saturating_duration_since(t) < LOOK_EVERY;
            if self.paper.looked.is_some_and(soon) {
                return Ok(());
            }
            self.paper.looked = Some(now);
            if !self.paper_due() {
                return Ok(());
            }
            self.paper.kept.tried = crate::device::now_secs();
            self.paper.kept.save(&self.root);
            self.paper.now = Some(Going {
                asked: false,
                errand: None,
            });
        }
        let now = self.now();
        let Some(g) = &mut self.paper.now else {
            return Ok(());
        };
        let Some(e) = &g.errand else {
            let receiver = &self.receiver;
            let words = match self.wifi.reach(now, || receiver.wifi_address()) {
                Reach::Waiting => return Ok(()),
                Reach::Up(own) => {
                    let conf = self.paper.conf.as_ref();
                    let kept = &self.paper.kept;
                    let started =
                        conf.map(|c| Errand::start(&self.root, c, kept, Some(own), g.asked));
                    match started {
                        Some(Ok(e)) => {
                            g.errand = Some(e);
                            return Ok(());
                        }
                        _ => "The news could not be fetched",
                    }
                }
                Reach::Off | Reach::No => "No Wi‑Fi here. The paper stays as it is.",
            };
            return self.paper_ends(words);
        };
        let Some(o) = e.poll() else {
            return Ok(());
        };
        if let (Outcome::New(..) | Outcome::Same, Some((day, _))) = (&o, day_and_secs()) {
            self.paper.kept.day = day;
        }
        match o {
            Outcome::New(tag, host) => {
                self.paper.kept.tag = tag;
                self.paper.kept.host = host.or(self.paper.kept.host);
                self.paper.kept.save(&self.root);
                self.battery.note("paper", "new");
                self.new_paper()
            }
            Outcome::Same => {
                self.paper.kept.save(&self.root);
                self.battery.note("paper", "same");
                self.paper_ends("This is the newest paper")
            }
            Outcome::NoComputer => {
                self.battery.note("paper", "no-computer");
                self.paper_ends("Your computer did not answer. The paper stays as it is.")
            }
            Outcome::Failed(why) => {
                eprintln!("folio-remarkable: paper: {why}");
                self.battery.note("paper", "failed");
                self.paper_ends("The news did not come through. The paper stays as it is.")
            }
        }
    }

    /// It is over: Wi-Fi off, and a word if the owner had asked.
    fn paper_ends(&mut self, words: &str) -> io::Result<()> {
        let asked = self.paper.now.as_ref().is_some_and(|g| g.asked);
        self.stop_paper();
        match asked {
            true => self.say(words, 3500),
            false => Ok(()),
        }
    }

    /// A new paper lies in `books/`: it opens at its front page.
    fn new_paper(&mut self) -> io::Result<()> {
        let asked = self.paper.now.as_ref().is_some_and(|g| g.asked);
        self.stop_paper();
        let Some(rel) = self.paper.conf.as_ref().map(|c| c.file.clone()) else {
            return Ok(());
        };
        let open = self.rel().as_ref() == Some(&rel);
        let reading = open && self.screen == Screen::Read;
        let on_front = self.pdf().is_some_and(|r| r.page() == r.part().start);
        self.paper.old_open = open;
        self.state.book_mut(&rel).finished = false;
        self.dirty = true;
        if reading && (self.write.on || self.sheet.is_some() || !(asked || on_front)) {
            // Not from under the pen or the eyes. The old one is whole in
            // memory.
            return self.say("Today’s paper is here. Tap Refresh to open it.", 5000);
        }
        if reading {
            return self.show_new_paper();
        }
        self.drop_old_paper(&rel);
        self.state.set_place(&rel, Place::default());
        if self.screen != Screen::Home || self.sheet.is_some() {
            return Ok(());
        }
        self.save_now();
        self.enter_home();
        self.update()?;
        self.say("Today’s paper is here", 3000)
    }

    /// The size to open the newspaper in: the one it was read in last, at
    /// first the middle one. `None` for every other book.
    pub(super) fn paper_size(&self, rel: &str, sizes: usize) -> Option<usize> {
        let ours = self.paper.conf.as_ref().is_some_and(|c| c.file == rel);
        (ours && sizes > 1).then(|| self.paper.kept.size.unwrap_or(sizes / 2).min(sizes - 1))
    }

    /// The owner is at some page: its size of text is the one to keep.
    pub(super) fn note_paper_size(&mut self) {
        let Some(OpenBook::Pdf(r)) = &self.open else {
            return;
        };
        let (rel, sizes, size) = (&r.rel, r.sizes(), Some(r.size()));
        if self.paper_size(rel, sizes).is_some() && self.paper.kept.size != size {
            self.paper.kept.size = size;
            self.paper.kept.save(&self.root);
        }
    }

    fn show_new_paper(&mut self) -> io::Result<()> {
        let Some(rel) = self.paper.conf.as_ref().map(|c| c.file.clone()) else {
            return Ok(());
        };
        self.drop_old_paper(&rel);
        self.rescan();
        self.open_book(&rel, false)?;
        self.say("Today’s paper is here", 3000)
    }

    /// Before `rel` is opened: lets go of an old paper that is still open, its
    /// ink written first, so that the new one is read, from its front page.
    pub(super) fn drop_old_paper(&mut self, rel: &str) {
        if self.paper.old_open && self.paper.conf.as_ref().is_some_and(|c| c.file == rel) {
            self.paper.old_open = false;
            if self.rel().as_deref() == Some(rel) {
                self.save_before_slow();
                self.flush_ink();
                self.put_book(None);
            }
            self.state.set_place(rel, Place::default());
        }
    }
}

//! The run loop: messages from the shell in, one handler at a time.

use std::fs;
use std::io;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::path::Path;
use std::time::{Duration, Instant};

use super::{App, Clock, Sheet};
use crate::link::{install_sigterm_handler, Link, Recv, SIGTERM};
use crate::proto::{Msg, PEN, PRESENTED, READY, SLEEP, STOP, TOUCH, VERSION, WAKE};
use crate::screens::Screen;
use crate::state::State;

const PRESENT_TIMEOUT: Duration = Duration::from_secs(5);
/// A handler slower than this may have taps waiting behind it that were
/// aimed at what was on the panel before; they are dropped. It is measured
/// with the app's clock.
pub(super) const SLOW_HANDLER: Duration = Duration::from_millis(300);
pub(super) const RECV_SLICE: Duration = Duration::from_millis(50);
/// The same while the thread that draws PDF pages ahead is at work or has
/// something to hand over, so that it is not left without the next task.
pub(super) const HELPER_SLICE: Duration = Duration::from_millis(10);
/// Close Folio waits this long for its last picture to be on the panel.
const CLOSE_WAIT: Duration = Duration::from_secs(2);
/// Asleep nothing is timed: only a message or SIGTERM matters.
const ASLEEP_SLICE: Duration = Duration::from_secs(1);
/// Quitting waits this long to give Wi-Fi back.
const WIFI_WAIT: Duration = Duration::from_secs(2);

fn stopped_by_signal() -> bool {
    SIGTERM.load(std::sync::atomic::Ordering::SeqCst)
}

/// Runs the core against `link` until STOP, EOF, SIGTERM or Close Folio
/// (exit 0), a PRESENTED timeout, or a fatal error (non-zero). The
/// HELLO/READY handshake gives the size of the panel.
pub fn run_with_link<L: Link>(link: L, root: &Path) -> i32 {
    run_with_clock(link, root, Box::new(Instant::now))
}

/// [`run_with_link`] with another clock, for tests.
pub fn run_with_clock<L: Link>(link: L, root: &Path, clock: Clock) -> i32 {
    run(link, root, clock, false)
}

/// `lively`: with pressed buttons, the small movements and PDF pages drawn
/// ahead on a thread of their own.
fn run<L: Link>(mut link: L, root: &Path, clock: Clock, lively: bool) -> i32 {
    let (w, h) = match handshake(&mut link) {
        Ok(size) => size,
        Err(code) => return code,
    };
    if link.init_frame(w as usize, h as usize).is_err() {
        eprintln!("folio-remarkable: cannot map the frame file");
        return 1;
    }
    // No live ink until a page is on screen.
    let _ = link.send_msg(&Msg::ink_off());
    let state = State::load(root);
    let mut app = App::with_clock(link, root, w, h, state, clock);
    app.motion.on = lively;
    app.draw_ahead = lively;
    app.battery.note("start", "");
    if lively {
        app.wifi = crate::wifi::Wifi::tablet(root);
    }
    app.start_paper();
    if let Err(e) = app.start_guarded() {
        eprintln!("folio-remarkable: cannot present the first screen: {e}");
        app.save_now();
        app.wifi.finish(WIFI_WAIT);
        return 1;
    }
    loop {
        if let Some(code) = app.step() {
            return code;
        }
    }
}

/// Waits for READY. `Err` is the exit code.
fn handshake<L: Link>(link: &mut L) -> Result<(u32, u32), i32> {
    if link.send_msg(&Msg::hello()).is_err() {
        return Err(1);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if stopped_by_signal() {
            return Err(0);
        }
        match link.recv_msg_timeout(RECV_SLICE) {
            Ok(Recv::Msg(m)) if m.ty == READY => {
                if m.f[0] != VERSION {
                    let v = m.f[0];
                    eprintln!("folio-remarkable: shell protocol version {v} not supported");
                    return Err(1);
                }
                if m.f[1] <= 0 || m.f[2] <= 0 {
                    eprintln!("folio-remarkable: bad READY dimensions");
                    return Err(1);
                }
                return Ok((m.f[1] as u32, m.f[2] as u32));
            }
            Ok(Recv::Msg(m)) if m.ty == STOP => return Err(0),
            // Unknown or early messages are ignored.
            Ok(Recv::Msg(_)) => {}
            Ok(Recv::Eof) => return Err(0),
            Ok(Recv::Timeout) if Instant::now() >= deadline => {
                eprintln!("folio-remarkable: no READY from the shell");
                return Err(1);
            }
            Ok(Recv::Timeout) => {}
            Err(e) => {
                eprintln!("folio-remarkable: socket error: {e}");
                return Err(1);
            }
        }
    }
}

impl<L: Link> App<L> {
    /// Saves everything and ends the run with `code`; `quit` tells the
    /// shell so.
    fn leave(&mut self, code: i32, quit: bool) -> Option<i32> {
        self.cancel_contact();
        self.save_before_slow();
        self.save_now();
        self.keep_counts();
        self.stop_paper();
        self.leave_add();
        self.leave_export();
        self.flush_ink();
        self.wifi.finish(WIFI_WAIT);
        self.note_wifi();
        self.battery.note("stop", "");
        if quit {
            let _ = self.presenter.link.send_msg(&Msg::quit());
        }
        Some(code)
    }

    /// Puts a switch of the radio in the battery log.
    pub(super) fn note_wifi(&mut self) {
        if let Some(on) = self.wifi.take_change() {
            self.battery
                .note(if on { "wifi-on" } else { "wifi-off" }, "");
        }
    }

    fn fail(&mut self, what: &str, e: impl std::fmt::Display) -> Option<i32> {
        eprintln!("folio-remarkable: {what}: {e}");
        self.leave(1, false)
    }

    /// "Folio is closed" is shown first; the loop quits once it is on the
    /// panel.
    pub(super) fn close_folio(&mut self) -> io::Result<()> {
        self.go(Screen::Closed)?;
        self.closing = Some(self.now());
        Ok(())
    }

    fn closed(&self) -> bool {
        self.closing.is_some_and(|at| {
            let waited = self.now().saturating_duration_since(at);
            !self.presenter.has_outstanding() || waited >= CLOSE_WAIT
        })
    }

    /// How long the next recv may wait: until the next timed step is
    /// due, a whole slice (a short one while pages are drawn ahead)
    /// when nothing is due (or a step is
    /// outstanding, whose PRESENTED wakes the wait at once). A step
    /// already due gets a 1 ms floor, never 0, so a state idle work
    /// cannot advance (none is known; this is the belt to that
    /// braces) cannot spin the loop at full CPU.
    pub(super) fn due_wait(&self) -> Duration {
        let slice = match self.pdf().is_some_and(|r| r.helper_pending()) {
            true => HELPER_SLICE,
            false => RECV_SLICE,
        };
        match (self.presenter.has_outstanding(), self.next_due()) {
            (false, Some(due)) => {
                let left = due.saturating_duration_since(self.now());
                if left.is_zero() {
                    Duration::from_millis(1)
                } else {
                    left.min(slice)
                }
            }
            _ => slice,
        }
    }

    /// One message, or one slice of idle work. `Some` ends the run.
    pub(super) fn step(&mut self) -> Option<i32> {
        if stopped_by_signal() || self.closed() {
            return self.leave(0, true);
        }
        // While pages may be counted the pauses between messages are for that.
        // Otherwise the wait ends when the next timed step is due, so a
        // sweep, a movement or a resting scrub is not left waiting out a
        // whole slice; with nothing due (or a step still outstanding,
        // whose PRESENTED wakes the wait at once) it is a full slice,
        // and the loop sleeps through it as before.
        // `due_wait` looks at the clock outside any guard (a recv wait
        // has to be chosen before there is a message to guard); a
        // panic there is handled here and now, as the guarded idle
        // work below handles one: the book ends on Home.
        let asleep = self.rest.asleep();
        let wait = match self.may_count() {
            _ if asleep && !self.presenter.has_outstanding() => ASLEEP_SLICE,
            true if !asleep => Duration::from_millis(1),
            _ => match catch_unwind(AssertUnwindSafe(|| self.due_wait())) {
                Ok(d) => d,
                Err(_) => {
                    eprintln!("folio-remarkable: internal error choosing a wait; showing Home");
                    return match self.guarded(|app| app.after_panic()) {
                        Ok(()) => None,
                        Err(e) => self.fail("present failed", e),
                    };
                }
            },
        };
        let next = match self.motion.later.pop_front() {
            Some(m) => Ok(Recv::Msg(m)),
            None => self.presenter.link.recv_msg_timeout(wait),
        };
        match next {
            Err(e) => self.fail("socket error", e),
            Ok(Recv::Eof) => {
                self.flush_taps();
                self.leave(0, false)
            }
            Ok(Recv::Timeout) => {
                // Only now, when the socket has nothing left to read, may an
                // overdue PRESENTED be declared lost: one the shell sent
                // while a slow handler ran is read before we get here.
                let waiting = self.presenter.link.poll_ready();
                if self.presenter.timed_out_after(PRESENT_TIMEOUT, waiting) {
                    if self.rest.owes_answer() {
                        let _ = self.answer_sleep(false);
                    }
                    return self.fail("PRESENTED did not arrive within", "5 s");
                }
                if self.rest.asleep() {
                    return None;
                }
                match self.guarded(|app| app.idle(!waiting)) {
                    Ok(()) => None,
                    Err(e) => self.fail("present failed", e),
                }
            }
            Ok(Recv::Msg(m)) => {
                let end = self.message(&m);
                let more = !self.motion.later.is_empty() || self.presenter.link.poll_ready();
                if end.is_some() || more || self.rest.asleep() {
                    return end;
                }
                // The last of some quick turns: now the page is drawn, and
                // the next ones are asked for without waiting for a slice.
                match self.guarded(|app| app.settle().and_then(|()| app.pdf_next())) {
                    Ok(()) => None,
                    Err(e) => self.fail("present failed", e),
                }
            }
        }
    }

    fn message(&mut self, m: &Msg) -> Option<i32> {
        if !self.rest.asleep() {
            self.battery.tick();
        }
        match m.ty {
            SLEEP => match self.sleep(m.f[0]) {
                Ok(()) => None,
                Err(e) => self.fail("present failed", e),
            },
            WAKE => match self.wake_up(m.f[1]) {
                Ok(()) => None,
                Err(e) => self.fail("present failed", e),
            },
            // The rest picture is all there is to show.
            PRESENTED if self.rest.asleep() => {
                let done = self.presenter.on_presented(m.f[0]);
                match done.and_then(|()| self.tell_asleep()) {
                    Ok(()) => None,
                    Err(e) => self.fail("present failed", e),
                }
            }
            // The knob catch-up and the sweep look at the clock here,
            // outside `input`'s guard; a panic in them is a book's,
            // like a touch's, and ends on Home the same way.
            PRESENTED => {
                let done = catch_unwind(AssertUnwindSafe(|| {
                    self.on_presented(m.f[0]).and_then(|()| self.sweep_on())
                }));
                match done {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => self.fail("present failed", e),
                    Err(_) => {
                        eprintln!("folio-remarkable: internal error on a PRESENTED; showing Home");
                        match self.after_panic() {
                            Ok(()) => None,
                            Err(e) => self.fail("present failed", e),
                        }
                    }
                }
            }
            STOP => {
                self.flush_taps();
                self.leave(0, true)
            }
            // Folio is closed: nothing can be touched any more.
            TOUCH | PEN if self.closing.is_some() || self.rest.asleep() => None,
            TOUCH | PEN => self.input(m),
            _ => None,
        }
    }

    /// A finger or the pen. A panic in a handler becomes a message on Home:
    /// one bad book never takes Folio down.
    fn input(&mut self, m: &Msg) -> Option<i32> {
        let started = self.now();
        let before = self.what_is_up();
        let done = catch_unwind(AssertUnwindSafe(|| match m.ty {
            TOUCH => self.on_touch(m.f[0], m.f[1], m.f[2], m.f[3], i64::from(m.f[4])),
            _ => self.on_pen_sub(m.f[0], m.f[1], m.f[2], m.f[3], m.f[4], m.f[5], m.f[6]),
        }));
        let result = done.unwrap_or_else(|_| {
            eprintln!("folio-remarkable: internal error on a touch; showing Home");
            self.after_panic()
        });
        if let Err(e) = result {
            return self.fail("present failed", e);
        }
        let changed = self.what_is_up() != before;
        if changed {
            // Half a tap must not end on another screen.
            self.touch.reset();
            self.pen.reset();
            self.pen_since = None;
        }
        // Taps that waited behind a slow handler were aimed at the old
        // picture. In a PDF only a change of screen counts: its reader
        // merges what waited.
        let slow = self.now().saturating_duration_since(started) > SLOW_HANDLER;
        // Taps behind a turn are turns too.
        let turned = !changed && self.turns.rushed();
        let in_game = self.screen == Screen::Play;
        if slow && !turned && (changed || in_game || self.pdf().is_none()) {
            return self.drain();
        }
        None
    }

    /// The screen and the sheet, to see whether a handler changed them.
    fn what_is_up(&self) -> (Screen, Option<Sheet>) {
        (self.screen, self.sheet.clone())
    }

    /// The first screen. A last book that brings Folio down must not do so at
    /// every start: then nobody could get to another one.
    pub(super) fn start_guarded(&mut self) -> io::Result<()> {
        catch_unwind(AssertUnwindSafe(|| self.start())).unwrap_or_else(|_| {
            eprintln!("folio-remarkable: internal error at the start; showing Home");
            self.after_panic()
        })
    }

    /// Work between messages. A panic with a book open is that book's, one in
    /// a game is the game's.
    fn guarded(&mut self, work: impl FnOnce(&mut Self) -> io::Result<()>) -> io::Result<()> {
        match catch_unwind(AssertUnwindSafe(|| work(self))) {
            Ok(r) => r,
            Err(_) if self.open.is_some() || self.screen == Screen::Play => {
                eprintln!("folio-remarkable: internal error between touches; showing Home");
                self.after_panic()
            }
            Err(e) => resume_unwind(e),
        }
    }

    pub(super) fn after_panic(&mut self) -> io::Result<()> {
        if let Some(done) = self.after_game_panic() {
            return done;
        }
        // What was written in the last second is still there.
        let _ = catch_unwind(AssertUnwindSafe(|| self.flush_ink()));
        // The book that did it is not trusted again.
        self.put_book(None);
        self.go(Screen::Home)?;
        self.open_sheet(Sheet::Trouble {
            title: "Something went wrong".into(),
            body: "Folio could not go on with that book. Your place is saved.".into(),
        })
    }

    /// Reads every message already waiting, dropping touches and strokes
    /// and doing the rest in order.
    pub(super) fn drain(&mut self) -> Option<i32> {
        // STOP is all that counts of what came while a book was opened.
        for m in std::mem::take(&mut self.motion.later) {
            if !matches!(m.ty, TOUCH | PEN) {
                if let Some(code) = self.message(&m) {
                    return Some(code);
                }
            }
        }
        while self.presenter.link.poll_ready() {
            match self.presenter.link.recv_msg_timeout(Duration::ZERO) {
                Ok(Recv::Msg(m)) => match m.ty {
                    TOUCH | PEN => {}
                    _ => {
                        if let Some(code) = self.message(&m) {
                            return Some(code);
                        }
                    }
                },
                Ok(Recv::Eof) => return self.leave(0, false),
                Ok(Recv::Timeout) => break,
                Err(e) => return self.fail("socket error", e),
            }
        }
        // Asleep there is nothing to tidy, and no live ink to bring back.
        if self.rest.asleep() {
            return None;
        }
        // A stroke or tap dropped half way is dropped whole.
        self.touch.reset();
        self.pen.reset();
        self.pen_since = None;
        self.cancel_contact();
        if let Some((r, _)) = self.pdf_parts() {
            r.reset_gesture();
        }
        // Its ink must not stay on the panel.
        if let Err(e) = self.clear_ink() {
            return self.fail("present failed", e);
        }
        self.sync_ink();
        None
    }
}

/// Real entry point used by `main`: SIGTERM handling, env, link.
pub fn run_real() -> i32 {
    install_sigterm_handler();
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let Some(socket) = var("FOLIO_SOCKET") else {
        eprintln!("folio-remarkable: FOLIO_SOCKET is not set");
        return 2;
    };
    let Some(frame) = var("FOLIO_FRAME") else {
        eprintln!("folio-remarkable: FOLIO_FRAME is not set");
        return 2;
    };
    let root = var("FOLIO_ROOT").unwrap_or_else(|| "/home/root/folio".into());
    let root = std::path::PathBuf::from(root);
    let link = match crate::link::UnixLink::connect(&socket, frame) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("folio-remarkable: cannot connect to {socket}: {e}");
            return 1;
        }
    };
    let _ = fs::create_dir_all(root.join("books"));
    let _ = fs::create_dir_all(root.join("state"));
    run(link, &root, Box::new(Instant::now), true)
}

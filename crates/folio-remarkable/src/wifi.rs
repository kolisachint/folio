//! Wi-Fi is off while Folio runs, on only to send books to and from the
//! phone, and given back as the owner had it.
//!
//! The marker `state/wifi-was-on` says the owner had it on. It is written
//! before Folio turns it off and removed once it is on again.
//! `state/wifi-was-off` is its mirror: the owner had it off and Folio has
//! turned it on. A crash or an empty battery leaves them for
//! `wifi-restore.sh` (remarkable/launch/). They hold the boot they were
//! written in: after a restart the owner may have chosen anew.
//!
//! `nmcli` runs on a short-lived thread, one at a time; [`Wifi::poll`] takes
//! the answer and starts what is wanted by then, so the last wish wins.

use std::fs;
use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Longest wait for an address after Wi-Fi is wanted.
pub const ADDRESS_WAIT: Duration = Duration::from_secs(30);
/// The address is looked for this often.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// An `nmcli` that takes longer is killed.
const NMCLI_WAIT: Duration = Duration::from_secs(5);
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

/// The radio switch.
pub trait Radio: Send + Sync {
    /// `None`: there is no telling (no NetworkManager).
    fn is_on(&self) -> Option<bool>;
    /// Whether it was done.
    fn set(&self, on: bool) -> bool;
}

/// The tablet's radio, through `nmcli`.
struct Nmcli;

fn nmcli(args: &[&str]) -> Option<String> {
    let mut child = Command::new("nmcli")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + NMCLI_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let out = child.wait_with_output().ok()?;
                return Some(String::from_utf8_lossy(&out.stdout).trim().to_string());
            }
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            Ok(Some(_)) => return None,
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

impl Radio for Nmcli {
    fn is_on(&self) -> Option<bool> {
        match nmcli(&["radio", "wifi"])?.as_str() {
            "enabled" => Some(true),
            "disabled" => Some(false),
            _ => None,
        }
    }
    fn set(&self, on: bool) -> bool {
        nmcli(&["radio", "wifi", if on { "on" } else { "off" }]).is_some()
    }
}

/// What to do about sending now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Up(Ipv4Addr),
    /// Turning it on, or no address yet.
    Waiting,
    /// The owner had it off and has not asked for it.
    Off,
    /// No address.
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// Still being read.
    Unknown,
    On,
    Off,
    /// No `nmcli`: nothing is switched.
    Absent,
}

enum Done {
    Start(Owner, Option<bool>),
    Set(bool, bool),
}

pub struct Wifi {
    radio: Option<Arc<dyn Radio>>,
    /// `state/wifi-was-on`.
    marker: PathBuf,
    /// This boot; empty: not known.
    boot: String,
    owner: Owner,
    /// The radio as last read or set; `None`: not known.
    on: Option<bool>,
    job: Option<Receiver<Done>>,
    /// A screen is sending.
    wanted: bool,
    /// "Turn on Wi-Fi" was tapped on this screen.
    asked: bool,
    /// What could not be set; not tried again until the next wish.
    failed: Option<bool>,
    since: Option<Instant>,
    looked: Option<Instant>,
    change: Option<bool>,
}

fn write_marker(marker: &Path, boot: &str) -> io::Result<()> {
    let dir = marker.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut file = fs::File::create(marker)?;
    file.write_all(boot.as_bytes())?;
    file.sync_all()?;
    fs::File::open(dir)?.sync_all()
}

fn remove_marker(marker: &Path) {
    match fs::remove_file(marker) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            eprintln!("folio-remarkable: Wi-Fi marker: {e}");
        }
        _ => {}
    }
}

/// The marker of a switched-on radio the owner had off.
fn off_marker(marker: &Path) -> PathBuf {
    marker.with_file_name("wifi-was-off")
}

/// Whether the marker is there and to be trusted. One from another boot is
/// removed.
fn left_behind(marker: &Path, boot: &str) -> bool {
    if !marker.exists() {
        return false;
    }
    let written = fs::read_to_string(marker).unwrap_or_default();
    let written = written.trim();
    let trusted = boot.is_empty() || written.is_empty() || written == boot;
    if !trusted {
        remove_marker(marker);
    }
    trusted
}

/// The first job: notes the owner's choice and turns the radio off.
fn take_over(radio: &dyn Radio, marker: &Path, boot: &str) -> Done {
    let off = off_marker(marker);
    // Left by a run that did not end well.
    let was_on = left_behind(marker, boot);
    let was_off = left_behind(&off, boot);
    if was_on {
        remove_marker(&off);
    } else if was_off {
        let done = radio.set(false);
        if done {
            remove_marker(&off);
        }
        return Done::Start(Owner::Off, done.then_some(false));
    } else {
        match radio.is_on() {
            None => return Done::Start(Owner::Absent, None),
            Some(false) => return Done::Start(Owner::Off, Some(false)),
            Some(true) => {
                if let Err(e) = write_marker(marker, boot) {
                    eprintln!("folio-remarkable: Wi-Fi stays on: {e}");
                    return Done::Start(Owner::Absent, None);
                }
            }
        }
    }
    let done = radio.set(false);
    Done::Start(Owner::On, done.then_some(false))
}

impl Wifi {
    /// Switches nothing: the host, and tests.
    pub fn absent() -> Wifi {
        Wifi {
            radio: None,
            marker: PathBuf::new(),
            boot: String::new(),
            owner: Owner::Absent,
            on: None,
            job: None,
            wanted: false,
            asked: false,
            failed: None,
            since: None,
            looked: None,
            change: None,
        }
    }

    /// The tablet's own Wi-Fi; on anything else, [`Wifi::absent`].
    pub fn tablet(root: &Path) -> Wifi {
        let model = fs::read_to_string("/proc/device-tree/model").unwrap_or_default();
        if model.starts_with("reMarkable") {
            Wifi::new(Arc::new(Nmcli), root)
        } else {
            Wifi::absent()
        }
    }

    pub fn new(radio: Arc<dyn Radio>, root: &Path) -> Wifi {
        Wifi::with_boot_id(radio, root, Path::new(BOOT_ID))
    }

    /// [`Wifi::new`] with the boot's name in another file, for tests.
    fn with_boot_id(radio: Arc<dyn Radio>, root: &Path, boot_id: &Path) -> Wifi {
        let boot = fs::read_to_string(boot_id).unwrap_or_default();
        let mut w = Wifi {
            radio: Some(radio),
            marker: root.join("state").join("wifi-was-on"),
            boot: boot.trim().to_string(),
            owner: Owner::Unknown,
            ..Wifi::absent()
        };
        let (marker, boot) = (w.marker.clone(), w.boot.clone());
        w.run(move |r| take_over(r, &marker, &boot));
        w
    }

    fn run(&mut self, work: impl FnOnce(&dyn Radio) -> Done + Send + 'static) {
        let Some(radio) = self.radio.clone() else {
            return;
        };
        let (to, done) = channel();
        let spawned = std::thread::Builder::new()
            .name("wifi".into())
            .spawn(move || {
                let _ = to.send(work(&*radio));
            });
        match spawned {
            Ok(_) => self.job = Some(done),
            Err(e) => eprintln!("folio-remarkable: Wi-Fi: {e}"),
        }
    }

    fn set(&mut self, on: bool) {
        // The owner had it off: noted while it is on.
        let note = (self.owner == Owner::Off).then(|| off_marker(&self.marker));
        let boot = self.boot.clone();
        self.run(move |r| {
            if let Some(m) = note.as_deref().filter(|_| on) {
                if let Err(e) = write_marker(m, &boot) {
                    eprintln!("folio-remarkable: Wi-Fi stays off: {e}");
                    return Done::Set(on, false);
                }
            }
            let done = r.set(on);
            if let Some(m) = note.as_deref().filter(|_| !on && done) {
                remove_marker(m);
            }
            Done::Set(on, done)
        });
    }

    fn take(&mut self, done: Done) {
        self.job = None;
        match done {
            Done::Start(owner, on) => {
                self.owner = owner;
                self.on = on;
                match (owner, on) {
                    (_, Some(false)) => self.change = Some(false),
                    (Owner::On | Owner::Off, None) => self.failed = Some(false),
                    _ => {}
                }
            }
            Done::Set(on, true) => {
                self.on = Some(on);
                self.failed = None;
                self.change = Some(on);
            }
            Done::Set(on, false) => {
                eprintln!("folio-remarkable: nmcli could not switch Wi-Fi");
                self.on = None;
                self.failed = Some(on);
            }
        }
    }

    /// Whether the radio should be on; `None`: leave it as it is.
    fn target(&self) -> Option<bool> {
        match self.owner {
            Owner::On => Some(self.wanted),
            Owner::Off => Some(self.wanted && self.asked),
            Owner::Unknown | Owner::Absent => None,
        }
    }

    /// Takes a finished `nmcli` and starts the next. Never waits.
    pub fn poll(&mut self) {
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(done) => self.take(done),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.job = None,
            }
        }
        match self.target() {
            Some(on) if self.on != Some(on) && self.failed != Some(on) => self.set(on),
            _ => {}
        }
    }

    /// For a screen that is about to send, once per slice until the answer is
    /// not [`Reach::Waiting`]. Wants the radio on.
    pub fn reach(&mut self, now: Instant, address: impl FnOnce() -> Option<Ipv4Addr>) -> Reach {
        self.wanted = true;
        self.poll();
        let reach = self.look(now, address);
        if reach != Reach::Waiting {
            self.since = None;
            self.looked = None;
        }
        reach
    }

    fn look(&mut self, now: Instant, address: impl FnOnce() -> Option<Ipv4Addr>) -> Reach {
        match self.owner {
            Owner::Absent => return address().map_or(Reach::No, Reach::Up),
            Owner::Off if !self.asked => return Reach::Off,
            _ => {}
        }
        if self.failed == Some(true) {
            return Reach::No;
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_duration_since(since) >= ADDRESS_WAIT {
            return Reach::No;
        }
        let due = self
            .looked
            .is_none_or(|t| now.saturating_duration_since(t) >= LOOK_EVERY);
        if self.on == Some(true) && self.job.is_none() && due {
            self.looked = Some(now);
            if let Some(a) = address() {
                return Reach::Up(a);
            }
        }
        Reach::Waiting
    }

    /// "Turn on Wi-Fi": for this screen only.
    pub fn ask(&mut self) {
        self.asked = true;
        self.failed = None;
    }

    /// "Try again".
    pub fn retry(&mut self) {
        self.failed = None;
        self.since = None;
        self.looked = None;
    }

    /// Nothing is being sent: off, but a tap on "Turn on Wi-Fi" still holds.
    pub fn pause(&mut self) {
        if self.wanted {
            self.wanted = false;
            self.failed = None;
            self.since = None;
            self.looked = None;
            self.poll();
        }
    }

    /// The screen is left.
    pub fn leave(&mut self) {
        self.pause();
        self.asked = false;
    }

    /// The radio was switched, or first read, since the last call: `true` on.
    pub fn take_change(&mut self) -> Option<bool> {
        self.change.take()
    }

    /// Waits until `until` for the job that runs.
    fn wait(&mut self, until: Instant) -> bool {
        let Some(job) = &self.job else {
            return true;
        };
        match job.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(done) => self.take(done),
            Err(RecvTimeoutError::Disconnected) => self.job = None,
            Err(RecvTimeoutError::Timeout) => return false,
        }
        true
    }

    /// The owner has Wi-Fi on, but for Folio.
    pub fn owner_has_it_on(&self) -> bool {
        self.owner == Owner::On
    }

    /// Waits, at most `limit`, until the radio nobody wants any more is off.
    pub fn off_within(&mut self, limit: Duration) {
        let until = Instant::now() + limit;
        self.poll();
        while self.job.is_some() && self.wait(until) {
            self.poll();
        }
    }

    /// Folio ends: gives the radio back, waiting at most `limit`. What does
    /// not get done in time is left to `wifi-restore.sh`.
    pub fn finish(&mut self, limit: Duration) {
        let until = Instant::now() + limit;
        self.wanted = false;
        self.asked = false;
        if !self.wait(until) {
            return;
        }
        let back = match self.owner {
            Owner::On => true,
            Owner::Off => false,
            Owner::Unknown | Owner::Absent => return,
        };
        if self.on != Some(back) {
            self.set(back);
            if !self.wait(until) {
                return;
            }
        }
        if back && self.on == Some(true) {
            remove_marker(&self.marker);
        }
    }

    /// Waits until no job runs and none is to be started.
    #[cfg(test)]
    pub(crate) fn settle(&mut self) {
        let until = Instant::now() + Duration::from_secs(5);
        self.poll();
        while self.job.is_some() {
            assert!(self.wait(until), "a radio that does not answer");
            self.poll();
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex};

    use super::Radio;

    #[derive(Default)]
    struct State {
        on: Option<bool>,
        fails: bool,
        /// Every `set` so far.
        sets: Vec<bool>,
        busy: u32,
        most_busy: u32,
        gate: Option<Receiver<()>>,
    }

    #[derive(Clone, Default)]
    pub(crate) struct Fake(Arc<Mutex<State>>);

    impl Fake {
        pub fn new(on: Option<bool>) -> Fake {
            let f = Fake::default();
            f.0.lock().unwrap().on = on;
            f
        }
        pub fn on(&self) -> Option<bool> {
            self.0.lock().unwrap().on
        }
        pub fn sets(&self) -> Vec<bool> {
            self.0.lock().unwrap().sets.clone()
        }
        pub fn most_at_once(&self) -> u32 {
            self.0.lock().unwrap().most_busy
        }
        pub fn fail(&self, fails: bool) {
            self.0.lock().unwrap().fails = fails;
        }
        /// Every `set` from now waits for a send, or for the sender to go.
        pub fn hold(&self) -> Sender<()> {
            let (to, gate) = channel();
            self.0.lock().unwrap().gate = Some(gate);
            to
        }
    }

    impl Radio for Fake {
        fn is_on(&self) -> Option<bool> {
            self.on()
        }
        fn set(&self, on: bool) -> bool {
            let gate = {
                let mut s = self.0.lock().unwrap();
                s.busy += 1;
                s.most_busy = s.most_busy.max(s.busy);
                s.gate.take()
            };
            if let Some(g) = &gate {
                let _ = g.recv();
            }
            let mut s = self.0.lock().unwrap();
            if gate.is_some() && s.gate.is_none() {
                s.gate = gate;
            }
            s.busy -= 1;
            s.sets.push(on);
            if !s.fails {
                s.on = Some(on);
            }
            !s.fails
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Fake;
    use super::*;
    use tempfile::{tempdir, TempDir};

    const ADDR: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 24);
    const LONG: Duration = Duration::from_secs(5);

    fn keeper(on: Option<bool>) -> (Wifi, Fake, TempDir) {
        let d = tempdir().unwrap();
        let radio = Fake::new(on);
        let mut w = Wifi::new(Arc::new(radio.clone()), d.path());
        w.settle();
        (w, radio, d)
    }

    fn marked(d: &TempDir) -> bool {
        d.path().join("state/wifi-was-on").exists()
    }

    #[test]
    fn on_is_noted_and_turned_off() {
        let (mut w, radio, d) = keeper(Some(true));
        assert!(marked(&d));
        assert_eq!((radio.on(), radio.sets()), (Some(false), vec![false]));
        assert_eq!((w.take_change(), w.take_change()), (Some(false), None));
        w.finish(LONG);
        assert_eq!((radio.on(), marked(&d)), (Some(true), false));
        assert_eq!(w.take_change(), Some(true));
    }

    #[test]
    fn off_is_left_alone() {
        let (mut w, radio, d) = keeper(Some(false));
        let now = Instant::now();
        assert_eq!(w.reach(now, || Some(ADDR)), Reach::Off);
        w.settle();
        w.leave();
        w.finish(LONG);
        assert!(!marked(&d) && radio.sets().is_empty());
    }

    #[test]
    fn a_marker_left_behind_means_on() {
        let d = tempdir().unwrap();
        write_marker(&d.path().join("state/wifi-was-on"), "").unwrap();
        let radio = Fake::new(Some(false));
        let mut w = Wifi::new(Arc::new(radio.clone()), d.path());
        w.settle();
        assert_eq!((radio.on(), marked(&d)), (Some(false), true));
        w.finish(LONG);
        assert_eq!((radio.on(), marked(&d)), (Some(true), false));
    }

    #[test]
    fn without_nmcli_nothing_is_switched() {
        let (mut w, radio, d) = keeper(None);
        let now = Instant::now();
        assert_eq!(w.reach(now, || None), Reach::No);
        assert_eq!(w.reach(now, || Some(ADDR)), Reach::Up(ADDR));
        w.finish(LONG);
        assert!(!marked(&d) && radio.sets().is_empty());
        assert_eq!(Wifi::absent().reach(now, || Some(ADDR)), Reach::Up(ADDR));
    }

    #[test]
    fn it_waits_for_an_address_for_half_a_minute() {
        let (mut w, radio, _d) = keeper(Some(true));
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(w.reach(at(0), || None), Reach::Waiting);
        w.settle();
        assert_eq!(radio.on(), Some(true));
        assert_eq!(w.reach(at(100), || None), Reach::Waiting);
        // Looked at a moment ago.
        assert_eq!(w.reach(at(600), || Some(ADDR)), Reach::Waiting);
        assert_eq!(w.reach(at(1100), || Some(ADDR)), Reach::Up(ADDR));
        assert_eq!(w.reach(at(2000), || None), Reach::Waiting);
        assert_eq!(w.reach(at(32_000), || None), Reach::No);
        assert_eq!(w.reach(at(33_000), || None), Reach::Waiting, "again");
        w.pause();
        w.settle();
        assert_eq!(radio.on(), Some(false));
    }

    #[test]
    fn asked_for_one_screen_only() {
        let (mut w, radio, d) = keeper(Some(false));
        let now = Instant::now();
        w.ask();
        assert_eq!(w.reach(now, || None), Reach::Waiting);
        w.settle();
        assert_eq!(radio.on(), Some(true));
        w.pause();
        w.settle();
        assert_eq!(radio.on(), Some(false));
        assert_eq!(w.reach(now, || None), Reach::Waiting, "still asked");
        w.leave();
        w.settle();
        assert_eq!(w.reach(now, || None), Reach::Off);
        w.settle();
        assert_eq!((radio.on(), marked(&d)), (Some(false), false));
    }

    #[test]
    fn leaving_and_coming_back_ends_in_the_last_wish() {
        let (mut w, radio, _d) = keeper(Some(true));
        let now = Instant::now();
        let gate = radio.hold();
        w.reach(now, || None);
        for _ in 0..3 {
            w.leave();
            assert_eq!(w.reach(now, || Some(ADDR)), Reach::Waiting);
        }
        w.leave();
        drop(gate);
        w.settle();
        assert_eq!(radio.on(), Some(false));
        assert_eq!(radio.sets(), [false, true, false]);
        assert_eq!(radio.most_at_once(), 1);
    }

    #[test]
    fn a_stale_address_is_not_used_while_it_is_being_switched() {
        let (mut w, radio, _d) = keeper(Some(true));
        let now = Instant::now();
        w.reach(now, || None);
        w.settle();
        let gate = radio.hold();
        w.leave();
        assert_eq!(w.reach(now, || Some(ADDR)), Reach::Waiting);
        drop(gate);
        w.settle();
        assert_eq!(w.reach(now, || Some(ADDR)), Reach::Up(ADDR));
    }

    #[test]
    fn a_failure_is_not_tried_again_until_asked() {
        let (mut w, radio, d) = keeper(Some(true));
        radio.fail(true);
        let now = Instant::now();
        w.reach(now, || None);
        w.settle();
        assert_eq!(w.reach(now, || None), Reach::No);
        w.settle();
        assert_eq!(radio.sets(), [false, true]);
        w.retry();
        assert_eq!(w.reach(now, || None), Reach::Waiting);
        w.settle();
        assert_eq!(radio.sets(), [false, true, true]);
        w.finish(LONG);
        assert!(marked(&d), "left for the script");
    }

    #[test]
    fn a_slow_radio_does_not_hold_up_the_end() {
        let (mut w, radio, d) = keeper(Some(true));
        let _gate = radio.hold();
        let start = Instant::now();
        w.finish(Duration::from_millis(100));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(marked(&d));
    }

    #[test]
    fn what_was_asked_for_goes_off_at_the_end() {
        let (mut w, radio, d) = keeper(Some(false));
        w.ask();
        w.reach(Instant::now(), || None);
        w.finish(LONG);
        assert_eq!((radio.on(), marked(&d)), (Some(false), false));
        assert_eq!(radio.sets(), [true, false]);
    }

    fn noted_off(d: &TempDir) -> bool {
        d.path().join("state/wifi-was-off").exists()
    }

    /// A keeper in the boot `boot`, over the same folder.
    fn booted(d: &TempDir, radio: &Fake, boot: &str) -> Wifi {
        let id = d.path().join("boot_id");
        fs::write(&id, format!("{boot}\n")).unwrap();
        let mut w = Wifi::with_boot_id(Arc::new(radio.clone()), d.path(), &id);
        w.settle();
        w
    }

    #[test]
    fn turned_on_for_an_owner_who_had_it_off_is_noted() {
        let (mut w, radio, d) = keeper(Some(false));
        w.ask();
        w.reach(Instant::now(), || None);
        w.settle();
        assert!(noted_off(&d) && !marked(&d));
        w.leave();
        w.settle();
        assert!(!noted_off(&d));
        // A crash while it is on.
        w.ask();
        w.reach(Instant::now(), || None);
        w.settle();
        drop(w);
        assert_eq!((radio.on(), noted_off(&d)), (Some(true), true));
        let mut w = Wifi::new(Arc::new(radio.clone()), d.path());
        w.settle();
        assert_eq!((radio.on(), noted_off(&d)), (Some(false), false));
        assert_eq!(w.reach(Instant::now(), || None), Reach::Off);
        w.finish(LONG);
        assert_eq!((radio.on(), marked(&d)), (Some(false), false));
    }

    #[test]
    fn an_end_too_slow_to_turn_it_off_keeps_the_note() {
        let (mut w, radio, d) = keeper(Some(false));
        w.ask();
        w.reach(Instant::now(), || None);
        w.settle();
        let _gate = radio.hold();
        w.finish(Duration::from_millis(100));
        assert!(noted_off(&d));
    }

    #[test]
    fn of_both_notes_on_wins() {
        let d = tempdir().unwrap();
        for name in ["state/wifi-was-on", "state/wifi-was-off"] {
            write_marker(&d.path().join(name), "a").unwrap();
        }
        let radio = Fake::new(Some(true));
        let mut w = booted(&d, &radio, "a");
        assert_eq!((radio.on(), noted_off(&d)), (Some(false), false));
        w.finish(LONG);
        assert_eq!((radio.on(), marked(&d)), (Some(true), false));
    }

    #[test]
    fn a_note_from_another_boot_is_not_trusted() {
        // Flight mode, set after a restart.
        let d = tempdir().unwrap();
        let radio = Fake::new(Some(true));
        drop(booted(&d, &radio, "a"));
        let written = fs::read_to_string(d.path().join("state/wifi-was-on")).unwrap();
        assert_eq!(written, "a");
        let mut w = booted(&d, &radio, "b");
        assert!(!marked(&d));
        w.finish(LONG);
        assert_eq!(radio.on(), Some(false));
        // The same for the other note.
        write_marker(&d.path().join("state/wifi-was-off"), "a").unwrap();
        let radio = Fake::new(Some(true));
        let mut w = booted(&d, &radio, "b");
        assert!(marked(&d) && !noted_off(&d));
        w.finish(LONG);
        assert_eq!(radio.on(), Some(true));
    }

    #[test]
    fn without_a_boot_id_a_note_is_trusted() {
        let d = tempdir().unwrap();
        write_marker(&d.path().join("state/wifi-was-on"), "a").unwrap();
        let radio = Fake::new(Some(false));
        let gone = d.path().join("no-such-file");
        let mut w = Wifi::with_boot_id(Arc::new(radio.clone()), d.path(), &gone);
        w.settle();
        w.finish(LONG);
        assert_eq!((radio.on(), marked(&d)), (Some(true), false));
    }
}

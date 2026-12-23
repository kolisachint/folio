//! Pure five-finger gesture state machine and launch rate limiter.
//!
//! No device, clock or process access: the caller feeds multitouch-B
//! frames (one per SYN_REPORT, with a monotonic millisecond time) and
//! asks `tick` when no events arrive. That makes every rule unit
//! testable with recorded-style event sequences.
//!
//! Gesture: exactly five fingers down, the fifth within 400 ms of the
//! first, no finger moved more than about 5 mm from where it landed,
//! no palm (a contact whose touch-major axis exceeds the palm limit),
//! held for 1.5 s. Folio itself quits on a slightly longer five-finger
//! hold (remarkable/shell/page_view.cpp, 2 s), so one completed hold
//! must never fire twice: after a trigger, and after any suppression
//! by the caller, the machine stays blocked until every finger has
//! lifted. The caller likewise gets only one `Launch` per hold.

use std::collections::{BTreeMap, VecDeque};

/// Tunables. The movement and palm thresholds are in raw evdev axis
/// units; `main` derives them from the device's ABS ranges (about
/// 5 mm on a 1404x1872, 226 ppi panel, and a quarter of the smaller
/// axis for a palm).
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub arrival_window_ms: i64,
    pub hold_ms: i64,
    pub ignore_after_trigger_ms: i64,
    pub move_threshold: (i32, i32),
    pub palm_major_max: i32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            arrival_window_ms: 400,
            hold_ms: 1500,
            ignore_after_trigger_ms: 10_000,
            move_threshold: (512, 512),
            palm_major_max: i32::MAX / 2,
        }
    }
}

/// One multitouch-B contact change inside a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MtEvent {
    Down {
        slot: i32,
        x: i32,
        y: i32,
        /// ABS_MT_TOUCH_MAJOR, when the device reports it.
        major: Option<i32>,
    },
    Move {
        slot: i32,
        x: i32,
        y: i32,
        major: Option<i32>,
    },
    Up {
        slot: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing to do.
    None,
    /// The fifth finger just landed and a hold is now pending. The
    /// caller reads the unit states here (gate.rs), before this same
    /// hold can quit a running Folio.
    Armed,
    /// A complete, valid hold just finished. Fire at most once per
    /// hold: the machine stays blocked until all fingers lift, even
    /// if the caller decides not to launch (e.g. Folio is running and
    /// this same hold is about to quit it).
    Launch,
}

#[derive(Clone, Copy)]
struct Contact {
    start_x: i32,
    start_y: i32,
    x: i32,
    y: i32,
    major: Option<i32>,
    /// When this finger landed; the five landings must span at most
    /// the arrival window, including after a mid-hold finger swap.
    down_t: i64,
}

pub struct Gesture {
    cfg: Config,
    contacts: BTreeMap<i32, Contact>,
    /// Time the fifth valid finger landed, if a hold is in progress.
    held_since: Option<i64>,
    /// This attempt can no longer trigger (late finger, movement,
    /// palm, sixth finger, started inside the post-trigger ignore
    /// window, ...). Cleared only when every finger lifts.
    invalid: bool,
    /// A trigger (or a completed-but-suppressed hold) already fired
    /// for this hold; cleared only when every finger lifts.
    blocked: bool,
    /// Input from attempts starting before this time is ignored.
    ignore_until: i64,
    /// Last time seen, so a backwards clock never extends a hold.
    last_t: i64,
}

impl Gesture {
    pub fn new(cfg: Config) -> Self {
        Gesture {
            cfg,
            contacts: BTreeMap::new(),
            held_since: None,
            invalid: false,
            blocked: false,
            ignore_until: i64::MIN,
            last_t: i64::MIN,
        }
    }

    /// Drop all contact state (device gone, SYN_DROPPED). The next
    /// gesture must be five fresh downs. Failure-closed: a desync
    /// can lose a gesture, never invent one.
    pub fn reset(&mut self) {
        self.contacts.clear();
        self.held_since = None;
        self.invalid = false;
        self.blocked = false;
    }

    fn now(&mut self, t_ms: i64) -> i64 {
        if t_ms > self.last_t {
            self.last_t = t_ms;
        }
        self.last_t
    }

    /// Feed one SYN_REPORT frame. `t_ms` is the frame time.
    pub fn feed(&mut self, events: &[MtEvent], t_ms: i64) -> Action {
        let t = self.now(t_ms);
        let was_empty = self.contacts.is_empty();
        for ev in events {
            match *ev {
                MtEvent::Down { slot, x, y, major } => {
                    // A down on a live slot is a re-report: treat it
                    // as a move so the landing point is kept.
                    match self.contacts.get_mut(&slot) {
                        Some(c) => {
                            c.x = x;
                            c.y = y;
                            if major.is_some() {
                                c.major = major;
                            }
                        }
                        None => {
                            self.contacts.insert(
                                slot,
                                Contact {
                                    start_x: x,
                                    start_y: y,
                                    x,
                                    y,
                                    major,
                                    down_t: t,
                                },
                            );
                        }
                    }
                }
                MtEvent::Move { slot, x, y, major } => {
                    if let Some(c) = self.contacts.get_mut(&slot) {
                        c.x = x;
                        c.y = y;
                        if major.is_some() {
                            c.major = major;
                        }
                    }
                }
                MtEvent::Up { slot } => {
                    self.contacts.remove(&slot);
                }
            }
        }
        // Whole attempt ignored if it started inside the
        // post-trigger window.
        if was_empty && !self.contacts.is_empty() && t < self.ignore_until {
            self.invalid = true;
        }
        self.evaluate(t)
    }

    /// SYN_DROPPED: events were lost; nothing in the partial state
    /// can be trusted to complete a hold.
    pub fn on_syn_dropped(&mut self) {
        self.reset();
    }

    /// Called when poll wakes with no events (a still hold produces
    /// none): fire if the hold deadline has passed. `deadline()` says
    /// when the caller should wake for this.
    pub fn tick(&mut self, t_ms: i64) -> Action {
        let t = self.now(t_ms);
        self.evaluate(t)
    }

    /// Millisecond time at which `tick` could next change the
    /// outcome, if any. `None` means the caller may block in poll
    /// forever: no periodic wakeups while idle.
    pub fn deadline(&self) -> Option<i64> {
        if self.blocked || self.invalid || self.contacts.len() != 5 {
            return None;
        }
        self.held_since.map(|since| since + self.cfg.hold_ms)
    }

    fn evaluate(&mut self, t: i64) -> Action {
        if self.contacts.is_empty() {
            // Rearmed: the next attempt starts from nothing.
            self.held_since = None;
            self.invalid = false;
            self.blocked = false;
            return Action::None;
        }
        if self.contacts.len() > 5 {
            self.invalid = true;
            self.held_since = None;
            return Action::None;
        }
        if self.invalid || self.blocked {
            self.held_since = None;
            return Action::None;
        }
        // Movement and palm checks over the whole frame.
        let (tx, ty) = self.cfg.move_threshold;
        for c in self.contacts.values() {
            let moved = (c.x - c.start_x).abs() > tx || (c.y - c.start_y).abs() > ty;
            let palm = matches!(c.major, Some(m) if m > self.cfg.palm_major_max);
            if moved || palm {
                self.invalid = true;
                self.held_since = None;
                return Action::None;
            }
        }
        if self.contacts.len() != 5 {
            self.held_since = None;
            return Action::None;
        }
        // All five landings must lie within the arrival window. This
        // is checked on every frame, so a finger swapped in mid-hold
        // (down_t long after the others) voids the hold too.
        let earliest = self.contacts.values().map(|c| c.down_t).min().unwrap_or(t);
        let latest = self.contacts.values().map(|c| c.down_t).max().unwrap_or(t);
        if latest - earliest > self.cfg.arrival_window_ms {
            self.invalid = true;
            self.held_since = None;
            return Action::None;
        }
        match self.held_since {
            None => {
                self.held_since = Some(t);
                Action::Armed
            }
            Some(since) => {
                if t - since >= self.cfg.hold_ms {
                    if t < self.ignore_until {
                        self.blocked = true;
                        self.held_since = None;
                        return Action::None;
                    }
                    self.blocked = true;
                    self.held_since = None;
                    self.ignore_until = t.saturating_add(self.cfg.ignore_after_trigger_ms);
                    Action::Launch
                } else {
                    Action::None
                }
            }
        }
    }
}

/// At most `max` launches per `window_ms`, in memory only. The
/// caller counts a launch when it actually issues it. This is a
/// second line of defence behind folio-app's ExecStopPost resetting
/// xochitl's start counter before every start: even if a watcher
/// restart wipes this memory, folio-app's own start limit still
/// applies (see remarkable/launch/folio-app.service).
pub struct RateLimiter {
    max: usize,
    window_ms: i64,
    launches: VecDeque<i64>,
}

impl RateLimiter {
    pub fn new(max: usize, window_ms: i64) -> Self {
        RateLimiter {
            max,
            window_ms,
            launches: VecDeque::new(),
        }
    }

    /// Record a launch at `t_ms` if allowed; return whether it was.
    pub fn allow(&mut self, t_ms: i64) -> bool {
        let cutoff = t_ms.saturating_sub(self.window_ms);
        while matches!(self.launches.front(), Some(&old) if old <= cutoff) {
            self.launches.pop_front();
        }
        if self.launches.len() >= self.max {
            return false;
        }
        self.launches.push_back(t_ms);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config {
            arrival_window_ms: 400,
            hold_ms: 1500,
            ignore_after_trigger_ms: 10_000,
            move_threshold: (44, 34),
            palm_major_max: 1000,
        }
    }

    fn g() -> Gesture {
        Gesture::new(cfg())
    }

    fn down(slot: i32, x: i32, y: i32) -> MtEvent {
        MtEvent::Down {
            slot,
            x,
            y,
            major: None,
        }
    }

    fn down_major(slot: i32, x: i32, y: i32, major: i32) -> MtEvent {
        MtEvent::Down {
            slot,
            x,
            y,
            major: Some(major),
        }
    }

    fn mv(slot: i32, x: i32, y: i32) -> MtEvent {
        MtEvent::Move {
            slot,
            x,
            y,
            major: None,
        }
    }

    fn up(slot: i32) -> MtEvent {
        MtEvent::Up { slot }
    }

    /// Five fingers landing at t, t+80, ..., t+320 (inside 400 ms).
    fn five_down(m: &mut Gesture, t: i64) -> Action {
        let mut a = Action::None;
        for i in 0..5 {
            a = m.feed(&[down(i, 1000 + i * 100, 1000)], t + i64::from(i) * 80);
        }
        a
    }

    fn all_up(m: &mut Gesture, t: i64) {
        let ups: Vec<MtEvent> = (0..5).map(up).collect();
        m.feed(&ups, t);
    }

    #[test]
    fn five_fingers_held_triggers_at_1_5s() {
        let mut m = g();
        assert_eq!(five_down(&mut m, 1000), Action::Armed);
        assert_eq!(m.tick(1000 + 320 + 1499), Action::None);
        assert_eq!(m.tick(1000 + 320 + 1500), Action::Launch);
    }

    #[test]
    fn all_five_in_one_frame_triggers() {
        let mut m = g();
        let evs: Vec<MtEvent> = (0..5).map(|i| down(i, 500, 500)).collect();
        assert_eq!(m.feed(&evs, 0), Action::Armed);
        assert_eq!(m.tick(1500), Action::Launch);
    }

    #[test]
    fn four_fingers_never_trigger() {
        let mut m = g();
        for i in 0..4 {
            m.feed(&[down(i, 1000, 1000)], i64::from(i) * 50);
        }
        assert_eq!(m.tick(150), Action::None);
        assert_eq!(m.tick(60_000), Action::None);
    }

    #[test]
    fn six_fingers_never_trigger_then_rearm() {
        let mut m = g();
        for i in 0..6 {
            m.feed(&[down(i, 1000 + i * 100, 1000)], i64::from(i) * 50);
        }
        assert_eq!(m.tick(250 + 5000), Action::None);
        assert_eq!(m.tick(60_000), Action::None);
        // Lift everything (including the sixth), then a clean five.
        let ups: Vec<MtEvent> = (0..6).map(up).collect();
        m.feed(&ups, 61_000);
        five_down(&mut m, 70_000);
        assert_eq!(m.tick(70_000 + 320 + 1500), Action::Launch);
    }

    #[test]
    fn a_moving_finger_voids_the_hold() {
        let mut m = g();
        five_down(&mut m, 0);
        // Slot 2 drifts past the threshold mid-hold.
        m.feed(&[mv(2, 1200 + 45, 1000)], 600);
        assert_eq!(m.tick(320 + 1500), Action::None);
        assert_eq!(m.tick(10_000), Action::None);
        all_up(&mut m, 11_000);
        five_down(&mut m, 20_000);
        assert_eq!(m.tick(20_000 + 320 + 1500), Action::Launch);
    }

    #[test]
    fn movement_at_exactly_threshold_is_still_a_hold() {
        let mut m = g();
        five_down(&mut m, 0);
        m.feed(&[mv(1, 1100 + 44, 1000 + 34)], 600);
        assert_eq!(m.tick(320 + 1500), Action::Launch);
    }

    #[test]
    fn late_fifth_finger_voids_the_hold() {
        let mut m = g();
        for i in 0..4 {
            m.feed(&[down(i, 1000 + i * 100, 1000)], i64::from(i) * 50);
        }
        m.feed(&[down(4, 1400, 1000)], 401);
        assert_eq!(m.tick(401 + 1500), Action::None);
        assert_eq!(m.tick(10_000), Action::None);
    }

    #[test]
    fn fifth_finger_at_exactly_400ms_counts() {
        let mut m = g();
        for i in 0..4 {
            m.feed(&[down(i, 1000 + i * 100, 1000)], i64::from(i) * 50);
        }
        m.feed(&[down(4, 1400, 1000)], 400);
        assert_eq!(m.tick(400 + 1500), Action::Launch);
    }

    #[test]
    fn hold_too_short_does_not_trigger() {
        let mut m = g();
        five_down(&mut m, 0);
        assert_eq!(m.tick(320 + 1499), Action::None);
        all_up(&mut m, 320 + 1499);
        assert_eq!(m.tick(320 + 1500), Action::None);
    }

    #[test]
    fn lifting_one_finger_before_the_deadline_voids_it() {
        let mut m = g();
        five_down(&mut m, 0);
        m.feed(&[up(3)], 1000);
        assert_eq!(m.tick(320 + 1500), Action::None);
        // A replacement finger now is late (attempt is old).
        m.feed(&[down(3, 1300, 1000)], 1100);
        assert_eq!(m.tick(1100 + 1500), Action::None);
    }

    #[test]
    fn finger_swapped_in_mid_hold_voids_it() {
        let mut m = g();
        five_down(&mut m, 0);
        // One finger lifts and a fresh one lands at t=1000, in the
        // same frame: the five landings now span 1000 ms.
        m.feed(&[up(2), down(2, 1200, 1000)], 1000);
        assert_eq!(m.tick(320 + 1500), Action::None);
        assert_eq!(m.tick(1000 + 1500), Action::None);
    }

    #[test]
    fn palm_contact_voids_the_hold() {
        let mut m = g();
        for i in 0..4 {
            m.feed(&[down(i, 1000 + i * 100, 1000)], i64::from(i) * 50);
        }
        m.feed(&[down_major(4, 1400, 1000, 1001)], 200);
        assert_eq!(m.tick(200 + 1500), Action::None);
        all_up(&mut m, 5000);
        // A palm arriving as a move mid-hold also voids it.
        five_down(&mut m, 10_000);
        m.feed(
            &[MtEvent::Move {
                slot: 1,
                x: 1100,
                y: 1000,
                major: Some(5000),
            }],
            10_600,
        );
        assert_eq!(m.tick(10_000 + 320 + 1500), Action::None);
    }

    #[test]
    fn syn_dropped_voids_the_hold_and_state() {
        let mut m = g();
        five_down(&mut m, 0);
        m.on_syn_dropped();
        assert_eq!(m.deadline(), None);
        assert_eq!(m.tick(320 + 1500), Action::None);
        // Fresh downs after the drop work normally.
        five_down(&mut m, 5000);
        assert_eq!(m.tick(5000 + 320 + 1500), Action::Launch);
    }

    #[test]
    fn one_hold_fires_once_until_all_fingers_lift() {
        // The Folio-quit case: the same hold that triggers (and is
        // suppressed by the caller because Folio is running) passes
        // Folio's own 2 s quit hold while the fingers are still down.
        // It must not fire again when Folio exits mid-hold.
        let mut m = g();
        five_down(&mut m, 0);
        assert_eq!(m.tick(320 + 1500), Action::Launch);
        assert_eq!(m.tick(320 + 2000), Action::None);
        assert_eq!(m.feed(&[mv(0, 1000, 1000)], 320 + 3000), Action::None);
        assert_eq!(m.tick(320 + 5000), Action::None);
        all_up(&mut m, 320 + 5000);
        // Rearmed, but inside the 10 s post-trigger ignore window a
        // new attempt is ignored as a whole (see next test), so wait.
        five_down(&mut m, 320 + 1500 + 10_000);
        let base = 320 + 1500 + 10_000;
        assert_eq!(m.tick(base + 320 + 1500), Action::Launch);
    }

    #[test]
    fn attempts_starting_inside_ignore_window_are_ignored() {
        let mut m = g();
        five_down(&mut m, 0);
        assert_eq!(m.tick(320 + 1500), Action::Launch); // fires at 1820
        all_up(&mut m, 2000);
        // New attempt at 3000 (< 1820 + 10_000): ignored even though
        // its hold would finish after the window ends.
        five_down(&mut m, 3000);
        assert_eq!(m.tick(3000 + 320 + 1500), Action::None);
        assert_eq!(m.tick(20_000), Action::None);
        all_up(&mut m, 21_000);
        five_down(&mut m, 22_000);
        assert_eq!(m.tick(22_000 + 320 + 1500), Action::Launch);
    }

    #[test]
    fn deadline_only_while_a_hold_is_pending() {
        let mut m = g();
        assert_eq!(m.deadline(), None);
        five_down(&mut m, 0);
        assert_eq!(m.deadline(), Some(320 + 1500));
        assert_eq!(m.tick(320 + 1500), Action::Launch);
        assert_eq!(m.deadline(), None);
    }

    #[test]
    fn backwards_time_never_completes_a_hold_early() {
        let mut m = g();
        five_down(&mut m, 10_000);
        assert_eq!(m.tick(5), Action::None);
        assert_eq!(m.tick(10_320 + 1500), Action::Launch);
    }

    #[test]
    fn rate_limiter_allows_three_per_ten_minutes() {
        let mut r = RateLimiter::new(3, 600_000);
        assert!(r.allow(0));
        assert!(r.allow(60_000));
        assert!(r.allow(120_000));
        assert!(!r.allow(180_000));
        assert!(!r.allow(599_999));
        // The launch at t=0 leaves the window at t=600_000.
        assert!(r.allow(600_000));
        assert!(!r.allow(600_001));
    }

    #[test]
    fn rate_limiter_denied_attempts_do_not_consume_slots() {
        let mut r = RateLimiter::new(3, 600_000);
        assert!(r.allow(0));
        assert!(r.allow(1));
        assert!(r.allow(2));
        assert!(!r.allow(3));
        assert!(!r.allow(4));
        assert!(r.allow(600_002));
    }
}

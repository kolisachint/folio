//! Turns raw touch samples into gestures. Pure logic, no I/O.
//!
//! Every point is in panel coordinates after calibration (`Calibration`).
//! The app turns them into its own picture with `Rotation`.
//!
//! One finger (rules from DESIGN §7.7, thresholds in `GestureConfig`):
//! - Tap: finger up after a short press, moved `slop_px` or less.
//! - LongPress: finger still for `long_press_ms` (600 ms). It fires when the
//!   threshold passes (`poll`, or the next Move), so a timer can deliver it
//!   while the finger is still down. The Up that follows then gives `Release`,
//!   not a tap.
//! - LongHold: still `long_hold_ms` (3000 ms) after its LongPress. Fires once.
//! - Release: finger up after a LongPress or LongHold (for example to remove a
//!   name bubble).
//! - Swipe: the finger moved more than the slop and no LongPress fired. It is
//!   reported at finger-up, with the point where it went down and the total
//!   movement to the last position before the lift.
//! - A tap, long-press or swipe is reported at the point where the finger went
//!   down. Movement is measured from there.
//!
//! Two fingers (slots 0 and 1 only):
//! - A second finger landing while the first one is pressing cancels that
//!   press and starts a pinch. The start distance is at least 20 px. If the
//!   cancelled press had already given its LongPress, a `Release` follows.
//! - `PinchMove` is reported for each move of a pinching finger. Its `ratio` is
//!   the current distance over the start distance, in permille (1000 = unchanged).
//! - `PinchEnd` is reported when the first finger of the pinch lifts.
//!
//! Ignored fingers. The finger left over when a pinch ends is ignored until it
//! lifts, whichever slot it is in. So is a contact that has stayed within the
//! slop for `STUCK_MS` (10 s): a resting palm or bezel contact is ignored
//! after that. An ignored finger never pinches with, or cancels, another
//! finger. A new Down in the other slot starts a normal press, as if the
//! ignored finger were not there. An ignored finger's own LongPress and
//! LongHold still happen before it is ignored, and its lift still gives
//! `Release` if its LongPress fired.
//!
//! Cancellation and reset. A press whose LongPress already fired gives
//! `Release` when a second finger cancels it, and when a reset forgets it. A
//! pinch that has reported a `PinchMove` ends with `PinchEnd` at ratio 1000
//! (nothing changed) when a reset forgets it. A reset reports nothing else.
//!
//! Gestures that are due at the same time are queued and come out one per
//! call of `feed` or `poll`, in the order they were due.
//!
//! `TouchKind::Reset` (from a dropped sync on the device) forgets every finger
//! and any pending press or pinch, as described above.

use std::collections::VecDeque;

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Most fingers tracked at once: the device's Type B slots 0 and 1.
pub(crate) const MAX_FINGERS: usize = 2;

/// The start distance of a pinch is at least this many pixels, so a ratio
/// never divides by a tiny distance.
const MIN_PINCH_PX: f64 = 20.0;

/// A contact that stays within the slop this long counts as stuck, and is
/// ignored until it lifts. Its own LongPress and LongHold come first.
pub(crate) const STUCK_MS: u64 = 10_000;

/// Thresholds for the gesture recognizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureConfig {
    /// Hold time before a long-press fires, in milliseconds.
    pub long_press_ms: u64,
    /// Hold time before a long-hold fires, in milliseconds, counted from the
    /// finger going down (not from the long-press).
    pub long_hold_ms: u64,
    /// Movement allowed before a press is cancelled, in pixels (Euclidean).
    pub slop_px: u32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        GestureConfig {
            long_press_ms: 600,
            long_hold_ms: 3000,
            slop_px: 16,
        }
    }
}

/// One raw touch sample, already in panel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchSample {
    /// Monotonic time in milliseconds (same clock for all samples).
    pub t_ms: u64,
    /// Which finger: 0 or 1 (the device's multitouch slot). Ignored for
    /// `TouchKind::Reset`.
    pub finger: u8,
    pub kind: TouchKind,
}

/// What happened to the finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchKind {
    Down {
        x: i32,
        y: i32,
    },
    Move {
        x: i32,
        y: i32,
    },
    Up,
    /// The input stream lost events (SYN_DROPPED). Every finger is forgotten
    /// without an Up. See `GestureRecognizer::reset` for what it reports.
    Reset,
}

/// A finished or ongoing gesture, in panel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Tap {
        x: i32,
        y: i32,
    },
    LongPress {
        x: i32,
        y: i32,
    },
    /// One finger moved beyond the slop and lifted. `x,y` is where it went
    /// down. `dx,dy` is the movement from there to the last position before
    /// the lift.
    Swipe {
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
    },
    /// Still held without moving, `long_hold_ms` after it went down. Reported
    /// once. `x,y` is where it went down.
    LongHold {
        x: i32,
        y: i32,
    },
    /// The end of a press whose LongPress or LongHold fired. Sent when the
    /// finger lifts, when a second finger cancels the press, and when a reset
    /// forgets it. The app takes its bubble away on it.
    Release,
    /// Two fingers moved. `ratio` is the distance now over the distance when
    /// the second finger landed, in permille. `cx,cy` is the midpoint at the
    /// start of the pinch.
    PinchMove {
        ratio: u32,
        cx: i32,
        cy: i32,
    },
    /// The pinch ended. Sent when the first of the two fingers lifts, with
    /// the last positions. Also sent when a reset forgets a pinch that had
    /// reported a `PinchMove`: then `ratio` is 1000 (nothing changed).
    PinchEnd {
        ratio: u32,
        cx: i32,
        cy: i32,
    },
    /// The physical power button was pressed.
    Power,
}

/// Maps raw touch coordinates to screen coordinates.
///
/// Pipeline: invert (in raw space), swap, then scale to the 600x800 screen.
/// `max_x` and `max_y` are the inclusive maximum raw values of the raw X and Y
/// axes, before any swap. A max of 0 means "unknown": that axis is not
/// inverted or scaled. The default is the identity (then clamped to the
/// screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Calibration {
    pub swap_xy: bool,
    pub invert_x: bool,
    pub invert_y: bool,
    pub max_x: u32,
    pub max_y: u32,
}

impl Calibration {
    /// Map a raw point to a screen point, clamped to the screen.
    pub fn apply(&self, raw_x: i32, raw_y: i32) -> (i32, i32) {
        let mut x = raw_x as i64;
        let mut y = raw_y as i64;
        let mut range_x = self.max_x as i64;
        let mut range_y = self.max_y as i64;

        if self.invert_x && range_x > 0 {
            x = range_x - x;
        }
        if self.invert_y && range_y > 0 {
            y = range_y - y;
        }
        if self.swap_xy {
            std::mem::swap(&mut x, &mut y);
            std::mem::swap(&mut range_x, &mut range_y);
        }

        let sx = scale(x, range_x, SCREEN_WIDTH as i64 - 1);
        let sy = scale(y, range_y, SCREEN_HEIGHT as i64 - 1);
        (clamp(sx, SCREEN_WIDTH), clamp(sy, SCREEN_HEIGHT))
    }

    /// Calibrate the point in a sample.
    pub fn apply_sample(&self, s: TouchSample) -> TouchSample {
        let kind = match s.kind {
            TouchKind::Down { x, y } => {
                let (x, y) = self.apply(x, y);
                TouchKind::Down { x, y }
            }
            TouchKind::Move { x, y } => {
                let (x, y) = self.apply(x, y);
                TouchKind::Move { x, y }
            }
            TouchKind::Up => TouchKind::Up,
            TouchKind::Reset => TouchKind::Reset,
        };
        TouchSample {
            t_ms: s.t_ms,
            finger: s.finger,
            kind,
        }
    }
}

/// Scale `v` from `0..=range` to `0..=out_max`. A range of 0 means no scaling.
fn scale(v: i64, range: i64, out_max: i64) -> i64 {
    if range <= 0 {
        return v;
    }
    // Round to nearest.
    (v * out_max * 2 + range) / (range * 2)
}

fn clamp(v: i64, size: u32) -> i32 {
    v.clamp(0, size as i64 - 1) as i32
}

/// A point on the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Point {
    x: i32,
    y: i32,
}

/// Squared distance, so the slop check needs no square root.
fn dist2(a: Point, b: Point) -> i64 {
    let dx = (a.x - b.x) as i64;
    let dy = (a.y - b.y) as i64;
    dx * dx + dy * dy
}

/// A single finger that may still become a tap, long-press, long-hold or
/// swipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Press {
    t0: u64,
    /// Where the finger went down.
    down: Point,
    long_done: bool,
    hold_done: bool,
    /// Set once the finger has moved beyond the slop. It stays set.
    moved: bool,
    /// The point the finger has stayed within the slop of since `rest_t`.
    /// It moves when the finger gets beyond the slop of it.
    rest: Point,
    rest_t: u64,
}

/// What one finger slot is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Contact {
    /// Not touching.
    Up,
    /// The finger that may still become a tap, long-press, long-hold or
    /// swipe.
    Press(Press),
    /// One of the two fingers of a running pinch.
    Pinch,
    /// Ignored until it lifts. `long` is set when its LongPress fired, so its
    /// lift still gives `Release`.
    Ignored { long: bool },
}

/// Two fingers down. The reference values are taken when the second finger
/// lands.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pinch {
    start_dist: f64,
    cx: i32,
    cy: i32,
    /// True once a `PinchMove` has been reported.
    reported: bool,
}

/// The gesture state machine.
#[derive(Debug, Clone)]
pub struct GestureRecognizer {
    cfg: GestureConfig,
    /// Last known position of each finger. `None` while the finger is up.
    pos: [Option<Point>; MAX_FINGERS],
    contacts: [Contact; MAX_FINGERS],
    pinch: Option<Pinch>,
    /// Gestures that are due but not returned yet, oldest first.
    queue: VecDeque<Gesture>,
}

impl Default for GestureRecognizer {
    fn default() -> Self {
        Self::new(GestureConfig::default())
    }
}

impl GestureRecognizer {
    pub fn new(cfg: GestureConfig) -> Self {
        GestureRecognizer {
            cfg,
            pos: [None; MAX_FINGERS],
            contacts: [Contact::Up; MAX_FINGERS],
            pinch: None,
            queue: VecDeque::new(),
        }
    }

    /// Feed one sample. Returns the oldest gesture that is due, if any.
    ///
    /// Timers that are due at a Down or Move are queued before it is handled,
    /// so a long-press that was due before a move is reported first. A
    /// gesture still in the queue is returned by the next `feed` or `poll`.
    pub fn feed(&mut self, s: TouchSample) -> Option<Gesture> {
        let id = s.finger as usize;
        match s.kind {
            TouchKind::Reset => self.reset(),
            _ if id >= MAX_FINGERS => {}
            TouchKind::Down { x, y } => {
                if self.press_is_stuck(s.t_ms) {
                    // The pressing finger is stuck: its own timers come first.
                    self.expire(s.t_ms);
                }
                self.down(id, s.t_ms, Point { x, y });
            }
            TouchKind::Move { x, y } => {
                self.expire(s.t_ms);
                self.move_to(id, s.t_ms, Point { x, y });
            }
            TouchKind::Up => self.up(id, s.t_ms),
        }
        self.queue.pop_front()
    }

    /// Check the timers at `now_ms`. Returns the oldest gesture that is due,
    /// if any. A long-press fires once, after `long_press_ms` without
    /// movement. A long-hold fires once, `long_hold_ms` after the finger went
    /// down. Each is queued as soon as it is due, so none is lost.
    pub fn poll(&mut self, now_ms: u64) -> Option<Gesture> {
        self.expire(now_ms);
        self.queue.pop_front()
    }

    /// The time (same clock as `t_ms`) when `poll` next has something to
    /// report. `Some(0)` while a gesture is already queued. `None` if nothing
    /// is pending.
    pub fn next_deadline(&self) -> Option<u64> {
        if !self.queue.is_empty() {
            return Some(0);
        }
        let press = self.press()?;
        if press.moved {
            None
        } else if !press.long_done {
            Some(press.t0.saturating_add(self.cfg.long_press_ms))
        } else if !press.hold_done {
            Some(press.t0.saturating_add(self.cfg.long_hold_ms))
        } else {
            None
        }
    }

    /// Forget every finger and any pending press or pinch, as a dropped sync
    /// does. Nothing is lost that the app is showing:
    /// - a `Release` is queued for each press or ignored finger whose
    ///   LongPress fired, in slot order;
    /// - a `PinchEnd` with ratio 1000 is queued if the pinch had reported a
    ///   `PinchMove`.
    ///
    /// Gestures already queued stay queued.
    pub fn reset(&mut self) {
        for c in self.contacts {
            if has_long(c) {
                self.queue.push_back(Gesture::Release);
            }
        }
        if let Some(pinch) = self.pinch.take() {
            if pinch.reported {
                self.queue.push_back(Gesture::PinchEnd {
                    ratio: 1000,
                    cx: pinch.cx,
                    cy: pinch.cy,
                });
            }
        }
        self.pos = [None; MAX_FINGERS];
        self.contacts = [Contact::Up; MAX_FINGERS];
    }

    /// The pressing finger, if there is one.
    fn press(&self) -> Option<Press> {
        self.contacts.iter().find_map(|c| match c {
            Contact::Press(p) => Some(*p),
            _ => None,
        })
    }

    /// The slot of the pressing finger, if there is one.
    fn press_index(&self) -> Option<usize> {
        self.contacts
            .iter()
            .position(|c| matches!(c, Contact::Press(_)))
    }

    /// True while a finger is down in a way that still counts: a Press
    /// that has not stayed within the slop for `STUCK_MS`, or a finger
    /// of a running pinch. Ignored fingers (stuck, or left over from a
    /// pinch) do not count, so a ghost contact that never lifts stops
    /// counting after `STUCK_MS` of stillness, exactly as it stops
    /// producing gestures. Computed from `now_ms` without mutating: the
    /// stuck transition itself happens in `due`, as before.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Only the Linux reader calls it.
    pub(crate) fn any_active(&self, now_ms: u64) -> bool {
        self.contacts.iter().any(|c| match c {
            Contact::Press(p) => now_ms.saturating_sub(p.rest_t) < STUCK_MS,
            Contact::Pinch => true,
            _ => false,
        })
    }

    /// True if the pressing finger has stayed within the slop for `STUCK_MS`.
    fn press_is_stuck(&self, now: u64) -> bool {
        self.press()
            .is_some_and(|p| now.saturating_sub(p.rest_t) >= STUCK_MS)
    }

    /// Queue every timer gesture that is due at `now`.
    fn expire(&mut self, now: u64) {
        while let Some(g) = self.due(now) {
            self.queue.push_back(g);
        }
    }

    /// The next timer gesture due for the pressing finger at `now`, if any.
    /// Once its LongPress and LongHold have been given, a press that stays
    /// within the slop for `STUCK_MS` becomes ignored here, with no gesture.
    fn due(&mut self, now: u64) -> Option<Gesture> {
        let i = self.press_index()?;
        let Contact::Press(mut press) = self.contacts[i] else {
            return None;
        };
        let elapsed = now.saturating_sub(press.t0);
        if !press.moved {
            if !press.long_done && elapsed >= self.cfg.long_press_ms {
                press.long_done = true;
                self.contacts[i] = Contact::Press(press);
                return Some(Gesture::LongPress {
                    x: press.down.x,
                    y: press.down.y,
                });
            }
            if press.long_done && !press.hold_done && elapsed >= self.cfg.long_hold_ms {
                press.hold_done = true;
                self.contacts[i] = Contact::Press(press);
                return Some(Gesture::LongHold {
                    x: press.down.x,
                    y: press.down.y,
                });
            }
        }
        self.contacts[i] = if now.saturating_sub(press.rest_t) >= STUCK_MS {
            Contact::Ignored {
                long: press.long_done,
            }
        } else {
            Contact::Press(press)
        };
        None
    }

    /// A finger lands in slot `id` at time `t`.
    fn down(&mut self, id: usize, t: u64, p: Point) {
        match self.contacts[id] {
            // A third touch while a pinch runs is not a finger this recognizer
            // can use: the pinch goes on.
            Contact::Pinch => return,
            // This slot was still down, so its Up was missed. The old contact
            // is gone, and it gives its Release if its LongPress had fired.
            Contact::Press(_) | Contact::Ignored { .. } => {
                if has_long(self.contacts[id]) {
                    self.queue.push_back(Gesture::Release);
                }
                self.contacts[id] = Contact::Up;
            }
            Contact::Up => {}
        }
        self.pos[id] = Some(p);
        let other = 1 - id;
        match (self.contacts[other], self.pos[other]) {
            (Contact::Press(press), Some(q)) => {
                // The second finger: the first press becomes a pinch.
                if press.long_done {
                    self.queue.push_back(Gesture::Release);
                }
                self.contacts[other] = Contact::Pinch;
                self.contacts[id] = Contact::Pinch;
                self.pinch = Some(Pinch {
                    start_dist: (dist2(q, p) as f64).sqrt().max(MIN_PINCH_PX),
                    cx: (q.x + p.x) / 2,
                    cy: (q.y + p.y) / 2,
                    reported: false,
                });
            }
            // Nothing else is pressing (an ignored finger does not count), so
            // this is a normal press.
            _ => self.contacts[id] = Contact::Press(new_press(t, p)),
        }
    }

    fn move_to(&mut self, id: usize, t: u64, p: Point) {
        if self.pos[id].is_none() {
            return;
        }
        self.pos[id] = Some(p);
        match self.contacts[id] {
            Contact::Pinch => {
                if let Some(mut pinch) = self.pinch {
                    pinch.reported = true;
                    self.pinch = Some(pinch);
                    let ratio = self.pinch_ratio(&pinch);
                    self.queue.push_back(Gesture::PinchMove {
                        ratio,
                        cx: pinch.cx,
                        cy: pinch.cy,
                    });
                }
            }
            Contact::Press(mut press) => {
                let slop = self.cfg.slop_px as i64;
                if dist2(press.down, p) > slop * slop {
                    press.moved = true;
                }
                if dist2(press.rest, p) > slop * slop {
                    press.rest = p;
                    press.rest_t = t;
                }
                self.contacts[id] = Contact::Press(press);
            }
            Contact::Up | Contact::Ignored { .. } => {}
        }
    }

    fn up(&mut self, id: usize, t: u64) {
        let Some(last) = self.pos[id] else {
            return;
        };
        match self.contacts[id] {
            Contact::Pinch => {
                if let Some(pinch) = self.pinch.take() {
                    // Report with the last positions, then the other finger
                    // is ignored until it lifts.
                    let ratio = self.pinch_ratio(&pinch);
                    self.queue.push_back(Gesture::PinchEnd {
                        ratio,
                        cx: pinch.cx,
                        cy: pinch.cy,
                    });
                }
                let other = 1 - id;
                if self.contacts[other] == Contact::Pinch {
                    self.contacts[other] = Contact::Ignored { long: false };
                }
            }
            Contact::Press(press) => {
                let g = finish_press(press, last, t, self.cfg.long_press_ms);
                self.queue.push_back(g);
            }
            Contact::Ignored { long } => {
                if long {
                    self.queue.push_back(Gesture::Release);
                }
            }
            Contact::Up => {}
        }
        self.contacts[id] = Contact::Up;
        self.pos[id] = None;
    }

    /// Current distance between the two fingers over the start distance, in
    /// permille. Both fingers must be known, else 1000.
    fn pinch_ratio(&self, pinch: &Pinch) -> u32 {
        match (self.pos[0], self.pos[1]) {
            (Some(a), Some(b)) => {
                let now = (dist2(a, b) as f64).sqrt();
                (now * 1000.0 / pinch.start_dist).round() as u32
            }
            _ => 1000,
        }
    }
}

/// True if this contact's LongPress has fired, so ending it owes a `Release`.
fn has_long(c: Contact) -> bool {
    match c {
        Contact::Press(p) => p.long_done,
        Contact::Ignored { long } => long,
        Contact::Up | Contact::Pinch => false,
    }
}

fn new_press(t0: u64, p: Point) -> Press {
    Press {
        t0,
        down: p,
        long_done: false,
        hold_done: false,
        moved: false,
        rest: p,
        rest_t: t0,
    }
}

/// The gesture for a single finger that lifts at `t`, where it was at `last`.
/// A press that never fired a long-press and never moved is a tap. A press
/// that is still held past the long-press time (no timer fired in time) is a
/// long-press, as before.
fn finish_press(press: Press, last: Point, t: u64, long_press_ms: u64) -> Gesture {
    if press.long_done {
        Gesture::Release
    } else if press.moved {
        Gesture::Swipe {
            x: press.down.x,
            y: press.down.y,
            dx: last.x - press.down.x,
            dy: last.y - press.down.y,
        }
    } else if t.saturating_sub(press.t0) >= long_press_ms {
        Gesture::LongPress {
            x: press.down.x,
            y: press.down.y,
        }
    } else {
        Gesture::Tap {
            x: press.down.x,
            y: press.down.y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t: u64, finger: u8, kind: TouchKind) -> TouchSample {
        TouchSample {
            t_ms: t,
            finger,
            kind,
        }
    }
    fn down(t: u64, x: i32, y: i32) -> TouchSample {
        at(t, 0, TouchKind::Down { x, y })
    }
    fn mv(t: u64, x: i32, y: i32) -> TouchSample {
        at(t, 0, TouchKind::Move { x, y })
    }
    fn up(t: u64) -> TouchSample {
        at(t, 0, TouchKind::Up)
    }
    fn fdown(t: u64, f: u8, x: i32, y: i32) -> TouchSample {
        at(t, f, TouchKind::Down { x, y })
    }
    fn fmv(t: u64, f: u8, x: i32, y: i32) -> TouchSample {
        at(t, f, TouchKind::Move { x, y })
    }
    fn fup(t: u64, f: u8) -> TouchSample {
        at(t, f, TouchKind::Up)
    }

    fn rec() -> GestureRecognizer {
        GestureRecognizer::new(GestureConfig::default())
    }

    #[test]
    fn default_config_has_the_v6_thresholds() {
        let c = GestureConfig::default();
        assert_eq!(c.long_press_ms, 600);
        assert_eq!(c.long_hold_ms, 3000);
        assert_eq!(c.slop_px, 16);
    }

    #[test]
    fn quick_tap_reports_at_up_with_down_point() {
        let mut r = rec();
        assert_eq!(r.feed(down(0, 100, 200)), None);
        assert_eq!(r.feed(up(120)), Some(Gesture::Tap { x: 100, y: 200 }));
    }

    #[test]
    fn tap_just_under_threshold_is_a_tap() {
        let mut r = rec();
        r.feed(down(0, 5, 5));
        assert_eq!(r.feed(up(599)), Some(Gesture::Tap { x: 5, y: 5 }));
    }

    #[test]
    fn long_press_fires_from_poll_at_threshold() {
        let mut r = rec();
        r.feed(down(1000, 300, 400));
        assert_eq!(r.poll(1599), None);
        assert_eq!(r.poll(1600), Some(Gesture::LongPress { x: 300, y: 400 }));
        // Only once, and not before the hold time.
        assert_eq!(r.poll(2500), None);
    }

    #[test]
    fn long_hold_fires_once_at_3000_ms_from_the_down() {
        let mut r = rec();
        r.feed(down(0, 30, 40));
        assert_eq!(r.poll(600), Some(Gesture::LongPress { x: 30, y: 40 }));
        assert_eq!(r.poll(2999), None);
        assert_eq!(r.poll(3000), Some(Gesture::LongHold { x: 30, y: 40 }));
        assert_eq!(r.poll(9000), None);
    }

    #[test]
    fn long_hold_is_not_reported_without_a_long_press_first() {
        // Held from 0 to 3000 with no poll in between: the long-press is
        // reported first, the hold on the next poll.
        let mut r = rec();
        r.feed(down(0, 1, 1));
        assert_eq!(r.poll(3000), Some(Gesture::LongPress { x: 1, y: 1 }));
        assert_eq!(r.poll(3000), Some(Gesture::LongHold { x: 1, y: 1 }));
    }

    #[test]
    fn up_after_polled_long_press_is_a_release_not_a_tap() {
        let mut r = rec();
        r.feed(down(0, 1, 2));
        assert!(r.poll(600).is_some());
        assert_eq!(r.feed(up(900)), Some(Gesture::Release));
        // State is idle again: a new tap works.
        r.feed(down(1000, 7, 8));
        assert_eq!(r.feed(up(1050)), Some(Gesture::Tap { x: 7, y: 8 }));
    }

    #[test]
    fn release_follows_a_long_hold() {
        let mut r = rec();
        r.feed(down(0, 9, 9));
        r.poll(600);
        assert_eq!(r.poll(3000), Some(Gesture::LongHold { x: 9, y: 9 }));
        assert_eq!(r.feed(up(3100)), Some(Gesture::Release));
    }

    #[test]
    fn up_after_threshold_without_poll_is_long_press() {
        let mut r = rec();
        r.feed(down(0, 9, 9));
        assert_eq!(r.feed(up(650)), Some(Gesture::LongPress { x: 9, y: 9 }));
    }

    #[test]
    fn move_beyond_slop_makes_a_swipe_not_a_tap() {
        let mut r = rec();
        r.feed(down(0, 100, 100));
        assert_eq!(r.feed(mv(50, 121, 100)), None);
        assert_eq!(
            r.feed(up(100)),
            Some(Gesture::Swipe {
                x: 100,
                y: 100,
                dx: 21,
                dy: 0
            })
        );
    }

    #[test]
    fn swipe_reports_the_down_point_and_total_movement_at_up() {
        let mut r = rec();
        r.feed(down(0, 100, 300));
        // Moves are silent until the finger lifts.
        assert_eq!(r.feed(mv(40, 120, 300)), None);
        assert_eq!(r.feed(mv(60, 150, 340)), None);
        assert_eq!(
            r.feed(up(70)),
            Some(Gesture::Swipe {
                x: 100,
                y: 300,
                dx: 50,
                dy: 40
            })
        );
    }

    #[test]
    fn swipe_after_long_time_without_a_long_press_is_still_a_swipe() {
        // The finger moved first, so the long-press never arms.
        let mut r = rec();
        r.feed(down(0, 10, 10));
        r.feed(mv(100, 60, 10));
        assert_eq!(r.poll(900), None);
        assert_eq!(
            r.feed(up(1000)),
            Some(Gesture::Swipe {
                x: 10,
                y: 10,
                dx: 50,
                dy: 0
            })
        );
    }

    #[test]
    fn move_beyond_slop_cancels_long_press() {
        let mut r = rec();
        r.feed(down(0, 100, 100));
        r.feed(mv(300, 130, 100));
        assert_eq!(r.poll(900), None);
        assert!(matches!(r.feed(up(950)), Some(Gesture::Swipe { .. })));
    }

    #[test]
    fn move_exactly_slop_is_not_a_cancel() {
        let mut r = rec();
        r.feed(down(0, 100, 100));
        r.feed(mv(10, 116, 100));
        assert_eq!(r.feed(up(20)), Some(Gesture::Tap { x: 100, y: 100 }));
    }

    #[test]
    fn diagonal_move_uses_euclidean_distance() {
        // 11,11 is about 15.6 px: within the 16 px slop.
        let mut r = rec();
        r.feed(down(0, 0, 0));
        r.feed(mv(10, 11, 11));
        assert_eq!(r.feed(up(20)), Some(Gesture::Tap { x: 0, y: 0 }));
        // 12,12 is about 17.0 px: over the slop.
        let mut r = rec();
        r.feed(down(0, 0, 0));
        r.feed(mv(10, 12, 12));
        assert_eq!(
            r.feed(up(20)),
            Some(Gesture::Swipe {
                x: 0,
                y: 0,
                dx: 12,
                dy: 12
            })
        );
    }

    #[test]
    fn small_jitter_still_long_press() {
        let mut r = rec();
        r.feed(down(0, 50, 50));
        r.feed(mv(100, 55, 48));
        assert_eq!(r.poll(600), Some(Gesture::LongPress { x: 50, y: 50 }));
    }

    #[test]
    fn move_after_threshold_still_fires_long_press_first() {
        // The finger was still for 600 ms, then moved far. The long-press
        // was due before the move, so it is reported. The lift is a release.
        let mut r = rec();
        r.feed(down(0, 10, 10));
        assert_eq!(
            r.feed(mv(900, 200, 200)),
            Some(Gesture::LongPress { x: 10, y: 10 })
        );
        assert_eq!(r.feed(up(950)), Some(Gesture::Release));
    }

    #[test]
    fn moving_after_long_press_stops_the_long_hold() {
        let mut r = rec();
        r.feed(down(0, 0, 0));
        r.poll(600);
        assert_eq!(r.feed(mv(700, 50, 0)), None);
        assert_eq!(r.poll(3000), None);
        assert_eq!(r.next_deadline(), None);
        assert_eq!(r.feed(up(3100)), Some(Gesture::Release));
    }

    #[test]
    fn next_deadline_tracks_pending_press_only() {
        let mut r = rec();
        assert_eq!(r.next_deadline(), None);
        r.feed(down(500, 0, 0));
        assert_eq!(r.next_deadline(), Some(1100));
        r.feed(mv(600, 100, 0));
        assert_eq!(r.next_deadline(), None);
        r.feed(up(700));
        assert_eq!(r.next_deadline(), None);
        r.feed(down(800, 0, 0));
        r.poll(1400);
        // The long-press is done: the next thing is the hold, 3000 ms after
        // the down.
        assert_eq!(r.next_deadline(), Some(3800));
        assert_eq!(r.poll(3800), Some(Gesture::LongHold { x: 0, y: 0 }));
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn second_down_restarts_the_press() {
        let mut r = rec();
        r.feed(down(0, 0, 0));
        r.feed(down(700, 40, 40));
        assert_eq!(r.poll(800), None);
        assert_eq!(r.feed(up(900)), Some(Gesture::Tap { x: 40, y: 40 }));
    }

    #[test]
    fn any_active_counts_a_press_and_a_pinch_but_not_a_stuck_finger() {
        let mut r = GestureRecognizer::default();
        assert!(!r.any_active(0));
        r.feed(down(1_000, 100, 100));
        assert!(r.any_active(1_000), "a fresh press counts");
        assert!(r.any_active(1_000 + STUCK_MS - 1));
        assert!(
            !r.any_active(1_000 + STUCK_MS),
            "still for STUCK_MS: stuck, no longer counts"
        );
        // Moving beyond the slop refreshes the rest clock.
        let mut r = GestureRecognizer::default();
        r.feed(down(0, 100, 100));
        r.feed(mv(5_000, 300, 100));
        assert!(r.any_active(5_000 + STUCK_MS - 1));
        assert!(!r.any_active(5_000 + STUCK_MS));
        // A pinch's fingers count; lifting one ends that.
        let mut r = GestureRecognizer::default();
        r.feed(down(0, 100, 100));
        r.feed(at(10, 1, TouchKind::Down { x: 200, y: 100 }));
        assert!(r.any_active(10), "pinch fingers count");
        r.feed(at(20, 0, TouchKind::Up));
        assert!(
            !r.any_active(20),
            "after the pinch the leftover finger is ignored"
        );
    }

    #[test]
    fn stray_up_or_move_is_ignored() {
        let mut r = rec();
        assert_eq!(r.feed(up(0)), None);
        assert_eq!(r.feed(mv(1, 5, 5)), None);
        assert_eq!(r.poll(10_000), None);
    }

    #[test]
    fn up_of_a_finger_that_is_not_down_leaves_the_others_alone() {
        let mut r = rec();
        r.feed(down(0, 3, 3));
        assert_eq!(r.feed(fup(10, 1)), None);
        assert_eq!(r.feed(up(20)), Some(Gesture::Tap { x: 3, y: 3 }));
    }

    #[test]
    fn finger_ids_beyond_the_two_slots_are_ignored() {
        let mut r = rec();
        assert_eq!(r.feed(fdown(0, 2, 5, 5)), None);
        assert_eq!(r.poll(10_000), None);
        assert_eq!(r.feed(fup(20, 2)), None);
    }

    #[test]
    fn custom_config_is_used() {
        let mut r = GestureRecognizer::new(GestureConfig {
            long_press_ms: 300,
            long_hold_ms: 1000,
            slop_px: 5,
        });
        r.feed(down(0, 0, 0));
        assert_eq!(r.poll(299), None);
        assert_eq!(r.poll(300), Some(Gesture::LongPress { x: 0, y: 0 }));
        assert_eq!(r.poll(999), None);
        assert_eq!(r.poll(1000), Some(Gesture::LongHold { x: 0, y: 0 }));

        let mut r = GestureRecognizer::new(GestureConfig {
            long_press_ms: 300,
            long_hold_ms: 1000,
            slop_px: 5,
        });
        r.feed(down(0, 0, 0));
        r.feed(mv(10, 6, 0));
        assert_eq!(
            r.feed(up(20)),
            Some(Gesture::Swipe {
                x: 0,
                y: 0,
                dx: 6,
                dy: 0
            })
        );
    }

    #[test]
    fn second_finger_cancels_a_pending_tap() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        // The second finger lands: no tap for the first, a pinch starts.
        assert_eq!(r.feed(fdown(10, 1, 200, 100)), None);
        assert_eq!(
            r.feed(fup(20, 0)),
            Some(Gesture::PinchEnd {
                ratio: 1000,
                cx: 150,
                cy: 100
            })
        );
        // The remaining finger gives nothing.
        assert_eq!(r.feed(fup(30, 1)), None);
    }

    #[test]
    fn second_finger_cancels_a_pending_long_press() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        r.feed(fdown(100, 1, 200, 100));
        assert_eq!(r.poll(900), None);
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn second_finger_cancels_a_pending_swipe() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        r.feed(fmv(10, 0, 160, 100));
        r.feed(fdown(20, 1, 300, 100));
        assert_eq!(
            r.feed(fup(30, 1)),
            Some(Gesture::PinchEnd {
                ratio: 1000,
                cx: 230,
                cy: 100
            })
        );
        assert_eq!(r.feed(fup(40, 0)), None);
    }

    #[test]
    fn pinch_ratio_grows_and_the_midpoint_stays_at_the_start() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 400));
        r.feed(fdown(0, 1, 200, 400));
        // Start distance 100, midpoint (150, 400).
        assert_eq!(
            r.feed(fmv(10, 1, 300, 400)),
            Some(Gesture::PinchMove {
                ratio: 2000,
                cx: 150,
                cy: 400
            })
        );
        assert_eq!(
            r.feed(fmv(20, 0, 150, 400)),
            Some(Gesture::PinchMove {
                ratio: 1500,
                cx: 150,
                cy: 400
            })
        );
    }

    #[test]
    fn pinch_end_uses_the_last_positions_and_the_lifted_finger_last_point() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 400));
        r.feed(fdown(0, 1, 200, 400));
        r.feed(fmv(10, 1, 300, 400));
        r.feed(fmv(20, 0, 150, 400));
        // Finger 0 lifts with the positions (150,400) and (300,400).
        assert_eq!(
            r.feed(fup(30, 0)),
            Some(Gesture::PinchEnd {
                ratio: 1500,
                cx: 150,
                cy: 400
            })
        );
    }

    #[test]
    fn pinch_start_distance_is_floored_at_20_px() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        r.feed(fdown(0, 1, 105, 100));
        // Start distance is 5, floored to 20. Now 25 apart: 25 / 20 = 1.25.
        assert_eq!(
            r.feed(fmv(10, 1, 125, 100)),
            Some(Gesture::PinchMove {
                ratio: 1250,
                cx: 102,
                cy: 100
            })
        );
    }

    #[test]
    fn pinch_shrinks_below_1000() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        r.feed(fdown(0, 1, 300, 100));
        assert_eq!(
            r.feed(fmv(10, 1, 200, 100)),
            Some(Gesture::PinchMove {
                ratio: 500,
                cx: 200,
                cy: 100
            })
        );
    }

    #[test]
    fn after_pinch_end_the_remaining_finger_gives_nothing_until_all_up() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        r.feed(fdown(0, 1, 200, 100));
        assert!(matches!(r.feed(fup(10, 0)), Some(Gesture::PinchEnd { .. })));
        assert_eq!(r.feed(fmv(20, 1, 250, 100)), None);
        assert_eq!(r.feed(fup(30, 1)), None);
        // All up: a new single finger taps.
        r.feed(fdown(40, 0, 7, 8));
        assert_eq!(r.feed(fup(50, 0)), Some(Gesture::Tap { x: 7, y: 8 }));
    }

    #[test]
    fn pinch_move_events_are_silent_after_the_first_finger_lifted() {
        let mut r = rec();
        r.feed(fdown(0, 0, 0, 0));
        r.feed(fdown(0, 1, 100, 0));
        r.feed(fup(5, 1));
        assert_eq!(r.feed(fmv(10, 0, 50, 0)), None);
        assert_eq!(r.poll(10_000), None);
    }

    #[test]
    fn reset_clears_everything_without_a_gesture() {
        let mut r = rec();
        r.feed(down(0, 0, 0));
        assert_eq!(r.feed(at(10, 0, TouchKind::Reset)), None);
        assert_eq!(r.next_deadline(), None);
        assert_eq!(r.poll(10_000), None);
        // The lift that the reset swallowed is not reported now.
        assert_eq!(r.feed(up(20)), None);
        r.feed(down(30, 4, 4));
        assert_eq!(r.feed(up(40)), Some(Gesture::Tap { x: 4, y: 4 }));
    }

    #[test]
    fn reset_during_a_pinch_forgets_both_fingers() {
        let mut r = rec();
        r.feed(fdown(0, 0, 0, 0));
        r.feed(fdown(0, 1, 100, 0));
        r.feed(fmv(10, 1, 200, 0));
        // The pinch had reported a move, so the reset ends it: nothing changed.
        assert_eq!(
            r.feed(at(20, 0, TouchKind::Reset)),
            Some(Gesture::PinchEnd {
                ratio: 1000,
                cx: 50,
                cy: 0
            })
        );
        assert_eq!(r.feed(fmv(30, 1, 300, 0)), None);
        assert_eq!(r.feed(fup(40, 0)), None);
        assert_eq!(r.feed(fup(50, 1)), None);
        r.feed(fdown(60, 0, 9, 9));
        assert_eq!(r.feed(fup(70, 0)), Some(Gesture::Tap { x: 9, y: 9 }));
    }

    #[test]
    fn calibration_default_is_identity_inside_screen() {
        let c = Calibration::default();
        assert_eq!(c.apply(0, 0), (0, 0));
        assert_eq!(c.apply(300, 400), (300, 400));
        assert_eq!(c.apply(599, 799), (599, 799));
    }

    #[test]
    fn calibration_default_clamps_outside_screen() {
        let c = Calibration::default();
        assert_eq!(c.apply(-5, -1), (0, 0));
        assert_eq!(c.apply(900, 900), (599, 799));
    }

    #[test]
    fn calibration_scales_raw_range_to_screen() {
        let c = Calibration {
            max_x: 1199,
            max_y: 1599,
            ..Calibration::default()
        };
        assert_eq!(c.apply(0, 0), (0, 0));
        assert_eq!(c.apply(1199, 1599), (599, 799));
        // Midpoint rounds to nearest.
        assert_eq!(c.apply(600, 800), (300, 400));
    }

    #[test]
    fn calibration_inverts_in_raw_space() {
        let c = Calibration {
            invert_x: true,
            max_x: 599,
            ..Calibration::default()
        };
        assert_eq!(c.apply(0, 10), (599, 10));
        assert_eq!(c.apply(599, 10), (0, 10));
    }

    #[test]
    fn calibration_invert_without_range_is_ignored() {
        let c = Calibration {
            invert_x: true,
            ..Calibration::default()
        };
        assert_eq!(c.apply(10, 10), (10, 10));
    }

    #[test]
    fn calibration_swap_exchanges_axes_and_ranges() {
        // Raw X runs 0..=799 and raw Y runs 0..=1199. After the swap, raw
        // Y drives screen X (scaled to 599) and raw X drives screen Y.
        let c = Calibration {
            swap_xy: true,
            max_x: 799,
            max_y: 1199,
            ..Calibration::default()
        };
        assert_eq!(c.apply(0, 0), (0, 0));
        assert_eq!(c.apply(0, 1199), (599, 0));
        assert_eq!(c.apply(799, 0), (0, 799));
    }

    #[test]
    fn calibration_apply_sample_maps_points_only() {
        let c = Calibration {
            invert_y: true,
            max_y: 100,
            ..Calibration::default()
        };
        let s = c.apply_sample(TouchSample {
            t_ms: 42,
            finger: 1,
            kind: TouchKind::Move { x: 3, y: 0 },
        });
        assert_eq!(s.t_ms, 42);
        assert_eq!(s.finger, 1);
        // Raw y 0 inverts to 100 (the top of its range), which scales to 799.
        // Raw x has no range, so it is unscaled.
        assert_eq!(s.kind, TouchKind::Move { x: 3, y: 799 });
        assert_eq!(c.apply_sample(up(7)).kind, TouchKind::Up);
        assert_eq!(
            c.apply_sample(at(8, 0, TouchKind::Reset)).kind,
            TouchKind::Reset
        );
    }

    #[test]
    fn a_second_finger_after_a_long_press_gives_release_then_a_pinch() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        assert_eq!(r.poll(600), Some(Gesture::LongPress { x: 100, y: 100 }));
        // The second finger cancels the press. Its bubble is taken away.
        assert_eq!(r.feed(fdown(700, 1, 300, 100)), Some(Gesture::Release));
        assert_eq!(
            r.feed(fup(750, 1)),
            Some(Gesture::PinchEnd {
                ratio: 1000,
                cx: 200,
                cy: 100
            })
        );
        assert_eq!(r.feed(fup(800, 0)), None);
    }

    #[test]
    fn reset_after_a_long_press_gives_release() {
        let mut r = rec();
        r.feed(fdown(0, 0, 5, 5));
        assert_eq!(r.poll(600), Some(Gesture::LongPress { x: 5, y: 5 }));
        assert_eq!(r.feed(at(700, 0, TouchKind::Reset)), Some(Gesture::Release));
        assert_eq!(r.feed(fup(800, 0)), None);
        r.feed(fdown(900, 0, 7, 8));
        assert_eq!(r.feed(fup(950, 0)), Some(Gesture::Tap { x: 7, y: 8 }));
    }

    #[test]
    fn reset_during_a_pinch_without_a_move_gives_nothing() {
        let mut r = rec();
        r.feed(fdown(0, 0, 0, 0));
        r.feed(fdown(0, 1, 100, 0));
        assert_eq!(r.feed(at(10, 0, TouchKind::Reset)), None);
        assert_eq!(r.feed(fup(20, 1)), None);
    }

    #[test]
    fn after_a_pinch_the_other_slot_gives_tap_long_press_long_hold_and_swipe() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 400));
        r.feed(fdown(0, 1, 200, 400));
        assert!(matches!(r.feed(fup(10, 0)), Some(Gesture::PinchEnd { .. })));
        // Finger 1 is left over and ignored. Finger 0 is a normal press again.
        assert_eq!(r.feed(fdown(100, 0, 50, 50)), None);
        assert_eq!(r.feed(fup(150, 0)), Some(Gesture::Tap { x: 50, y: 50 }));
        assert_eq!(r.feed(fdown(200, 0, 60, 60)), None);
        assert_eq!(r.poll(800), Some(Gesture::LongPress { x: 60, y: 60 }));
        assert_eq!(r.poll(3200), Some(Gesture::LongHold { x: 60, y: 60 }));
        assert_eq!(r.feed(fup(3300, 0)), Some(Gesture::Release));
        assert_eq!(r.feed(fdown(4000, 0, 100, 100)), None);
        assert_eq!(r.feed(fmv(4010, 0, 150, 100)), None);
        assert_eq!(
            r.feed(fup(4020, 0)),
            Some(Gesture::Swipe {
                x: 100,
                y: 100,
                dx: 50,
                dy: 0
            })
        );
        // The ignored finger moves and lifts: nothing.
        assert_eq!(r.feed(fmv(4100, 1, 250, 400)), None);
        assert_eq!(r.feed(fup(5000, 1)), None);
    }

    #[test]
    fn pinch_leftover_in_slot_0_does_not_block_taps_in_slot_1() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 400));
        r.feed(fdown(0, 1, 200, 400));
        // Finger 1 lifts first, so finger 0 is the leftover.
        assert!(matches!(r.feed(fup(10, 1)), Some(Gesture::PinchEnd { .. })));
        assert_eq!(r.feed(fdown(100, 1, 300, 300)), None);
        assert_eq!(r.feed(fup(150, 1)), Some(Gesture::Tap { x: 300, y: 300 }));
        assert_eq!(r.feed(fmv(200, 0, 120, 400)), None);
        assert_eq!(r.feed(fup(300, 0)), None);
        assert_eq!(r.next_deadline(), None);
    }

    #[test]
    fn a_young_resting_finger_makes_the_first_tap_a_pinch_then_taps_work() {
        // Within 10 s a resting finger is indistinguishable from a real one.
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        assert_eq!(r.feed(fdown(2_000, 1, 300, 100)), None);
        assert_eq!(
            r.feed(fup(2_100, 1)),
            Some(Gesture::PinchEnd {
                ratio: 1000,
                cx: 200,
                cy: 100
            })
        );
        // The resting finger is now ignored, so the next tap is a tap.
        assert_eq!(r.feed(fdown(3_000, 1, 300, 100)), None);
        assert_eq!(r.feed(fup(3_100, 1)), Some(Gesture::Tap { x: 300, y: 100 }));
    }

    #[test]
    fn a_resting_finger_still_for_10_s_no_longer_turns_taps_into_pinches() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        assert_eq!(r.poll(600), Some(Gesture::LongPress { x: 100, y: 100 }));
        assert_eq!(r.poll(3000), Some(Gesture::LongHold { x: 100, y: 100 }));
        // Still for 10 s: a tap in slot 1 is a plain tap.
        assert_eq!(r.feed(fdown(10_000, 1, 300, 300)), None);
        assert_eq!(
            r.feed(fup(10_060, 1)),
            Some(Gesture::Tap { x: 300, y: 300 })
        );
        // Its own lift still gives the Release for its LongPress.
        assert_eq!(r.feed(fup(10_100, 0)), Some(Gesture::Release));
    }

    #[test]
    fn a_resting_finger_gives_its_long_press_and_hold_before_it_is_ignored() {
        // The resting finger's timers were never polled. Its LongPress and
        // LongHold come out first, in order, then it is ignored.
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 100));
        assert_eq!(
            r.feed(fdown(11_000, 1, 300, 300)),
            Some(Gesture::LongPress { x: 100, y: 100 })
        );
        assert_eq!(r.poll(11_000), Some(Gesture::LongHold { x: 100, y: 100 }));
        assert_eq!(r.poll(11_000), None);
        assert_eq!(
            r.feed(fup(11_050, 1)),
            Some(Gesture::Tap { x: 300, y: 300 })
        );
    }

    #[test]
    fn a_finger_that_keeps_moving_is_not_stuck() {
        let mut r = rec();
        r.feed(fdown(0, 0, 0, 0));
        // 20 px every half second for 6 s: never still for 10 s, and never
        // still long enough for a LongPress.
        for i in 1..=12u64 {
            r.feed(fmv(i * 500, 0, (i as i32) * 20, 0));
        }
        assert_eq!(r.feed(fdown(12_500, 1, 300, 0)), None);
        assert!(matches!(
            r.feed(fup(12_600, 1)),
            Some(Gesture::PinchEnd { .. })
        ));
    }

    #[test]
    fn a_moved_finger_that_then_rests_is_ignored_after_10_s() {
        let mut r = rec();
        r.feed(fdown(0, 0, 0, 0));
        r.feed(fmv(500, 0, 100, 0));
        // Rested since 500 ms: at 10.5 s a tap in slot 1 is a plain tap.
        assert_eq!(r.feed(fdown(10_500, 1, 300, 300)), None);
        assert_eq!(
            r.feed(fup(10_600, 1)),
            Some(Gesture::Tap { x: 300, y: 300 })
        );
        // It was moved, but ignored: its lift gives no swipe.
        assert_eq!(r.feed(fup(10_700, 0)), None);
    }

    #[test]
    fn a_real_pinch_works_again_after_an_earlier_pinch() {
        let mut r = rec();
        r.feed(fdown(0, 0, 100, 400));
        r.feed(fdown(0, 1, 200, 400));
        assert_eq!(
            r.feed(fmv(10, 1, 300, 400)),
            Some(Gesture::PinchMove {
                ratio: 2000,
                cx: 150,
                cy: 400
            })
        );
        assert!(matches!(r.feed(fup(20, 0)), Some(Gesture::PinchEnd { .. })));
        assert_eq!(r.feed(fup(30, 1)), None);
        // Both lifted. A new pinch works.
        assert_eq!(r.feed(fdown(100, 0, 100, 400)), None);
        assert_eq!(r.feed(fdown(100, 1, 200, 400)), None);
        assert_eq!(
            r.feed(fmv(110, 1, 150, 400)),
            Some(Gesture::PinchMove {
                ratio: 500,
                cx: 150,
                cy: 400
            })
        );
        assert_eq!(
            r.feed(fup(120, 1)),
            Some(Gesture::PinchEnd {
                ratio: 500,
                cx: 150,
                cy: 400
            })
        );
    }

    #[test]
    fn reset_releases_every_contact_whose_long_press_fired() {
        let mut r = rec();
        // Slot 1 rests, its LongPress fires, and it goes stuck when slot 0 lands.
        r.feed(fdown(0, 1, 500, 500));
        assert_eq!(r.poll(600), Some(Gesture::LongPress { x: 500, y: 500 }));
        assert_eq!(
            r.feed(fdown(11_000, 0, 100, 100)),
            Some(Gesture::LongHold { x: 500, y: 500 })
        );
        assert_eq!(r.poll(11_600), Some(Gesture::LongPress { x: 100, y: 100 }));
        // Both LongPresses fired: two Releases, one after the other.
        assert_eq!(
            r.feed(at(11_700, 0, TouchKind::Reset)),
            Some(Gesture::Release)
        );
        assert_eq!(r.poll(11_700), Some(Gesture::Release));
        assert_eq!(r.poll(11_700), None);
    }
}

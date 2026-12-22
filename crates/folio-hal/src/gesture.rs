//! Turns raw touch samples into gestures. Pure logic, no I/O.
//!
//! Every point is in panel coordinates after calibration (`Calibration`).
//! The app turns them into its own picture with `Rotation`.
//!
//! One finger (rules from DESIGN §7.7, thresholds in `GestureConfig`):
//! - Tap: finger up after a short press, moved `slop_px` or less.
//! - LongPress: finger still for `long_press_ms` (600 ms). It fires when the
//!   threshold passes (`poll`), so a timer can deliver it while the finger is
//!   still down. The Up that follows then gives `Release`, not a tap.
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
//! - The second finger landing cancels a pending tap, long-press or swipe and
//!   starts a pinch. Its start distance is at least 20 px.
//! - `PinchMove` is reported for each move while both fingers are down. Its
//!   `ratio` is the current distance over the start distance, in permille
//!   (1000 = unchanged).
//! - `PinchEnd` is reported when the first finger lifts. The other finger then
//!   gives nothing until it lifts too.
//!
//! `TouchKind::Reset` (from a dropped sync on the device) clears every finger
//! and any pending gesture, and reports nothing.

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Most fingers tracked at once: the device's Type B slots 0 and 1.
pub(crate) const MAX_FINGERS: usize = 2;

/// The start distance of a pinch is at least this many pixels, so a ratio
/// never divides by a tiny distance.
const MIN_PINCH_PX: f64 = 20.0;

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
    /// The input stream lost events (SYN_DROPPED). Every finger is treated as
    /// lifted, with no gesture.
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
    /// The finger lifted after a LongPress or LongHold.
    Release,
    /// Two fingers moved. `ratio` is the distance now over the distance when
    /// the second finger landed, in permille. `cx,cy` is the midpoint at the
    /// start of the pinch.
    PinchMove {
        ratio: u32,
        cx: i32,
        cy: i32,
    },
    /// The first of the two fingers lifted. Same fields as `PinchMove`, with
    /// the last positions.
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
    finger: u8,
    t0: u64,
    x0: i32,
    y0: i32,
    long_done: bool,
    hold_done: bool,
    /// Set once the finger has moved beyond the slop. It stays set.
    moved: bool,
}

/// Two fingers down. The reference values are taken when the second finger
/// lands.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pinch {
    start_dist: f64,
    cx: i32,
    cy: i32,
    /// True once the first finger lifted. Nothing more is reported until all
    /// fingers are up.
    ended: bool,
}

/// The gesture state machine.
#[derive(Debug, Clone, Copy)]
pub struct GestureRecognizer {
    cfg: GestureConfig,
    /// Last known position of each finger. `None` while the finger is up.
    fingers: [Option<Point>; MAX_FINGERS],
    press: Option<Press>,
    pinch: Option<Pinch>,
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
            fingers: [None; MAX_FINGERS],
            press: None,
            pinch: None,
        }
    }

    /// Feed one sample. Returns a gesture if one is finished or reported now.
    ///
    /// Before handling a move, any long-press or long-hold that was due by its
    /// time is reported first. Only one gesture comes back per call. A timer
    /// gesture that is still due is returned by the next `poll`.
    pub fn feed(&mut self, s: TouchSample) -> Option<Gesture> {
        if let TouchKind::Reset = s.kind {
            self.reset();
            return None;
        }
        let id = s.finger;
        if id as usize >= MAX_FINGERS {
            return None;
        }
        match s.kind {
            TouchKind::Down { x, y } => self.down(id, s.t_ms, Point { x, y }),
            TouchKind::Move { x, y } => self.move_to(id, s.t_ms, Point { x, y }),
            TouchKind::Up => self.up(id, s.t_ms),
            TouchKind::Reset => None,
        }
    }

    /// Check the timer at `now_ms`. Returns a long-press once, when the hold
    /// time has passed without movement. Returns a long-hold once, later.
    pub fn poll(&mut self, now_ms: u64) -> Option<Gesture> {
        let cfg = self.cfg;
        let press = self.press.as_mut()?;
        if press.moved {
            return None;
        }
        let elapsed = now_ms.saturating_sub(press.t0);
        if !press.long_done {
            if elapsed >= cfg.long_press_ms {
                press.long_done = true;
                return Some(Gesture::LongPress {
                    x: press.x0,
                    y: press.y0,
                });
            }
        } else if !press.hold_done && elapsed >= cfg.long_hold_ms {
            press.hold_done = true;
            return Some(Gesture::LongHold {
                x: press.x0,
                y: press.y0,
            });
        }
        None
    }

    /// The time (same clock as `t_ms`) when `poll` next has something to
    /// report. `None` if nothing is pending.
    pub fn next_deadline(&self) -> Option<u64> {
        let press = self.press?;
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

    /// Forget every finger and pending gesture. Nothing is reported.
    pub fn reset(&mut self) {
        self.fingers = [None; MAX_FINGERS];
        self.press = None;
        self.pinch = None;
    }

    fn down(&mut self, id: u8, t: u64, p: Point) -> Option<Gesture> {
        let i = id as usize;
        if self.fingers[i].is_some() {
            // This finger is already down (its up was missed). Start its press
            // again, unless a pinch is running.
            if self.pinch.is_none() {
                self.fingers[i] = Some(p);
                self.press = Some(new_press(id, t, p));
            }
            return None;
        }
        let other = self.fingers[1 - i];
        self.fingers[i] = Some(p);
        match other {
            None => {
                self.press = Some(new_press(id, t, p));
            }
            Some(q) => {
                // The second finger: cancel any pending tap, long-press or
                // swipe, and start a pinch. A third finger is not possible.
                if self.pinch.is_none() {
                    self.press = None;
                    self.pinch = Some(Pinch {
                        start_dist: (dist2(q, p) as f64).sqrt().max(MIN_PINCH_PX),
                        cx: (q.x + p.x) / 2,
                        cy: (q.y + p.y) / 2,
                        ended: false,
                    });
                }
            }
        }
        None
    }

    fn move_to(&mut self, id: u8, t: u64, p: Point) -> Option<Gesture> {
        let i = id as usize;
        self.fingers[i]?;
        self.fingers[i] = Some(p);
        if let Some(pinch) = self.pinch {
            if pinch.ended {
                return None;
            }
            return Some(Gesture::PinchMove {
                ratio: self.pinch_ratio(&pinch),
                cx: pinch.cx,
                cy: pinch.cy,
            });
        }
        // A long-press that was due before this move is reported first.
        let fired = self.poll(t);
        let slop = self.cfg.slop_px as i64;
        if let Some(press) = &mut self.press {
            if press.finger == id && !press.moved {
                let at_down = Point {
                    x: press.x0,
                    y: press.y0,
                };
                if dist2(at_down, p) > slop * slop {
                    press.moved = true;
                }
            }
        }
        fired
    }

    fn up(&mut self, id: u8, t: u64) -> Option<Gesture> {
        let i = id as usize;
        let last = self.fingers[i]?;
        let out = if let Some(pinch) = self.pinch {
            if pinch.ended {
                None
            } else {
                // Report with the lifted finger's last position, then mark the
                // pinch as ended.
                let ratio = self.pinch_ratio(&pinch);
                self.pinch = Some(Pinch {
                    ended: true,
                    ..pinch
                });
                Some(Gesture::PinchEnd {
                    ratio,
                    cx: pinch.cx,
                    cy: pinch.cy,
                })
            }
        } else {
            match self.press {
                Some(press) if press.finger == id => {
                    self.press = None;
                    finish_press(press, last, t, self.cfg.long_press_ms)
                }
                _ => None,
            }
        };
        self.fingers[i] = None;
        if self.fingers.iter().all(Option::is_none) {
            self.press = None;
            self.pinch = None;
        }
        out
    }

    /// Current distance between the two fingers over the start distance, in
    /// permille. Both fingers must be known.
    fn pinch_ratio(&self, pinch: &Pinch) -> u32 {
        match (self.fingers[0], self.fingers[1]) {
            (Some(a), Some(b)) => {
                let now = (dist2(a, b) as f64).sqrt();
                (now * 1000.0 / pinch.start_dist).round() as u32
            }
            _ => 1000,
        }
    }
}

fn new_press(finger: u8, t0: u64, p: Point) -> Press {
    Press {
        finger,
        t0,
        x0: p.x,
        y0: p.y,
        long_done: false,
        hold_done: false,
        moved: false,
    }
}

/// The gesture for a single finger that lifts at `t`, where it was at `last`.
/// A press that never fired a long-press and never moved is a tap. A press
/// that is still held past the long-press time (no timer fired in time) is a
/// long-press, as before.
fn finish_press(press: Press, last: Point, t: u64, long_press_ms: u64) -> Option<Gesture> {
    if press.long_done {
        Some(Gesture::Release)
    } else if press.moved {
        Some(Gesture::Swipe {
            x: press.x0,
            y: press.y0,
            dx: last.x - press.x0,
            dy: last.y - press.y0,
        })
    } else if t.saturating_sub(press.t0) >= long_press_ms {
        Some(Gesture::LongPress {
            x: press.x0,
            y: press.y0,
        })
    } else {
        Some(Gesture::Tap {
            x: press.x0,
            y: press.y0,
        })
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
        assert_eq!(r.feed(at(20, 0, TouchKind::Reset)), None);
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
}

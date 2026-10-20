//! Turns raw touch samples into taps and long-presses. Pure logic, no I/O.
//!
//! Rules (DESIGN §7.7):
//! - Tap: finger up after a short press, moved 20 px or less.
//! - Long-press: finger down for 800 ms or more, moved 20 px or less.
//!   It fires when the threshold passes (`poll`), so a timer can deliver it
//!   while the finger is still down. The Up that follows produces nothing.
//! - Moving more than the slop cancels both. No gesture.
//! - A tap or long-press is reported at the point where the finger went down.

use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Thresholds for the gesture recognizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureConfig {
    /// Hold time before a long-press fires, in milliseconds.
    pub long_press_ms: u64,
    /// Movement allowed before a press is cancelled, in pixels (Euclidean).
    pub slop_px: u32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        GestureConfig {
            long_press_ms: 800,
            slop_px: 20,
        }
    }
}

/// One raw touch sample, already in screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchSample {
    /// Monotonic time in milliseconds (same clock for all samples).
    pub t_ms: u64,
    pub kind: TouchKind,
}

/// What happened to the finger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TouchKind {
    Down { x: i32, y: i32 },
    Move { x: i32, y: i32 },
    Up,
}

/// A finished gesture, at the point where the finger went down.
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
        };
        TouchSample { t_ms: s.t_ms, kind }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Pressing {
        t0: u64,
        x0: i32,
        y0: i32,
        long_done: bool,
        moved: bool,
    },
}

/// The gesture state machine.
#[derive(Debug, Clone, Copy)]
pub struct GestureRecognizer {
    cfg: GestureConfig,
    state: State,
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
            state: State::Idle,
        }
    }

    /// Feed one sample. Returns a gesture if one is finished now.
    ///
    /// Before handling a move, any long-press that was due by its time is
    /// reported first.
    pub fn feed(&mut self, s: TouchSample) -> Option<Gesture> {
        match s.kind {
            TouchKind::Down { x, y } => {
                self.state = State::Pressing {
                    t0: s.t_ms,
                    x0: x,
                    y0: y,
                    long_done: false,
                    moved: false,
                };
                None
            }
            TouchKind::Move { x, y } => {
                let fired = self.poll(s.t_ms);
                let slop2 = (self.cfg.slop_px as i64) * (self.cfg.slop_px as i64);
                if let State::Pressing { x0, y0, moved, .. } = &mut self.state {
                    let dx = (x - *x0) as i64;
                    let dy = (y - *y0) as i64;
                    if dx * dx + dy * dy > slop2 {
                        *moved = true;
                    }
                }
                fired
            }
            TouchKind::Up => {
                let out = match self.state {
                    State::Pressing {
                        t0,
                        x0,
                        y0,
                        long_done: false,
                        moved: false,
                    } => {
                        if s.t_ms.saturating_sub(t0) >= self.cfg.long_press_ms {
                            Some(Gesture::LongPress { x: x0, y: y0 })
                        } else {
                            Some(Gesture::Tap { x: x0, y: y0 })
                        }
                    }
                    _ => None,
                };
                self.state = State::Idle;
                out
            }
        }
    }

    /// Check the timer at `now_ms`. Returns a long-press once, when the hold
    /// time has passed without movement.
    pub fn poll(&mut self, now_ms: u64) -> Option<Gesture> {
        let threshold = self.cfg.long_press_ms;
        match &mut self.state {
            State::Pressing {
                t0,
                x0,
                y0,
                long_done,
                moved,
            } if !*long_done && !*moved && now_ms.saturating_sub(*t0) >= threshold => {
                *long_done = true;
                Some(Gesture::LongPress { x: *x0, y: *y0 })
            }
            _ => None,
        }
    }

    /// The time (same clock as `t_ms`) when `poll` next has something to
    /// report. `None` if nothing is pending.
    pub fn next_deadline(&self) -> Option<u64> {
        match self.state {
            State::Pressing {
                t0,
                long_done: false,
                moved: false,
                ..
            } => Some(t0.saturating_add(self.cfg.long_press_ms)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(t: u64, x: i32, y: i32) -> TouchSample {
        TouchSample {
            t_ms: t,
            kind: TouchKind::Down { x, y },
        }
    }
    fn mv(t: u64, x: i32, y: i32) -> TouchSample {
        TouchSample {
            t_ms: t,
            kind: TouchKind::Move { x, y },
        }
    }
    fn up(t: u64) -> TouchSample {
        TouchSample {
            t_ms: t,
            kind: TouchKind::Up,
        }
    }

    fn rec() -> GestureRecognizer {
        GestureRecognizer::new(GestureConfig::default())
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
        assert_eq!(r.feed(up(799)), Some(Gesture::Tap { x: 5, y: 5 }));
    }

    #[test]
    fn long_press_fires_from_poll_at_threshold() {
        let mut r = rec();
        r.feed(down(1000, 300, 400));
        assert_eq!(r.poll(1799), None);
        assert_eq!(r.poll(1800), Some(Gesture::LongPress { x: 300, y: 400 }));
        // Only once.
        assert_eq!(r.poll(2500), None);
    }

    #[test]
    fn up_after_polled_long_press_produces_nothing() {
        let mut r = rec();
        r.feed(down(0, 1, 2));
        assert!(r.poll(800).is_some());
        assert_eq!(r.feed(up(900)), None);
        // State is idle again: a new tap works.
        r.feed(down(1000, 7, 8));
        assert_eq!(r.feed(up(1050)), Some(Gesture::Tap { x: 7, y: 8 }));
    }

    #[test]
    fn up_after_threshold_without_poll_is_long_press() {
        let mut r = rec();
        r.feed(down(0, 9, 9));
        assert_eq!(r.feed(up(850)), Some(Gesture::LongPress { x: 9, y: 9 }));
    }

    #[test]
    fn move_beyond_slop_cancels_tap() {
        let mut r = rec();
        r.feed(down(0, 100, 100));
        assert_eq!(r.feed(mv(50, 121, 100)), None);
        assert_eq!(r.feed(up(100)), None);
    }

    #[test]
    fn move_beyond_slop_cancels_long_press() {
        let mut r = rec();
        r.feed(down(0, 100, 100));
        r.feed(mv(300, 130, 100));
        assert_eq!(r.poll(900), None);
        assert_eq!(r.feed(up(950)), None);
    }

    #[test]
    fn move_exactly_slop_is_not_a_cancel() {
        let mut r = rec();
        r.feed(down(0, 100, 100));
        r.feed(mv(10, 120, 100));
        assert_eq!(r.feed(up(20)), Some(Gesture::Tap { x: 100, y: 100 }));
    }

    #[test]
    fn diagonal_move_uses_euclidean_distance() {
        // 15,15 is about 21.2 px: over the slop.
        let mut r = rec();
        r.feed(down(0, 0, 0));
        r.feed(mv(10, 15, 15));
        assert_eq!(r.feed(up(20)), None);
        // 14,14 is about 19.8 px: within the slop.
        let mut r = rec();
        r.feed(down(0, 0, 0));
        r.feed(mv(10, 14, 14));
        assert_eq!(r.feed(up(20)), Some(Gesture::Tap { x: 0, y: 0 }));
    }

    #[test]
    fn small_jitter_still_long_press() {
        let mut r = rec();
        r.feed(down(0, 50, 50));
        r.feed(mv(100, 55, 48));
        assert_eq!(r.poll(800), Some(Gesture::LongPress { x: 50, y: 50 }));
    }

    #[test]
    fn move_after_threshold_still_fires_long_press_first() {
        // The finger was still for 800 ms, then moved far. The long-press
        // was due before the move, so it is reported.
        let mut r = rec();
        r.feed(down(0, 10, 10));
        assert_eq!(
            r.feed(mv(900, 200, 200)),
            Some(Gesture::LongPress { x: 10, y: 10 })
        );
        assert_eq!(r.feed(up(950)), None);
    }

    #[test]
    fn next_deadline_tracks_pending_press_only() {
        let mut r = rec();
        assert_eq!(r.next_deadline(), None);
        r.feed(down(500, 0, 0));
        assert_eq!(r.next_deadline(), Some(1300));
        r.feed(mv(600, 100, 0));
        assert_eq!(r.next_deadline(), None);
        r.feed(up(700));
        assert_eq!(r.next_deadline(), None);
        r.feed(down(800, 0, 0));
        r.poll(1600);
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
    fn custom_config_is_used() {
        let mut r = GestureRecognizer::new(GestureConfig {
            long_press_ms: 300,
            slop_px: 5,
        });
        r.feed(down(0, 0, 0));
        assert_eq!(r.poll(299), None);
        assert_eq!(r.poll(300), Some(Gesture::LongPress { x: 0, y: 0 }));

        let mut r = GestureRecognizer::new(GestureConfig {
            long_press_ms: 300,
            slop_px: 5,
        });
        r.feed(down(0, 0, 0));
        r.feed(mv(10, 6, 0));
        assert_eq!(r.feed(up(20)), None);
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
            kind: TouchKind::Move { x: 3, y: 0 },
        });
        assert_eq!(s.t_ms, 42);
        // Raw y 0 inverts to 100 (the top of its range), which scales to 799.
        // Raw x has no range, so it is unscaled.
        assert_eq!(s.kind, TouchKind::Move { x: 3, y: 799 });
        assert_eq!(c.apply_sample(up(7)).kind, TouchKind::Up);
    }
}

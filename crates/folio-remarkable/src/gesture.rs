//! Pure touch-gesture recognizer for the PDF reader.
//!
//! Input is raw TOUCH messages (phase, finger id, x, y, time ms)
//! exactly as the shell sends them; output is a small stream of
//! [`Gesture`]s. The recognizer owns no clock of its own: times come
//! from the messages, so tests inject them. It knows nothing about
//! pages, zooms or screens — the PDF reader interprets gestures.
//!
//! Rules (SPEC / task):
//! - A drag starts after 24 px of movement from the down point.
//! - A second finger down during a one-finger gesture turns it into
//!   a pinch; from then on the gesture never yields a tap or a page
//!   turn, and lifting one pinch finger does not start a drag (the
//!   remaining finger is inert until it lifts).
//! - Three or more fingers cancel everything until all fingers lift
//!   (five held fingers quit the shell; that is the shell's rule).
//! - A cancel phase resets everything immediately.
//! - A fast one-finger flick (see [`SWIPE_MIN_PX`]/[`SWIPE_MAX_MS`],
//!   axis-dominant) reports a [`Gesture::Swipe`] instead of a drag end.
//!
//! The text reader keeps using `ui::TapTracker`; this recognizer is
//! only for the PDF screen.

use std::collections::HashMap;

use crate::proto::{PHASE_CANCEL, PHASE_DOWN, PHASE_MOVE, PHASE_UP};

/// Movement from the down point that turns a tap-sized touch into a drag.
pub const DRAG_START_PX: i32 = 24;
/// Longest down→up time that still counts as a tap.
pub const TAP_MAX_MS: i64 = 700;
/// Shortest flick distance (dominant axis) that counts as a swipe.
pub const SWIPE_MIN_PX: i32 = 96;
/// Longest down→up time that counts as a swipe.
pub const SWIPE_MAX_MS: i64 = 350;
/// Swipe dominance: the long axis must be at least this many times
/// the short axis (compared as squares, so 2:1 dominance).
pub const SWIPE_DOMINANCE_SQ: i32 = 4;
/// Smallest pinch start distance used as the scale baseline
/// (SPEC: start distance at least 20 px), so fingers landing
/// almost on top of each other cannot explode the scale.
pub const MIN_PINCH_START_PX: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PhaseKind {
    Begin,
    Move,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SwipeDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// Quick touch within [`DRAG_START_PX`] of the down point.
    Tap { x: i32, y: i32, at_ms: i64 },
    /// One-finger drag. `delta` is cumulative from the down point
    /// (`from`), so receivers compute positions from the gesture
    /// start each move instead of accumulating (queued moves merge).
    Drag {
        from: (i32, i32),
        delta: (i32, i32),
        phase: PhaseKind,
    },
    /// Two-finger pinch. `scale` is the finger distance divided by
    /// the distance when the pinch began (1.0 at Begin); `centre`
    /// is the current midpoint of the two fingers.
    Pinch {
        centre: (f32, f32),
        scale: f32,
        phase: PhaseKind,
    },
    /// Fast one-finger flick; displacement over the whole gesture.
    Swipe { dir: SwipeDir, dx: i32, dy: i32 },
    /// The gesture was cancelled (third finger, or a cancel phase).
    /// Receivers drop any preview and restore the pre-gesture view.
    Cancelled,
}

#[derive(Clone, Copy)]
struct Finger {
    down_x: i32,
    down_y: i32,
    x: i32,
    y: i32,
    down_ms: i64,
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Idle,
    One {
        dragging: bool,
    },
    Pinch {
        ids: [i32; 2],
        start_dist: f32,
    },
    /// Cancelled or pinch-half-lifted: swallow everything until
    /// every finger is up.
    Dead,
}

#[derive(Default)]
pub struct GestureRecognizer {
    fingers: HashMap<i32, Finger>,
    mode: Mode,
}

impl GestureRecognizer {
    pub fn new() -> Self {
        GestureRecognizer::default()
    }

    pub fn reset(&mut self) {
        self.fingers.clear();
        self.mode = Mode::Idle;
    }

    pub fn is_active(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// Feeds one TOUCH message. Returns the gestures it produced
    /// (usually none or one; a pinch conversion can follow a drag
    /// start in the same call only across messages, never both).
    pub fn feed(&mut self, phase: i32, id: i32, x: i32, y: i32, time_ms: i64) -> Vec<Gesture> {
        match phase {
            PHASE_DOWN => self.on_down(id, x, y, time_ms),
            PHASE_MOVE => self.on_move(id, x, y),
            PHASE_UP => self.on_up(id, x, y, time_ms),
            PHASE_CANCEL => {
                let was_active = !self.fingers.is_empty();
                self.reset();
                if was_active {
                    vec![Gesture::Cancelled]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn on_down(&mut self, id: i32, x: i32, y: i32, time_ms: i64) -> Vec<Gesture> {
        if self.fingers.contains_key(&id) {
            // A repeated down for a known finger: refresh its point.
            if let Some(f) = self.fingers.get_mut(&id) {
                f.x = x;
                f.y = y;
            }
            return Vec::new();
        }
        self.fingers.insert(
            id,
            Finger {
                down_x: x,
                down_y: y,
                x,
                y,
                down_ms: time_ms,
            },
        );
        match self.mode {
            Mode::Idle => {
                self.mode = Mode::One { dragging: false };
                Vec::new()
            }
            Mode::One { .. } => {
                // Second finger: pinch from here on. Any drag already
                // begun is superseded — the receiver cancels its
                // drag preview on Pinch Begin and must not turn a
                // page for this gesture.
                let ids: Vec<i32> = self.fingers.keys().copied().collect();
                let (a, b) = (ids[0], ids[1]);
                let start_dist = self.dist(a, b).max(MIN_PINCH_START_PX);
                self.mode = Mode::Pinch {
                    ids: [a, b],
                    start_dist,
                };
                let (centre, _) = self.pinch_state(a, b, start_dist);
                vec![Gesture::Pinch {
                    centre,
                    scale: 1.0,
                    phase: PhaseKind::Begin,
                }]
            }
            Mode::Pinch { .. } | Mode::Dead => {
                // A third finger cancels the whole gesture.
                self.mode = Mode::Dead;
                vec![Gesture::Cancelled]
            }
        }
    }

    fn on_move(&mut self, id: i32, x: i32, y: i32) -> Vec<Gesture> {
        let Some(f) = self.fingers.get_mut(&id) else {
            return Vec::new();
        };
        f.x = x;
        f.y = y;
        let f = *f;
        match self.mode {
            Mode::One { dragging } => {
                let delta = (f.x - f.down_x, f.y - f.down_y);
                let started = dragging
                    || delta.0 * delta.0 + delta.1 * delta.1 >= DRAG_START_PX * DRAG_START_PX;
                if !started {
                    return Vec::new();
                }
                self.mode = Mode::One { dragging: true };
                vec![Gesture::Drag {
                    from: (f.down_x, f.down_y),
                    delta,
                    phase: if dragging {
                        PhaseKind::Move
                    } else {
                        PhaseKind::Begin
                    },
                }]
            }
            Mode::Pinch { ids, start_dist } => {
                if !ids.contains(&id) {
                    return Vec::new();
                }
                let (centre, scale) = self.pinch_state(ids[0], ids[1], start_dist);
                vec![Gesture::Pinch {
                    centre,
                    scale,
                    phase: PhaseKind::Move,
                }]
            }
            _ => Vec::new(),
        }
    }

    fn on_up(&mut self, id: i32, x: i32, y: i32, time_ms: i64) -> Vec<Gesture> {
        let Some(mut f) = self.fingers.remove(&id) else {
            return Vec::new();
        };
        f.x = x;
        f.y = y;
        let out = match self.mode {
            Mode::One { dragging } => {
                let delta = (f.x - f.down_x, f.y - f.down_y);
                let dt = time_ms.saturating_sub(f.down_ms);
                let dist_sq = delta.0 * delta.0 + delta.1 * delta.1;
                if dragging {
                    if let Some(dir) = swipe_dir(delta, dt) {
                        vec![Gesture::Swipe {
                            dir,
                            dx: delta.0,
                            dy: delta.1,
                        }]
                    } else {
                        vec![Gesture::Drag {
                            from: (f.down_x, f.down_y),
                            delta,
                            phase: PhaseKind::End,
                        }]
                    }
                } else if dist_sq < DRAG_START_PX * DRAG_START_PX && dt <= TAP_MAX_MS {
                    vec![Gesture::Tap {
                        x: f.down_x,
                        y: f.down_y,
                        at_ms: time_ms,
                    }]
                } else {
                    Vec::new()
                }
            }
            Mode::Pinch { ids, start_dist } => {
                // One finger lifted: the other is inert until it
                // lifts too (no drag may start from it).
                self.mode = Mode::Dead;
                if ids.contains(&id) {
                    let (centre, scale) = {
                        // Final state from the two points just before
                        // this up: the lifting finger at its up
                        // point, the other at its last point.
                        let other = self
                            .fingers
                            .values()
                            .next()
                            .map(|o| (o.x, o.y))
                            .unwrap_or((f.x, f.y));
                        let d = dist_points((f.x, f.y), other);
                        let s = if start_dist > 0.5 {
                            d / start_dist
                        } else {
                            1.0
                        };
                        (
                            ((f.x + other.0) as f32 / 2.0, (f.y + other.1) as f32 / 2.0),
                            s,
                        )
                    };
                    vec![Gesture::Pinch {
                        centre,
                        scale,
                        phase: PhaseKind::End,
                    }]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        if self.fingers.is_empty() {
            self.mode = Mode::Idle;
        }
        out
    }

    fn dist(&self, a: i32, b: i32) -> f32 {
        match (self.fingers.get(&a), self.fingers.get(&b)) {
            (Some(p), Some(q)) => dist_points((p.x, p.y), (q.x, q.y)),
            _ => 0.0,
        }
    }

    fn pinch_state(&self, a: i32, b: i32, start_dist: f32) -> ((f32, f32), f32) {
        let (Some(p), Some(q)) = (self.fingers.get(&a), self.fingers.get(&b)) else {
            return ((0.0, 0.0), 1.0);
        };
        let centre = ((p.x + q.x) as f32 / 2.0, (p.y + q.y) as f32 / 2.0);
        let scale = if start_dist > 0.5 {
            dist_points((p.x, p.y), (q.x, q.y)) / start_dist
        } else {
            1.0
        };
        (centre, scale)
    }
}

fn dist_points(a: (i32, i32), b: (i32, i32)) -> f32 {
    let dx = (a.0 - b.0) as f32;
    let dy = (a.1 - b.1) as f32;
    (dx * dx + dy * dy).sqrt()
}

/// Direction of a fast flick, if `delta`/`dt` qualify as a swipe.
fn swipe_dir(delta: (i32, i32), dt: i64) -> Option<SwipeDir> {
    if dt > SWIPE_MAX_MS {
        return None;
    }
    let (dx, dy) = delta;
    let (adx, ady) = (dx.abs(), dy.abs());
    if adx.max(ady) < SWIPE_MIN_PX {
        return None;
    }
    if adx * adx >= SWIPE_DOMINANCE_SQ * ady * ady && adx > 0 {
        Some(if dx < 0 {
            SwipeDir::Left
        } else {
            SwipeDir::Right
        })
    } else if ady * ady >= SWIPE_DOMINANCE_SQ * adx * adx && ady > 0 {
        Some(if dy < 0 { SwipeDir::Up } else { SwipeDir::Down })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PHASE_DOWN as D, PHASE_MOVE as M, PHASE_UP as U};

    fn run(g: &mut GestureRecognizer, evts: &[(i32, i32, i32, i32, i64)]) -> Vec<Gesture> {
        let mut out = Vec::new();
        for &(phase, id, x, y, t) in evts {
            out.extend(g.feed(phase, id, x, y, t));
        }
        out
    }

    #[test]
    fn tap_and_slow_small_touch() {
        let mut g = GestureRecognizer::new();
        let out = run(&mut g, &[(D, 1, 100, 100, 0), (U, 1, 110, 108, 200)]);
        assert_eq!(
            out,
            vec![Gesture::Tap {
                x: 100,
                y: 100,
                at_ms: 200
            }]
        );
        // Too slow: nothing.
        let out = run(&mut g, &[(D, 1, 100, 100, 0), (U, 1, 100, 100, 701)]);
        assert!(out.is_empty(), "{out:?}");
        // Moved beyond tolerance without ever crossing as a move
        // (down+up far apart): no tap.
        let out = run(&mut g, &[(D, 1, 100, 100, 0), (U, 1, 200, 100, 100)]);
        assert!(!out.iter().any(|x| matches!(x, Gesture::Tap { .. })));
    }

    #[test]
    fn drag_starts_after_24px_and_reports_cumulative_delta() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 7, 400, 400, 0),
                (M, 7, 410, 400, 50),  // 10 px: nothing yet
                (M, 7, 430, 405, 80),  // past 24 px: Begin
                (M, 7, 500, 405, 110), // Move, cumulative
                (U, 7, 500, 405, 600), // slow: Drag End, no swipe
            ],
        );
        assert_eq!(
            out,
            vec![
                Gesture::Drag {
                    from: (400, 400),
                    delta: (30, 5),
                    phase: PhaseKind::Begin
                },
                Gesture::Drag {
                    from: (400, 400),
                    delta: (100, 5),
                    phase: PhaseKind::Move
                },
                Gesture::Drag {
                    from: (400, 400),
                    delta: (100, 5),
                    phase: PhaseKind::End
                },
            ]
        );
    }

    #[test]
    fn fast_flick_is_a_swipe_slow_flick_is_a_drag() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 1, 800, 400, 0),
                (M, 1, 600, 410, 60),
                (U, 1, 550, 410, 120),
            ],
        );
        assert_eq!(
            out.last(),
            Some(&Gesture::Swipe {
                dir: SwipeDir::Left,
                dx: -250,
                dy: 10
            })
        );
        let out = run(
            &mut g,
            &[
                (D, 1, 800, 400, 0),
                (M, 1, 600, 410, 60),
                (U, 1, 550, 410, 900),
            ],
        );
        assert!(matches!(
            out.last(),
            Some(Gesture::Drag {
                phase: PhaseKind::End,
                ..
            })
        ));
        // Diagonal flick (no dominant axis) is not a swipe.
        let out = run(
            &mut g,
            &[
                (D, 1, 800, 400, 0),
                (M, 1, 650, 550, 60),
                (U, 1, 650, 550, 120),
            ],
        );
        assert!(matches!(
            out.last(),
            Some(Gesture::Drag {
                phase: PhaseKind::End,
                ..
            })
        ));
        // Vertical flick down.
        let out = run(
            &mut g,
            &[
                (D, 1, 400, 400, 0),
                (M, 1, 410, 650, 60),
                (U, 1, 410, 700, 120),
            ],
        );
        assert!(matches!(
            out.last(),
            Some(Gesture::Swipe {
                dir: SwipeDir::Down,
                ..
            })
        ));
    }

    #[test]
    fn second_finger_turns_drag_into_pinch_and_never_a_tap_or_turn() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 1, 300, 400, 0),
                (M, 1, 380, 400, 50),  // drag begins (80 px)
                (D, 2, 500, 400, 80),  // second finger: pinch
                (M, 2, 600, 400, 120), // spread: scale grows
                (M, 1, 260, 400, 140),
                (U, 1, 260, 400, 180), // one finger lifts: pinch End
                (M, 2, 300, 400, 220), // remaining finger: inert
                (U, 2, 300, 400, 260),
            ],
        );
        assert!(out.iter().any(
            |x| matches!(x, Gesture::Pinch { phase: PhaseKind::Begin, scale, .. } if *scale == 1.0)
        ));
        let scales: Vec<f32> = out
            .iter()
            .filter_map(|x| match x {
                Gesture::Pinch { scale, .. } => Some(*scale),
                _ => None,
            })
            .collect();
        // Start distance was 120 (500-380); at 600/380 it is 220/120.
        assert!((scales[1] - 220.0 / 120.0).abs() < 0.01, "{scales:?}");
        assert_eq!(scales.len(), 4, "Begin, two Moves, End: {out:?}");
        assert!(!out
            .iter()
            .any(|x| matches!(x, Gesture::Tap { .. } | Gesture::Swipe { .. })));
        // No Drag End after the pinch began (the pre-pinch drag is
        // superseded by Pinch Begin).
        let pinch_at = out
            .iter()
            .position(|x| {
                matches!(
                    x,
                    Gesture::Pinch {
                        phase: PhaseKind::Begin,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(!out[pinch_at..]
            .iter()
            .any(|x| matches!(x, Gesture::Drag { .. })));
        // After all fingers lift, a fresh tap works again.
        let out = run(&mut g, &[(D, 9, 10, 10, 1000), (U, 9, 10, 10, 1100)]);
        assert_eq!(
            out,
            vec![Gesture::Tap {
                x: 10,
                y: 10,
                at_ms: 1100
            }]
        );
    }

    #[test]
    fn pinch_centre_and_scale_follow_both_fingers() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 1, 100, 100, 0),
                (D, 2, 300, 100, 10),
                (M, 2, 400, 200, 20),
            ],
        );
        let last = out.last().unwrap();
        assert!(
            matches!(last, Gesture::Pinch { centre, scale, phase: PhaseKind::Move }
                if *centre == (250.0, 150.0) && (*scale - 1.5811).abs() < 0.01),
            "{last:?}"
        );
    }

    #[test]
    fn third_finger_and_cancel_kill_the_gesture() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 1, 300, 400, 0),
                (D, 2, 500, 400, 10),
                (D, 3, 700, 400, 20), // cancel everything
                (M, 1, 200, 400, 30),
                (U, 1, 200, 400, 40),
                (U, 2, 500, 400, 40),
                (U, 3, 700, 400, 40),
            ],
        );
        assert!(out.contains(&Gesture::Cancelled), "{out:?}");
        assert!(!out.iter().any(|x| matches!(x, Gesture::Tap { .. })));
        // Cancel phase mid-drag.
        let out = run(
            &mut g,
            &[
                (D, 1, 100, 100, 0),
                (M, 1, 200, 100, 50),
                (PHASE_CANCEL, 1, 200, 100, 60),
            ],
        );
        assert!(out.contains(&Gesture::Cancelled), "{out:?}");
        assert!(!g.is_active());
        // A cancel with nothing down is silent.
        assert!(g.feed(PHASE_CANCEL, 1, 0, 0, 0).is_empty());
    }

    #[test]
    fn messy_finger_order_never_panics_or_loses_track() {
        let mut g = GestureRecognizer::new();
        // Ups for unknown fingers, moves after up, repeated downs.
        let out = run(
            &mut g,
            &[
                (U, 5, 0, 0, 0),
                (M, 5, 50, 50, 10),
                (D, 1, 100, 100, 20),
                (D, 1, 120, 100, 30), // repeated down: refresh only
                (M, 9, 300, 300, 40), // unknown finger move
                (U, 9, 300, 300, 50),
                (U, 1, 120, 100, 60),
                (U, 1, 120, 100, 70), // double up
            ],
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(matches!(out[0], Gesture::Tap { .. }));
        assert!(!g.is_active());
        // Interleaved: finger 2 down first, then 1; pinch lifts 2.
        let out = run(
            &mut g,
            &[
                (D, 2, 500, 400, 0),
                (D, 1, 300, 400, 10),
                (M, 1, 200, 400, 20),
                (U, 2, 500, 400, 30),
                (M, 1, 150, 400, 40),
                (U, 1, 150, 400, 50),
            ],
        );
        assert!(out.iter().any(|x| matches!(
            x,
            Gesture::Pinch {
                phase: PhaseKind::End,
                ..
            }
        )));
        assert!(!out.iter().any(|x| matches!(
            x,
            Gesture::Drag {
                phase: PhaseKind::Begin,
                ..
            }
        )));
        assert!(!g.is_active());
    }

    #[test]
    fn pinch_start_distance_is_floored_at_20px() {
        let mut g = GestureRecognizer::new();
        // Fingers land 8 px apart; spreading to 40 px is a 2x
        // pinch against the 20 px floor, not 5x.
        let out = run(
            &mut g,
            &[
                (D, 1, 400, 400, 0),
                (D, 2, 408, 400, 10),
                (M, 2, 440, 400, 20),
                (U, 2, 440, 400, 30),
                (U, 1, 400, 400, 30),
            ],
        );
        let scales: Vec<f32> = out
            .iter()
            .filter_map(|x| match x {
                Gesture::Pinch { scale, .. } => Some(*scale),
                _ => None,
            })
            .collect();
        assert!(
            scales.iter().all(|s| *s <= 2.0 + 0.01),
            "floored scales: {scales:?}"
        );
        assert!((scales[1] - 2.0).abs() < 0.01, "{scales:?}");
    }

    #[test]
    fn second_finger_landing_late_starts_pinch_from_landing_points() {
        let mut g = GestureRecognizer::new();
        // First finger drags a long way (slowly) before the second
        // lands: the pinch baseline is the distance at landing,
        // and no swipe/tap leaks out of the combined gesture.
        let out = run(
            &mut g,
            &[
                (D, 1, 200, 400, 0),
                (M, 1, 500, 400, 100),
                (M, 1, 560, 420, 200),
                (D, 2, 760, 420, 250), // lands 200 px from finger 1
                (M, 2, 860, 420, 300), // 300 px apart: scale 1.5
                (U, 2, 860, 420, 350),
                (M, 1, 400, 400, 400), // inert after pinch end
                (U, 1, 400, 400, 450),
            ],
        );
        let pinch_at = out
            .iter()
            .position(|x| matches!(x, Gesture::Pinch { .. }))
            .unwrap();
        assert!(
            !out[pinch_at..]
                .iter()
                .any(|x| matches!(x, Gesture::Swipe { .. } | Gesture::Tap { .. })),
            "{out:?}"
        );
        let scales: Vec<f32> = out
            .iter()
            .filter_map(|x| match x {
                Gesture::Pinch { scale, .. } => Some(*scale),
                _ => None,
            })
            .collect();
        assert!((scales[1] - 1.5).abs() < 0.01, "scales {scales:?}");
        assert!(!g.is_active());
    }

    #[test]
    fn finger_lost_mid_pinch_cancels_and_recovers() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 1, 300, 400, 0),
                (D, 2, 500, 400, 10),
                (M, 2, 600, 400, 50),
                // Finger 2 vanishes with no up (cancel phase).
                (PHASE_CANCEL, 2, 600, 400, 80),
            ],
        );
        assert!(out.contains(&Gesture::Cancelled), "{out:?}");
        assert!(
            !out.iter().any(|x| matches!(
                x,
                Gesture::Pinch {
                    phase: PhaseKind::End,
                    ..
                } | Gesture::Tap { .. }
                    | Gesture::Swipe { .. }
            )),
            "no pinch end or tap may leak from a lost finger: {out:?}"
        );
        assert!(!g.is_active());
        // The recognizer is clean: a fresh tap still works, and a
        // stray up from the lost finger is ignored.
        let out = run(
            &mut g,
            &[
                (U, 1, 300, 400, 90),
                (D, 9, 100, 100, 1000),
                (U, 9, 100, 100, 1100),
            ],
        );
        assert_eq!(
            out,
            vec![Gesture::Tap {
                x: 100,
                y: 100,
                at_ms: 1100
            }]
        );
    }

    #[test]
    fn pinch_with_coincident_fingers_does_not_divide_by_zero() {
        let mut g = GestureRecognizer::new();
        let out = run(
            &mut g,
            &[
                (D, 1, 400, 400, 0),
                (D, 2, 400, 400, 10),
                (M, 2, 500, 400, 20),
                (U, 1, 400, 400, 30),
                (U, 2, 500, 400, 30),
            ],
        );
        assert!(out.iter().all(|x| match x {
            Gesture::Pinch { scale, .. } => scale.is_finite(),
            _ => true,
        }));
    }
}

//! Multitouch protocol B batching: raw evdev triples in, complete
//! SYN_REPORT frames out. Pure and device-free so the conversion
//! (slot tracking, tracking-id -1 as lift, SYN_DROPPED) is testable.

use crate::gesture::MtEvent;

pub const EV_SYN: u16 = 0x00;
pub const EV_ABS: u16 = 0x03;
pub const SYN_REPORT: u16 = 0x00;
pub const SYN_DROPPED: u16 = 0x03;

pub const ABS_MT_SLOT: u16 = 0x2f;
pub const ABS_MT_TOUCH_MAJOR: u16 = 0x30;
pub const ABS_MT_POSITION_X: u16 = 0x35;
pub const ABS_MT_POSITION_Y: u16 = 0x36;
pub const ABS_MT_TRACKING_ID: u16 = 0x39;

/// What a batcher turn produces.
#[derive(Clone, Debug, PartialEq)]
pub enum Batch {
    /// A complete frame, ready for the gesture machine.
    Frame { events: Vec<MtEvent>, t_ms: i64 },
    /// The kernel dropped events; caller should reset and reopen.
    Dropped,
    /// Mid-frame; keep feeding.
    Pending,
}

#[derive(Clone, Copy)]
struct SlotState {
    x: i32,
    y: i32,
    major: Option<i32>,
    down: bool,
    /// Down state as of the last flushed frame: distinguishes a
    /// fresh landing (Down) from a move of a reported contact.
    reported: bool,
}

/// Accumulates one device's events between SYN_REPORTs.
pub struct Batcher {
    slot: i32,
    slots: Vec<SlotState>,
    /// Slots changed since the last report, in first-touch order.
    touched: Vec<i32>,
}

impl Batcher {
    pub fn new(slot_count: usize) -> Self {
        Batcher {
            slot: 0,
            slots: vec![
                SlotState {
                    x: 0,
                    y: 0,
                    major: None,
                    down: false,
                    reported: false,
                };
                slot_count.max(1)
            ],
            touched: Vec::new(),
        }
    }

    fn touch(&mut self, slot: i32) {
        if !self.touched.contains(&slot) {
            self.touched.push(slot);
        }
    }

    /// Feed one evdev triple. `t_ms` is used only at SYN_REPORT:
    /// with EVIOCSCLOCKID set it is CLOCK_MONOTONIC, the same clock
    /// the caller passes to `tick`.
    pub fn feed(&mut self, ty: u16, code: u16, value: i32, t_ms: i64) -> Batch {
        if ty == EV_SYN {
            return match code {
                SYN_REPORT => Batch::Frame {
                    events: self.flush(),
                    t_ms,
                },
                SYN_DROPPED => {
                    self.reset_slots();
                    Batch::Dropped
                }
                _ => Batch::Pending,
            };
        }
        if ty != EV_ABS {
            return Batch::Pending;
        }
        match code {
            ABS_MT_SLOT => {
                if value >= 0 && (value as usize) < self.slots.len() {
                    self.slot = value;
                }
            }
            ABS_MT_TRACKING_ID => {
                let idx = self.slot as usize;
                if value < 0 {
                    if self.slots[idx].down {
                        self.slots[idx].down = false;
                        // A later touch on this slot must not inherit
                        // the previous touch's touch-major (palm data).
                        self.slots[idx].major = None;
                        self.touch(self.slot);
                    }
                } else {
                    self.slots[idx].down = true;
                    self.touch(self.slot);
                }
            }
            ABS_MT_POSITION_X => {
                self.slots[self.slot as usize].x = value;
                if self.slots[self.slot as usize].down {
                    self.touch(self.slot);
                }
            }
            ABS_MT_POSITION_Y => {
                self.slots[self.slot as usize].y = value;
                if self.slots[self.slot as usize].down {
                    self.touch(self.slot);
                }
            }
            ABS_MT_TOUCH_MAJOR => {
                self.slots[self.slot as usize].major = Some(value);
                if self.slots[self.slot as usize].down {
                    self.touch(self.slot);
                }
            }
            _ => {}
        }
        Batch::Pending
    }

    fn flush(&mut self) -> Vec<MtEvent> {
        let mut out = Vec::with_capacity(self.touched.len());
        for slot in self.touched.drain(..) {
            let s = self.slots[slot as usize];
            if s.down && s.reported {
                out.push(MtEvent::Move {
                    slot,
                    x: s.x,
                    y: s.y,
                    major: s.major,
                });
            } else if s.down {
                out.push(MtEvent::Down {
                    slot,
                    x: s.x,
                    y: s.y,
                    major: s.major,
                });
            } else {
                out.push(MtEvent::Up { slot });
            }
            self.slots[slot as usize].reported = s.down;
        }
        out
    }

    fn reset_slots(&mut self) {
        self.slots.fill(SlotState {
            x: 0,
            y: 0,
            major: None,
            down: false,
            reported: false,
        });
        self.touched.clear();
        self.slot = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(b: &mut Batcher, seq: &[(u16, u16, i32)], t: i64) -> Batch {
        let mut last = Batch::Pending;
        for &(ty, code, v) in seq {
            last = b.feed(ty, code, v, t);
        }
        last
    }

    #[test]
    fn protocol_b_frame_becomes_down_events() {
        let mut b = Batcher::new(10);
        for slot in 0..5 {
            let seq = [
                (EV_ABS, ABS_MT_SLOT, slot),
                (EV_ABS, ABS_MT_TRACKING_ID, 100 + slot),
                (EV_ABS, ABS_MT_POSITION_X, 1000 + slot * 100),
                (EV_ABS, ABS_MT_POSITION_Y, 2000),
                (EV_ABS, ABS_MT_TOUCH_MAJOR, 120),
            ];
            for &(ty, code, v) in &seq {
                assert_eq!(b.feed(ty, code, v, 42), Batch::Pending);
            }
        }
        match b.feed(EV_SYN, SYN_REPORT, 0, 42) {
            Batch::Frame { events, t_ms } => {
                assert_eq!(t_ms, 42);
                assert_eq!(events.len(), 5);
                assert_eq!(
                    events[2],
                    MtEvent::Down {
                        slot: 2,
                        x: 1200,
                        y: 2000,
                        major: Some(120)
                    }
                );
            }
            other => panic!("expected frame, got {other:?}"),
        }
    }

    #[test]
    fn tracking_id_minus_one_is_lift_and_moves_keep_position() {
        let mut b = Batcher::new(10);
        feed_all(
            &mut b,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_TRACKING_ID, 7),
                (EV_ABS, ABS_MT_POSITION_X, 500),
                (EV_ABS, ABS_MT_POSITION_Y, 600),
                (EV_SYN, SYN_REPORT, 0),
            ],
            10,
        );
        // Slot still selected from before: a bare move frame.
        let out = feed_all(
            &mut b,
            &[(EV_ABS, ABS_MT_POSITION_X, 520), (EV_SYN, SYN_REPORT, 0)],
            20,
        );
        match out {
            Batch::Frame { events, .. } => {
                assert_eq!(
                    events,
                    vec![MtEvent::Move {
                        slot: 1,
                        x: 520,
                        y: 600,
                        major: None
                    }]
                );
            }
            other => panic!("expected frame, got {other:?}"),
        }
        // Lift needs no slot reselect: slot 1 is still current.
        let out = feed_all(
            &mut b,
            &[(EV_ABS, ABS_MT_TRACKING_ID, -1), (EV_SYN, SYN_REPORT, 0)],
            30,
        );
        match out {
            Batch::Frame { events, .. } => {
                assert_eq!(events, vec![MtEvent::Up { slot: 1 }]);
            }
            other => panic!("expected frame, got {other:?}"),
        }
    }

    #[test]
    fn syn_dropped_reports_and_clears() {
        let mut b = Batcher::new(10);
        feed_all(
            &mut b,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 3),
                (EV_ABS, ABS_MT_POSITION_X, 100),
                (EV_SYN, SYN_REPORT, 0),
            ],
            0,
        );
        assert_eq!(b.feed(EV_SYN, SYN_DROPPED, 0, 5), Batch::Dropped);
        // State was cleared: an empty report carries nothing.
        match b.feed(EV_SYN, SYN_REPORT, 0, 6) {
            Batch::Frame { events, .. } => assert!(events.is_empty()),
            other => panic!("expected empty frame, got {other:?}"),
        }
    }

    #[test]
    fn non_abs_and_unknown_abs_codes_are_ignored() {
        let mut b = Batcher::new(10);
        // BTN_TOUCH and a stray axis must not invent contacts.
        let out = feed_all(
            &mut b,
            &[
                (0x01, 0x14a, 1),
                (EV_ABS, 0x18, 999),
                (EV_SYN, SYN_REPORT, 0),
            ],
            0,
        );
        match out {
            Batch::Frame { events, .. } => assert!(events.is_empty()),
            other => panic!("expected empty frame, got {other:?}"),
        }
    }
}

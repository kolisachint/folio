//! When Folio may be given the touches after a launch.
//!
//! The hand that starts Folio is often still on the glass when the shell
//! opens the touch device. Qt's evdev handler never sees the start of those
//! contacts, and a contact without an id sent its touch thread into an endless
//! loop (Qt 6.10.3, seen on the tablet 2026-12-27): no finger did anything
//! until Folio was restarted, and one processor core ran all the while. So the
//! launcher keeps the device to itself until the shell has it open and the
//! glass is clear; the shell then only sees touches from their start.

/// Between two looks.
pub const LOOK_MS: u64 = 100;
/// The shell may open the device more than once: this long after the first.
const SETTLE_MS: i64 = 500;
/// Longest hold. The unit itself may wait 15 s for xochitl first.
const LIMIT_MS: i64 = 40_000;

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    Free,
    GiveUp,
}

pub struct Hold {
    since: i64,
    open_since: Option<i64>,
}

impl Hold {
    pub fn new(now: i64) -> Hold {
        Hold {
            since: now,
            open_since: None,
        }
    }

    /// `open` is asked only until the shell has the device.
    pub fn look(&mut self, now: i64, clear: bool, open: impl FnOnce() -> bool) -> Step {
        if self.open_since.is_none() && open() {
            self.open_since = Some(now);
        }
        if clear && self.open_since.is_some_and(|t| now - t >= SETTLE_MS) {
            Step::Free
        } else if now - self.since >= LIMIT_MS {
            Step::GiveUp
        } else {
            Step::Wait
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hand_that_stays_until_folio_is_up_is_waited_for() {
        let mut h = Hold::new(0);
        assert_eq!(h.look(0, false, || false), Step::Wait);
        assert_eq!(h.look(2000, false, || true), Step::Wait);
        assert_eq!(h.look(9000, false, || unreachable!()), Step::Wait);
        assert_eq!(h.look(9100, true, || unreachable!()), Step::Free);
    }

    #[test]
    fn a_hand_that_lifts_early_waits_for_the_shell() {
        // A tap while Folio starts would do the same harm.
        let mut h = Hold::new(0);
        assert_eq!(h.look(100, true, || false), Step::Wait);
        assert_eq!(h.look(3000, true, || true), Step::Wait);
        assert_eq!(h.look(3400, true, || true), Step::Wait);
        assert_eq!(h.look(3500, true, || true), Step::Free);
    }

    #[test]
    fn it_lets_go_in_the_end_whatever_happens() {
        let mut h = Hold::new(0);
        assert_eq!(h.look(39_999, false, || false), Step::Wait);
        assert_eq!(h.look(40_000, false, || false), Step::GiveUp);
    }
}

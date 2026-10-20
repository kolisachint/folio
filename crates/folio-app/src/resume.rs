//! Detects that the device was suspended (DESIGN §7.9).
//!
//! `CLOCK_BOOTTIME` keeps counting while the kernel is suspended, and
//! `CLOCK_MONOTONIC` does not. If boottime has moved on by more than
//! monotonic, the device slept between two samples. Folio never suspends the
//! device itself (AGENTS.md). This catches a suspend started by someone else,
//! so the screen can be redrawn after it.

use std::time::Duration;

/// One reading of both clocks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClockSample {
    pub boottime: Duration,
    pub monotonic: Duration,
}

/// How much boottime may run ahead of monotonic before it counts as a suspend.
/// Allows for scheduling noise between two samples.
pub const SUSPEND_THRESHOLD: Duration = Duration::from_secs(5);

/// Time spent suspended between `prev` and `now`: boottime's advance minus
/// monotonic's advance. Zero if the clocks went backwards.
pub fn suspend_gap(prev: ClockSample, now: ClockSample) -> Duration {
    let boot = now.boottime.saturating_sub(prev.boottime);
    let mono = now.monotonic.saturating_sub(prev.monotonic);
    boot.saturating_sub(mono)
}

/// True if the gap is over `threshold`.
pub fn is_suspend(gap: Duration, threshold: Duration) -> bool {
    gap > threshold
}

/// Reads both clocks. `None` if the kernel refuses (never seen on the device).
#[cfg(target_os = "linux")]
pub fn sample() -> Option<ClockSample> {
    Some(ClockSample {
        boottime: clock(libc::CLOCK_BOOTTIME)?,
        monotonic: clock(libc::CLOCK_MONOTONIC)?,
    })
}

/// Host builds have no `CLOCK_BOOTTIME` to compare, so detection is off.
#[cfg(not(target_os = "linux"))]
pub fn sample() -> Option<ClockSample> {
    None
}

#[cfg(target_os = "linux")]
fn clock(id: libc::clockid_t) -> Option<Duration> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec and `id` is a clock id the
    // kernel knows. The call writes only into `ts`.
    let r = unsafe { libc::clock_gettime(id, &mut ts) };
    if r != 0 {
        return None;
    }
    let secs = u64::try_from(ts.tv_sec).ok()?;
    let nanos = u32::try_from(ts.tv_nsec).ok()?;
    Some(Duration::new(secs, nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(boot: u64, mono: u64) -> ClockSample {
        ClockSample {
            boottime: Duration::from_secs(boot),
            monotonic: Duration::from_secs(mono),
        }
    }

    #[test]
    fn steady_running_is_not_a_suspend() {
        let gap = suspend_gap(s(100, 100), s(101, 101));
        assert_eq!(gap, Duration::ZERO);
        assert!(!is_suspend(gap, SUSPEND_THRESHOLD));
    }

    #[test]
    fn an_hour_asleep_is_a_suspend() {
        // Monotonic advanced 1 s; boottime advanced 3601 s.
        let gap = suspend_gap(s(100, 100), s(3701, 101));
        assert_eq!(gap, Duration::from_secs(3600));
        assert!(is_suspend(gap, SUSPEND_THRESHOLD));
    }

    #[test]
    fn small_scheduling_noise_is_not_a_suspend() {
        let gap = suspend_gap(s(100, 100), s(104, 100));
        assert_eq!(gap, Duration::from_secs(4));
        assert!(!is_suspend(gap, SUSPEND_THRESHOLD));
    }

    #[test]
    fn gap_at_the_threshold_is_not_a_suspend() {
        assert!(!is_suspend(SUSPEND_THRESHOLD, SUSPEND_THRESHOLD));
        assert!(is_suspend(
            SUSPEND_THRESHOLD + Duration::from_millis(1),
            SUSPEND_THRESHOLD
        ));
    }

    #[test]
    fn clocks_going_backwards_give_no_gap() {
        assert_eq!(suspend_gap(s(200, 200), s(100, 100)), Duration::ZERO);
    }

    #[test]
    fn monotonic_ahead_of_boottime_gives_no_gap() {
        // Not possible on a real kernel, but must not wrap or panic.
        assert_eq!(suspend_gap(s(100, 100), s(101, 200)), Duration::ZERO);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn real_clocks_read_and_do_not_go_backwards() {
        let a = sample().expect("clocks readable");
        let b = sample().expect("clocks readable");
        assert!(b.boottime >= a.boottime);
        assert!(b.monotonic >= a.monotonic);
        assert!(suspend_gap(a, b) < SUSPEND_THRESHOLD);
    }
}

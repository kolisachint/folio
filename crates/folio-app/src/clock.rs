//! The clock in the status line: local time as "7:05" (design §7.7, prototype
//! `clock()`).
//!
//! Local time comes from libc's `localtime_r`, which reads the time zone the
//! system is set to. On the Kindle the zone file is picked up by the static
//! musl build from `/etc/localtime` or `TZ` (verify on device, see
//! kindle/docs/RUNBOOK.md).

use std::mem::MaybeUninit;

/// The status-line label for `hour` (0 to 23) and `minute` (0 to 59), 12-hour
/// with no AM or PM: 0:05 is "12:05", 13:00 is "1:00". Out-of-range input is
/// wrapped into range rather than panicking.
pub fn label(hour: u32, minute: u32) -> String {
    let h = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{h}:{:02}", minute % 60)
}

/// The local time now as a status-line label, or "" if the clock cannot be
/// read.
pub fn now_label() -> String {
    match local_time() {
        Some(tm) => label(tm.tm_hour as u32, tm.tm_min as u32),
        None => String::new(),
    }
}

/// Whole minutes since the epoch, to notice that a new minute has started.
/// `None` if the clock cannot be read.
pub fn minute() -> Option<u64> {
    let secs = now_secs()?;
    Some(secs / 60)
}

fn now_secs() -> Option<u64> {
    // SAFETY: time(NULL) only reads the clock and has no other preconditions.
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    u64::try_from(t).ok()
}

/// The broken-down local time now, or `None` if the time or the conversion
/// fails.
fn local_time() -> Option<libc::tm> {
    // The type is inferred from `localtime_r`'s parameter, which avoids the
    // deprecated `libc::time_t` alias on musl while keeping the same type.
    let t = now_secs()?.try_into().ok()?;
    let mut out = MaybeUninit::<libc::tm>::uninit();
    // SAFETY: `t` is a valid time value and `out` is a valid buffer for the
    // result. On success localtime_r has written every field of `out`.
    unsafe {
        let ptr = libc::localtime_r(&t, out.as_mut_ptr());
        if ptr.is_null() {
            None
        } else {
            Some(out.assume_init())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_is_twelve_hour_without_am_pm() {
        assert_eq!(label(7, 5), "7:05");
        assert_eq!(label(13, 0), "1:00");
        assert_eq!(label(0, 5), "12:05");
        assert_eq!(label(12, 30), "12:30");
        assert_eq!(label(23, 59), "11:59");
        assert_eq!(label(11, 9), "11:09");
    }

    #[test]
    fn label_wraps_out_of_range_input() {
        assert_eq!(label(25, 61), "1:01");
    }

    #[test]
    fn now_label_has_the_label_shape_or_is_empty() {
        let text = now_label();
        if !text.is_empty() {
            let (h, m) = text.split_once(':').expect("h:mm");
            assert!((1..=12).contains(&h.parse::<u32>().expect("hour")));
            assert_eq!(m.len(), 2);
            assert!(m.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn minute_counts_whole_minutes_since_the_epoch() {
        let m = minute().expect("the clock works on the host");
        assert!(m > 25_000_000, "after 2017");
        let again = minute().unwrap();
        assert!(again >= m);
    }
}

//! The few things the core reads from the tablet itself: the battery
//! charge and the local time shown on Home. Read only, and never a
//! reason to fail: a missing or odd file gives `None`.
//!
//! For screenshots on a host, `FOLIO_BATTERY_DIR` points at another
//! folder and `FOLIO_NOW` (Unix seconds) fixes the time
//! (`remarkable/scripts/host_run.py` sets both). Neither is set on the
//! tablet.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// `remarkable/docs/FACTS.md`, read from the tablet on 2026-12-23.
const BATTERY_DIR: &str = "/sys/class/power_supply/max77818_battery";

/// Battery charge in percent, or `None` when it cannot be read.
pub fn battery_percent() -> Option<u8> {
    let dir = std::env::var_os("FOLIO_BATTERY_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(BATTERY_DIR));
    battery_percent_in(&dir)
}

fn battery_percent_in(dir: &Path) -> Option<u8> {
    let text = std::fs::read_to_string(dir.join("capacity")).ok()?;
    text.trim().parse::<u8>().ok().filter(|p| *p <= 100)
}

/// Now, in seconds since 1970 (UTC).
pub fn now_secs() -> i64 {
    fixed_now(std::env::var("FOLIO_NOW").ok().as_deref()).unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    })
}

fn fixed_now(v: Option<&str>) -> Option<i64> {
    v?.trim().parse().ok().filter(|t| *t >= 0)
}

/// A local date and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1..=12
    pub month: u32,
    /// 1..=31
    pub day: u32,
    /// 0 = Sunday
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
}

/// [`now_secs`] in the tablet's time zone (`TZ`, else `/etc/localtime`,
/// else UTC: whatever the C library finds).
pub fn local_now() -> Option<LocalTime> {
    local_time(now_secs())
}

fn local_time(secs: i64) -> Option<LocalTime> {
    let t = secs as libc::time_t;
    // SAFETY: `tm` is plain data, valid when zeroed; both pointers are to
    // locals that outlive the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        tm
    };
    Some(LocalTime {
        year: tm.tm_year + 1900,
        month: tm.tm_mon as u32 + 1,
        day: tm.tm_mday as u32,
        weekday: tm.tm_wday as u32,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_reads_a_percentage_and_tolerates_everything_else() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(battery_percent_in(d.path()), None, "no file");
        assert_eq!(battery_percent_in(&d.path().join("none")), None);
        for (text, want) in [
            ("82\n", Some(82)),
            ("0", Some(0)),
            ("100\n", Some(100)),
            ("101", None),
            ("-1", None),
            ("", None),
            ("full", None),
        ] {
            std::fs::write(d.path().join("capacity"), text).unwrap();
            assert_eq!(battery_percent_in(d.path()), want, "{text:?}");
        }
    }

    #[test]
    fn fixed_time_is_used_only_when_it_is_a_number() {
        assert_eq!(fixed_now(None), None);
        assert_eq!(fixed_now(Some("soon")), None);
        assert_eq!(fixed_now(Some("-5")), None);
        assert_eq!(fixed_now(Some(" 1798146000\n")), Some(1_798_146_000));
    }

    #[test]
    fn local_time_is_in_range() {
        let t = local_time(1_798_146_000).unwrap();
        assert_eq!((t.year, t.month), (2026, 12));
        assert!((23..=25).contains(&t.day) && t.weekday < 7);
        assert!(t.hour < 24 && t.minute < 60);
    }
}

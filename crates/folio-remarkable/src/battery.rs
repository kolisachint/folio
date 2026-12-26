//! The battery log, `state/battery.log`, read by
//! `remarkable/scripts/battery-report.py`. One line an event:
//!
//! `<unix seconds> <event> <percent> <charge_uAh> <power 0|1> <detail>`
//!
//! It wakes nothing: a `tick` is written only when a message is handled
//! anyway. When the battery cannot be read (a host, a test) nothing is
//! written, and nothing that goes wrong here matters.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::device::now_secs;

const SUPPLIES: &str = "/sys/class/power_supply";
/// At most one `tick` in this many seconds.
const TICK_EVERY: i64 = 600;
/// A log over this becomes `battery.log.1`.
const MAX_BYTES: u64 = 256 * 1024;

pub struct Log {
    file: PathBuf,
    /// `/sys/class/power_supply`, or a test's folder.
    pub(crate) supplies: PathBuf,
    /// Time of the last line, or of the last try.
    last: Option<i64>,
}

impl Log {
    pub fn new(root: &Path) -> Log {
        Log {
            file: root.join("state/battery.log"),
            supplies: PathBuf::from(SUPPLIES),
            last: None,
        }
    }

    /// One line now. An empty `detail` is written as `-`.
    pub fn note(&mut self, event: &str, detail: &str) {
        self.note_at(now_secs(), event, detail);
    }

    /// A `tick`, if the last line is old enough.
    pub fn tick(&mut self) {
        self.tick_at(now_secs());
    }

    fn tick_at(&mut self, now: i64) {
        // A clock set back counts as due.
        let due = |t: i64| !(0..TICK_EVERY).contains(&(now - t));
        if self.last.is_none_or(due) {
            self.note_at(now, "tick", "");
        }
    }

    fn note_at(&mut self, now: i64, event: &str, detail: &str) {
        self.last = Some(now);
        let read = |file: &str| -> Option<i64> {
            let text = fs::read_to_string(self.supplies.join(file)).ok()?;
            text.trim().parse().ok()
        };
        let (Some(percent), Some(charge), Some(power)) = (
            read("max77818_battery/capacity"),
            read("max77818_battery/charge_now"),
            read("max77818-charger/online"),
        ) else {
            return;
        };
        let detail = if detail.is_empty() { "-" } else { detail };
        let power = i32::from(power != 0);
        let line = format!("{now} {event} {percent} {charge} {power} {detail}\n");
        if fs::metadata(&self.file).is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = fs::rename(&self.file, self.file.with_extension("log.1"));
        }
        if let Some(dir) = self.file.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let open = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file);
        if let Ok(mut f) = open {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// A folder standing in for `/sys/class/power_supply`.
#[cfg(test)]
pub(crate) fn fake_supplies(dir: &Path) -> PathBuf {
    let s = dir.join("supplies");
    for (file, text) in [
        ("max77818_battery/capacity", "81\n"),
        ("max77818_battery/charge_now", "2345000\n"),
        ("max77818-charger/online", "0\n"),
    ] {
        let p = s.join(file);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(d: &Path, name: &str) -> Vec<String> {
        let text = fs::read_to_string(d.join("state").join(name)).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn a_line_says_what_the_battery_said() {
        let d = tempfile::tempdir().unwrap();
        let mut log = Log::new(d.path());
        log.supplies = fake_supplies(d.path());
        log.note_at(100, "start", "");
        log.note_at(130, "wake", "25");
        assert_eq!(
            lines(d.path(), "battery.log"),
            ["100 start 81 2345000 0 -", "130 wake 81 2345000 0 25"]
        );
    }

    #[test]
    fn without_the_files_nothing_is_written() {
        let d = tempfile::tempdir().unwrap();
        let mut log = Log::new(d.path());
        log.supplies = d.path().join("none");
        log.note("start", "");
        log.tick();
        log.supplies = fake_supplies(d.path());
        fs::remove_file(log.supplies.join("max77818-charger/online")).unwrap();
        log.note("stop", "");
        assert!(!d.path().join("state/battery.log").exists());
    }

    #[test]
    fn a_tick_waits_ten_minutes_after_any_line() {
        let d = tempfile::tempdir().unwrap();
        let mut log = Log::new(d.path());
        log.supplies = fake_supplies(d.path());
        log.note_at(1000, "start", "");
        for t in [1001, 1599, 1600, 1601, 2199, 2200, 50] {
            log.tick_at(t);
        }
        let times: Vec<String> = lines(d.path(), "battery.log")
            .iter()
            .map(|l| l.split(' ').take(2).collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(times, ["1000 start", "1600 tick", "2200 tick", "50 tick"]);
    }

    #[test]
    fn a_full_log_is_put_aside() {
        let d = tempfile::tempdir().unwrap();
        let mut log = Log::new(d.path());
        log.supplies = fake_supplies(d.path());
        let file = d.path().join("state/battery.log");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        log.note_at(5, "start", "");
        assert_eq!(lines(d.path(), "battery.log").len(), 1);
        let old = fs::metadata(d.path().join("state/battery.log.1")).unwrap();
        assert_eq!(old.len(), MAX_BYTES + 1);
    }
}

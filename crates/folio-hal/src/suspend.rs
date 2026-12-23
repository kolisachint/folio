//! Real suspend through `/sys/power/state`: the one guarded suspend path.
//!
//! Folio may suspend the device only through this module, only from the
//! app's guarded real-sleep path (AGENTS.md), and only when every check
//! there passes. The choice of state is a device fact
//! (`device_facts::REAL_SUSPEND_STATE`, (verify)); the write is a single
//! `mem` to `/sys/power/state`. On the device that write blocks until a
//! charger wake resumes the process; `suspend_mem` returning `Ok` means
//! the device has resumed (or, against a fake sysfs in tests, that the
//! write was accepted).
//!
//! `KindlePower::suspend` (the lipc one) stays unused. Nothing here calls
//! powerd.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::device_facts::{
    AC_ONLINE_PATH, INTERRUPTS_PATH, PMIC_WAKEUP_PATH, REAL_SUSPEND_STATE, SYS_POWER_STATE_PATH,
};
use crate::{require, HalError};

/// Reads and writes for the guarded real suspend. Paths are injectable so
/// tests run against a fake sysfs in a temp directory.
pub trait RealSuspend {
    /// True when the value in `device_facts::REAL_SUSPEND_STATE` is listed
    /// in `/sys/power/state` (for example `freeze standby mem`).
    fn mem_available(&mut self) -> Result<bool, HalError>;

    /// True when the PMIC wakeup reads `enabled`, so a charger interrupt
    /// can wake the device from suspend.
    fn pmic_wakeup_enabled(&mut self) -> Result<bool, HalError>;

    /// True while external (charger) power is present.
    fn external_power(&mut self) -> Result<bool, HalError>;

    /// The bd7181x PMIC interrupt total from `/proc/interrupts`
    /// (exact action name `bd7181x`). Read at the start of an attempt
    /// and again right before the write; a change aborts the attempt.
    fn pmic_interrupt_count(&mut self) -> Result<u64, HalError>;

    /// One write of the suspend state (`mem`) to `/sys/power/state`.
    fn suspend_mem(&mut self) -> Result<(), HalError>;
}

/// A suspend control that can never suspend: every call fails with
/// `Unverified` and touches no file. It is the shared `App` default, so
/// a binary cannot suspend unless it explicitly installs a real
/// control; only the Kindle binary installs `SysfsSuspend`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSuspend;

impl RealSuspend for NoSuspend {
    fn mem_available(&mut self) -> Result<bool, HalError> {
        Err(HalError::Unverified("no suspend control installed"))
    }

    fn pmic_wakeup_enabled(&mut self) -> Result<bool, HalError> {
        Err(HalError::Unverified("no suspend control installed"))
    }

    fn external_power(&mut self) -> Result<bool, HalError> {
        Err(HalError::Unverified("no suspend control installed"))
    }

    fn pmic_interrupt_count(&mut self) -> Result<u64, HalError> {
        Err(HalError::Unverified("no suspend control installed"))
    }

    fn suspend_mem(&mut self) -> Result<(), HalError> {
        Err(HalError::Unverified("no suspend control installed"))
    }
}

/// The sysfs implementation. Device paths come from `device_facts`;
/// `with_paths` injects fake ones for tests.
#[derive(Debug, Clone)]
pub struct SysfsSuspend {
    /// `None` while the matching device fact is still `None`: reads and
    /// writes then fail with `Unverified` instead of touching a guess.
    state_path: Option<PathBuf>,
    wakeup_path: Option<PathBuf>,
    ac_online_path: Option<PathBuf>,
    interrupts_path: Option<PathBuf>,
}

impl SysfsSuspend {
    /// The device paths from `device_facts`. A fact that is still `None`
    /// makes the matching read or write fail with `Unverified` rather than
    /// guessing a path; with the current facts all three are set.
    pub fn device_default() -> Self {
        SysfsSuspend {
            state_path: SYS_POWER_STATE_PATH.map(PathBuf::from),
            wakeup_path: PMIC_WAKEUP_PATH.map(PathBuf::from),
            ac_online_path: AC_ONLINE_PATH.map(PathBuf::from),
            interrupts_path: INTERRUPTS_PATH.map(PathBuf::from),
        }
    }

    /// A suspend control over explicit paths (tests): the state file, the
    /// PMIC `power/wakeup` file, and the AC `online` file.
    pub fn with_paths(
        state_path: impl Into<PathBuf>,
        wakeup_path: impl Into<PathBuf>,
        ac_online_path: impl Into<PathBuf>,
        interrupts_path: impl Into<PathBuf>,
    ) -> Self {
        SysfsSuspend {
            state_path: Some(state_path.into()),
            wakeup_path: Some(wakeup_path.into()),
            ac_online_path: Some(ac_online_path.into()),
            interrupts_path: Some(interrupts_path.into()),
        }
    }

    /// The state file these paths use, for tests that watch the write.
    pub fn state_path(&self) -> &Path {
        self.state_path.as_deref().unwrap_or(Path::new(""))
    }

    fn state_file(&self) -> Result<&Path, HalError> {
        self.state_path
            .as_deref()
            .ok_or(HalError::Unverified("SYS_POWER_STATE_PATH"))
    }

    fn wakeup_file(&self) -> Result<&Path, HalError> {
        self.wakeup_path
            .as_deref()
            .ok_or(HalError::Unverified("PMIC_WAKEUP_PATH"))
    }

    fn online_file(&self) -> Result<&Path, HalError> {
        self.ac_online_path
            .as_deref()
            .ok_or(HalError::Unverified("AC_ONLINE_PATH"))
    }

    fn interrupts_file(&self) -> Result<&Path, HalError> {
        self.interrupts_path
            .as_deref()
            .ok_or(HalError::Unverified("INTERRUPTS_PATH"))
    }
}

fn read_trim(path: &Path) -> Result<String, HalError> {
    Ok(std::fs::read_to_string(path)?.trim().to_string())
}

/// Parse a power_supply `online` value: `1` is present, `0` is not.
/// Anything else is an error, so the app never guesses.
pub fn parse_online(text: &str) -> Result<bool, HalError> {
    match text.trim() {
        "1" => Ok(true),
        "0" => Ok(false),
        other => Err(HalError::Format(format!(
            "power_supply online is not 0 or 1: {other:?}"
        ))),
    }
}

/// Parse a `power/wakeup` value: only `enabled` counts as wakeable.
pub fn parse_wakeup_enabled(text: &str) -> Result<bool, HalError> {
    match text.trim() {
        "enabled" => Ok(true),
        "disabled" => Ok(false),
        other => Err(HalError::Format(format!(
            "power/wakeup is not enabled or disabled: {other:?}"
        ))),
    }
}

/// The bd7181x interrupt total in `/proc/interrupts` text: the sum of
/// the numeric counts on the line whose LAST token is exactly
/// `bd7181x` (the real `322: 25 bd7181x bd7181x-power` line has
/// `bd7181x` only as its chip column, and `bd7181x-rtc` lines likewise
/// must not match). An error when no such line exists or it carries
/// no count, so the caller never guesses.
pub fn parse_pmic_interrupt_count(text: &str) -> Result<u64, HalError> {
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        // The action name is the LAST token: the real lines include
        // `322: 25 bd7181x bd7181x-power`, where `bd7181x` is only the
        // chip column and the last token names bd7181x-power.
        if tokens.last() != Some(&"bd7181x") {
            continue;
        }
        // The first token is the irq number (`276:`); every all-digit
        // token after it is a per-cpu count.
        let mut total: u64 = 0;
        let mut seen_count = false;
        for tok in tokens.iter().skip(1) {
            if tok.bytes().all(|b| b.is_ascii_digit()) && !tok.is_empty() {
                let n: u64 = tok
                    .parse()
                    .map_err(|_| HalError::Format(format!("bad irq count {tok:?}")))?;
                total = total.saturating_add(n);
                seen_count = true;
            }
        }
        if !seen_count {
            return Err(HalError::Format(
                "bd7181x interrupt line has no count".into(),
            ));
        }
        return Ok(total);
    }
    Err(HalError::Format("no exact bd7181x interrupt line".into()))
}

/// True when `value` is one of the whitespace-separated states listed.
pub fn state_listed(text: &str, value: &str) -> bool {
    text.split_whitespace().any(|s| s == value)
}

impl RealSuspend for SysfsSuspend {
    fn mem_available(&mut self) -> Result<bool, HalError> {
        let value = require(REAL_SUSPEND_STATE, "REAL_SUSPEND_STATE")?;
        Ok(state_listed(&read_trim(self.state_file()?)?, value))
    }

    fn pmic_wakeup_enabled(&mut self) -> Result<bool, HalError> {
        parse_wakeup_enabled(&read_trim(self.wakeup_file()?)?)
    }

    fn external_power(&mut self) -> Result<bool, HalError> {
        parse_online(&read_trim(self.online_file()?)?)
    }

    fn pmic_interrupt_count(&mut self) -> Result<u64, HalError> {
        let text = std::fs::read_to_string(self.interrupts_file()?)?;
        parse_pmic_interrupt_count(&text)
    }

    fn suspend_mem(&mut self) -> Result<(), HalError> {
        let value = require(REAL_SUSPEND_STATE, "REAL_SUSPEND_STATE")?;
        let mut file = OpenOptions::new().write(true).open(self.state_file()?)?;
        let text = format!("{value}\n");
        // One write of `mem`; a short write is an error, never a retry.
        let n = file.write(text.as_bytes())?;
        if n != text.len() {
            return Err(HalError::Io(std::io::Error::other(format!(
                "/sys/power/state accepted {n} of {} bytes",
                text.len()
            ))));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct FakeSysfs {
        _dir: tempfile::TempDir,
        ctl: SysfsSuspend,
    }

    fn fake(state: &str, wakeup: &str, online: &str) -> FakeSysfs {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("state");
        let wakeup_path = dir.path().join("wakeup");
        let online_path = dir.path().join("online");
        let interrupts_path = dir.path().join("interrupts");
        fs::write(&state_path, state).unwrap();
        fs::write(&wakeup_path, wakeup).unwrap();
        fs::write(&online_path, online).unwrap();
        fs::write(&interrupts_path, " 276:         25   gpio-mxc  bd7181x\n").unwrap();
        FakeSysfs {
            _dir: dir,
            ctl: SysfsSuspend::with_paths(state_path, wakeup_path, online_path, interrupts_path),
        }
    }

    #[test]
    fn mem_listed_in_the_device_state_line() {
        let mut f = fake("freeze standby mem\n", "enabled\n", "0\n");
        assert!(f.ctl.mem_available().unwrap());
        assert!(f.ctl.pmic_wakeup_enabled().unwrap());
        assert!(!f.ctl.external_power().unwrap());
    }

    #[test]
    fn mem_absent_is_false_not_an_error() {
        let mut f = fake("freeze standby\n", "enabled\n", "0\n");
        assert!(!f.ctl.mem_available().unwrap());
        // A longer token containing mem does not count.
        assert!(!state_listed("freeze memory standby", "mem"));
    }

    #[test]
    fn external_power_parses_zero_and_one_only() {
        let mut f = fake("mem", "disabled", "1\n");
        assert!(f.ctl.external_power().unwrap());
        assert!(!f.ctl.pmic_wakeup_enabled().unwrap());
        for bad in ["2", "", "yes"] {
            assert!(parse_online(bad).is_err(), "{bad:?}");
        }
        assert!(parse_wakeup_enabled("enabled ").unwrap());
        assert!(parse_wakeup_enabled("on").is_err());
    }

    #[test]
    fn suspend_mem_writes_mem_once_to_the_state_file() {
        let mut f = fake("freeze standby mem\n", "enabled\n", "0\n");
        f.ctl.suspend_mem().unwrap();
        // A regular file keeps its tail (a real sysfs write is parsed,
        // not stored); the write itself is the single "mem\n" at offset 0.
        let written = fs::read_to_string(f.ctl.state_path()).unwrap();
        assert!(written.starts_with("mem\n"), "one mem write: {written:?}");
    }

    #[test]
    fn missing_files_are_errors_so_the_app_stays_asleep() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctl = SysfsSuspend::with_paths(
            dir.path().join("no-state"),
            dir.path().join("no-wakeup"),
            dir.path().join("no-online"),
            dir.path().join("no-interrupts"),
        );
        assert!(matches!(ctl.mem_available(), Err(HalError::Io(_))));
        assert!(matches!(ctl.pmic_wakeup_enabled(), Err(HalError::Io(_))));
        assert!(matches!(ctl.external_power(), Err(HalError::Io(_))));
        assert!(matches!(ctl.pmic_interrupt_count(), Err(HalError::Io(_))));
        assert!(matches!(ctl.suspend_mem(), Err(HalError::Io(_))));
    }

    #[test]
    fn pmic_interrupt_count_matches_only_the_exact_bd7181x_name() {
        // The real measured lines (wake-check log): only 276 ends in
        // bd7181x; 322/330/331 carry it as the chip column with
        // bd7181x-power / bd7181x-rtc last. Counts are made distinct
        // so the selected line is provable, in several orders.
        let l276 = "276:         25  gpio-mxc  bd7181x";
        let l322 = "322:         25   bd7181x  bd7181x-power";
        let l330 = "330:          0   bd7181x  bd7181x-power";
        let l331 = "331:          0   bd7181x  bd7181x-rtc";
        let distinct = |s: &str| s.replace("25", "112");
        for order in [
            format!("{}\n{}\n{}\n{}\n", distinct(l276), l322, l330, l331),
            format!("{}\n{}\n{}\n{}\n", l331, l330, l322, distinct(l276)),
            format!("{}\n{}\n{}\n{}\n", l322, distinct(l276), l331, l330),
        ] {
            assert_eq!(
                parse_pmic_interrupt_count(&order).unwrap(),
                112,
                "order:\n{order}"
            );
        }
        // Per-cpu counts on the matched line sum.
        assert_eq!(
            parse_pmic_interrupt_count("276: 25 3 gpio-mxc bd7181x\n").unwrap(),
            28
        );
        // Only decoy lines (chip column present, last token differs):
        // no matching line is an error, never a guess.
        for decoys in [
            "322: 25 bd7181x bd7181x-power\n",
            "331: 0 bd7181x bd7181x-rtc\n",
            "322: 25 bd7181x-power\n",
        ] {
            assert!(parse_pmic_interrupt_count(decoys).is_err(), "{decoys:?}");
        }
        // The exact line without counts is an error too.
        assert!(parse_pmic_interrupt_count("276: gpio-mxc bd7181x\n").is_err());
        assert!(parse_pmic_interrupt_count("").is_err());
        // And through the fake sysfs file.
        let mut f = fake("mem\n", "enabled\n", "0\n");
        assert_eq!(f.ctl.pmic_interrupt_count().unwrap(), 25);
    }

    #[test]
    fn no_suspend_returns_unverified_for_every_call() {
        let mut ctl = NoSuspend;
        assert!(matches!(ctl.mem_available(), Err(HalError::Unverified(_))));
        assert!(matches!(
            ctl.pmic_wakeup_enabled(),
            Err(HalError::Unverified(_))
        ));
        assert!(matches!(ctl.external_power(), Err(HalError::Unverified(_))));
        assert!(matches!(
            ctl.pmic_interrupt_count(),
            Err(HalError::Unverified(_))
        ));
        assert!(matches!(ctl.suspend_mem(), Err(HalError::Unverified(_))));
    }

    #[test]
    fn device_facts_name_the_mem_path_and_the_pmic_wakeup() {
        // (verify) on the device: the one-off wake test still decides.
        assert_eq!(SYS_POWER_STATE_PATH, Some("/sys/power/state"));
        assert_eq!(REAL_SUSPEND_STATE, Some("mem"));
        assert_eq!(
            PMIC_WAKEUP_PATH,
            Some("/sys/bus/i2c/devices/0-004b/power/wakeup")
        );
        assert_eq!(
            AC_ONLINE_PATH,
            Some("/sys/class/power_supply/bd7181x_ac/online")
        );
    }
}

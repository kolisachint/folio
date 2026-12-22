//! lipc access through the device's own command-line tools.
//!
//! Folio runs `lipc-get-prop`, `lipc-set-prop` and `lipc-send-event` as child
//! processes. It links no Amazon code (DESIGN §2). Arguments are passed as
//! separate argv entries, never through a shell.
//!
//! Publisher, property and event names are device facts (`device_facts.rs`).
//! The Kindle `Power` and `Wifi` impls return `Unverified` until those names
//! are filled in, so nothing is spawned with a guessed name.

use std::io::Read;
use std::net::Ipv4Addr;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::device_facts::{
    POWERD_BATT_LEVEL_PROP, POWERD_EVENTS_TO_LOG, POWERD_IS_CHARGING_PROP,
    POWERD_PREVENT_SCREENSAVER_PROP, POWERD_PREVENT_SCREENSAVER_VALUES, POWERD_PUBLISHER,
    POWERD_SUSPEND_EVENT, POWERD_WAKE_PROP, WIFI_ENABLE_PROP, WIFI_ENABLE_VALUES, WIFI_PUBLISHER,
};
use crate::{require, HalError, Power, Wifi};

/// Tool that reads a property.
pub const GET_PROP_TOOL: &str = "lipc-get-prop";
/// Tool that sets a property.
pub const SET_PROP_TOOL: &str = "lipc-set-prop";
/// Tool that sends an event.
pub const SEND_EVENT_TOOL: &str = "lipc-send-event";

/// Reject names that could be read as options or that contain whitespace or
/// control characters.
fn check_arg(what: &str, s: &str) -> Result<(), HalError> {
    if s.is_empty() {
        return Err(HalError::Format(format!("lipc {what} is empty")));
    }
    if s.starts_with('-') {
        return Err(HalError::Format(format!(
            "lipc {what} must not start with '-': {s}"
        )));
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(HalError::Format(format!(
            "lipc {what} has whitespace or control characters: {s:?}"
        )));
    }
    Ok(())
}

/// Argv for `lipc-get-prop <publisher> <prop>`.
pub fn get_prop_args(publisher: &str, prop: &str) -> Result<Vec<String>, HalError> {
    check_arg("publisher", publisher)?;
    check_arg("property", prop)?;
    Ok(vec![publisher.to_string(), prop.to_string()])
}

/// Argv for `lipc-set-prop <publisher> <prop> <value>`.
pub fn set_prop_args(publisher: &str, prop: &str, value: &str) -> Result<Vec<String>, HalError> {
    check_arg("publisher", publisher)?;
    check_arg("property", prop)?;
    check_arg("value", value)?;
    Ok(vec![
        publisher.to_string(),
        prop.to_string(),
        value.to_string(),
    ])
}

/// Argv for `lipc-send-event <publisher> <event>`.
pub fn send_event_args(publisher: &str, event: &str) -> Result<Vec<String>, HalError> {
    check_arg("publisher", publisher)?;
    check_arg("event", event)?;
    Ok(vec![publisher.to_string(), event.to_string()])
}

/// How long a lipc tool may run before it is killed. The tools run on the
/// main loop, so a hung tool must never block it forever (AGENTS.md).
pub const LIPC_TIMEOUT: Duration = Duration::from_secs(5);

/// Poll interval while waiting for a lipc tool to exit.
const LIPC_POLL_EVERY: Duration = Duration::from_millis(10);

/// How long a finished tool's output may stay open before the run gives up.
/// The pipes close when the tool exits, so this only matters when a child the
/// tool started still holds them.
const PIPE_GRACE: Duration = Duration::from_millis(200);

/// Run a tool and return its stdout with surrounding whitespace trimmed.
/// A non-zero exit is an error that includes stderr.
fn run_tool(tool: &str, args: &[String]) -> Result<String, HalError> {
    run_tool_within(tool, args, LIPC_TIMEOUT)
}

/// Read a pipe to its end on a thread. The result comes back on the channel,
/// so the caller can stop waiting for it.
fn read_in_thread<R: Read + Send + 'static>(mut pipe: R) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    rx
}

/// Kill every process in the group `pgid`: the tool and anything it started.
///
/// The tool runs as the leader of its own group, so its pid is the group id.
/// Only call this while the group still has a member (the tool itself, or a
/// child that holds a pipe), so the id cannot have been reused.
fn kill_group(pgid: libc::pid_t) {
    // SAFETY: kill(2) with a negative pid signals a process group. It reads no
    // memory of ours.
    unsafe {
        libc::kill(-pgid, libc::SIGKILL);
    }
}

fn run_tool_within(tool: &str, args: &[String], timeout: Duration) -> Result<String, HalError> {
    use std::os::unix::process::CommandExt;
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own process group. A timeout then kills the tool and anything it
        // started. A child that is left running would keep the pipes open, and
        // the run would wait for it.
        .process_group(0)
        .spawn()?;
    let pgid = child.id() as libc::pid_t;
    let out_rx = read_in_thread(child.stdout.take().expect("stdout was piped"));
    let err_rx = read_in_thread(child.stderr.take().expect("stderr was piped"));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Err(e) => {
                kill_group(pgid);
                let _ = child.wait();
                return Err(HalError::from(e));
            }
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(LIPC_POLL_EVERY),
            Ok(None) => {
                kill_group(pgid);
                let _ = child.wait();
                return Err(HalError::Io(std::io::Error::other(format!(
                    "{tool} timed out after {}s",
                    timeout.as_secs()
                ))));
            }
        }
    };
    // The tool has exited, but a child it started may still hold the pipes.
    // Wait only a short grace period for them to close. If they stay open,
    // kill the group (it still has that child, so the id is in use) and fail,
    // rather than block the main loop.
    let grace_end = Instant::now() + PIPE_GRACE;
    let out = out_rx.recv_timeout(grace_end.saturating_duration_since(Instant::now()));
    let err = err_rx.recv_timeout(grace_end.saturating_duration_since(Instant::now()));
    let (Ok(out), Ok(err)) = (out, err) else {
        kill_group(pgid);
        return Err(HalError::Io(std::io::Error::other(format!(
            "{tool} left its output open after it exited"
        ))));
    };
    if !status.success() {
        let stderr = String::from_utf8_lossy(&err);
        return Err(HalError::Io(std::io::Error::other(format!(
            "{tool} exited with {status}: {}",
            stderr.trim()
        ))));
    }
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Read a property with `lipc-get-prop`.
pub fn get_prop(publisher: &str, prop: &str) -> Result<String, HalError> {
    let args = get_prop_args(publisher, prop)?;
    run_tool(GET_PROP_TOOL, &args)
}

/// Set a property with `lipc-set-prop`.
pub fn set_prop(publisher: &str, prop: &str, value: &str) -> Result<(), HalError> {
    let args = set_prop_args(publisher, prop, value)?;
    run_tool(SET_PROP_TOOL, &args).map(|_| ())
}

/// Send an event with `lipc-send-event`.
pub fn send_event(publisher: &str, event: &str) -> Result<(), HalError> {
    let args = send_event_args(publisher, event)?;
    run_tool(SEND_EVENT_TOOL, &args).map(|_| ())
}

/// Tool that waits for lipc events and prints them, one per line.
/// Unverified on the Kindle: the output format is not known yet.
pub const WAIT_EVENT_TOOL: &str = "lipc-wait-event";

/// Finds `name` in the first of `dirs` that holds it.
pub fn find_in_dirs(dirs: &[std::path::PathBuf], name: &str) -> Option<std::path::PathBuf> {
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// Copies each line from `reader` into `tx` until EOF, a read error, or the receiver is gone.
pub fn pump_lines<R: std::io::BufRead>(reader: R, tx: std::sync::mpsc::Sender<String>) {
    for line in reader.lines() {
        match line {
            Ok(l) => {
                if tx.send(l).is_err() {
                    break;
                }
            }
            Err(_) => break,
        }
    }
}

/// A `lipc-wait-event` child that reports powerd's events. Diagnostics only
/// (AGENTS.md): the lines are logged, and the app re-asserts keep-awake on
/// `goingToScreenSaver`. Nothing here may sleep or exit the device.
///
/// Optional. `start` returns `None` if the tool is missing or will not start.
/// The child is killed on drop.
pub struct PowerdEvents {
    child: std::process::Child,
    rx: std::sync::mpsc::Receiver<String>,
}

impl PowerdEvents {
    /// Starts the listener, or returns `None` if it cannot run. Never fails the app.
    pub fn start() -> Option<Self> {
        use std::process::{Command, Stdio};
        let publisher = POWERD_PUBLISHER?;
        let dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let tool = find_in_dirs(&dirs, WAIT_EVENT_TOOL)?;
        let events = POWERD_EVENTS_TO_LOG.join(",");
        // Argv only, never a shell. The `-m` flag is (verify) on the device.
        let mut child = Command::new(tool)
            .args(["-m", publisher, &events])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || pump_lines(std::io::BufReader::new(stdout), tx));
        Some(PowerdEvents { child, rx })
    }

    /// The next event line, if one has arrived. Never blocks.
    pub fn try_next(&self) -> Option<String> {
        self.rx.try_recv().ok()
    }
}

impl Drop for PowerdEvents {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Power control through powerd. Needs the `POWERD_*` facts.
#[derive(Debug, Default, Clone, Copy)]
pub struct KindlePower;

impl Power for KindlePower {
    fn suspend(&mut self) -> Result<(), HalError> {
        let publisher = require(POWERD_PUBLISHER, "POWERD_PUBLISHER")?;
        let event = require(POWERD_SUSPEND_EVENT, "POWERD_SUSPEND_EVENT")?;
        send_event(publisher, event)
    }

    fn block_screensaver(&mut self, on: bool) -> Result<(), HalError> {
        let publisher = require(POWERD_PUBLISHER, "POWERD_PUBLISHER")?;
        let prop = require(
            POWERD_PREVENT_SCREENSAVER_PROP,
            "POWERD_PREVENT_SCREENSAVER_PROP",
        )?;
        let (on_value, off_value) = require(
            POWERD_PREVENT_SCREENSAVER_VALUES,
            "POWERD_PREVENT_SCREENSAVER_VALUES",
        )?;
        set_prop(publisher, prop, if on { on_value } else { off_value })
    }

    fn screensaver_blocked(&mut self) -> Result<bool, HalError> {
        let publisher = require(POWERD_PUBLISHER, "POWERD_PUBLISHER")?;
        let prop = require(
            POWERD_PREVENT_SCREENSAVER_PROP,
            "POWERD_PREVENT_SCREENSAVER_PROP",
        )?;
        let (on_value, _) = require(
            POWERD_PREVENT_SCREENSAVER_VALUES,
            "POWERD_PREVENT_SCREENSAVER_VALUES",
        )?;
        Ok(get_prop(publisher, prop)? == on_value)
    }

    fn battery_percent(&mut self) -> Result<u8, HalError> {
        let publisher = require(POWERD_PUBLISHER, "POWERD_PUBLISHER")?;
        let prop = require(POWERD_BATT_LEVEL_PROP, "POWERD_BATT_LEVEL_PROP")?;
        parse_battery_percent(&get_prop(publisher, prop)?)
    }

    fn wake_up(&mut self) -> Result<(), HalError> {
        let publisher = require(POWERD_PUBLISHER, "POWERD_PUBLISHER")?;
        let prop = require(POWERD_WAKE_PROP, "POWERD_WAKE_PROP")?;
        set_prop(publisher, prop, "1")
    }

    fn charging(&mut self) -> Result<bool, HalError> {
        let publisher = require(POWERD_PUBLISHER, "POWERD_PUBLISHER")?;
        let prop = require(POWERD_IS_CHARGING_PROP, "POWERD_IS_CHARGING_PROP")?;
        parse_charging(&get_prop(publisher, prop)?)
    }
}

/// Parse powerd's charging flag: `1` is charging, `0` is not. Anything else is
/// an error, so the app does not guess.
fn parse_charging(text: &str) -> Result<bool, HalError> {
    match text.trim() {
        "1" => Ok(true),
        "0" => Ok(false),
        other => Err(HalError::Format(format!(
            "charging flag is not 0 or 1: {other:?}"
        ))),
    }
}

/// Parse a battery percent: an integer in 0..=100, nothing else.
fn parse_battery_percent(text: &str) -> Result<u8, HalError> {
    let pct: i64 = text
        .trim()
        .parse()
        .map_err(|_| HalError::Format(format!("battery level is not an integer: {text:?}")))?;
    if (0..=100).contains(&pct) {
        Ok(pct as u8)
    } else {
        Err(HalError::Format(format!(
            "battery level out of range 0..=100: {pct}"
        )))
    }
}

/// Wi-Fi control through wifid. Needs the `WIFI_*` facts.
#[derive(Debug, Default, Clone, Copy)]
pub struct KindleWifi;

impl Wifi for KindleWifi {
    fn set_enabled(&mut self, on: bool) -> Result<(), HalError> {
        let publisher = require(WIFI_PUBLISHER, "WIFI_PUBLISHER")?;
        let prop = require(WIFI_ENABLE_PROP, "WIFI_ENABLE_PROP")?;
        let (on_value, off_value) = require(WIFI_ENABLE_VALUES, "WIFI_ENABLE_VALUES")?;
        set_prop(publisher, prop, if on { on_value } else { off_value })
    }

    fn ipv4(&self, iface: &str) -> Option<Ipv4Addr> {
        crate::net::interface_ipv4(iface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_args_are_publisher_then_prop() {
        let args = get_prop_args("com.lab126.powerd", "battLevel").unwrap();
        assert_eq!(args, vec!["com.lab126.powerd", "battLevel"]);
    }

    #[test]
    fn set_args_are_publisher_prop_value() {
        let args = set_prop_args("com.lab126.wifid", "enable", "1").unwrap();
        assert_eq!(args, vec!["com.lab126.wifid", "enable", "1"]);
    }

    #[test]
    fn send_event_args_are_publisher_event() {
        let args = send_event_args("com.lab126.powerd", "suspend").unwrap();
        assert_eq!(args, vec!["com.lab126.powerd", "suspend"]);
    }

    #[test]
    fn arg_builders_reject_bad_names() {
        assert!(get_prop_args("", "x").is_err());
        assert!(get_prop_args("-i", "x").is_err());
        assert!(get_prop_args("a b", "x").is_err());
        assert!(get_prop_args("a", "x\ny").is_err());
        assert!(set_prop_args("a", "b", "").is_err());
        assert!(set_prop_args("a", "b", "-1").is_err());
        assert!(send_event_args("a", "").is_err());
    }

    #[test]
    fn shell_punctuation_is_plain_argv_text_but_spaces_are_rejected() {
        // Args go straight to exec, with no shell. Punctuation is allowed.
        // Whitespace is rejected so one value can't become several words.
        assert!(matches!(
            set_prop_args("a", "b", "1;rm -rf /"),
            Err(HalError::Format(_))
        ));
        let args = set_prop_args("a", "b", "1;rm").unwrap();
        assert_eq!(args[2], "1;rm");
    }

    #[test]
    fn run_tool_returns_trimmed_stdout() {
        // `echo` exists on macOS and Linux.
        let out = run_tool("/bin/echo", &["hello".to_string()]).unwrap();
        assert_eq!(out, "hello");
    }

    #[test]
    fn run_tool_reports_failed_exit() {
        let args = vec!["-c".to_string(), "echo oops >&2; exit 3".to_string()];
        let err = run_tool("/bin/sh", &args).unwrap_err();
        match err {
            HalError::Io(e) => assert!(e.to_string().contains("oops")),
            other => panic!("expected Io error, got {other}"),
        }
    }

    #[test]
    fn run_tool_kills_a_tool_that_hangs_past_the_timeout() {
        // A fake tool that sleeps: the run must give up, not block the loop.
        let started = Instant::now();
        let args = vec!["-c".to_string(), "sleep 30".to_string()];
        let err = run_tool_within("/bin/sh", &args, Duration::from_millis(150)).unwrap_err();
        match err {
            HalError::Io(e) => assert!(e.to_string().contains("timed out"), "{e}"),
            other => panic!("expected Io error, got {other}"),
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the run was not cut short"
        );
    }

    #[test]
    fn run_tool_does_not_wait_for_a_child_that_keeps_the_output_open() {
        // The tool exits 0 at once, but its background child holds stdout.
        // The run gives up after the grace period instead of waiting for it.
        let started = Instant::now();
        let args = vec!["-c".to_string(), "sleep 30 & echo done".to_string()];
        let err = run_tool_within("/bin/sh", &args, Duration::from_secs(5)).unwrap_err();
        match err {
            HalError::Io(e) => assert!(e.to_string().contains("left its output open"), "{e}"),
            other => panic!("expected Io error, got {other}"),
        }
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "the run waited for the stray child"
        );
    }

    #[test]
    fn run_tool_timeout_also_kills_what_the_tool_started() {
        // The shell is killed at the timeout, and so is the sleep it started.
        // Otherwise the sleep would hold the pipes open for 30 s.
        let started = Instant::now();
        let args = vec!["-c".to_string(), "sleep 30; echo never".to_string()];
        let err = run_tool_within("/bin/sh", &args, Duration::from_millis(150)).unwrap_err();
        assert!(matches!(err, HalError::Io(_)));
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn run_tool_missing_binary_is_io_error() {
        let err = run_tool("/nonexistent/folio-tool", &[]).unwrap_err();
        assert!(matches!(err, HalError::Io(_)));
    }

    #[test]
    fn find_in_dirs_finds_a_file_in_a_later_dir() {
        let dirs = vec![
            std::path::PathBuf::from("/nonexistent/folio-dir"),
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        ];
        assert_eq!(
            find_in_dirs(&dirs, "Cargo.toml"),
            Some(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        );
        assert_eq!(find_in_dirs(&dirs, "no-such-lipc-tool"), None);
    }

    #[test]
    fn pump_lines_forwards_every_line_then_stops() {
        let (tx, rx) = std::sync::mpsc::channel();
        pump_lines(std::io::Cursor::new("goingToScreenSaver\nresuming\n"), tx);
        let got: Vec<String> = rx.try_iter().collect();
        assert_eq!(got, vec!["goingToScreenSaver", "resuming"]);
    }

    #[test]
    fn pump_lines_stops_when_the_receiver_is_gone() {
        let (tx, rx) = std::sync::mpsc::channel();
        drop(rx);
        // Must return rather than loop or panic.
        pump_lines(std::io::Cursor::new("a\nb\n"), tx);
    }

    #[test]
    fn kindle_power_suspend_stays_unverified() {
        // Suspend is kept for future use only. Its event is `None`, so nothing
        // is spawned, and the runtime never calls it (AGENTS.md).
        let mut p = KindlePower;
        assert!(matches!(
            p.suspend(),
            Err(HalError::Unverified("POWERD_SUSPEND_EVENT"))
        ));
    }

    #[test]
    fn kindle_power_keep_awake_facts_are_set() {
        // preventScreenSaver has its values now, so block_screensaver builds
        // argv and runs lipc-set-prop. That tool is missing on the Mac, so the
        // error is Io, not Unverified.
        assert_eq!(POWERD_PREVENT_SCREENSAVER_VALUES, Some(("1", "0")));
        let mut p = KindlePower;
        assert!(matches!(p.block_screensaver(true), Err(HalError::Io(_))));
        // The read-back runs lipc-get-prop, also missing on the Mac.
        assert!(matches!(p.screensaver_blocked(), Err(HalError::Io(_))));
    }

    #[test]
    fn battery_percent_parses_a_plain_integer_in_range() {
        assert_eq!(parse_battery_percent("42").unwrap(), 42);
        assert_eq!(parse_battery_percent(" 100\n").unwrap(), 100);
        assert_eq!(parse_battery_percent("0").unwrap(), 0);
        for bad in ["101", "-1", "full", "", "4.2"] {
            assert!(
                matches!(parse_battery_percent(bad), Err(HalError::Format(_))),
                "{bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn charging_flag_is_one_or_zero_and_nothing_else() {
        assert!(parse_charging("1\n").unwrap());
        assert!(!parse_charging(" 0 ").unwrap());
        for bad in ["2", "", "yes", "true", "-1"] {
            assert!(
                matches!(parse_charging(bad), Err(HalError::Format(_))),
                "{bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn kindle_power_charging_runs_lipc_get_prop() {
        // lipc-get-prop is missing on the host: the read is an Io error.
        let mut p = KindlePower;
        assert!(matches!(p.charging(), Err(HalError::Io(_))));
    }

    #[test]
    fn kindle_power_battery_runs_lipc_get_prop() {
        // lipc-get-prop is missing on the Mac: the read is an Io error, which
        // the app logs once and ignores.
        let mut p = KindlePower;
        assert!(matches!(p.battery_percent(), Err(HalError::Io(_))));
    }

    #[test]
    fn wake_prop_is_set_but_unverified_in_value() {
        // The property name is known; the value is not. The call builds argv and
        // runs lipc-set-prop, which is missing on the Mac, so the error is Io.
        assert_eq!(POWERD_WAKE_PROP, Some("wakeUp"));
        let mut p = KindlePower;
        assert!(matches!(p.wake_up(), Err(HalError::Io(_))));
    }

    #[test]
    fn kindle_wifi_uses_verified_facts() {
        // WIFI_* facts are now verified, so set_enabled should build argv
        // and try to run lipc-set-prop. That binary is missing on the Mac,
        // so the result is an Io error, not Unverified.
        let mut w = KindleWifi;
        let err = w.set_enabled(true).unwrap_err();
        assert!(
            matches!(err, HalError::Io(_)),
            "expected Io error from missing lipc-set-prop, got {err:?}"
        );
    }

    #[test]
    fn kindle_wifi_ipv4_uses_interface_lookup() {
        let w = KindleWifi;
        let name = if cfg!(target_os = "macos") {
            "lo0"
        } else {
            "lo"
        };
        assert_eq!(w.ipv4(name), Some(Ipv4Addr::new(127, 0, 0, 1)));
    }
}

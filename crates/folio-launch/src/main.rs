//! folio-launch: start Folio on the reMarkable 2 with a touch gesture.
//!
//! A small watcher (see remarkable/launch/): it finds the `pt_mt`
//! multitouch device by name, reads it WITHOUT grabbing (evdev
//! delivers to every reader, so xochitl/Folio keep working; the one
//! exception is the few seconds of a launch, see hold.rs), and
//! blocks in poll with no timeout while idle -- no periodic wakeups,
//! no wake locks, nothing that disturbs tablet sleep. A poll timeout
//! is used only while a five-finger hold is pending, because a still
//! hold produces no events to wake on.
//!
//! On a completed gesture (gesture.rs) it runs
//! `systemctl start folio-app.service`, but only if Folio was inactive
//! and xochitl active both when the fifth finger landed and at the
//! trigger (gate.rs), and the in-memory rate limit (3 launches /
//! 10 min) allows it. This program contains no
//! power code: no suspend, reboot or poweroff path exists in it.

mod gate;
mod gesture;
mod hold;
mod mt;

use gate::{Gate, States};
use gesture::{Action, Config, Gesture, RateLimiter};
use hold::{Hold, Step};
use mt::{Batch, Batcher};
use std::ffi::{CStr, CString};
use std::io;
use std::os::unix::io::RawFd;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const TOUCH_NAME: &str = "pt_mt";
/// In the order `parse_states` expects.
const STATE_UNITS: [&str; 3] = ["folio", "folio-app", "xochitl"];
const APP_UNIT: &str = "folio-app.service";

/// Panel geometry behind the "about 5 mm" movement threshold:
/// 1404x1872 at 226 ppi (remarkable/docs/ARCHITECTURE.md).
const PANEL_WIDTH_MM: i64 = 158;
const PANEL_HEIGHT_MM: i64 = 210;

/// Raw input_event layout. The kernel's `time` field (old timeval)
/// is two 32-bit words on the 32-bit target and two 64-bit words on
/// 64-bit hosts; match the arch so the struct stride is the
/// kernel's in both builds. Only type/code/value are read; frame
/// times come from CLOCK_MONOTONIC at processing time, which keeps
/// the gesture clock consistent.
#[cfg(target_pointer_width = "32")]
type KernelTime = i32;
#[cfg(not(target_pointer_width = "32"))]
type KernelTime = i64;

#[repr(C)]
struct RawEvent {
    _sec: KernelTime,
    _usec: KernelTime,
    ty: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    _fuzz: i32,
    _flat: i32,
    _resolution: i32,
}

fn log(msg: &str) {
    eprintln!("[folio-launch] {msg}");
}

// time_t/suseconds_t are i64 on 64-bit hosts, i32 on the target.
#[allow(clippy::unnecessary_cast)]
fn now_ms() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if rc != 0 {
        return 0;
    }
    (ts.tv_sec as i64)
        .saturating_mul(1000)
        .saturating_add((ts.tv_nsec / 1_000_000) as i64)
}

/// `_IOC(_IOC_READ, 'E', nr, size)` without depending on macro
/// availability across libc targets.
fn ioc_read(nr: u32, size: u32) -> u32 {
    (2u32 << 30) | (size << 16) | (b'E' as u32) << 8 | nr
}

fn abs_info(fd: RawFd, code: u16) -> Option<(i32, i32)> {
    let mut info = AbsInfo {
        value: 0,
        minimum: 0,
        maximum: 0,
        _fuzz: 0,
        _flat: 0,
        _resolution: 0,
    };
    let req = ioc_read(0x40 + code as u32, std::mem::size_of::<AbsInfo>() as u32);
    // `req as _`: ioctl's request type is c_ulong on glibc/macOS
    // and c_int on musl; the bit pattern is the same either way.
    let rc = unsafe { libc::ioctl(fd, req as _, &mut info as *mut AbsInfo) };
    if rc != 0 {
        return None;
    }
    Some((info.minimum, info.maximum))
}

/// `_IOW('E', 0x90, int)`: this reader alone gets the events, or (off)
/// everyone again. Closing the device lets go too.
fn grab(fd: RawFd, on: bool) -> bool {
    let req: u32 = (1 << 30) | (4 << 16) | (b'E' as u32) << 8 | 0x90;
    unsafe { libc::ioctl(fd, req as _, on as libc::c_int) == 0 }
}

/// Whether no finger is on the glass now, from the kernel's own slots
/// (EVIOCGMTSLOTS). Unreadable counts as clear.
fn glass_clear(fd: RawFd, slots: usize) -> bool {
    let mut ids = vec![-1i32; slots + 1];
    ids[0] = mt::ABS_MT_TRACKING_ID as i32;
    let req = ioc_read(0x0a, std::mem::size_of_val(&ids[..]) as u32);
    let rc = unsafe { libc::ioctl(fd, req as _, ids.as_mut_ptr()) };
    rc < 0 || ids[1..].iter().all(|id| *id < 0)
}

/// Whether Folio's shell has the touch device open.
fn shell_reads(device: &str) -> bool {
    let Ok(all) = std::fs::read_dir("/proc") else {
        return false;
    };
    all.flatten().map(|p| p.path()).any(|p| {
        std::fs::read_to_string(p.join("comm")).is_ok_and(|c| c.trim() == "folio-shell")
            && std::fs::read_dir(p.join("fd")).is_ok_and(|fds| {
                fds.flatten()
                    .any(|f| std::fs::read_link(f.path()).is_ok_and(|to| to == Path::new(device)))
            })
    })
}

fn device_name(fd: RawFd) -> Option<String> {
    let mut buf = vec![0u8; 256];
    let req = ioc_read(0x06, buf.len() as u32); // EVIOCGNAME(256)
    let rc = unsafe { libc::ioctl(fd, req as _, buf.as_mut_ptr()) };
    if rc <= 0 {
        return None;
    }
    let cstr = CStr::from_bytes_until_nul(&buf).ok()?;
    Some(cstr.to_string_lossy().into_owned())
}

/// Find `pt_mt` by EVIOCGNAME, never by event number (event numbers
/// are not stable). Opened read-only, never grabbed.
struct Opened {
    fd: RawFd,
    path: String,
    slot_count: usize,
    range_x: Option<(i32, i32)>,
    range_y: Option<(i32, i32)>,
}

fn find_touch() -> Option<Opened> {
    let dir = std::fs::read_dir("/dev/input").ok()?;
    let mut names: Vec<String> = dir
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("event"))
        .collect();
    names.sort();
    for name in names {
        let path = format!("/dev/input/{name}");
        let cpath = CString::new(path.clone()).ok()?;
        let fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            continue;
        }
        let found = device_name(fd).as_deref() == Some(TOUCH_NAME);
        if !found {
            unsafe { libc::close(fd) };
            continue;
        }
        let slot_count = abs_info(fd, mt::ABS_MT_SLOT)
            .map(|(_, max)| (max as usize + 1).clamp(1, 64))
            .unwrap_or(10);
        let range_x = abs_info(fd, mt::ABS_MT_POSITION_X);
        let range_y = abs_info(fd, mt::ABS_MT_POSITION_Y);
        return Some(Opened {
            fd,
            path,
            slot_count,
            range_x,
            range_y,
        });
    }
    None
}

/// Derive gesture thresholds from the device's own axis ranges.
/// (verify on the device: the ranges are logged at start-up, and
/// whether MT X runs along the panel's long side is checked there.)
fn gesture_config(range_x: Option<(i32, i32)>, range_y: Option<(i32, i32)>) -> Config {
    fn span(r: Option<(i32, i32)>) -> Option<i64> {
        r.and_then(|(lo, hi)| {
            if hi > lo {
                Some((hi - lo) as i64)
            } else {
                None
            }
        })
    }
    let (move_x, move_y, palm) = match (span(range_x), span(range_y)) {
        (Some(sx), Some(sy)) => {
            let mx = ((sx * 5) / PANEL_WIDTH_MM).max(1);
            let my = ((sy * 5) / PANEL_HEIGHT_MM).max(1);
            let palm_min = sx.min(sy) / 4;
            (mx as i32, my as i32, palm_min as i32)
        }
        _ => {
            log("warning: touch axis ranges unreadable; using fallback thresholds (verify)");
            (1024, 1024, i32::MAX / 2)
        }
    };
    Config {
        move_threshold: (move_x, move_y),
        palm_major_max: palm,
        ..Config::default()
    }
}

fn systemctl() -> String {
    for cand in ["/usr/bin/systemctl", "/bin/systemctl"] {
        if Path::new(cand).exists() {
            return cand.to_string();
        }
    }
    "systemctl".to_string()
}

/// All three states in one systemctl call: one word per line, in
/// argument order. The exit status says nothing useful here.
fn read_states() -> Option<States> {
    let out = Command::new(systemctl())
        .arg("is-active")
        .args(STATE_UNITS)
        .output()
        .ok()?;
    parse_states(&String::from_utf8_lossy(&out.stdout))
}

fn parse_states(text: &str) -> Option<States> {
    let words: Vec<&str> = text.lines().map(str::trim).collect();
    let [folio, folio_app, xochitl] = words[..] else {
        return None;
    };
    Some(States {
        folio: folio.to_string(),
        folio_app: folio_app.to_string(),
        xochitl: xochitl.to_string(),
    })
}

/// Turns gesture actions into the early state check and, at most once
/// per hold, a launch: only when both checks pass (gate.rs) and the
/// rate limit allows it.
struct Launcher {
    gate: Gate,
    limiter: RateLimiter,
}

impl Launcher {
    fn on_action(&mut self, action: Action, t_ms: i64, dev: &Opened) {
        match action {
            Action::None => {}
            Action::Armed => self.gate.armed(t_ms, &mut read_states, &now_ms),
            Action::Launch => self.try_launch(t_ms, dev),
        }
    }

    fn try_launch(&mut self, t_ms: i64, dev: &Opened) {
        if let Err(why) = self.gate.trigger(t_ms, &mut read_states, &now_ms) {
            log(&format!("gesture seen but not launching: {why}"));
            return;
        }
        if !self.limiter.allow(t_ms) {
            log("gesture seen but launch rate limit (3 in 10 min) reached; not launching");
            return;
        }
        log(&format!("five-finger hold: starting {APP_UNIT}"));
        let held = grab(dev.fd, true);
        if !held {
            log("could not hold the touch device; lift the fingers before Folio opens");
        }
        let ok = match Command::new(systemctl()).args(["start", APP_UNIT]).status() {
            Ok(status) => {
                log(&format!("systemctl start {APP_UNIT}: {status}"));
                status.success()
            }
            Err(e) => {
                log(&format!("systemctl start {APP_UNIT} failed: {e}"));
                false
            }
        };
        if held {
            if ok {
                hold_until_safe(dev);
            }
            grab(dev.fd, false);
        }
    }
}

/// Waits, with the device held, until Folio can be given the touches.
fn hold_until_safe(dev: &Opened) {
    let mut hold = Hold::new(now_ms());
    loop {
        let clear = glass_clear(dev.fd, dev.slot_count);
        match hold.look(now_ms(), clear, || shell_reads(&dev.path)) {
            Step::Wait => std::thread::sleep(Duration::from_millis(hold::LOOK_MS)),
            Step::Free => return log("fingers are off; Folio has the touch device"),
            Step::GiveUp => return log("held the touch device long enough; letting go"),
        }
    }
}

fn backoff_sleep(step: &mut usize) {
    const DELAYS: [u64; 7] = [1, 2, 5, 10, 20, 40, 60];
    let secs = DELAYS[(*step).min(DELAYS.len() - 1)];
    *step += 1;
    log(&format!("waiting {secs}s before retrying the touch device"));
    std::thread::sleep(Duration::from_secs(secs));
}

/// One device session: poll/read until the device errors, hangs up,
/// or drops events. Returns how long it stayed open.
fn run_session(opened: Opened, gesture: &mut Gesture, launcher: &mut Launcher) -> Duration {
    let started = Instant::now();
    log(&format!(
        "found {TOUCH_NAME} at {} (slots {}, x {:?}, y {:?})",
        opened.path, opened.slot_count, opened.range_x, opened.range_y
    ));
    let mut batcher = Batcher::new(opened.slot_count);
    let mut buf = vec![0u8; 8192];
    let ev_size = std::mem::size_of::<RawEvent>();
    loop {
        let timeout: libc::c_int = match gesture.deadline() {
            // A hold is pending and a still hand sends no events:
            // wake exactly at its deadline. This is the only poll
            // timeout; idle (no hold pending) blocks forever.
            Some(d) => (d - now_ms()).clamp(0, i32::MAX as i64) as libc::c_int,
            None => -1,
        };
        let mut pfd = libc::pollfd {
            fd: opened.fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, timeout) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            log(&format!("poll failed ({err}); reopening touch device"));
            break;
        }
        if rc == 0 {
            // Hold deadline reached with no new events.
            let t = now_ms();
            launcher.on_action(gesture.tick(t), t, &opened);
            continue;
        }
        if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            log(&format!(
                "touch device hangup (revents {:#x}); reopening",
                pfd.revents
            ));
            break;
        }
        if pfd.revents & libc::POLLIN == 0 {
            continue;
        }
        loop {
            let n =
                unsafe { libc::read(opened.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::WouldBlock {
                    break;
                }
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                log(&format!("read failed ({err}); reopening touch device"));
                unsafe { libc::close(opened.fd) };
                return started.elapsed();
            }
            if n == 0 {
                break;
            }
            let n = n as usize;
            let mut off = 0;
            while off + ev_size <= n {
                let ev = unsafe {
                    let p = buf.as_ptr().add(off) as *const RawEvent;
                    std::ptr::read_unaligned(p)
                };
                off += ev_size;
                let t = now_ms();
                match batcher.feed(ev.ty, ev.code, ev.value, t) {
                    Batch::Frame { events, t_ms } => {
                        if !events.is_empty() {
                            launcher.on_action(gesture.feed(&events, t_ms), t_ms, &opened);
                        }
                    }
                    Batch::Dropped => {
                        log("SYN_DROPPED on touch device; resetting and reopening");
                        gesture.on_syn_dropped();
                        unsafe { libc::close(opened.fd) };
                        return started.elapsed();
                    }
                    Batch::Pending => {}
                }
            }
        }
    }
    unsafe { libc::close(opened.fd) };
    started.elapsed()
}

fn main() {
    log("folio-launch starting (five fingers held 1.5 s starts Folio)");
    let mut launcher = Launcher {
        gate: Gate::default(),
        limiter: RateLimiter::new(3, 600_000),
    };
    let mut step = 0usize;
    loop {
        let opened = match find_touch() {
            Some(o) => o,
            None => {
                log(&format!("no touch device named {TOUCH_NAME} yet"));
                backoff_sleep(&mut step);
                continue;
            }
        };
        let cfg = gesture_config(opened.range_x, opened.range_y);
        let mut gesture = Gesture::new(cfg);
        let stayed = run_session(opened, &mut gesture, &mut launcher);
        // A device that stayed healthy a while earns a fresh backoff;
        // one that flaps keeps backing off up to 60 s.
        if stayed >= Duration::from_secs(10) {
            step = 0;
        }
        backoff_sleep(&mut step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_parse_in_argument_order() {
        let s = parse_states("inactive\nfailed\nactive\n").unwrap();
        assert_eq!(s.folio, "inactive");
        assert_eq!(s.folio_app, "failed");
        assert_eq!(s.xochitl, "active");
        assert_eq!(parse_states(""), None);
        assert_eq!(parse_states("inactive\nactive\n"), None);
    }
}

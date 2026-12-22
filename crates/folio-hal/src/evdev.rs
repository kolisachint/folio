//! Touch input from a Linux evdev node.
//!
//! The parser and decoder are pure and build on every host. The reader
//! (`EvdevInput`) is Linux only.
//!
//! `struct input_event` has two possible sizes. The timeval inside it is
//! either two 32-bit fields (16 bytes in total) or two 64-bit fields (24 bytes).
//! Which one applies is the device fact `INPUT_EVENT_SIZE` (verify). Nothing
//! here assumes a size.
//!
//! Event type and code numbers come from the Linux input UAPI header
//! (`linux/input-event-codes.h`). They are fixed by the kernel ABI.
//!
//! Touch: Type B multitouch slots 0 and 1 (`ABS_MT_SLOT`, `TRACKING_ID`,
//! `POSITION_X/Y`) become two fingers. Other slots are ignored. Without any
//! tracking ID the single-touch `BTN_TOUCH` and `ABS_X/Y` pair is used for
//! finger 0. Two-finger support on this IR panel is (verify).
//!
//! `SYN_DROPPED` means the kernel lost events. The decoder forgets which fingers
//! are down (no Up is sent) and the reader resets the gesture recognizer with no
//! gesture. Until the next `SYN_REPORT` the tracking IDs are ignored, but the
//! slot and the positions are kept: the kernel does not resend an axis that did
//! not change, so a position sent inside the drop may be the only copy.
//!
//! Timing. The reader asks the kernel to stamp each event with
//! `CLOCK_MONOTONIC` (`EVIOCSCLOCKID`, (verify) on the device). A press is then
//! as long as the finger was really down, however late the app reads the events.
//! A stamp that is impossible (later than the read, more than 60 s old, or
//! before the last event used) is replaced by the read time. If the ioctl fails,
//! every event is timed by its read time.

#[cfg(target_os = "linux")]
use crate::device_facts::{INPUT_EVENT_SIZE, TOUCH_DEVICE_PATH};
#[cfg(target_os = "linux")]
use crate::gesture::{Calibration, GestureConfig, GestureRecognizer};
use crate::gesture::{Gesture, TouchKind, TouchSample, MAX_FINGERS};
#[cfg(target_os = "linux")]
use crate::{HalError, Input};
use std::collections::VecDeque;

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;
pub const SYN_REPORT: u16 = 0x00;
pub const SYN_DROPPED: u16 = 0x03;
pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;
pub const ABS_MT_SLOT: u16 = 0x2f;
pub const ABS_MT_POSITION_X: u16 = 0x35;
pub const ABS_MT_POSITION_Y: u16 = 0x36;
pub const ABS_MT_TRACKING_ID: u16 = 0x39;
pub const BTN_TOUCH: u16 = 0x14a;
pub const KEY_POWER: u16 = 0x74;

/// Byte layout of one `input_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventLayout {
    /// 16 bytes: timeval is two 32-bit fields.
    Layout16,
    /// 24 bytes: timeval is two 64-bit fields.
    Layout24,
}

impl EventLayout {
    /// Size of one event in bytes.
    pub const fn size(self) -> usize {
        match self {
            EventLayout::Layout16 => 16,
            EventLayout::Layout24 => 24,
        }
    }

    /// The layout for a given event size, if it is one of the two known.
    pub fn from_size(n: usize) -> Option<Self> {
        match n {
            16 => Some(EventLayout::Layout16),
            24 => Some(EventLayout::Layout24),
            _ => None,
        }
    }
}

/// One decoded event, before any touch logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawEvent {
    /// Kernel timestamp in microseconds. Not used for gesture timing.
    pub time_us: i64,
    pub ty: u16,
    pub code: u16,
    pub value: i32,
}

fn rd_i32(b: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn rd_i64(b: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_ne_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn rd_u16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

/// Parse one event from the start of `b`. Returns `None` if `b` is too short.
pub fn parse_event(b: &[u8], layout: EventLayout) -> Option<RawEvent> {
    let (time_us, ty, code, value) = match layout {
        EventLayout::Layout16 => {
            let sec = rd_i32(b, 0)? as i64;
            let usec = rd_i32(b, 4)? as i64;
            (
                sec.saturating_mul(1_000_000).saturating_add(usec),
                rd_u16(b, 8)?,
                rd_u16(b, 10)?,
                rd_i32(b, 12)?,
            )
        }
        EventLayout::Layout24 => {
            let sec = rd_i64(b, 0)?;
            let usec = rd_i64(b, 8)?;
            (
                sec.saturating_mul(1_000_000).saturating_add(usec),
                rd_u16(b, 16)?,
                rd_u16(b, 18)?,
                rd_i32(b, 20)?,
            )
        }
    };
    Some(RawEvent {
        time_us,
        ty,
        code,
        value,
    })
}

/// Parse every whole event in `buf`. A trailing partial event is ignored.
pub fn parse_events(buf: &[u8], layout: EventLayout) -> impl Iterator<Item = RawEvent> + '_ {
    buf.chunks_exact(layout.size())
        .filter_map(move |c| parse_event(c, layout))
}

/// Returns a power-button press gesture if `ev` is one.
pub fn decode_power_event(ev: &RawEvent) -> Option<Gesture> {
    if ev.ty == EV_KEY && ev.code == KEY_POWER && ev.value == 1 {
        Some(Gesture::Power)
    } else {
        None
    }
}

/// Adds `g` to the end of `queue`. A `PinchMove` that directly follows another
/// `PinchMove` replaces it, so only the newest move of a run is kept. No other
/// gesture is ever dropped.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Only the Linux reader calls it.
pub(crate) fn push_coalesced(queue: &mut VecDeque<Gesture>, g: Gesture) {
    let is_pinch_move = matches!(g, Gesture::PinchMove { .. });
    if let Some(back) = queue.back_mut() {
        if is_pinch_move && matches!(back, Gesture::PinchMove { .. }) {
            *back = g;
            return;
        }
    }
    queue.push_back(g);
}

/// Per-finger state while decoding.
#[derive(Debug, Default, Clone, Copy)]
struct SlotState {
    /// The slot has a tracking ID (a finger is on it).
    active: bool,
    x: Option<i32>,
    y: Option<i32>,
    /// The decoder has reported a Down and not yet an Up.
    down: bool,
    last_sent: Option<(i32, i32)>,
}

/// Turns raw events into touch samples, one finger per slot.
///
/// Handles both protocols: Type B multitouch (`ABS_MT_*`, with tracking IDs,
/// where -1 means finger up) and single-touch (`ABS_X`/`ABS_Y` with
/// `BTN_TOUCH`, finger 0 only). Once a tracking ID is seen, the device is
/// treated as Type B. Slots other than 0 and 1 are ignored.
///
/// Samples are emitted on `SYN_REPORT`, one per finger that changed. A Move is
/// emitted only when the position changed.
#[derive(Debug, Default, Clone)]
pub struct TouchDecoder {
    /// The slot that the following position and tracking events apply to.
    slot: i32,
    seen_tracking: bool,
    btn_touch: bool,
    slots: [SlotState; MAX_FINGERS],
    /// True from `SYN_DROPPED` to the next `SYN_REPORT`: events are discarded.
    dropping: bool,
}

impl TouchDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one event. `t_ms` is the monotonic time used for the samples.
    /// Samples that come out are appended to `out`.
    pub fn feed(&mut self, ev: &RawEvent, t_ms: u64, out: &mut Vec<TouchSample>) {
        if ev.ty == EV_SYN && ev.code == SYN_DROPPED {
            // Forget which fingers are down, without sending Up: the caller
            // resets its gestures instead. x and y stay, because a finger that
            // lands again at the same x or y is not resent by the kernel.
            for s in self.slots.iter_mut() {
                s.active = false;
                s.down = false;
            }
            self.btn_touch = false;
            self.dropping = true;
            out.push(TouchSample {
                t_ms,
                finger: 0,
                kind: TouchKind::Reset,
            });
            return;
        }
        if self.dropping {
            // Inside the drop only the slot and the positions are kept. The
            // kernel sends an axis only when it changes, so a position sent
            // here may be the only copy the decoder will ever see. Tracking IDs
            // are not kept: they decide Down and Up, which the drop erased.
            match (ev.ty, ev.code) {
                (EV_SYN, SYN_REPORT) => self.dropping = false,
                (EV_ABS, ABS_MT_SLOT) => self.slot = ev.value,
                (EV_ABS, ABS_MT_POSITION_X) => self.set_x(ev.value),
                (EV_ABS, ABS_MT_POSITION_Y) => self.set_y(ev.value),
                (EV_ABS, ABS_X) if self.slot == 0 => self.set_x(ev.value),
                (EV_ABS, ABS_Y) if self.slot == 0 => self.set_y(ev.value),
                _ => {}
            }
            return;
        }
        match (ev.ty, ev.code) {
            (EV_ABS, ABS_MT_SLOT) => self.slot = ev.value,
            (EV_ABS, ABS_MT_TRACKING_ID) => {
                if let Some(i) = self.current_index() {
                    self.slots[i].active = ev.value >= 0;
                    self.seen_tracking = true;
                }
            }
            (EV_ABS, ABS_MT_POSITION_X) => self.set_x(ev.value),
            (EV_ABS, ABS_MT_POSITION_Y) => self.set_y(ev.value),
            // Single-touch axes belong to finger 0.
            (EV_ABS, ABS_X) if self.slot == 0 => self.set_x(ev.value),
            (EV_ABS, ABS_Y) if self.slot == 0 => self.set_y(ev.value),
            (EV_KEY, BTN_TOUCH) => self.btn_touch = ev.value != 0,
            (EV_SYN, SYN_REPORT) => self.report(t_ms, out),
            _ => {}
        }
    }

    /// The index of the current slot, if it is one this decoder tracks.
    fn current_index(&self) -> Option<usize> {
        usize::try_from(self.slot).ok().filter(|&i| i < MAX_FINGERS)
    }

    /// Sets the x of the current slot. A slot this decoder does not track
    /// (one that is out of range) is ignored.
    fn set_x(&mut self, v: i32) {
        if let Some(i) = self.current_index() {
            self.slots[i].x = Some(v);
        }
    }

    /// Sets the y of the current slot. See `set_x`.
    fn set_y(&mut self, v: i32) {
        if let Some(i) = self.current_index() {
            self.slots[i].y = Some(v);
        }
    }

    fn report(&mut self, t_ms: u64, out: &mut Vec<TouchSample>) {
        for (i, s) in self.slots.iter_mut().enumerate() {
            let active = if self.seen_tracking {
                s.active
            } else {
                i == 0 && self.btn_touch
            };
            let pos = s.x.zip(s.y);
            let kind = match (active, s.down) {
                // Wait until a position is known before reporting Down.
                (true, false) => pos.map(|(x, y)| {
                    s.down = true;
                    s.last_sent = Some((x, y));
                    TouchKind::Down { x, y }
                }),
                (true, true) => match pos {
                    Some((x, y)) if s.last_sent != Some((x, y)) => {
                        s.last_sent = Some((x, y));
                        Some(TouchKind::Move { x, y })
                    }
                    _ => None,
                },
                (false, true) => {
                    s.down = false;
                    s.last_sent = None;
                    Some(TouchKind::Up)
                }
                (false, false) => None,
            };
            if let Some(kind) = kind {
                out.push(TouchSample {
                    t_ms,
                    finger: i as u8,
                    kind,
                });
            }
        }
    }
}

/// How many more reads `read_ready` makes without blocking. Bounded, so a flood
/// of input cannot hold the caller forever.
#[cfg(target_os = "linux")]
const READY_READS_MAX: usize = 16;

/// The longest age an input stamp may have, in µs, before it is judged
/// impossible and the read time is used instead.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MAX_STAMP_AGE_US: i64 = 60_000_000;

/// The time to use for one input event, in µs on the monotonic clock.
///
/// `stamp_us` is the kernel's time for the event, `now_us` the time the reader
/// read it, and `last_us` the time of the last event used. The stamp is used
/// when it is possible: not later than `now_us`, not more than
/// `MAX_STAMP_AGE_US` before it, and not before `last_us` (time must not go
/// backwards). Otherwise the read time is used. The read time is never before
/// `last_us`, because the reader only moves forward.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Only the Linux reader calls it.
pub(crate) fn choose_event_time(stamp_us: i64, now_us: i64, last_us: i64) -> i64 {
    let possible =
        stamp_us <= now_us && stamp_us >= now_us - MAX_STAMP_AGE_US && stamp_us >= last_us;
    if possible {
        stamp_us
    } else {
        now_us
    }
}

/// `EVIOCSCLOCKID`: `_IOW('E', 0xa0, int)`. Makes the kernel stamp the events
/// of an input device with the clock given as the argument. Added in kernel
/// 3.4. (verify) on the Kindle's 3.10 kernel, on the touch node.
#[cfg(target_os = "linux")]
const EVIOCSCLOCKID: u32 = 0x4004_45a0;

/// Asks the kernel to stamp the events on `fd` with CLOCK_MONOTONIC. Returns
/// false if the ioctl fails, and then the reader uses the read time.
#[cfg(target_os = "linux")]
fn use_monotonic_stamps(fd: std::os::unix::io::RawFd) -> bool {
    let clock = libc::CLOCK_MONOTONIC as libc::c_int;
    // SAFETY: `fd` is an open descriptor owned by the caller, and the argument
    // points to one c_int that the kernel only reads.
    unsafe { libc::ioctl(fd, EVIOCSCLOCKID as _, &clock as *const libc::c_int) == 0 }
}

/// Time now on CLOCK_MONOTONIC, in µs. The kernel stamps input with the same
/// clock once `use_monotonic_stamps` has worked.
#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)] // tv_nsec is i32 on 32-bit ARM, i64 on the host.
fn monotonic_us() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid timespec for the call to fill in. CLOCK_MONOTONIC
    // is always available on Linux, so the call does not fail.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as i64 * 1_000_000 + ts.tv_nsec as i64 / 1000
}

/// Where the reader reads the time from.
#[cfg(target_os = "linux")]
#[derive(Clone)]
enum Clock {
    /// The real monotonic clock.
    Monotonic,
    /// A clock the tests move by hand, in µs.
    #[cfg(test)]
    Manual(std::sync::Arc<std::sync::atomic::AtomicI64>),
}

#[cfg(target_os = "linux")]
impl Clock {
    fn now_us(&self) -> i64 {
        match self {
            Clock::Monotonic => monotonic_us(),
            #[cfg(test)]
            Clock::Manual(now) => now.load(std::sync::atomic::Ordering::SeqCst),
        }
    }
}

/// Evdev touch reader. Linux only. Needs both device facts set.
///
/// Each event is timed by the kernel's stamp, so a press is as long as the
/// finger was down, not as long as the app took to read it. Input is read and
/// fed before any timer is judged, and every timer is judged at the time of the
/// sample it comes before. A long-press that is due before a lift is therefore
/// reported only if the finger really was down that long.
#[cfg(target_os = "linux")]
pub struct EvdevInput {
    file: std::fs::File,
    layout: EventLayout,
    decoder: TouchDecoder,
    calib: Calibration,
    gestures: GestureRecognizer,
    clock: Clock,
    /// True if the kernel stamps the events with `clock`. False when the
    /// ioctl failed, and then every event is timed by its read time.
    kernel_stamps: bool,
    /// The clock reading when the reader was made. Times are counted from it.
    origin_us: i64,
    /// The time of the last event used, in µs on `clock`. Starts at the origin.
    last_us: i64,
    pending: VecDeque<Gesture>,
    /// The node path, kept so a read error after a resume can reopen it.
    /// Empty for the pipes the tests wrap with `from_file`.
    path: std::path::PathBuf,
    buf: Vec<u8>,
    /// Samples from one event. Kept between events to reuse the buffer.
    samples: Vec<TouchSample>,
}

#[cfg(target_os = "linux")]
impl EvdevInput {
    /// Open the touch node. Returns `Unverified` while `TOUCH_DEVICE_PATH` or
    /// `INPUT_EVENT_SIZE` is `None`.
    pub fn open(calib: Calibration, cfg: GestureConfig) -> Result<Self, HalError> {
        use std::os::unix::io::AsRawFd;
        let path = crate::require(TOUCH_DEVICE_PATH, "TOUCH_DEVICE_PATH")?;
        let size = crate::require(INPUT_EVENT_SIZE, "INPUT_EVENT_SIZE")?;
        let layout = EventLayout::from_size(size)
            .ok_or_else(|| HalError::Format(format!("unsupported input_event size {size}")))?;
        let file = std::fs::OpenOptions::new().read(true).open(path)?;
        let kernel_stamps = use_monotonic_stamps(file.as_raw_fd());
        let mut input = Self::from_file(file, layout, calib, cfg, Clock::Monotonic, kernel_stamps);
        input.path = std::path::PathBuf::from(path);
        Ok(input)
    }

    /// Wrap an already open event stream. `open` uses it for the device node,
    /// and the tests use it for a pipe.
    fn from_file(
        file: std::fs::File,
        layout: EventLayout,
        calib: Calibration,
        cfg: GestureConfig,
        clock: Clock,
        kernel_stamps: bool,
    ) -> Self {
        let origin_us = clock.now_us();
        EvdevInput {
            file,
            layout,
            decoder: TouchDecoder::new(),
            calib,
            gestures: GestureRecognizer::new(cfg),
            clock,
            kernel_stamps,
            origin_us,
            last_us: origin_us,
            pending: VecDeque::new(),
            path: std::path::PathBuf::new(),
            buf: vec![0u8; 64 * layout.size()],
            samples: Vec::new(),
        }
    }

    /// Milliseconds since the reader was made, for a time in µs.
    fn ms_since_origin(&self, us: i64) -> u64 {
        ((us - self.origin_us).max(0) / 1000) as u64
    }

    fn now_ms(&self) -> u64 {
        self.ms_since_origin(self.clock.now_us())
    }

    /// The time to use for the event with kernel stamp `stamp_us`, which was
    /// read at `now_us`. Records it as the last time used.
    fn event_time_us(&mut self, stamp_us: i64, now_us: i64) -> i64 {
        let t = if self.kernel_stamps {
            choose_event_time(stamp_us, now_us, self.last_us)
        } else {
            now_us
        };
        self.last_us = t;
        t
    }

    /// Wait up to `timeout_ms` (-1 = forever) for the fd to be readable.
    /// `Ok(None)` means a signal interrupted the wait, so the caller should
    /// return and let the app check its stop flag.
    fn wait_readable(&self, timeout_ms: i32) -> Result<Option<bool>, HalError> {
        use std::os::unix::io::AsRawFd;
        let mut pfd = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `pfd` is a valid, initialised pollfd and nfds is 1.
        let r = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                return Ok(None);
            }
            return Err(e.into());
        }
        Ok(Some(r > 0))
    }

    /// Reads one batch of events and feeds them in order.
    fn read_and_feed(&mut self) -> Result<(), HalError> {
        use std::io::Read;
        let now_us = self.clock.now_us();
        let n = match self.file.read(&mut self.buf) {
            Ok(0) => {
                return Err(HalError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "touch device closed",
                )))
            }
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let size = self.layout.size();
        let whole = n - n % size;
        // Taken out of `self` so the batch can be walked while the state changes.
        let buf = std::mem::take(&mut self.buf);
        for chunk in buf[..whole].chunks_exact(size) {
            let Some(ev) = parse_event(chunk, self.layout) else {
                continue;
            };
            if decode_power_event(&ev).is_some() {
                self.pending.push_back(Gesture::Power);
                continue;
            }
            let t_us = self.event_time_us(ev.time_us, now_us);
            let mut samples = std::mem::take(&mut self.samples);
            self.decoder
                .feed(&ev, self.ms_since_origin(t_us), &mut samples);
            for s in samples.drain(..) {
                self.feed_sample(s);
            }
            self.samples = samples;
        }
        self.buf = buf;
        Ok(())
    }

    /// Feeds one touch sample. The timers due before its time are judged
    /// first, so a press is judged at the moment its own events happened.
    fn feed_sample(&mut self, s: TouchSample) {
        self.fire_timers(s.t_ms);
        if let Some(g) = self.gestures.feed(self.calib.apply_sample(s)) {
            push_coalesced(&mut self.pending, g);
        }
        // A sample can make two gestures due at once: the rest are queued in
        // the recognizer, and come out here in order.
        self.fire_timers(s.t_ms);
    }

    /// Moves every timer gesture due at `now_ms` into `pending`, in order.
    fn fire_timers(&mut self, now_ms: u64) {
        while let Some(g) = self.gestures.poll(now_ms) {
            push_coalesced(&mut self.pending, g);
        }
    }

    /// Drops every stale contact, as after a real suspend resumes: the
    /// decoder and the recognizer forget all fingers (a press whose
    /// LongPress fired still queues its Release, and a pinched reported
    /// pinch its PinchEnd at ratio 1000, so the app clears its bubble),
    /// gestures queued before the suspend go, and the event clock restarts
    /// at now. Touch had no power while suspended, so anything the
    /// recognizer still believes is stale.
    pub fn reset_after_resume(&mut self) {
        self.pending.clear();
        self.decoder = TouchDecoder::new();
        self.last_us = self.clock.now_us();
        let sample = TouchSample {
            t_ms: self.now_ms(),
            finger: 0,
            kind: TouchKind::Reset,
        };
        self.feed_sample(sample);
    }

    /// Reopens the touch node after a read error (a resumed device may
    /// present a fresh node) and drops stale contacts. False when there
    /// is no path to reopen or the open fails; the caller then reports
    /// the original error.
    fn reopen_after_error(&mut self) -> bool {
        use std::os::unix::io::AsRawFd;
        if self.path.as_os_str().is_empty() {
            return false;
        }
        let Ok(file) = std::fs::OpenOptions::new().read(true).open(&self.path) else {
            return false;
        };
        self.kernel_stamps = use_monotonic_stamps(file.as_raw_fd());
        self.file = file;
        self.reset_after_resume();
        true
    }

    /// Reads and feeds the input already waiting, without blocking. Returns
    /// false if the read limit was reached with input still waiting.
    fn read_ready(&mut self) -> Result<bool, HalError> {
        for _ in 0..READY_READS_MAX {
            match self.wait_readable(0)? {
                Some(true) => self.read_and_feed()?,
                _ => return Ok(true),
            }
        }
        Ok(false)
    }
}

#[cfg(target_os = "linux")]
impl Input for EvdevInput {
    /// A finger down whose gesture has not finished: a press still
    /// counting (not stuck), or a finger of a running pinch. Mirrors the
    /// recognizer's ignored fingers, so a resting ghost contact stops
    /// counting after `STUCK_MS` however long it stays down.
    fn touching(&self) -> bool {
        self.gestures.any_active(self.now_ms())
    }

    fn next_event(&mut self, timeout_ms: Option<u32>) -> Result<Option<Gesture>, HalError> {
        let user_deadline = timeout_ms
            .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms as u64));
        loop {
            // Everything already waiting is read and fed before any timer is
            // judged. So a press whose lift is waiting is judged by its real
            // length, however long the app was away.
            let drained = match self.read_ready() {
                Ok(d) => d,
                Err(e) => {
                    // A resumed device may have dropped the node: reopen
                    // it once and drop stale contacts instead of failing.
                    if self.reopen_after_error() {
                        continue;
                    }
                    return Err(e);
                }
            };
            if let Some(g) = self.pending.pop_front() {
                return Ok(Some(g));
            }
            if !drained {
                // The read limit was hit with input still waiting: read on.
                continue;
            }
            let now = self.now_ms();
            self.fire_timers(now);
            if let Some(g) = self.pending.pop_front() {
                return Ok(Some(g));
            }
            let user_left = match user_deadline {
                Some(d) => {
                    let left = d.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() {
                        return Ok(None);
                    }
                    // Round up so the poll never returns just before the deadline.
                    Some(left.as_micros().div_ceil(1000) as u64)
                }
                None => None,
            };
            let gesture_left = self
                .gestures
                .next_deadline()
                .map(|dl| dl.saturating_sub(now));
            let wait = match (user_left, gesture_left) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let poll_ms = match wait {
                None => -1,
                Some(ms) => ms.min(i32::MAX as u64) as i32,
            };
            match self.wait_readable(poll_ms)? {
                Some(true) => {
                    if let Err(e) = self.read_and_feed() {
                        if self.reopen_after_error() {
                            continue;
                        }
                        return Err(e);
                    }
                }
                Some(false) => {}
                // A signal (SIGTERM and friends): report nothing, so the caller
                // can check its stop flag even while it blocks with no timeout.
                None => return Ok(None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes16(sec: i32, usec: i32, ty: u16, code: u16, value: i32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&sec.to_ne_bytes());
        v.extend_from_slice(&usec.to_ne_bytes());
        v.extend_from_slice(&ty.to_ne_bytes());
        v.extend_from_slice(&code.to_ne_bytes());
        v.extend_from_slice(&value.to_ne_bytes());
        assert_eq!(v.len(), 16);
        v
    }

    fn bytes24(sec: i64, usec: i64, ty: u16, code: u16, value: i32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&sec.to_ne_bytes());
        v.extend_from_slice(&usec.to_ne_bytes());
        v.extend_from_slice(&ty.to_ne_bytes());
        v.extend_from_slice(&code.to_ne_bytes());
        v.extend_from_slice(&value.to_ne_bytes());
        assert_eq!(v.len(), 24);
        v
    }

    #[test]
    fn layout_sizes_and_from_size() {
        assert_eq!(EventLayout::Layout16.size(), 16);
        assert_eq!(EventLayout::Layout24.size(), 24);
        assert_eq!(EventLayout::from_size(16), Some(EventLayout::Layout16));
        assert_eq!(EventLayout::from_size(24), Some(EventLayout::Layout24));
        assert_eq!(EventLayout::from_size(20), None);
        assert_eq!(EventLayout::from_size(0), None);
    }

    #[test]
    fn parses_16_byte_event() {
        let b = bytes16(3, 250_000, EV_ABS, ABS_MT_POSITION_X, 412);
        let ev = parse_event(&b, EventLayout::Layout16).unwrap();
        assert_eq!(
            ev,
            RawEvent {
                time_us: 3_250_000,
                ty: EV_ABS,
                code: ABS_MT_POSITION_X,
                value: 412,
            }
        );
    }

    #[test]
    fn parses_24_byte_event() {
        let b = bytes24(7, 1, EV_KEY, BTN_TOUCH, 1);
        let ev = parse_event(&b, EventLayout::Layout24).unwrap();
        assert_eq!(
            ev,
            RawEvent {
                time_us: 7_000_001,
                ty: EV_KEY,
                code: BTN_TOUCH,
                value: 1,
            }
        );
    }

    #[test]
    fn huge_seconds_saturate_instead_of_panicking() {
        // Near i64::MAX seconds: the time multiply must not overflow.
        let b = bytes24(i64::MAX - 1, i64::MAX, EV_KEY, BTN_TOUCH, 1);
        let ev = parse_event(&b, EventLayout::Layout24).unwrap();
        assert_eq!(ev.time_us, i64::MAX);
        let b = bytes24(i64::MIN + 1, i64::MIN, EV_KEY, BTN_TOUCH, 1);
        let ev = parse_event(&b, EventLayout::Layout24).unwrap();
        assert_eq!(ev.time_us, i64::MIN);
        // 32-bit seconds cannot overflow an i64 multiply, but must still parse.
        let b = bytes16(i32::MAX, i32::MAX, EV_KEY, BTN_TOUCH, 1);
        assert!(parse_event(&b, EventLayout::Layout16).is_some());
    }

    #[test]
    fn negative_value_survives_both_layouts() {
        let b16 = bytes16(0, 0, EV_ABS, ABS_MT_TRACKING_ID, -1);
        let b24 = bytes24(0, 0, EV_ABS, ABS_MT_TRACKING_ID, -1);
        assert_eq!(parse_event(&b16, EventLayout::Layout16).unwrap().value, -1);
        assert_eq!(parse_event(&b24, EventLayout::Layout24).unwrap().value, -1);
    }

    #[test]
    fn short_buffer_is_none() {
        let b = bytes16(0, 0, EV_SYN, SYN_REPORT, 0);
        assert!(parse_event(&b[..15], EventLayout::Layout16).is_none());
        assert!(parse_event(&b, EventLayout::Layout24).is_none());
    }

    #[test]
    fn parse_events_walks_whole_events_and_skips_tail() {
        let mut buf = Vec::new();
        buf.extend(bytes16(0, 1, EV_ABS, ABS_MT_POSITION_X, 10));
        buf.extend(bytes16(0, 2, EV_ABS, ABS_MT_POSITION_Y, 20));
        buf.extend_from_slice(&[0xAA; 5]); // partial trailing event
        let evs: Vec<RawEvent> = parse_events(&buf, EventLayout::Layout16).collect();
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].value, 10);
        assert_eq!(evs[1].code, ABS_MT_POSITION_Y);
    }

    #[test]
    fn both_layouts_decode_the_same_events() {
        let events = [
            (EV_ABS, ABS_MT_SLOT, 0),
            (EV_ABS, ABS_MT_TRACKING_ID, 5),
            (EV_ABS, ABS_MT_POSITION_X, 123),
            (EV_SYN, SYN_REPORT, 0),
        ];
        let mut b16 = Vec::new();
        let mut b24 = Vec::new();
        for (ty, code, value) in events {
            b16.extend(bytes16(9, 9, ty, code, value));
            b24.extend(bytes24(9, 9, ty, code, value));
        }
        let a: Vec<RawEvent> = parse_events(&b16, EventLayout::Layout16).collect();
        let b: Vec<RawEvent> = parse_events(&b24, EventLayout::Layout24).collect();
        assert_eq!(a, b);
        assert_eq!(a.len(), 4);
    }

    /// Feed a list of (ty, code, value) events at time `t`. Returns the
    /// samples produced.
    fn run(dec: &mut TouchDecoder, evs: &[(u16, u16, i32)], t: u64) -> Vec<TouchSample> {
        let mut out = Vec::new();
        for &(ty, code, value) in evs {
            dec.feed(
                &RawEvent {
                    time_us: 0,
                    ty,
                    code,
                    value,
                },
                t,
                &mut out,
            );
        }
        out
    }

    const SYN: (u16, u16, i32) = (EV_SYN, SYN_REPORT, 0);

    fn sample(t: u64, finger: u8, kind: TouchKind) -> TouchSample {
        TouchSample {
            t_ms: t,
            finger,
            kind,
        }
    }

    #[test]
    fn type_b_down_move_up() {
        let mut d = TouchDecoder::new();
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 77),
                (EV_ABS, ABS_MT_POSITION_X, 100),
                (EV_ABS, ABS_MT_POSITION_Y, 200),
                SYN,
            ],
            5,
        );
        assert_eq!(out, vec![sample(5, 0, TouchKind::Down { x: 100, y: 200 })]);
        // Same position: no sample.
        assert!(run(&mut d, &[SYN], 6).is_empty());
        let out = run(&mut d, &[(EV_ABS, ABS_MT_POSITION_X, 110), SYN], 7);
        assert_eq!(out, vec![sample(7, 0, TouchKind::Move { x: 110, y: 200 })]);
        let out = run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 9);
        assert_eq!(out, vec![sample(9, 0, TouchKind::Up)]);
    }

    #[test]
    fn two_fingers_come_from_slots_0_and_1() {
        let mut d = TouchDecoder::new();
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 1),
                (EV_ABS, ABS_MT_POSITION_X, 100),
                (EV_ABS, ABS_MT_POSITION_Y, 100),
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_TRACKING_ID, 2),
                (EV_ABS, ABS_MT_POSITION_X, 300),
                (EV_ABS, ABS_MT_POSITION_Y, 120),
                SYN,
            ],
            1,
        );
        assert_eq!(
            out,
            vec![
                sample(1, 0, TouchKind::Down { x: 100, y: 100 }),
                sample(1, 1, TouchKind::Down { x: 300, y: 120 }),
            ]
        );
        // Only slot 1 moves.
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_POSITION_X, 310),
                SYN,
            ],
            2,
        );
        assert_eq!(out, vec![sample(2, 1, TouchKind::Move { x: 310, y: 120 })]);
        // Slot 1 lifts; slot 0 stays down.
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_TRACKING_ID, -1),
                SYN,
            ],
            3,
        );
        assert_eq!(out, vec![sample(3, 1, TouchKind::Up)]);
    }

    #[test]
    fn other_slots_are_ignored() {
        let mut d = TouchDecoder::new();
        // Slot 2 touches. Nothing comes out, and slot 0 is not started.
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 2),
                (EV_ABS, ABS_MT_TRACKING_ID, 9),
                (EV_ABS, ABS_MT_POSITION_X, 500),
                (EV_ABS, ABS_MT_POSITION_Y, 500),
                SYN,
            ],
            1,
        );
        assert!(out.is_empty());
        // Slot 0 touches.
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 10),
                (EV_ABS, ABS_MT_POSITION_X, 1),
                (EV_ABS, ABS_MT_POSITION_Y, 2),
                SYN,
            ],
            2,
        );
        assert_eq!(out, vec![sample(2, 0, TouchKind::Down { x: 1, y: 2 })]);
    }

    #[test]
    fn single_touch_with_btn_touch_is_finger_0() {
        let mut d = TouchDecoder::new();
        let out = run(
            &mut d,
            &[
                (EV_KEY, BTN_TOUCH, 1),
                (EV_ABS, ABS_X, 30),
                (EV_ABS, ABS_Y, 40),
                SYN,
            ],
            1,
        );
        assert_eq!(out, vec![sample(1, 0, TouchKind::Down { x: 30, y: 40 })]);
        let out = run(&mut d, &[(EV_KEY, BTN_TOUCH, 0), SYN], 2);
        assert_eq!(out, vec![sample(2, 0, TouchKind::Up)]);
    }

    #[test]
    fn btn_touch_never_drives_the_second_finger() {
        let mut d = TouchDecoder::new();
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_KEY, BTN_TOUCH, 1),
                (EV_ABS, ABS_X, 30),
                (EV_ABS, ABS_Y, 40),
                SYN,
            ],
            1,
        );
        // ABS_X/Y only count for slot 0, and BTN_TOUCH only for finger 0.
        assert!(out.is_empty());
    }

    #[test]
    fn down_waits_for_a_position() {
        let mut d = TouchDecoder::new();
        // Touch starts before any position is known: nothing yet.
        assert!(run(&mut d, &[(EV_KEY, BTN_TOUCH, 1), SYN], 1).is_empty());
        let out = run(&mut d, &[(EV_ABS, ABS_X, 5), (EV_ABS, ABS_Y, 6), SYN], 2);
        assert_eq!(out, vec![sample(2, 0, TouchKind::Down { x: 5, y: 6 })]);
    }

    #[test]
    fn up_without_down_is_silent() {
        let mut d = TouchDecoder::new();
        assert!(run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 1).is_empty());
        assert!(run(&mut d, &[(EV_KEY, BTN_TOUCH, 0), SYN], 2).is_empty());
    }

    #[test]
    fn full_16_byte_stream_to_samples() {
        // Bytes from a 16-byte layout, decoded and fed through the decoder.
        let mut buf = Vec::new();
        buf.extend(bytes16(1, 0, EV_KEY, BTN_TOUCH, 1));
        buf.extend(bytes16(1, 0, EV_ABS, ABS_X, 8));
        buf.extend(bytes16(1, 0, EV_ABS, ABS_Y, 9));
        buf.extend(bytes16(1, 0, EV_SYN, SYN_REPORT, 0));
        let mut d = TouchDecoder::new();
        let mut samples = Vec::new();
        for ev in parse_events(&buf, EventLayout::Layout16) {
            d.feed(&ev, 33, &mut samples);
        }
        assert_eq!(samples, vec![sample(33, 0, TouchKind::Down { x: 8, y: 9 })]);
    }

    #[test]
    fn dropped_sync_resets_fingers_and_discards_until_syn_report() {
        let mut d = TouchDecoder::new();
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 1),
                (EV_ABS, ABS_MT_POSITION_X, 100),
                (EV_ABS, ABS_MT_POSITION_Y, 100),
                SYN,
            ],
            1,
        );
        assert_eq!(out, vec![sample(1, 0, TouchKind::Down { x: 100, y: 100 })]);

        // SYN_DROPPED: one Reset, and no Up for the finger that was down.
        // Everything up to the next SYN_REPORT is discarded, including a
        // finger on slot 1.
        let out = run(
            &mut d,
            &[
                (EV_SYN, SYN_DROPPED, 0),
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_TRACKING_ID, 2),
                (EV_ABS, ABS_MT_POSITION_X, 300),
                (EV_ABS, ABS_MT_POSITION_Y, 300),
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, -1),
            ],
            2,
        );
        assert_eq!(out, vec![sample(2, 0, TouchKind::Reset)]);
        assert!(run(&mut d, &[SYN], 3).is_empty());

        // After the sync, events are read again. Slot 1 was not started
        // by the discarded events, so a move on it gives nothing.
        assert!(run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_POSITION_X, 310),
                SYN
            ],
            4
        )
        .is_empty());
        // And slot 0 works again from a fresh Down.
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 3),
                (EV_ABS, ABS_MT_POSITION_X, 50),
                (EV_ABS, ABS_MT_POSITION_Y, 60),
                SYN,
            ],
            5,
        );
        assert_eq!(out, vec![sample(5, 0, TouchKind::Down { x: 50, y: 60 })]);
    }

    #[test]
    fn push_coalesced_keeps_only_the_newest_pinch_move_in_a_row() {
        let mut q = VecDeque::new();
        push_coalesced(
            &mut q,
            Gesture::PinchMove {
                ratio: 1100,
                cx: 1,
                cy: 2,
            },
        );
        push_coalesced(
            &mut q,
            Gesture::PinchMove {
                ratio: 1200,
                cx: 1,
                cy: 2,
            },
        );
        push_coalesced(
            &mut q,
            Gesture::PinchMove {
                ratio: 1300,
                cx: 1,
                cy: 2,
            },
        );
        assert_eq!(
            q.into_iter().collect::<Vec<_>>(),
            vec![Gesture::PinchMove {
                ratio: 1300,
                cx: 1,
                cy: 2
            }]
        );
    }

    #[test]
    fn push_coalesced_never_drops_other_gestures() {
        let mut q = VecDeque::new();
        let tap = Gesture::Tap { x: 1, y: 1 };
        let pm = |ratio| Gesture::PinchMove {
            ratio,
            cx: 0,
            cy: 0,
        };
        push_coalesced(&mut q, tap);
        push_coalesced(&mut q, pm(1100));
        push_coalesced(&mut q, tap);
        push_coalesced(&mut q, pm(1200));
        push_coalesced(&mut q, pm(1300));
        push_coalesced(&mut q, Gesture::Release);
        assert_eq!(
            q.into_iter().collect::<Vec<_>>(),
            vec![tap, pm(1100), tap, pm(1300), Gesture::Release]
        );
    }

    #[test]
    fn power_key_press_decodes_to_power_gesture() {
        let press = RawEvent {
            time_us: 0,
            ty: EV_KEY,
            code: KEY_POWER,
            value: 1,
        };
        assert_eq!(decode_power_event(&press), Some(Gesture::Power));

        let release = RawEvent { value: 0, ..press };
        assert_eq!(decode_power_event(&release), None);

        let repeat = RawEvent { value: 2, ..press };
        assert_eq!(decode_power_event(&repeat), None);

        let other_key = RawEvent {
            code: BTN_TOUCH,
            ..press
        };
        assert_eq!(decode_power_event(&other_key), None);
    }

    /// The decoder and the recognizer together, as the reader runs them, minus
    /// the device. Every gesture that comes out is returned, in order.
    #[derive(Clone)]
    struct Raw {
        dec: TouchDecoder,
        rec: crate::gesture::GestureRecognizer,
    }

    impl Raw {
        fn new() -> Self {
            Raw {
                dec: TouchDecoder::new(),
                rec: crate::gesture::GestureRecognizer::default(),
            }
        }

        /// Feed raw events at time `t`, then drain the timers due at `t`.
        fn step(&mut self, t: u64, evs: &[(u16, u16, i32)]) -> Vec<Gesture> {
            let mut out = Vec::new();
            let mut samples = Vec::new();
            for &(ty, code, value) in evs {
                let ev = RawEvent {
                    time_us: 0,
                    ty,
                    code,
                    value,
                };
                self.dec.feed(&ev, t, &mut samples);
                for s in samples.drain(..) {
                    out.extend(self.rec.feed(s));
                }
            }
            while let Some(g) = self.rec.poll(t) {
                out.push(g);
            }
            out
        }
    }

    fn taps(gs: &[Gesture]) -> Vec<Gesture> {
        gs.iter()
            .copied()
            .filter(|g| matches!(g, Gesture::Tap { .. }))
            .collect()
    }

    #[test]
    fn dropped_sync_keeps_the_last_x_and_y_so_a_tap_at_the_same_x_or_y_is_seen() {
        let mut d = TouchDecoder::new();
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_ABS, ABS_MT_TRACKING_ID, 1),
                    (EV_ABS, ABS_MT_POSITION_X, 100),
                    (EV_ABS, ABS_MT_POSITION_Y, 100),
                    SYN
                ],
                1
            ),
            vec![sample(1, 0, TouchKind::Down { x: 100, y: 100 })]
        );
        assert_eq!(
            run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 2),
            vec![sample(2, 0, TouchKind::Up)]
        );
        assert_eq!(
            run(&mut d, &[(EV_SYN, SYN_DROPPED, 0), SYN], 3),
            vec![sample(3, 0, TouchKind::Reset)]
        );
        // The kernel sends only the axis that changed: x is still 100.
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_ABS, ABS_MT_TRACKING_ID, 2),
                    (EV_ABS, ABS_MT_POSITION_Y, 300),
                    SYN
                ],
                4
            ),
            vec![sample(4, 0, TouchKind::Down { x: 100, y: 300 })]
        );
        assert_eq!(
            run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 5),
            vec![sample(5, 0, TouchKind::Up)]
        );
        // And the same y, with a new x.
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_ABS, ABS_MT_TRACKING_ID, 3),
                    (EV_ABS, ABS_MT_POSITION_X, 250),
                    SYN
                ],
                6
            ),
            vec![sample(6, 0, TouchKind::Down { x: 250, y: 300 })]
        );
    }

    #[test]
    fn ghost_on_slot_1_does_not_stop_taps_in_slot_0() {
        let mut raw = Raw::new();
        // A palm lands in slot 1 and stays.
        raw.step(
            0,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_TRACKING_ID, 7),
                (EV_ABS, ABS_MT_POSITION_X, 599),
                (EV_ABS, ABS_MT_POSITION_Y, 3),
                SYN,
            ],
        );
        let mut got = Vec::new();
        for i in 1..6u64 {
            let t = i * 10_000;
            got.extend(raw.step(
                t,
                &[
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, 7 + i as i32),
                    (EV_ABS, ABS_MT_POSITION_X, 300 + i as i32),
                    (EV_ABS, ABS_MT_POSITION_Y, 400),
                    SYN,
                ],
            ));
            got.extend(raw.step(t + 80, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN]));
        }
        assert_eq!(
            taps(&got),
            (1..6)
                .map(|i| Gesture::Tap { x: 300 + i, y: 400 })
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn ghost_whose_tracking_id_changes_does_not_block_taps_in_slot_1() {
        let mut raw = Raw::new();
        raw.step(
            0,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_TRACKING_ID, 7),
                (EV_ABS, ABS_MT_POSITION_X, 100),
                (EV_ABS, ABS_MT_POSITION_Y, 100),
                SYN,
            ],
        );
        // The id changes with no lift in between, and the ghost drifts a little.
        raw.step(
            5_000,
            &[
                (EV_ABS, ABS_MT_TRACKING_ID, 8),
                (EV_ABS, ABS_MT_POSITION_X, 103),
                SYN,
            ],
        );
        let mut got = raw.step(
            11_000,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
                (EV_ABS, ABS_MT_TRACKING_ID, 9),
                (EV_ABS, ABS_MT_POSITION_X, 300),
                (EV_ABS, ABS_MT_POSITION_Y, 300),
                SYN,
            ],
        );
        got.extend(raw.step(11_060, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN]));
        assert_eq!(taps(&got), vec![Gesture::Tap { x: 300, y: 300 }]);
        // The ghost lifts later. It was ignored, but its LongPress fired when it
        // went stuck, so its lift gives the Release for that bubble.
        assert_eq!(
            raw.step(
                12_000,
                &[
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, -1),
                    SYN
                ]
            ),
            vec![Gesture::Release]
        );
    }

    /// A tiny seeded generator, so a failing seed can be run again.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }
    }

    /// What the decoder counts as down, as the generator makes events.
    #[derive(Default)]
    struct Model {
        slot: i32,
        held: [bool; 2],
    }

    /// One report: random slot, tracking, and position events, sometimes
    /// without a tracking id, sometimes slots 2 to 4, or a SYN_DROPPED. The
    /// model follows the decoder's rules.
    fn random_report(rng: &mut Lcg, m: &mut Model) -> Vec<(u16, u16, i32)> {
        if rng.below(12) == 0 {
            // A drop forgets every finger. Events before the next report are
            // discarded, so they do not reach the model.
            let mut evs = vec![(EV_SYN, SYN_DROPPED, 0)];
            for _ in 0..rng.below(4) {
                evs.push((EV_ABS, ABS_MT_TRACKING_ID, rng.below(20) as i32 - 1));
            }
            evs.push(SYN);
            m.held = [false; 2];
            return evs;
        }
        let mut evs = Vec::new();
        for _ in 0..1 + rng.below(4) {
            match rng.below(5) {
                0 => {
                    m.slot = rng.below(5) as i32;
                    evs.push((EV_ABS, ABS_MT_SLOT, m.slot));
                }
                1 | 2 => {
                    let id = if rng.below(3) == 0 {
                        -1
                    } else {
                        1 + rng.below(50) as i32
                    };
                    evs.push((EV_ABS, ABS_MT_TRACKING_ID, id));
                    if let Ok(i) = usize::try_from(m.slot) {
                        if i < 2 {
                            m.held[i] = id >= 0;
                        }
                    }
                }
                3 => evs.push((EV_ABS, ABS_MT_POSITION_X, rng.below(600) as i32)),
                _ => evs.push((EV_ABS, ABS_MT_POSITION_Y, rng.below(800) as i32)),
            }
        }
        evs.push(SYN);
        evs
    }

    /// The check after a prefix: a clean tap in a free slot gives exactly one
    /// Tap. A finger still down must first be still for over 10 s, so that it
    /// is ignored; if both slots are down, slot 1 lifts first.
    fn clean_tap_is_seen(
        raw: &Raw,
        held: [bool; 2],
        t: u64,
        (x, y): (i32, i32),
    ) -> Result<(), String> {
        let mut raw = raw.clone();
        let mut held = held;
        let mut t = t;
        if held.iter().any(|&h| h) {
            t += crate::gesture::STUCK_MS + 1_000;
        }
        if held[0] && held[1] {
            raw.step(
                t,
                &[
                    (EV_ABS, ABS_MT_SLOT, 1),
                    (EV_ABS, ABS_MT_TRACKING_ID, -1),
                    SYN,
                ],
            );
            held[1] = false;
        }
        let k = if held[0] { 1 } else { 0 };
        let mut got = raw.step(
            t + 10,
            &[
                (EV_ABS, ABS_MT_SLOT, k),
                (EV_ABS, ABS_MT_TRACKING_ID, 900),
                (EV_ABS, ABS_MT_POSITION_X, x),
                (EV_ABS, ABS_MT_POSITION_Y, y),
                SYN,
            ],
        );
        got.extend(raw.step(
            t + 110,
            &[
                (EV_ABS, ABS_MT_SLOT, k),
                (EV_ABS, ABS_MT_TRACKING_ID, -1),
                SYN,
            ],
        ));
        let found = taps(&got);
        if found == [Gesture::Tap { x, y }] {
            Ok(())
        } else {
            Err(format!(
                "a clean tap at ({x},{y}) in slot {k} gave {found:?} (held {held:?})"
            ))
        }
    }

    #[test]
    fn after_any_random_prefix_a_clean_tap_in_a_free_slot_gives_one_tap() {
        // 300 seeds, 40 reports each. The check runs after every report.
        for seed in 1..=300u64 {
            let mut rng = Lcg(seed);
            let mut raw = Raw::new();
            let mut m = Model::default();
            let mut t = 0u64;
            for n in 0..40 {
                let evs = random_report(&mut rng, &mut m);
                t += 1 + rng.below(200);
                raw.step(t, &evs);
                let pos = (rng.below(600) as i32, rng.below(800) as i32);
                if let Err(msg) = clean_tap_is_seen(&raw, m.held, t, pos) {
                    panic!("seed {seed}, after report {n}: {msg}");
                }
            }
        }
    }

    /// A pipe: the read end as a `File` for the reader, and the write end for
    /// the test. Linux only, like the reader.
    #[cfg(target_os = "linux")]
    fn pipe_pair() -> (std::fs::File, std::fs::File) {
        use std::os::unix::io::FromRawFd;
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: pipe(2) writes two new descriptors into the 2-element array.
        let r = unsafe { libc::pipe(fds.as_mut_ptr()) };
        assert_eq!(r, 0, "pipe(2) failed");
        // SAFETY: both descriptors are new and owned by nothing else. Each is
        // wrapped exactly once.
        unsafe {
            (
                std::fs::File::from_raw_fd(fds[0]),
                std::fs::File::from_raw_fd(fds[1]),
            )
        }
    }

    /// The reader on a pipe, so the blocking path, timers and coalescing run
    /// as they do on the device. Linux only, like the reader.
    #[cfg(target_os = "linux")]
    mod pipe {
        use super::*;
        use std::io::Write;
        use std::time::{Duration, Instant};

        /// A reader on the read end of a pipe, and the write end for the test.
        /// The clock is the real one, and the kernel does not stamp the pipe.
        fn input(cfg: GestureConfig) -> (EvdevInput, std::fs::File) {
            let (rd, wr) = pipe_pair();
            let reader = EvdevInput::from_file(
                rd,
                EventLayout::Layout16,
                Calibration::default(),
                cfg,
                Clock::Monotonic,
                false,
            );
            (reader, wr)
        }

        fn send(w: &mut std::fs::File, evs: &[(u16, u16, i32)]) {
            let mut buf = Vec::new();
            for &(ty, code, value) in evs {
                buf.extend(bytes16(0, 0, ty, code, value));
            }
            w.write_all(&buf).unwrap();
        }

        /// Events that put a finger down on `slot` at (x, y), with a report.
        fn touch_down(slot: i32, id: i32, x: i32, y: i32) -> Vec<(u16, u16, i32)> {
            vec![
                (EV_ABS, ABS_MT_SLOT, slot),
                (EV_ABS, ABS_MT_TRACKING_ID, id),
                (EV_ABS, ABS_MT_POSITION_X, x),
                (EV_ABS, ABS_MT_POSITION_Y, y),
                SYN,
            ]
        }

        fn touch_up(slot: i32) -> Vec<(u16, u16, i32)> {
            vec![
                (EV_ABS, ABS_MT_SLOT, slot),
                (EV_ABS, ABS_MT_TRACKING_ID, -1),
                SYN,
            ]
        }

        fn cat(parts: &[Vec<(u16, u16, i32)>]) -> Vec<(u16, u16, i32)> {
            parts.concat()
        }

        #[test]
        fn timer_delivers_long_press_then_long_hold_while_still() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(&mut w, &touch_down(0, 1, 100, 200));
            let t0 = Instant::now();
            assert_eq!(
                r.next_event(Some(2000)).unwrap(),
                Some(Gesture::LongPress { x: 100, y: 200 })
            );
            let first = t0.elapsed();
            assert!(
                first >= Duration::from_millis(450),
                "long-press came at {first:?}"
            );
            assert!(
                first < Duration::from_millis(1500),
                "long-press came at {first:?}"
            );
            assert_eq!(
                r.next_event(Some(4000)).unwrap(),
                Some(Gesture::LongHold { x: 100, y: 200 })
            );
            assert!(t0.elapsed() >= Duration::from_millis(2900));
            // Still down: nothing more until the finger lifts.
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
            send(&mut w, &touch_up(0));
            assert_eq!(r.next_event(Some(500)).unwrap(), Some(Gesture::Release));
        }

        #[test]
        fn timeout_returns_none_when_nothing_happens() {
            let (mut r, _w) = input(GestureConfig::default());
            let t0 = Instant::now();
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
            assert!(t0.elapsed() >= Duration::from_millis(45));
            assert!(t0.elapsed() < Duration::from_secs(2));
        }

        #[test]
        fn touching_is_true_from_down_until_lift_through_a_drag() {
            let (mut r, mut w) = input(GestureConfig::default());
            assert!(!r.touching());
            send(&mut w, &touch_down(0, 1, 100, 300));
            // A drag reports nothing until the lift, but the wait that
            // times out is not idle: a finger is down.
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
            assert!(r.touching(), "finger down mid-drag");
            send(&mut w, &[(EV_ABS, ABS_MT_POSITION_X, 150), SYN]);
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
            assert!(r.touching(), "still down while moving");
            send(&mut w, &touch_up(0));
            assert!(matches!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::Swipe { .. })
            ));
            assert!(!r.touching(), "lifted");
        }

        #[test]
        fn single_touch_tap_still_works() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(
                &mut w,
                &[
                    (EV_KEY, BTN_TOUCH, 1),
                    (EV_ABS, ABS_X, 30),
                    (EV_ABS, ABS_Y, 40),
                    SYN,
                    (EV_KEY, BTN_TOUCH, 0),
                    SYN,
                ],
            );
            assert_eq!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::Tap { x: 30, y: 40 })
            );
        }

        #[test]
        fn one_finger_swipe_is_reported_at_lift() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(
                &mut w,
                &cat(&[
                    touch_down(0, 1, 100, 300),
                    vec![
                        (EV_ABS, ABS_MT_POSITION_X, 150),
                        (EV_ABS, ABS_MT_POSITION_Y, 340),
                        SYN,
                    ],
                    touch_up(0),
                ]),
            );
            assert_eq!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::Swipe {
                    x: 100,
                    y: 300,
                    dx: 50,
                    dy: 40
                })
            );
        }

        #[test]
        fn pinch_moves_are_coalesced_to_the_newest() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(
                &mut w,
                &cat(&[
                    touch_down(0, 1, 100, 400),
                    touch_down(1, 2, 200, 400),
                    vec![
                        (EV_ABS, ABS_MT_SLOT, 1),
                        (EV_ABS, ABS_MT_POSITION_X, 250),
                        SYN,
                    ],
                    vec![(EV_ABS, ABS_MT_POSITION_X, 300), SYN],
                    vec![(EV_ABS, ABS_MT_POSITION_X, 400), SYN],
                ]),
            );
            // Start distance 100, now 300: ratio 3000, midpoint (150, 400).
            assert_eq!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::PinchMove {
                    ratio: 3000,
                    cx: 150,
                    cy: 400
                })
            );
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
        }

        #[test]
        fn coalescing_reads_past_one_buffer_to_the_newest_move() {
            // More events than one read holds (64 per read), all waiting at once.
            let (mut r, mut w) = input(GestureConfig::default());
            let mut evs = cat(&[touch_down(0, 1, 100, 400), touch_down(1, 2, 200, 400)]);
            for x in 201..=500 {
                evs.push((EV_ABS, ABS_MT_POSITION_X, x));
                evs.push(SYN);
            }
            send(&mut w, &evs);
            assert_eq!(
                r.next_event(Some(2000)).unwrap(),
                Some(Gesture::PinchMove {
                    ratio: 4000,
                    cx: 150,
                    cy: 400
                })
            );
        }

        #[test]
        fn a_tap_is_not_lost_when_pinch_moves_follow_it() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(
                &mut w,
                &cat(&[
                    touch_down(0, 1, 100, 100),
                    touch_up(0),
                    touch_down(0, 2, 100, 100),
                    touch_down(1, 3, 300, 100),
                    vec![
                        (EV_ABS, ABS_MT_SLOT, 1),
                        (EV_ABS, ABS_MT_POSITION_X, 400),
                        SYN,
                    ],
                    vec![(EV_ABS, ABS_MT_POSITION_X, 500), SYN],
                ]),
            );
            assert_eq!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::Tap { x: 100, y: 100 })
            );
            assert_eq!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::PinchMove {
                    ratio: 2000,
                    cx: 200,
                    cy: 100
                })
            );
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
        }

        #[test]
        fn dropped_sync_cancels_the_pending_long_press_without_a_gesture() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(&mut w, &touch_down(0, 1, 100, 100));
            send(
                &mut w,
                &[
                    (EV_SYN, SYN_DROPPED, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, -1),
                    (EV_ABS, ABS_MT_POSITION_X, 120),
                    SYN,
                ],
            );
            // The long-press would have fired at 600 ms. The reset removed it.
            assert_eq!(r.next_event(Some(900)).unwrap(), None);
            send(&mut w, &cat(&[touch_down(0, 5, 50, 50), touch_up(0)]));
            assert_eq!(
                r.next_event(Some(200)).unwrap(),
                Some(Gesture::Tap { x: 50, y: 50 })
            );
        }

        #[test]
        fn second_finger_cancels_the_pending_long_press() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(
                &mut w,
                &cat(&[touch_down(0, 1, 100, 100), touch_down(1, 2, 200, 100)]),
            );
            assert_eq!(r.next_event(Some(900)).unwrap(), None);
        }

        #[test]
        fn reset_after_resume_drops_a_stale_contact_and_a_fresh_tap_still_works() {
            let (mut r, mut w) = input(GestureConfig::default());
            // A finger lands before the suspend and never lifts in the
            // recognizer's view (touch loses power in suspend).
            send(&mut w, &touch_down(0, 1, 100, 100));
            assert_eq!(r.next_event(Some(50)).unwrap(), None);
            assert!(r.touching(), "the stale finger counts before the reset");
            // Resume: the stale contact is dropped at once.
            r.reset_after_resume();
            assert!(!r.touching(), "no stale contact survives the reset");
            // Its late lift (queued by the driver across the suspend)
            // produces nothing...
            send(&mut w, &touch_up(0));
            assert_eq!(r.next_event(Some(200)).unwrap(), None);
            // ...and a fresh tap is a plain tap, not a swipe from the
            // stale position.
            send(&mut w, &cat(&[touch_down(0, 2, 300, 400), touch_up(0)]));
            assert_eq!(
                r.next_event(Some(500)).unwrap(),
                Some(Gesture::Tap { x: 300, y: 400 })
            );
        }

        #[test]
        fn power_button_still_reaches_the_app() {
            let (mut r, mut w) = input(GestureConfig::default());
            send(&mut w, &[(EV_KEY, KEY_POWER, 1), SYN]);
            assert_eq!(r.next_event(Some(500)).unwrap(), Some(Gesture::Power));
        }
    }

    /// The time rules for one event's stamp.
    #[test]
    fn choose_event_time_uses_a_possible_stamp_and_the_read_time_otherwise() {
        let now = 100_000_000; // 100 s
        let last = 90_000_000;
        // Possible: between the last time used and now, and not too old.
        assert_eq!(choose_event_time(95_000_000, now, last), 95_000_000);
        assert_eq!(choose_event_time(now, now, last), now);
        assert_eq!(choose_event_time(last, now, last), last);
        assert_eq!(
            choose_event_time(now - MAX_STAMP_AGE_US, now, 0),
            now - MAX_STAMP_AGE_US
        );
        // Later than the read.
        assert_eq!(choose_event_time(now + 1, now, last), now);
        // More than 60 s before the read.
        assert_eq!(choose_event_time(now - MAX_STAMP_AGE_US - 1, now, 0), now);
        // Going backwards from the last time used.
        assert_eq!(choose_event_time(last - 1, now, last), now);
        // Nonsense values from a bad clock.
        assert_eq!(choose_event_time(i64::MAX, now, last), now);
        assert_eq!(choose_event_time(i64::MIN, now, last), now);
    }

    /// The exact case from the device: a touch lands inside a dropped sync at
    /// (300,300). Its tracking id is lost, but its positions are not. The next
    /// tap at (300,500) only sends a new id and a new y, so its x must come from
    /// the drop.
    #[test]
    fn a_tap_after_a_drop_gets_its_x_from_inside_the_drop() {
        let mut d = TouchDecoder::new();
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, 1),
                    (EV_ABS, ABS_MT_POSITION_X, 100),
                    (EV_ABS, ABS_MT_POSITION_Y, 100),
                    SYN,
                ],
                1,
            ),
            vec![sample(1, 0, TouchKind::Down { x: 100, y: 100 })]
        );
        assert_eq!(
            run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 2),
            vec![sample(2, 0, TouchKind::Up)]
        );
        // The drop, with the touch at (300,300) inside it. Only the reset comes
        // out: the touch's Down was lost with its tracking id.
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_SYN, SYN_DROPPED, 0),
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, 2),
                    (EV_ABS, ABS_MT_POSITION_X, 300),
                    (EV_ABS, ABS_MT_POSITION_Y, 300),
                    SYN,
                ],
                3,
            ),
            vec![sample(3, 0, TouchKind::Reset)]
        );
        // The touch lifts, and then the tap comes.
        assert!(run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 4).is_empty());
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, 3),
                    (EV_ABS, ABS_MT_POSITION_Y, 500),
                    SYN,
                ],
                5,
            ),
            vec![sample(5, 0, TouchKind::Down { x: 300, y: 500 })]
        );
    }

    /// A slot the decoder does not track, named inside a drop, must not take
    /// the positions. Slot 0 keeps its own x afterwards.
    #[test]
    fn positions_of_an_untracked_slot_inside_a_drop_are_ignored() {
        let mut d = TouchDecoder::new();
        run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 0),
                (EV_ABS, ABS_MT_POSITION_X, 100),
                (EV_ABS, ABS_MT_POSITION_Y, 100),
                SYN,
            ],
            1,
        );
        // Only the reset comes out of the drop.
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_SYN, SYN_DROPPED, 0),
                    (EV_ABS, ABS_MT_SLOT, 7),
                    (EV_ABS, ABS_MT_POSITION_X, 900),
                    (EV_ABS, ABS_MT_POSITION_Y, 900),
                    SYN,
                ],
                2,
            ),
            vec![sample(2, 0, TouchKind::Reset)]
        );
        assert_eq!(
            run(
                &mut d,
                &[
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_TRACKING_ID, 4),
                    (EV_ABS, ABS_MT_POSITION_Y, 60),
                    SYN,
                ],
                3,
            ),
            vec![sample(3, 0, TouchKind::Down { x: 100, y: 60 })]
        );
    }

    /// The true stream the random drop test plays: reports of events, with the
    /// true positions of every slot after each report.
    #[derive(Clone)]
    struct TrueEv {
        ev: (u16, u16, i32),
        /// For a position event: its slot and axis (0 = x, 1 = y).
        pos: Option<(usize, usize)>,
        /// For a SYN_REPORT: the true positions of the tracked slots.
        truth: Option<[[i32; 2]; MAX_FINGERS]>,
    }

    fn true_stream(rng: &mut Lcg, reports: usize) -> Vec<TrueEv> {
        let mut truth = [[0i32; 2]; MAX_FINGERS];
        let mut out = Vec::new();
        for _ in 0..reports {
            for _ in 0..1 + rng.below(3) {
                let slot = rng.below(5) as usize;
                out.push(TrueEv {
                    ev: (EV_ABS, ABS_MT_SLOT, slot as i32),
                    pos: None,
                    truth: None,
                });
                if rng.below(3) == 0 {
                    let id = if rng.below(3) == 0 {
                        -1
                    } else {
                        1 + rng.below(50) as i32
                    };
                    out.push(TrueEv {
                        ev: (EV_ABS, ABS_MT_TRACKING_ID, id),
                        pos: None,
                        truth: None,
                    });
                }
                // The kernel sends an axis only when it changes. Here each
                // axis changes at random.
                for axis in [0, 1] {
                    if rng.below(2) == 0 {
                        let (code, range) = if axis == 0 {
                            (ABS_MT_POSITION_X, 600)
                        } else {
                            (ABS_MT_POSITION_Y, 800)
                        };
                        let v = rng.below(range) as i32;
                        if slot < MAX_FINGERS {
                            truth[slot][axis] = v;
                        }
                        out.push(TrueEv {
                            ev: (EV_ABS, code, v),
                            pos: Some((slot, axis)),
                            truth: None,
                        });
                    }
                }
            }
            out.push(TrueEv {
                ev: SYN,
                pos: None,
                truth: Some(truth),
            });
        }
        out
    }

    /// A SYN_REPORT that the decoder must check: the true positions, and which
    /// axes are stale. An axis is stale when its last true change was lost, so
    /// the decoder cannot know its value.
    struct Check {
        /// Index of the SYN_REPORT in the delivered events.
        at: usize,
        truth: [[i32; 2]; MAX_FINGERS],
        stale: [[bool; 2]; MAX_FINGERS],
    }

    /// Plays the true stream through random drops and returns the events the
    /// decoder gets, with a `Check` for each report that is not in a drop.
    ///
    /// A drop loses some events, then sends SYN_DROPPED, then delivers the rest
    /// of its report up to the SYN_REPORT. Slot changes are never lost: a lost
    /// slot change would send positions to the wrong finger, and no decoder can
    /// tell that apart. Everything else may be lost.
    fn with_drops(rng: &mut Lcg, stream: &[TrueEv]) -> (Vec<(u16, u16, i32)>, Vec<Check>) {
        fn is_slot(e: &TrueEv) -> bool {
            e.ev.0 == EV_ABS && e.ev.1 == ABS_MT_SLOT
        }
        // Records a position event as delivered (fresh) or lost (stale).
        fn note(stale: &mut [[bool; 2]; MAX_FINGERS], e: &TrueEv, delivered: bool) {
            if let Some((slot, axis)) = e.pos {
                if slot < MAX_FINGERS {
                    stale[slot][axis] = !delivered;
                }
            }
        }
        let mut out = Vec::new();
        let mut checks = Vec::new();
        let mut stale = [[true; 2]; MAX_FINGERS];
        let n = stream.len();
        let mut i = 0;
        while i < n {
            if i + 1 < n && rng.below(8) == 0 {
                let end = (i + 1 + rng.below(10) as usize).min(n);
                for e in &stream[i..end] {
                    if is_slot(e) {
                        out.push(e.ev);
                    } else {
                        note(&mut stale, e, false);
                    }
                }
                if end >= n {
                    break;
                }
                out.push((EV_SYN, SYN_DROPPED, 0));
                // The rest of the report, up to its SYN_REPORT, is delivered.
                // That SYN ends the drop, and is not checked.
                let mut k = end;
                loop {
                    let e = &stream[k];
                    out.push(e.ev);
                    note(&mut stale, e, true);
                    k += 1;
                    if e.truth.is_some() || k == n {
                        break;
                    }
                }
                i = k;
            } else {
                let e = &stream[i];
                out.push(e.ev);
                note(&mut stale, e, true);
                if let Some(truth) = e.truth {
                    checks.push(Check {
                        at: out.len() - 1,
                        truth,
                        stale,
                    });
                }
                i += 1;
            }
        }
        (out, checks)
    }

    /// After random drops, every Down or Move that the decoder gives for a
    /// finger whose x and y are both fresh has the true position. Over 300
    /// seeds of 60 reports, with drops that lose positions and whole reports.
    #[test]
    fn dropped_sync_positions_match_the_true_positions_over_random_drops() {
        let mut checked = 0usize;
        let mut drops = 0usize;
        for seed in 1..=300u64 {
            let mut rng = Lcg(seed);
            let stream = true_stream(&mut rng, 60);
            let (evs, checks) = with_drops(&mut rng, &stream);
            drops += evs
                .iter()
                .filter(|&&e| e == (EV_SYN, SYN_DROPPED, 0))
                .count();
            let mut dec = TouchDecoder::new();
            let mut samples = Vec::new();
            let mut next = 0;
            for (idx, &(ty, code, value)) in evs.iter().enumerate() {
                samples.clear();
                dec.feed(
                    &RawEvent {
                        time_us: 0,
                        ty,
                        code,
                        value,
                    },
                    idx as u64,
                    &mut samples,
                );
                let Some(c) = checks.get(next).filter(|c| c.at == idx) else {
                    continue;
                };
                next += 1;
                for s in &samples {
                    let (TouchKind::Down { x, y } | TouchKind::Move { x, y }) = s.kind else {
                        continue;
                    };
                    let f = s.finger as usize;
                    if f < MAX_FINGERS && !c.stale[f][0] && !c.stale[f][1] {
                        assert_eq!(
                            (x, y),
                            (c.truth[f][0], c.truth[f][1]),
                            "seed {seed}, event {idx}: finger {f}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(drops > 500, "only {drops} drops were played");
        assert!(checked > 500, "only {checked} positions were checked");
    }

    /// The reader on a clock the test moves by hand. Nothing sleeps: "blocking"
    /// the reader is moving the clock on while the kernel keeps the events.
    #[cfg(target_os = "linux")]
    mod timed {
        use super::*;
        use std::collections::VecDeque;
        use std::io::Write;
        use std::sync::atomic::{AtomicI64, Ordering};
        use std::sync::Arc;

        /// The clock starts here, in µs. Stamps are counted from it.
        const START_US: i64 = 1_000_000_000;
        const MS: i64 = 1_000;

        type Ev = (u16, u16, i32);

        struct Sim {
            r: EvdevInput,
            w: std::fs::File,
            now: Arc<AtomicI64>,
            /// Events the kernel writes when the clock reaches their time.
            scheduled: VecDeque<(i64, Vec<Ev>)>,
        }

        impl Sim {
            fn new(kernel_stamps: bool) -> Self {
                let (rd, w) = pipe_pair();
                let now = Arc::new(AtomicI64::new(START_US));
                let r = EvdevInput::from_file(
                    rd,
                    EventLayout::Layout16,
                    Calibration::default(),
                    GestureConfig::default(),
                    Clock::Manual(now.clone()),
                    kernel_stamps,
                );
                Sim {
                    r,
                    w,
                    now,
                    scheduled: VecDeque::new(),
                }
            }

            fn now(&self) -> i64 {
                self.now.load(Ordering::SeqCst)
            }

            /// Moves the clock on by `ms`.
            fn advance_ms(&self, ms: i64) {
                self.now.fetch_add(ms * MS, Ordering::SeqCst);
            }

            /// Schedules `evs` to be written when the clock reaches `t_us`.
            fn at(&mut self, t_us: i64, evs: Vec<Ev>) {
                let pos = self.scheduled.partition_point(|(t, _)| *t <= t_us);
                self.scheduled.insert(pos, (t_us, evs));
            }

            /// Writes `evs` now, each stamped `stamp_us`.
            fn write(&mut self, stamp_us: i64, evs: &[Ev]) {
                let mut buf = Vec::new();
                for &(ty, code, value) in evs {
                    buf.extend(bytes16(
                        (stamp_us / 1_000_000) as i32,
                        (stamp_us % 1_000_000) as i32,
                        ty,
                        code,
                        value,
                    ));
                }
                self.w.write_all(&buf).unwrap();
            }

            /// Writes everything scheduled up to the clock.
            fn deliver(&mut self) {
                let now = self.now();
                while self.scheduled.front().is_some_and(|(t, _)| *t <= now) {
                    let (t, evs) = self.scheduled.pop_front().unwrap();
                    self.write(t, &evs);
                }
            }

            /// Reads gestures the way the app does: after each gesture the app is
            /// busy for `block_ms`. Runs until the clock reaches `until_us`, and
            /// then reads what is left.
            fn run(&mut self, block_ms: i64, until_us: i64) -> Vec<Gesture> {
                let mut out = Vec::new();
                while self.now() < until_us {
                    self.deliver();
                    match self.r.next_event(Some(0)).unwrap() {
                        Some(g) => {
                            out.push(g);
                            self.advance_ms(block_ms);
                        }
                        None => self.advance_ms(1),
                    }
                }
                self.deliver();
                while let Some(g) = self.r.next_event(Some(0)).unwrap() {
                    out.push(g);
                }
                out
            }
        }

        /// A finger down on `slot` at (x,y) with tracking id `id`, with its report.
        fn down(slot: i32, id: i32, x: i32, y: i32) -> Vec<Ev> {
            vec![
                (EV_ABS, ABS_MT_SLOT, slot),
                (EV_ABS, ABS_MT_TRACKING_ID, id),
                (EV_ABS, ABS_MT_POSITION_X, x),
                (EV_ABS, ABS_MT_POSITION_Y, y),
                SYN,
            ]
        }

        /// `slot` lifts, with its report.
        fn lift(slot: i32) -> Vec<Ev> {
            vec![
                (EV_ABS, ABS_MT_SLOT, slot),
                (EV_ABS, ABS_MT_TRACKING_ID, -1),
                SYN,
            ]
        }

        /// A press at `t_us` on slot 0, lifted `hold_us` later.
        fn press(sim: &mut Sim, t_us: i64, hold_us: i64, id: i32, x: i32, y: i32) {
            sim.at(t_us, down(0, id, x, y));
            sim.at(t_us + hold_us, lift(0));
        }

        /// A time `ms` after the start of the clock, in µs.
        fn at_ms(ms: i64) -> i64 {
            START_US + ms * MS
        }

        #[test]
        fn ten_quick_taps_are_ten_taps_however_long_the_app_blocks() {
            for block in [0, 300, 500, 700, 900, 3000] {
                let mut sim = Sim::new(true);
                for i in 0..10 {
                    press(
                        &mut sim,
                        at_ms(1_000 + 250 * i),
                        80 * MS,
                        1 + i as i32,
                        100 + i as i32,
                        200,
                    );
                }
                let got = sim.run(block, at_ms(1_000 + 2_500 + 5_000));
                let want: Vec<Gesture> = (0..10)
                    .map(|i| Gesture::Tap { x: 100 + i, y: 200 })
                    .collect();
                assert_eq!(got, want, "app blocked {block} ms after each gesture");
            }
        }

        #[test]
        fn a_real_700_ms_hold_is_a_long_press_then_a_release_however_late_it_is_read() {
            for block in [0, 300, 3000] {
                let mut sim = Sim::new(true);
                press(&mut sim, at_ms(1_000), 700 * MS, 1, 100, 200);
                let got = sim.run(block, at_ms(1_000 + 6_000));
                assert_eq!(
                    got,
                    vec![Gesture::LongPress { x: 100, y: 200 }, Gesture::Release],
                    "app blocked {block} ms"
                );
            }
        }

        #[test]
        fn a_real_3200_ms_hold_is_long_press_long_hold_release_however_late_it_is_read() {
            for block in [0, 300, 3000] {
                let mut sim = Sim::new(true);
                press(&mut sim, at_ms(1_000), 3_200 * MS, 1, 100, 200);
                let got = sim.run(block, at_ms(1_000 + 8_000));
                assert_eq!(
                    got,
                    vec![
                        Gesture::LongPress { x: 100, y: 200 },
                        Gesture::LongHold { x: 100, y: 200 },
                        Gesture::Release,
                    ],
                    "app blocked {block} ms"
                );
            }
        }

        #[test]
        fn taps_holds_and_taps_come_out_in_the_order_of_the_touches() {
            let mut sim = Sim::new(true);
            press(&mut sim, at_ms(1_000), 80 * MS, 1, 50, 50);
            press(&mut sim, at_ms(2_000), 700 * MS, 2, 300, 300);
            press(&mut sim, at_ms(3_000), 80 * MS, 3, 500, 700);
            let got = sim.run(3_000, at_ms(12_000));
            assert_eq!(
                got,
                vec![
                    Gesture::Tap { x: 50, y: 50 },
                    Gesture::LongPress { x: 300, y: 300 },
                    Gesture::Release,
                    Gesture::Tap { x: 500, y: 700 },
                ]
            );
        }

        #[test]
        fn a_finger_still_for_10_s_is_ignored_by_its_stamps() {
            // Finger 1 rests at (100,200) from 1 s. Finger 2 lands on slot 1 at
            // 11.5 s and lifts at 11.6 s. Finger 1 lifts at 12 s. Nothing is read
            // until 12 s. Finger 1 is stuck by its stamps when finger 2 lands, so
            // finger 2 is a plain tap, not a pinch.
            let mut sim = Sim::new(true);
            sim.at(at_ms(1_000), down(0, 1, 100, 200));
            sim.at(at_ms(11_500), down(1, 2, 300, 200));
            sim.at(at_ms(11_600), lift(1));
            sim.at(at_ms(12_000), lift(0));
            sim.advance_ms(12_000);
            let got = sim.run(0, at_ms(20_000));
            assert_eq!(
                got,
                vec![
                    Gesture::LongPress { x: 100, y: 200 },
                    Gesture::LongHold { x: 100, y: 200 },
                    Gesture::Tap { x: 300, y: 200 },
                    Gesture::Release,
                ]
            );
        }

        #[test]
        fn touching_stops_counting_a_finger_still_for_10_s() {
            // A finger lands at 1 s and never lifts. While it is fresh it
            // counts; once it has been still for STUCK_MS it is a ghost
            // the recognizer ignores, and must not block idle work for
            // ever. A later move does not revive it.
            let mut sim = Sim::new(true);
            sim.at(at_ms(1_000), down(0, 1, 100, 200));
            sim.advance_ms(2_000);
            sim.deliver();
            assert_eq!(
                sim.r.next_event(Some(0)).unwrap(),
                Some(Gesture::LongPress { x: 100, y: 200 })
            );
            assert!(sim.r.touching(), "fresh press counts");
            sim.advance_ms(10_000); // now 12 s; still since 1 s
            assert!(!sim.r.touching(), "stuck finger no longer counts");
            sim.at(
                at_ms(12_000),
                vec![
                    (EV_ABS, ABS_MT_SLOT, 0),
                    (EV_ABS, ABS_MT_POSITION_X, 300),
                    SYN,
                ],
            );
            sim.deliver();
            while sim.r.next_event(Some(0)).unwrap().is_some() {}
            assert!(
                !sim.r.touching(),
                "moving an ignored finger revives nothing"
            );
        }

        #[test]
        fn without_kernel_stamps_a_late_read_times_the_press_by_the_read() {
            // A pipe cannot take the stamp ioctl, so the reader must fall back.
            let (rd, _w) = pipe_pair();
            use std::os::unix::io::AsRawFd;
            assert!(!use_monotonic_stamps(rd.as_raw_fd()));

            // The same 700 ms hold, read 3 s late. With the stamps, it is a long
            // press. Without them the reader only knows when it read the events,
            // so both are one tap. That is the limit of the fallback.
            let mut with = Sim::new(true);
            press(&mut with, at_ms(1_000), 700 * MS, 1, 100, 200);
            with.advance_ms(3_000);
            assert_eq!(
                with.run(0, at_ms(10_000)),
                vec![Gesture::LongPress { x: 100, y: 200 }, Gesture::Release]
            );
            let mut without = Sim::new(false);
            press(&mut without, at_ms(1_000), 700 * MS, 1, 100, 200);
            without.advance_ms(3_000);
            assert_eq!(
                without.run(0, at_ms(10_000)),
                vec![Gesture::Tap { x: 100, y: 200 }]
            );
        }

        #[test]
        fn a_stamp_in_the_future_is_replaced_by_the_read_time() {
            let mut sim = Sim::new(true);
            sim.advance_ms(1_000);
            let now = sim.now();
            sim.write(now + 10_000 * MS, &down(0, 1, 100, 100));
            sim.write(now, &lift(0));
            assert_eq!(
                sim.run(0, at_ms(5_000)),
                vec![Gesture::Tap { x: 100, y: 100 }]
            );
        }

        #[test]
        fn a_stamp_that_goes_backwards_is_replaced_by_the_read_time() {
            // The lift is stamped before the press, so it cannot be used. It is
            // read at 1 s, so the press lasts 900 ms: a long press.
            let mut sim = Sim::new(true);
            sim.advance_ms(1_000);
            sim.write(at_ms(100), &down(0, 1, 100, 100));
            sim.write(at_ms(50), &lift(0));
            assert_eq!(
                sim.run(0, at_ms(5_000)),
                vec![Gesture::LongPress { x: 100, y: 100 }, Gesture::Release]
            );
        }

        #[test]
        fn a_clock_jump_of_over_60_s_uses_the_read_time_and_taps_still_work() {
            // The clock jumps 70 s while nothing is read. The events from before
            // the jump are older than 60 s, so they are read at the read time.
            let mut sim = Sim::new(true);
            sim.advance_ms(70_000);
            sim.write(at_ms(1_000), &down(0, 1, 100, 100));
            sim.write(at_ms(1_080), &lift(0));
            let later = sim.now() + 500 * MS;
            press(&mut sim, later, 80 * MS, 2, 200, 200);
            assert_eq!(
                sim.run(0, later + 5_000 * MS),
                vec![
                    Gesture::Tap { x: 100, y: 100 },
                    Gesture::Tap { x: 200, y: 200 }
                ]
            );
        }
    }
}

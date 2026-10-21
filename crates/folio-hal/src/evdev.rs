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

#[cfg(target_os = "linux")]
use crate::device_facts::{INPUT_EVENT_SIZE, TOUCH_DEVICE_PATH};
#[cfg(target_os = "linux")]
use crate::gesture::{Calibration, GestureConfig, GestureRecognizer};
use crate::gesture::{Gesture, TouchKind, TouchSample};
#[cfg(target_os = "linux")]
use crate::{HalError, Input};
#[cfg(target_os = "linux")]
use std::collections::VecDeque;

pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;
pub const SYN_REPORT: u16 = 0x00;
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

/// Turns raw events into touch samples.
///
/// Handles both protocols: Type B multitouch (`ABS_MT_*`, with tracking IDs,
/// where -1 means finger up) and single-touch (`ABS_X`/`ABS_Y` with
/// `BTN_TOUCH`). Once a tracking ID is seen, the device is treated as
/// Type B. Only slot 0 is used. Other slots are ignored.
///
/// Samples are emitted on `SYN_REPORT`. A Move is emitted only when the
/// position changed.
#[derive(Debug, Default)]
pub struct TouchDecoder {
    slot: i32,
    seen_tracking: bool,
    tracking_active: bool,
    btn_touch: bool,
    x: Option<i32>,
    y: Option<i32>,
    down: bool,
    last_sent: Option<(i32, i32)>,
}

impl TouchDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one event. `t_ms` is the monotonic time used for the sample.
    pub fn feed(&mut self, ev: &RawEvent, t_ms: u64) -> Option<TouchSample> {
        match (ev.ty, ev.code) {
            (EV_ABS, ABS_MT_SLOT) => {
                self.slot = ev.value;
                None
            }
            (EV_ABS, ABS_MT_TRACKING_ID) if self.slot == 0 => {
                self.seen_tracking = true;
                self.tracking_active = ev.value >= 0;
                None
            }
            (EV_ABS, ABS_MT_POSITION_X) | (EV_ABS, ABS_X) if self.slot == 0 => {
                self.x = Some(ev.value);
                None
            }
            (EV_ABS, ABS_MT_POSITION_Y) | (EV_ABS, ABS_Y) if self.slot == 0 => {
                self.y = Some(ev.value);
                None
            }
            (EV_KEY, BTN_TOUCH) => {
                self.btn_touch = ev.value != 0;
                None
            }
            (EV_SYN, SYN_REPORT) => self.report(t_ms),
            _ => None,
        }
    }

    fn report(&mut self, t_ms: u64) -> Option<TouchSample> {
        let active = if self.seen_tracking {
            self.tracking_active
        } else {
            self.btn_touch
        };
        let pos = match (self.x, self.y) {
            (Some(x), Some(y)) => Some((x, y)),
            _ => None,
        };
        match (active, self.down) {
            (true, false) => {
                // Wait until a position is known before reporting Down.
                let (x, y) = pos?;
                self.down = true;
                self.last_sent = Some((x, y));
                Some(TouchSample {
                    t_ms,
                    kind: TouchKind::Down { x, y },
                })
            }
            (true, true) => {
                let (x, y) = pos?;
                if self.last_sent == Some((x, y)) {
                    None
                } else {
                    self.last_sent = Some((x, y));
                    Some(TouchSample {
                        t_ms,
                        kind: TouchKind::Move { x, y },
                    })
                }
            }
            (false, true) => {
                self.down = false;
                self.last_sent = None;
                Some(TouchSample {
                    t_ms,
                    kind: TouchKind::Up,
                })
            }
            (false, false) => None,
        }
    }
}

/// Evdev touch reader. Linux only. Needs both device facts set.
#[cfg(target_os = "linux")]
pub struct EvdevInput {
    file: std::fs::File,
    layout: EventLayout,
    decoder: TouchDecoder,
    calib: Calibration,
    gestures: GestureRecognizer,
    origin: std::time::Instant,
    pending: VecDeque<Gesture>,
    buf: Vec<u8>,
}

#[cfg(target_os = "linux")]
impl EvdevInput {
    /// Open the touch node. Returns `Unverified` while `TOUCH_DEVICE_PATH` or
    /// `INPUT_EVENT_SIZE` is `None`.
    pub fn open(calib: Calibration, cfg: GestureConfig) -> Result<Self, HalError> {
        let path = crate::require(TOUCH_DEVICE_PATH, "TOUCH_DEVICE_PATH")?;
        let size = crate::require(INPUT_EVENT_SIZE, "INPUT_EVENT_SIZE")?;
        let layout = EventLayout::from_size(size)
            .ok_or_else(|| HalError::Format(format!("unsupported input_event size {size}")))?;
        let file = std::fs::OpenOptions::new().read(true).open(path)?;
        Ok(EvdevInput {
            file,
            layout,
            decoder: TouchDecoder::new(),
            calib,
            gestures: GestureRecognizer::new(cfg),
            origin: std::time::Instant::now(),
            pending: VecDeque::new(),
            buf: vec![0u8; 64 * layout.size()],
        })
    }

    fn now_ms(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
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

    fn read_and_feed(&mut self) -> Result<(), HalError> {
        use std::io::Read;
        let now = self.now_ms();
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
        for chunk in self.buf[..whole].chunks_exact(size) {
            let Some(ev) = parse_event(chunk, self.layout) else {
                continue;
            };
            if decode_power_event(&ev).is_some() {
                self.pending.push_front(Gesture::Power);
                continue;
            }
            if let Some(sample) = self.decoder.feed(&ev, now) {
                let sample = self.calib.apply_sample(sample);
                if let Some(g) = self.gestures.feed(sample) {
                    self.pending.push_back(g);
                }
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
impl Input for EvdevInput {
    fn next_event(&mut self, timeout_ms: Option<u32>) -> Result<Option<Gesture>, HalError> {
        let user_deadline = timeout_ms
            .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms as u64));
        loop {
            if let Some(g) = self.pending.pop_front() {
                return Ok(Some(g));
            }
            let now = self.now_ms();
            if let Some(g) = self.gestures.poll(now) {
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
                Some(true) => self.read_and_feed()?,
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

    /// Feed a list of (ty, code, value) events as one report each time SYN
    /// occurs. Returns the samples produced.
    fn run(dec: &mut TouchDecoder, evs: &[(u16, u16, i32)], t: u64) -> Vec<TouchSample> {
        evs.iter()
            .filter_map(|&(ty, code, value)| {
                dec.feed(
                    &RawEvent {
                        time_us: 0,
                        ty,
                        code,
                        value,
                    },
                    t,
                )
            })
            .collect()
    }

    const SYN: (u16, u16, i32) = (EV_SYN, SYN_REPORT, 0);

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
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 5,
                kind: TouchKind::Down { x: 100, y: 200 }
            }]
        );
        // Same position: no sample.
        assert!(run(&mut d, &[SYN], 6).is_empty());
        let out = run(&mut d, &[(EV_ABS, ABS_MT_POSITION_X, 110), SYN], 7);
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 7,
                kind: TouchKind::Move { x: 110, y: 200 }
            }]
        );
        let out = run(&mut d, &[(EV_ABS, ABS_MT_TRACKING_ID, -1), SYN], 9);
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 9,
                kind: TouchKind::Up
            }]
        );
    }

    #[test]
    fn single_touch_with_btn_touch() {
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
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 1,
                kind: TouchKind::Down { x: 30, y: 40 }
            }]
        );
        let out = run(&mut d, &[(EV_KEY, BTN_TOUCH, 0), SYN], 2);
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 2,
                kind: TouchKind::Up
            }]
        );
    }

    #[test]
    fn down_waits_for_a_position() {
        let mut d = TouchDecoder::new();
        // Touch starts before any position is known: nothing yet.
        assert!(run(&mut d, &[(EV_KEY, BTN_TOUCH, 1), SYN], 1).is_empty());
        let out = run(&mut d, &[(EV_ABS, ABS_X, 5), (EV_ABS, ABS_Y, 6), SYN], 2);
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 2,
                kind: TouchKind::Down { x: 5, y: 6 }
            }]
        );
    }

    #[test]
    fn other_slots_are_ignored() {
        let mut d = TouchDecoder::new();
        // Slot 1 moves. It must not start or move the touch in slot 0.
        let out = run(
            &mut d,
            &[
                (EV_ABS, ABS_MT_SLOT, 1),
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
        assert_eq!(
            out,
            vec![TouchSample {
                t_ms: 2,
                kind: TouchKind::Down { x: 1, y: 2 }
            }]
        );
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
        let samples: Vec<TouchSample> = parse_events(&buf, EventLayout::Layout16)
            .filter_map(|ev| d.feed(&ev, 33))
            .collect();
        assert_eq!(
            samples,
            vec![TouchSample {
                t_ms: 33,
                kind: TouchKind::Down { x: 8, y: 9 }
            }]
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
}

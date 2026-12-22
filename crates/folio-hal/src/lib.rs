//! Hardware access for Folio. This is the only crate that touches the device.
//!
//! Pure logic (gestures, calibration, event parsing, pixel packing) builds on
//! every host. Device code is `cfg(target_os = "linux")` and refuses to touch
//! hardware while a fact in `device_facts` is `None`.

use std::fmt;
use std::net::Ipv4Addr;

pub mod device_facts;
pub mod evdev;
pub mod fb;
pub mod gesture;
pub mod lipc;
pub mod mock;
pub mod net;
pub mod rotation;
pub mod suspend;
pub mod usb;

pub use gesture::{Calibration, Gesture, GestureConfig, GestureRecognizer, TouchKind, TouchSample};
pub use rotation::Rotation;

/// Return the value, or `Unverified(name)` if the device fact is still `None`.
pub(crate) fn require<T>(value: Option<T>, name: &'static str) -> Result<T, HalError> {
    value.ok_or(HalError::Unverified(name))
}

/// Screen width in pixels.
pub const SCREEN_WIDTH: u32 = 600;
/// Screen height in pixels.
pub const SCREEN_HEIGHT: u32 = 800;

/// Errors from hardware access.
#[derive(Debug)]
pub enum HalError {
    /// An OS call or a child process failed.
    Io(std::io::Error),
    /// A device fact in `device_facts` is still `None`. The payload is the
    /// constant's name.
    Unverified(&'static str),
    /// Input did not match what the code expects.
    Format(String),
}

impl fmt::Display for HalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HalError::Io(e) => write!(f, "I/O error: {e}"),
            HalError::Unverified(name) => {
                write!(f, "device fact {name} is not verified yet")
            }
            HalError::Format(msg) => write!(f, "format error: {msg}"),
        }
    }
}

impl std::error::Error for HalError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            HalError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for HalError {
    fn from(e: std::io::Error) -> Self {
        HalError::Io(e)
    }
}

/// An axis-aligned rectangle in screen pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    /// The whole screen.
    pub fn full(w: u32, h: u32) -> Self {
        Rect { x: 0, y: 0, w, h }
    }

    /// True if the point is inside the rectangle (right and bottom edges
    /// excluded).
    pub fn contains(&self, px: i32, py: i32) -> bool {
        let x2 = self.x as i64 + self.w as i64;
        let y2 = self.y as i64 + self.h as i64;
        (px as i64) >= self.x as i64
            && (px as i64) < x2
            && (py as i64) >= self.y as i64
            && (py as i64) < y2
    }
}

/// Refresh modes. Both use the GC16 waveform over the whole screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshMode {
    /// A full update: the panel is driven to the new frame from black and
    /// white, so the screen flashes.
    Gc16Full,
    /// A partial update: the kernel drives only the pixels that changed, with
    /// no black flash. The waveform and region are the same as `Gc16Full`.
    Gc16Partial,
}

/// The e-ink panel.
pub trait Display {
    /// Width and height in pixels.
    fn size(&self) -> (u32, u32);

    /// Show a frame. `gray` is `w * h` bytes, 8-bit, 255 is white.
    /// Converts to the framebuffer format, starts the update and returns. A
    /// previous update is waited for before the framebuffer is written, so a
    /// frame never overwrites one the panel is still updating. Call
    /// [`wait_idle`](Display::wait_idle) when the panel must be settled.
    fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError>;

    /// Wait until the last presented frame has finished updating the panel.
    /// The default is a no-op, so a display with no update in flight needs no
    /// change. Call it before soft sleep, before exit hands the screen to the
    /// stock UI, or before anything else that needs the panel settled.
    fn wait_idle(&mut self) -> Result<(), HalError> {
        Ok(())
    }

    /// A note about the last `present` that the caller may log, such as a
    /// partial refresh that was sent as a full one. Each note comes back once.
    /// The default has none, so a display with no notes needs no change.
    fn take_note(&mut self) -> Option<String> {
        None
    }
}

/// Touch input, delivered as finished gestures.
pub trait Input {
    /// Wait for the next gesture.
    ///
    /// `timeout_ms`: `None` waits until a gesture arrives. `Some(ms)` returns
    /// `Ok(None)` after `ms` with nothing to report.
    fn next_event(&mut self, timeout_ms: Option<u32>) -> Result<Option<Gesture>, HalError>;

    /// True while a finger is down and counts (not a ghost contact the
    /// recognizer has ignored). A drag in progress reports no gesture
    /// until it lifts, so callers must not treat a timed-out wait as
    /// idle while this is true. Default false for sources that cannot tell.
    fn touching(&self) -> bool {
        false
    }
}

/// Sleep and screensaver control through powerd (lipc).
///
/// The Kindle's power button is broken, so nothing but the charger can wake a
/// device that has suspended. The runtime must never call `suspend`
/// (AGENTS.md); the one guarded real-sleep path lives in the `suspend`
/// module and writes `/sys/power/state` directly. Folio's ordinary "sleep"
/// is a soft sleep in the app, not a call to this trait.
pub trait Power {
    /// Ask powerd to suspend the device.
    ///
    /// Not called by Folio. Kept for future use, and must not be wired up
    /// while the power button is broken.
    fn suspend(&mut self) -> Result<(), HalError>;

    /// Stop (`true`) or allow (`false`) powerd's own screensaver and auto-sleep.
    /// Folio sets `true` at start and leaves it set (AGENTS.md).
    fn block_screensaver(&mut self, on: bool) -> Result<(), HalError>;

    /// Reads powerd's screensaver flag back. `Ok(true)` only when it holds the
    /// "on" value, so the app can check that keep-awake really took effect.
    fn screensaver_blocked(&mut self) -> Result<bool, HalError>;

    /// Battery charge percent, 0..=100. `Err(HalError::Unverified)` while the
    /// powerd property is unverified; the app then ignores the reading.
    fn battery_percent(&mut self) -> Result<u8, HalError>;

    /// Ask powerd to wake the device. Unverified on the Kindle (see `POWERD_WAKE_PROP`).
    fn wake_up(&mut self) -> Result<(), HalError>;

    /// True while the charger is connected (powerd `isCharging`). `Err` when
    /// the property cannot be read or is not `"1"` or `"0"`. The app then
    /// shows no charging state.
    fn charging(&mut self) -> Result<bool, HalError>;
}

/// USB drive state: whether the Mac has `/mnt/us` exported (DESIGN §7.9).
pub trait Usb {
    /// The current gadget state. `Err` when the state cannot be read yet (for
    /// example an unverified device fact). The app treats `Err` as unknown,
    /// never as connected.
    fn state(&mut self) -> Result<usb::UsbState, HalError>;
}

/// Wi-Fi control.
pub trait Wifi {
    /// Turn Wi-Fi on or off through wifid.
    fn set_enabled(&mut self, on: bool) -> Result<(), HalError>;

    /// The IPv4 address of an interface, if it has one.
    fn ipv4(&self, iface: &str) -> Option<Ipv4Addr>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_excludes_right_and_bottom_edges() {
        let r = Rect {
            x: 10,
            y: 20,
            w: 5,
            h: 5,
        };
        assert!(r.contains(10, 20));
        assert!(r.contains(14, 24));
        assert!(!r.contains(15, 20));
        assert!(!r.contains(10, 25));
        assert!(!r.contains(9, 20));
    }

    #[test]
    fn hal_error_display_is_readable() {
        let s = HalError::Unverified("FB_BITS_PER_PIXEL").to_string();
        assert!(s.contains("FB_BITS_PER_PIXEL"));
        let s = HalError::Format("bad".into()).to_string();
        assert!(s.contains("bad"));
    }
}

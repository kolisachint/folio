//! Device facts. Every value here is UNVERIFIED until it is read from the
//! device (RUNBOOK Step 5.1 and DESIGN §3.1). `None` means "not known yet".
//!
//! Device code paths return `HalError::Unverified(NAME)` while a fact is
//! `None`, so nothing touches hardware with a guessed value.
//!
//! Do not fill these in from memory or from another project's source.
//! Read them from the device's own headers and logs, then record the source
//! in kindle/docs/FACTS.md.

// ---------------------------------------------------------------------------
// Framebuffer (/dev/fb0)
// ---------------------------------------------------------------------------

/// Verified 2026-10-11: `/sys/class/graphics/fb0/bits_per_pixel` = 8 and
/// `fbset` geometry `600 800 608 10752 8` (kindle/docs/FACTS.md).
/// Bits per pixel of the framebuffer the EPDC driver exposes: 4 or 8 are
/// supported by `fb::pack_gray`.
pub const FB_BITS_PER_PIXEL: Option<u32> = Some(8);

/// Verified 2026-10-11: the KT3 kernel (GPL 5.16.2.1.1, linux-3.10.53,
/// `drivers/video/mxc/mxc_epdc_fb.c`) sets `GRAYSCALE_8BIT` for 8 bpp, so
/// 0 is black. `KindleFb::open` also checks `var.grayscale` at run time.
/// `Some(true)` if 0 is white in the framebuffer (gray is inverted before
/// packing).
pub const FB_INVERTED: Option<bool> = Some(false);

/// (verify) read from device headers in RUNBOOK Step 5.1
/// Only used when `FB_BITS_PER_PIXEL` is 4. `Some(true)` if the left pixel
/// is the high nibble of each byte.
pub const FB_4BPP_HIGH_NIBBLE_FIRST: Option<bool> = None;

// ---------------------------------------------------------------------------
// mxcfb (EPDC update interface). Nothing here may be sent until all are set.
// ---------------------------------------------------------------------------

// Sources for every value below (2026-10-11), which agree:
// 1. Amazon GPL release for this device and firmware:
//    Kindle_src_5.16.2.1.1_4097490002.tar.gz ("Kindle (8th Generation)"),
//    linux-3.10.53, include/uapi/linux/mxcfb.h and include/linux/mxcfb.h.
//    The ioctl switch is in drivers/video/mxc/mxc_epdc_fb.c.
// 2. FBInk eink/mxcfb-kindle.h (the non-Zelda, non-Rex definitions).
// The kernel matches the running one: `uname -a` = 3.10.53-lab126, and
// /etc/version.txt names the Heisenberg board.

/// `_IOW('F', 0x2E, struct mxcfb_update_data)`, size 72.
/// ioctl request number for the send-update call.
pub const MXCFB_IOCTL_SEND_UPDATE: Option<u32> = Some(0x4048_462E);

/// `_IOWR('F', 0x2F, struct mxcfb_update_marker_data)`, size 8. The kernel
/// reads only the first u32 (the marker).
/// ioctl request number for the wait-for-completion call.
pub const MXCFB_IOCTL_WAIT_UPDATE_COMPLETE: Option<u32> = Some(0xC008_462F);

/// `WAVEFORM_MODE_GC16` = 0x2.
/// Waveform ID for GC16 (full-quality grayscale).
pub const MXCFB_WAVEFORM_GC16: Option<u32> = Some(0x2);

/// `UPDATE_MODE_FULL` = 0x1.
/// Update mode value for a full (non-partial) update.
pub const MXCFB_UPDATE_MODE_FULL: Option<u32> = Some(0x1);

/// `UPDATE_MODE_PARTIAL` = 0x0: the kernel drives only the changed pixels of
/// the update region. Read from the same mxcfb.h as the values above. Its look
/// on the panel (no black flash, ghosting) is (verify).
pub const MXCFB_UPDATE_MODE_PARTIAL: Option<u32> = Some(0x0);

/// `TEMP_USE_AMBIENT` = 0x1000.
/// Temperature value meaning "use ambient temperature".
pub const MXCFB_TEMP_USE_AMBIENT: Option<i32> = Some(0x1000);

/// The structs in `fb.rs` match the kernel header field by field, and their
/// sizes are checked at compile time (72 and 8 bytes).
pub const MXCFB_LAYOUT_VERIFIED: bool = true;

// ---------------------------------------------------------------------------
// Touch input
// ---------------------------------------------------------------------------

/// Verified 2026-10-11: `/proc/bus/input/devices` lists one device,
/// "zforce2" (IR touch), on `event0`. Its capability bits show Type B
/// multitouch (ABS_MT_SLOT, POSITION_X/Y, TRACKING_ID) and BTN_TOUCH.
/// Path of the touch device, from `/proc/bus/input/devices` (DESIGN §3.1).
pub const TOUCH_DEVICE_PATH: Option<&str> = Some("/dev/input/event0");

/// Verified 2026-10-11: 32-bit ARMv7 kernel 3.10.53, where `struct timeval`
/// is two 32-bit longs (include/uapi/linux/input.h in the GPL release).
/// `sizeof(struct input_event)` on the device: 16 or 24 (see `evdev.rs`).
pub const INPUT_EVENT_SIZE: Option<usize> = Some(16);

// ---------------------------------------------------------------------------
// powerd (sleep and screensaver). lipc publisher, property and event names.
// ---------------------------------------------------------------------------

/// Verified 2026-10-11: `lipc-probe -v com.lab126.powerd` answers.
/// lipc publisher that owns power state (DESIGN §7.9).
pub const POWERD_PUBLISHER: Option<&str> = Some("com.lab126.powerd");

/// (verify) in M2. `lipc-probe` lists properties only, not events, and no
/// suspend event was seen. Candidates to test: the `powerButton` property,
/// `rtcWakeup` (for wake), or `/sys/power/state`.
/// lipc event that asks powerd to suspend.
///
/// Keep this `None`. Folio must not suspend the device while the power button
/// is broken, because nothing but a fully drained battery and the charger can
/// wake it (AGENTS.md). Filling this in is not enough to re-enable suspend;
/// the runtime never calls `Power::suspend`.
pub const POWERD_SUSPEND_EVENT: Option<&str> = None;

/// Seen 2026-10-11: `rw Int preventScreenSaver [0]` on com.lab126.powerd,
/// and `prevent_screen_saver:0` in its status. That it also stops
/// auto-sleep is still (verify) in M2.
/// lipc property that stops powerd's own screensaver and auto-sleep.
pub const POWERD_PREVENT_SCREENSAVER_PROP: Option<&str> = Some("preventScreenSaver");

/// Values for the property above as `(on, off)`.
///
/// `1` (on) and `0` (off) come from widely used Kindle tooling: KOReader and
/// KUAL extensions use `lipc-set-prop com.lab126.powerd preventScreenSaver 1|0`
/// to keep the screen from timing out. They are NOT yet confirmed on this
/// device. The on-device acceptance test (RUNBOOK) must show that the device
/// stays awake with this set. This is a one-line change if the test fails.
///
/// Folio sets `on` at start and never sets `off` at runtime. The launchers
/// set `on` again before they start the stock UI (AGENTS.md).
pub const POWERD_PREVENT_SCREENSAVER_VALUES: Option<(&str, &str)> = Some(("1", "0"));

/// (verify) lipc event names that powerd is expected to publish when it goes
/// to its screensaver or changes charge state. Folio only logs them, and
/// re-asserts `preventScreenSaver` on `goingToScreenSaver`. None of these
/// names has been seen on the device yet.
pub const POWERD_EVENTS_TO_LOG: &[&str] = &[
    "goingToScreenSaver",
    "outOfScreenSaver",
    "resuming",
    "charging",
    "notCharging",
];

/// lipc property that asks powerd to wake the device. Seen 2026-10-11 as a
/// write-only property (`wakeUp (w)`) in `lipc-probe -v com.lab126.powerd`.
/// What value it expects, and whether it wakes anything, is still (verify).
/// Folio only sends it after `goingToScreenSaver`.
pub const POWERD_WAKE_PROP: Option<&str> = Some("wakeUp");

/// (verify) lipc Int property on com.lab126.powerd that is `"1"` while the
/// charger is connected and `"0"` while it is not. The name is the one common
/// Kindle tooling reads; it is not yet seen in a probe of this device. Any
/// other value is an error, and the app shows no charging state.
pub const POWERD_IS_CHARGING_PROP: Option<&str> = Some("isCharging");

/// (verify) lipc property that reports the battery level as a percent.
/// `battLevel` on com.lab126.powerd (0..=100) is what common Kindle tooling
/// reads; it is not yet seen in a probe of this device. It is filled in
/// anyway, like `POWERD_PREVENT_SCREENSAVER_VALUES`, because it only feeds a
/// safety exit: a missing property or a value that is not a plain 0..=100
/// integer is an error, and the app logs it and ignores the reading. The
/// launchers read the same property for their battery gate.
pub const POWERD_BATT_LEVEL_PROP: Option<&str> = Some("battLevel");

// ---------------------------------------------------------------------------
// wifid (Wi-Fi on and off)
// ---------------------------------------------------------------------------

/// Verified 2026-10-12: `lipc-probe -v com.lab126.wifid` lists
/// `rw Int enable [0]`. Setting it to 1 turns Wi-Fi on (tested by observing
/// `ifconfig wlan0` appear and scan results in the `711` property).
/// `com.lab126.cmd wirelessEnable` also exists but `wifid enable` is the
/// lower-level control used by the framework.
/// lipc publisher for Wi-Fi (DESIGN §7.9).
pub const WIFI_PUBLISHER: Option<&str> = Some("com.lab126.wifid");

/// Verified 2026-10-12: `enable` is `rw Int` on `com.lab126.wifid`.
/// lipc property that turns Wi-Fi on and off.
pub const WIFI_ENABLE_PROP: Option<&str> = Some("enable");

/// Verified 2026-10-12: Int property, 0 = off, 1 = on.
/// Values for the property above as `(on, off)`.
pub const WIFI_ENABLE_VALUES: Option<(&str, &str)> = Some(("1", "0"));

// ---------------------------------------------------------------------------
// USB drive mode (volumd exports /mnt/us to the Mac)
// ---------------------------------------------------------------------------

/// (verify) sysfs file listing the suspend states this kernel offers.
/// Measured 2026-12-23: `freeze standby mem` (device log
/// `device-logs-20261223-0028/wake-check.txt`). Only the guarded real-sleep
/// path in `suspend.rs` writes it, and only when `[power] real_sleep` is on.
pub const SYS_POWER_STATE_PATH: Option<&str> = Some("/sys/power/state");

/// (verify) the suspend state Folio writes. `mem` is listed on this kernel,
/// but that writing it suspends and that a charger plug wakes the device
/// from it is exactly what the separate one-off device test must show
/// before `[power] real_sleep` defaults on. Until that test passes the
/// config switch stays false, so this value is never written.
pub const REAL_SUSPEND_STATE: Option<&str> = Some("mem");

/// (verify) the PMIC's wakeup gate: `power/wakeup` on the bd7181x i2c
/// device (0-004b). Measured 2026-12-23 reading `enabled`, with its
/// interrupt rising when a charger is plugged in. Real sleep requires it
/// to read `enabled` immediately before suspending; that it then wakes
/// the device from suspend is (verify) by the one-off test.
pub const PMIC_WAKEUP_PATH: Option<&str> = Some("/sys/bus/i2c/devices/0-004b/power/wakeup");

/// (verify) `/proc/interrupts`: the bd7181x PMIC interrupt total is
/// read at the start of a real-sleep attempt and again right before
/// the write. A change means an interrupt (probably a charger being
/// plugged in, whose `online` lags by about a second) arrived during
/// the attempt, and the attempt aborts. Measured present with lines
/// for `bd7181x`, `bd7181x-power` and `bd7181x-rtc` (2026-12-23 wake
/// check); only the exact name `bd7181x` is read.
pub const INTERRUPTS_PATH: Option<&str> = Some("/proc/interrupts");

/// (verify) AC adapter `online` (1 = charger present, 0 = not) for the
/// bd7181x PMIC. Measured 2026-12-23 going 0 -> 1 on a wall charger,
/// together with `imx6_usb_charger/type` becoming `USB_DCP`. Real sleep
/// never suspends while this reads 1, and a resume with it at 1 is the
/// charger wake.
pub const AC_ONLINE_PATH: Option<&str> = Some("/sys/class/power_supply/bd7181x_ac/online");

/// (verify) sysfs node that shows the USB gadget state. Candidate:
/// `/sys/devices/virtual/android_usb/android0/state`, with values
/// `DISCONNECTED`, `CONNECTED` and `CONFIGURED` on Android-style gadget
/// kernels. Folio treats `CONFIGURED` as "the Mac has the drive".
///
/// Kept `None` until the node is read on the Kindle (`folio-ssh-probe.sh`
/// prints it; kindle/docs/FACTS.md). While `None`, every read fails with
/// `Unverified`, and Folio keeps its last USB state. It never starts USB
/// mode on its own from an unverified fact.
pub const USB_STATE_PATH: Option<&str> = None;

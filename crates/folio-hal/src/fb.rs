//! Framebuffer output for the e-ink panel.
//!
//! Pure parts (build on every host):
//! - `pack_gray`: convert an 8-bit gray page to the framebuffer format.
//! - `MarkerCounter`: update markers that are never 0.
//! - `UpdateSequencer`: waits for the previous update before the next write,
//!   retries a failed partial send as a full one, and tracks failures.
//!
//! Linux only: `KindleFb`. It maps `/dev/fb0` and sends mxcfb updates. It
//! sends nothing while any fact in `device_facts` is still `None`.

use crate::HalError;
#[cfg(any(target_os = "linux", test))]
use crate::RefreshMode;

/// How gray pixels are packed into the framebuffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelFormat {
    /// Bits per pixel. 8 or 4 are supported.
    pub bpp: u32,
    /// True if 0 is white in the framebuffer (levels are inverted).
    pub inverted: bool,
    /// Only for 4 bpp: the left pixel is in the high nibble.
    pub high_nibble_first: bool,
}

/// Pack an 8-bit gray page (`w * h` bytes, 255 white) into `dst`.
///
/// Each row starts at `r * stride`. Bytes between the end of a row's pixels
/// and the next row (stride padding) are left as they were. For 4 bpp the
/// unused low/high nibble of an odd-width row is written as 0.
pub fn pack_gray(
    src: &[u8],
    w: u32,
    h: u32,
    stride: usize,
    dst: &mut [u8],
    fmt: PixelFormat,
) -> Result<(), HalError> {
    let w = w as usize;
    let h = h as usize;
    let pixels = w
        .checked_mul(h)
        .ok_or_else(|| HalError::Format("page size overflows".into()))?;
    if src.len() != pixels {
        return Err(HalError::Format(format!(
            "gray buffer has {} bytes, expected {}",
            src.len(),
            pixels
        )));
    }
    let needed = stride
        .checked_mul(h)
        .ok_or_else(|| HalError::Format("stride overflows".into()))?;
    if dst.len() < needed {
        return Err(HalError::Format(format!(
            "framebuffer has {} bytes, need {}",
            dst.len(),
            needed
        )));
    }

    match fmt.bpp {
        8 => {
            if stride < w {
                return Err(HalError::Format(format!(
                    "stride {stride} is smaller than width {w}"
                )));
            }
            for row in 0..h {
                let s = &src[row * w..(row + 1) * w];
                let d = &mut dst[row * stride..row * stride + w];
                for (out, &g) in d.iter_mut().zip(s) {
                    *out = if fmt.inverted { 255 - g } else { g };
                }
            }
            Ok(())
        }
        4 => {
            let row_bytes = w.div_ceil(2);
            if stride < row_bytes {
                return Err(HalError::Format(format!(
                    "stride {stride} is smaller than {row_bytes} bytes per row"
                )));
            }
            for row in 0..h {
                let s = &src[row * w..(row + 1) * w];
                let d = &mut dst[row * stride..row * stride + row_bytes];
                d.fill(0);
                for (x, &g) in s.iter().enumerate() {
                    let level = gray_to_level4(g, fmt.inverted);
                    let high = (x % 2 == 0) == fmt.high_nibble_first;
                    let byte = &mut d[x / 2];
                    if high {
                        *byte |= level << 4;
                    } else {
                        *byte |= level;
                    }
                }
            }
            Ok(())
        }
        other => Err(HalError::Format(format!(
            "unsupported bits per pixel {other}"
        ))),
    }
}

/// Map 0..=255 to 0..=15, rounding to nearest. 255 maps to 15.
fn gray_to_level4(g: u8, inverted: bool) -> u8 {
    let level = ((g as u16 * 15 + 127) / 255) as u8;
    if inverted {
        15 - level
    } else {
        level
    }
}

/// Source of update markers. A marker is sent with each update and waited on.
/// It is never 0. The counter starts at 1 and skips 0 when it wraps.
#[derive(Debug, Clone, Copy)]
pub struct MarkerCounter {
    next: u32,
}

impl Default for MarkerCounter {
    fn default() -> Self {
        MarkerCounter { next: 1 }
    }
}

impl MarkerCounter {
    /// Return the next marker. Never 0.
    pub fn next_marker(&mut self) -> u32 {
        let m = self.next;
        self.next = match self.next.wrapping_add(1) {
            0 => 1,
            n => n,
        };
        assert!(m != 0, "update marker must be non-zero");
        m
    }
}

#[cfg(target_os = "linux")]
pub use device::KindleFb;

/// Partial updates that fail this many times in a row turn partial refresh off
/// for the rest of the session.
#[cfg(any(target_os = "linux", test))]
const PARTIAL_FAILURES_MAX: u32 = 3;

/// When partial refresh is tried. Pure, so its rules are checked on the host.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct PartialPolicy {
    /// Partial updates that failed in a row. A partial that works resets it.
    failures: u32,
    /// Set after `PARTIAL_FAILURES_MAX` failures in a row.
    off: bool,
    /// The first failure of the session has been noted.
    noted_first: bool,
}

#[cfg(any(target_os = "linux", test))]
impl PartialPolicy {
    /// True if a partial update should be tried.
    fn enabled(&self) -> bool {
        !self.off
    }

    /// A partial update worked.
    fn succeeded(&mut self) {
        self.failures = 0;
    }

    /// A partial update failed because of `why`, and the frame went out as a
    /// full update. Returns a note for the caller: once for the first failure
    /// of the session, and once when partial refresh is turned off.
    fn failed(&mut self, why: &str) -> Option<String> {
        if self.off {
            return None;
        }
        self.failures += 1;
        if self.failures >= PARTIAL_FAILURES_MAX {
            self.off = true;
            return Some(format!(
                "partial refresh failed {PARTIAL_FAILURES_MAX} times in a row ({why}); \
                 partial refresh is off for this session"
            ));
        }
        if self.noted_first {
            return None;
        }
        self.noted_first = true;
        Some(format!(
            "partial refresh failed ({why}); the frame was sent as a full refresh"
        ))
    }
}

/// An update that was sent and has not been waited on yet.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingUpdate {
    marker: u32,
    mode: RefreshMode,
}

/// What waiting for the previous update ended with.
#[cfg(any(target_os = "linux", test))]
enum WaitOutcome {
    /// Nothing was pending, or the update completed (possibly on the retry).
    Ready,
    /// Both waits timed out: the marker was dropped and `force_full` is set,
    /// so the caller may write and send the next frame as a full update. The
    /// error is still reported so repeated failures reach the app's failure
    /// guard.
    Dropped(HalError),
}

/// Sequencing for a display that waits for the previous update before writing
/// the next frame. Pure, so the order and the failure paths are host-tested.
///
/// Invariants:
/// - `pending` is set from a successful send until its wait succeeds.
/// - `pack` and `send` are never called while `pending` is set.
/// - a wait that times out is retried once (the kernel's wait is 5 s). If it
///   still times out, the driver has almost certainly lost the marker (for
///   example a PxP error path frees the descriptor without signalling it), so
///   the marker is dropped, `force_full` is set and the caller continues with
///   a full update instead of blocking every later frame forever.
/// - a failed partial send is retried once as a full update on the same frame.
#[cfg(any(target_os = "linux", test))]
struct UpdateSequencer {
    marker: MarkerCounter,
    pending: Option<PendingUpdate>,
    partial: PartialPolicy,
    note: Option<String>,
    /// The next frame must be sent as Gc16Full after a lost marker (and any
    /// earlier effective mode is ignored) until a full send succeeds.
    force_full: bool,
}

#[cfg(any(target_os = "linux", test))]
impl UpdateSequencer {
    fn new() -> Self {
        UpdateSequencer {
            marker: MarkerCounter::default(),
            pending: None,
            partial: PartialPolicy::default(),
            note: None,
            force_full: false,
        }
    }

    fn take_note(&mut self) -> Option<String> {
        self.note.take()
    }

    /// The mode that will actually be sent: once partial refresh has failed
    /// too often, a partial request becomes a full one.
    fn effective_mode(&self, requested: RefreshMode) -> RefreshMode {
        if self.force_full || (requested == RefreshMode::Gc16Partial && !self.partial.enabled()) {
            RefreshMode::Gc16Full
        } else {
            requested
        }
    }

    /// Waits for the pending update, if there is one. A wait error is retried
    /// once, because the kernel wait has its own 5 s timeout. If the retry
    /// also fails, the marker is dropped, `force_full` is set and the outcome
    /// is `Dropped` (never leaving a lost marker to block every later frame).
    /// Nothing is written or sent while the marker is pending.
    fn wait_pending<W>(&mut self, mut wait: W) -> WaitOutcome
    where
        W: FnMut(u32) -> Result<(), HalError>,
    {
        let Some(pending) = self.pending else {
            return WaitOutcome::Ready;
        };
        let first_err = match wait(pending.marker) {
            Ok(()) => {
                self.pending = None;
                if pending.mode == RefreshMode::Gc16Partial {
                    self.partial.succeeded();
                }
                return WaitOutcome::Ready;
            }
            Err(e) => e,
        };

        // One retry on the same marker. Keep the frame pending meanwhile: the
        // update may still be in flight.
        match wait(pending.marker) {
            Ok(()) => {
                self.pending = None;
                if pending.mode == RefreshMode::Gc16Partial {
                    self.partial.succeeded();
                }
                self.note = Some(format!(
                    "display update wait timed out ({first_err}); the retry completed"
                ));
                WaitOutcome::Ready
            }
            Err(second_err) => {
                // Two 5 s timeouts: the driver lost the marker (or the panel is
                // dead). Drop it so one lost marker cannot wedge every later
                // frame; the next frame goes as full.
                self.pending = None;
                self.force_full = true;
                let partial_note = if pending.mode == RefreshMode::Gc16Partial {
                    self.partial.failed(&second_err.to_string())
                } else {
                    None
                };
                let lost = format!(
                    "display update marker {} lost after two wait failures ({second_err}); \
                     dropped, next frame is a full refresh",
                    pending.marker
                );
                self.note = Some(match partial_note {
                    Some(partial_note) => format!("{lost}; {partial_note}"),
                    None => lost,
                });
                WaitOutcome::Dropped(second_err)
            }
        }
    }

    /// Explicitly waits for the last presented frame. If the marker is lost
    /// after the retry it is dropped and the error is returned; the next
    /// frame will be a full refresh.
    fn wait_idle<W>(&mut self, wait: W) -> Result<(), HalError>
    where
        W: FnMut(u32) -> Result<(), HalError>,
    {
        match self.wait_pending(wait) {
            WaitOutcome::Ready => Ok(()),
            WaitOutcome::Dropped(e) => Err(e),
        }
    }

    /// Presents one frame: wait for the previous update before `pack` writes
    /// the framebuffer, pack, send, and remember the new marker. A failed
    /// partial send is retried once as a full update of the same packed frame.
    fn present<W, P, S>(
        &mut self,
        requested: RefreshMode,
        mut wait: W,
        mut pack: P,
        mut send: S,
    ) -> Result<(), HalError>
    where
        W: FnMut(u32) -> Result<(), HalError>,
        P: FnMut() -> Result<(), HalError>,
        S: FnMut(u32, RefreshMode) -> Result<(), HalError>,
    {
        let wait_error = match self.wait_pending(&mut wait) {
            WaitOutcome::Ready => None,
            WaitOutcome::Dropped(e) => Some(e),
        };
        let mode = self.effective_mode(requested);
        pack()?;
        let marker = self.marker.next_marker();
        let send_result = match send(marker, mode) {
            Ok(()) => {
                // A partial update is not a success until its completion wait
                // succeeds (see wait_pending); a send alone only queues it.
                if mode == RefreshMode::Gc16Full {
                    self.force_full = false;
                }
                self.pending = Some(PendingUpdate { marker, mode });
                Ok(())
            }
            Err(e) if mode == RefreshMode::Gc16Partial => {
                if let Some(note) = self.partial.failed(&e.to_string()) {
                    self.note = Some(note);
                }
                let full = RefreshMode::Gc16Full;
                let marker = self.marker.next_marker();
                send(marker, full)?;
                self.force_full = false;
                self.pending = Some(PendingUpdate { marker, mode: full });
                Ok(())
            }
            Err(e) => Err(e),
        };
        match send_result {
            // The frame went out as a full refresh after a lost marker, but the
            // lost wait is still reported so a dead display reaches the app's
            // present-failure guard.
            Ok(()) => match wait_error {
                Some(e) => Err(e),
                None => Ok(()),
            },
            Err(e) => Err(e),
        }
    }

    /// Waits for a pending update before the framebuffer is unmapped, using
    /// the same bounded policy as `wait_pending`: one retry after a timeout,
    /// so at most two 5 s waits. The final error is ignored and the pending
    /// marker is cleared because the mapping is going away.
    fn wait_before_drop<W>(&mut self, mut wait: W)
    where
        W: FnMut(u32) -> Result<(), HalError>,
    {
        if let Some(pending) = self.pending.take() {
            if wait(pending.marker).is_err() {
                let _ = wait(pending.marker);
            }
        }
    }

    #[cfg(test)]
    fn pending_marker(&self) -> Option<u32> {
        self.pending.map(|p| p.marker)
    }
}

#[cfg(target_os = "linux")]
mod device {
    use super::{pack_gray, PixelFormat, UpdateSequencer};
    use crate::device_facts::{
        FB_4BPP_HIGH_NIBBLE_FIRST, FB_BITS_PER_PIXEL, FB_INVERTED, MXCFB_IOCTL_SEND_UPDATE,
        MXCFB_IOCTL_WAIT_UPDATE_COMPLETE, MXCFB_LAYOUT_VERIFIED, MXCFB_TEMP_USE_AMBIENT,
        MXCFB_UPDATE_MODE_FULL, MXCFB_UPDATE_MODE_PARTIAL, MXCFB_WAVEFORM_GC16,
    };
    use crate::{require, Display, HalError, RefreshMode};
    use std::fs::{File, OpenOptions};
    use std::os::unix::io::{AsRawFd, RawFd};

    /// Framebuffer device node.
    const FB_DEVICE_PATH: &str = "/dev/fb0";

    // Generic fbdev ioctls (linux/fb.h UAPI).
    const FBIOGET_VSCREENINFO: u32 = 0x4600;
    const FBIOGET_FSCREENINFO: u32 = 0x4602;

    /// `struct fb_bitfield` (generic fbdev UAPI).
    #[allow(dead_code)] // filled in by the kernel; not all fields are read
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FbBitfield {
        offset: u32,
        length: u32,
        msb_right: u32,
    }

    /// `struct fb_var_screeninfo` (generic fbdev UAPI). All fields are u32,
    /// so the size is 160 bytes on every arch.
    #[allow(dead_code)] // filled in by the kernel; not all fields are read
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct FbVarInfo {
        xres: u32,
        yres: u32,
        xres_virtual: u32,
        yres_virtual: u32,
        xoffset: u32,
        yoffset: u32,
        bits_per_pixel: u32,
        grayscale: u32,
        red: FbBitfield,
        green: FbBitfield,
        blue: FbBitfield,
        transp: FbBitfield,
        nonstd: u32,
        activate: u32,
        height: u32,
        width: u32,
        accel_flags: u32,
        pixclock: u32,
        left_margin: u32,
        right_margin: u32,
        upper_margin: u32,
        lower_margin: u32,
        hsync_len: u32,
        vsync_len: u32,
        sync: u32,
        vmode: u32,
        rotate: u32,
        colorspace: u32,
        reserved: [u32; 4],
    }

    const _: () = assert!(std::mem::size_of::<FbVarInfo>() == 160);

    /// `struct fb_fix_screeninfo` (generic fbdev UAPI). `unsigned long` fields
    /// are `c_ulong`, so the layout follows the target arch.
    #[allow(dead_code)] // filled in by the kernel; not all fields are read
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct FbFixInfo {
        id: [u8; 16],
        smem_start: libc::c_ulong,
        smem_len: u32,
        fb_type: u32,
        type_aux: u32,
        visual: u32,
        xpanstep: u16,
        ypanstep: u16,
        ywrapstep: u16,
        line_length: u32,
        mmio_start: libc::c_ulong,
        mmio_len: u32,
        accel: u32,
        capabilities: u16,
        reserved: [u16; 2],
    }

    #[cfg(target_pointer_width = "32")]
    const _: () = assert!(std::mem::size_of::<FbFixInfo>() == 68);

    // mxcfb structs, copied field by field from the KT3 kernel header
    // (GPL 5.16.2.1.1, linux-3.10.53, include/uapi/linux/mxcfb.h). This is
    // the Lab126 pre-Zelda layout: hist_* waveform fields, no dither_mode or
    // quant_bit. Sizes are checked below and match the ioctl numbers in
    // `device_facts` (size is encoded in bits 16..30).
    #[allow(dead_code)] // fields are read by the kernel, not by Rust
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MxcfbRect {
        top: u32,
        left: u32,
        width: u32,
        height: u32,
    }

    #[allow(dead_code)] // fields are read by the kernel, not by Rust
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MxcfbUpdateData {
        update_region: MxcfbRect,
        waveform_mode: u32,
        update_mode: u32,
        update_marker: u32,
        hist_bw_waveform_mode: u32,
        hist_gray_waveform_mode: u32,
        temp: i32,
        flags: u32,
        alt_buffer_data: MxcfbAltBufferData,
    }

    #[allow(dead_code)] // fields are read by the kernel, not by Rust
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MxcfbAltBufferData {
        phys_addr: u32,
        width: u32,
        height: u32,
        alt_update_region: MxcfbRect,
    }

    const _: () = assert!(std::mem::size_of::<MxcfbRect>() == 16);
    const _: () = assert!(std::mem::size_of::<MxcfbAltBufferData>() == 28);
    const _: () = assert!(std::mem::size_of::<MxcfbUpdateData>() == 72);

    #[allow(dead_code)] // fields are read by the kernel, not by Rust
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MxcfbMarkerData {
        update_marker: u32,
        collision_test: u32,
    }

    const _: () = assert!(std::mem::size_of::<MxcfbMarkerData>() == 8);

    /// `GRAYSCALE_8BIT` from the kernel header: 8-bit gray, 0 is black.
    const GRAYSCALE_8BIT: u32 = 0x1;
    /// `GRAYSCALE_8BIT_INVERTED`: 8-bit gray, 0 is white.
    const GRAYSCALE_8BIT_INVERTED: u32 = 0x2;

    /// The e-ink framebuffer. Maps `/dev/fb0`.
    pub struct KindleFb {
        file: File,
        ptr: *mut u8,
        map_len: usize,
        width: u32,
        height: u32,
        bpp: u32,
        grayscale: u32,
        stride: usize,
        /// Markers, partial-refresh policy, the note for the caller and the
        /// update in flight (see `Display::take_note`).
        seq: UpdateSequencer,
    }

    impl KindleFb {
        /// Open and map the framebuffer. Only reads its info. Sends no update.
        pub fn open() -> Result<Self, HalError> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(FB_DEVICE_PATH)?;
            let fd = file.as_raw_fd();

            let mut var = FbVarInfo::default();
            // SAFETY: fd is open; `var` matches the kernel's fb_var_screeninfo.
            let r =
                unsafe { libc::ioctl(fd, FBIOGET_VSCREENINFO as _, &mut var as *mut FbVarInfo) };
            if r < 0 {
                return Err(std::io::Error::last_os_error().into());
            }

            // present() always packs at offset 0. A panned frame is not handled.
            if var.xoffset != 0 || var.yoffset != 0 {
                return Err(HalError::Format(
                    "panned framebuffer not supported (verify)".into(),
                ));
            }

            let mut fix = FbFixInfo {
                id: [0; 16],
                smem_start: 0,
                smem_len: 0,
                fb_type: 0,
                type_aux: 0,
                visual: 0,
                xpanstep: 0,
                ypanstep: 0,
                ywrapstep: 0,
                line_length: 0,
                mmio_start: 0,
                mmio_len: 0,
                accel: 0,
                capabilities: 0,
                reserved: [0; 2],
            };
            // SAFETY: fd is open; `fix` matches the kernel's fb_fix_screeninfo.
            let r =
                unsafe { libc::ioctl(fd, FBIOGET_FSCREENINFO as _, &mut fix as *mut FbFixInfo) };
            if r < 0 {
                return Err(std::io::Error::last_os_error().into());
            }

            let width = var.xres;
            let height = var.yres;
            let stride = fix.line_length as usize;
            let map_len = fix.smem_len as usize;
            if width == 0 || height == 0 || stride == 0 {
                return Err(HalError::Format(format!(
                    "framebuffer reports {width}x{height}, stride {stride}"
                )));
            }
            let needed = stride
                .checked_mul(height as usize)
                .ok_or_else(|| HalError::Format("framebuffer size overflows".into()))?;
            if map_len < needed {
                return Err(HalError::Format(format!(
                    "framebuffer memory {map_len} bytes, need {needed}"
                )));
            }

            // SAFETY: a shared mapping of the framebuffer, length from the
            // kernel. It is unmapped in Drop.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    map_len,
                    libc::PROT_READ | libc::PROT_WRITE,
                    libc::MAP_SHARED,
                    fd,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error().into());
            }

            Ok(KindleFb {
                file,
                ptr: ptr as *mut u8,
                map_len,
                width,
                height,
                bpp: var.bits_per_pixel,
                grayscale: var.grayscale,
                stride,
                seq: UpdateSequencer::new(),
            })
        }

        /// Bits per pixel the kernel reports.
        pub fn bits_per_pixel(&self) -> u32 {
            self.bpp
        }

        /// Bytes per row in the framebuffer.
        pub fn stride(&self) -> usize {
            self.stride
        }
    }

    impl Drop for KindleFb {
        fn drop(&mut self) {
            // Let the panel finish the last update before the mapping goes
            // away, so the stock UI never starts over an update in flight.
            // Drop ignores errors: the kernel wait has its own timeout.
            if let Some(wait_ioctl) = MXCFB_IOCTL_WAIT_UPDATE_COMPLETE {
                let fd = self.file.as_raw_fd();
                self.seq
                    .wait_before_drop(|marker| wait_update(fd, wait_ioctl, marker));
            }
            // SAFETY: ptr and map_len come from a successful mmap in open().
            unsafe {
                libc::munmap(self.ptr as *mut libc::c_void, self.map_len);
            }
        }
    }

    /// The mxcfb request numbers and constants that one update needs. Read
    /// once per `present`, after every fact has been checked.
    #[derive(Clone, Copy)]
    struct UpdateRequests {
        send: u32,
        wait: u32,
        waveform: u32,
        temp: i32,
    }

    /// The mxcfb update mode for a refresh mode. Fails closed while the fact
    /// for that mode is unverified.
    fn update_mode_value(mode: RefreshMode) -> Result<u32, HalError> {
        match mode {
            RefreshMode::Gc16Full => require(MXCFB_UPDATE_MODE_FULL, "MXCFB_UPDATE_MODE_FULL"),
            RefreshMode::Gc16Partial => {
                require(MXCFB_UPDATE_MODE_PARTIAL, "MXCFB_UPDATE_MODE_PARTIAL")
            }
        }
    }

    /// Builds the update request for a full-screen region. Pure, so the fields
    /// can be checked on the host.
    fn build_update(
        width: u32,
        height: u32,
        req: UpdateRequests,
        update_mode: u32,
        marker: u32,
    ) -> MxcfbUpdateData {
        MxcfbUpdateData {
            update_region: MxcfbRect {
                top: 0,
                left: 0,
                width,
                height,
            },
            waveform_mode: req.waveform,
            update_mode,
            update_marker: marker,
            // 0 = WAVEFORM_MODE_INIT: the kernel replaces it with its own
            // default (mxc_epdc_fb.c, "Lab126: Check validity of
            // prefered waveforms").
            hist_bw_waveform_mode: 0,
            hist_gray_waveform_mode: 0,
            temp: req.temp,
            flags: 0,
            alt_buffer_data: MxcfbAltBufferData {
                phys_addr: 0,
                width: 0,
                height: 0,
                alt_update_region: MxcfbRect {
                    top: 0,
                    left: 0,
                    width: 0,
                    height: 0,
                },
            },
        }
    }

    /// Sends one update for the frame already packed in the framebuffer.
    fn send_update(
        fd: RawFd,
        width: u32,
        height: u32,
        req: UpdateRequests,
        update_mode: u32,
        marker: u32,
    ) -> Result<(), HalError> {
        assert!(marker != 0, "update marker must be non-zero");
        let mut update = build_update(width, height, req, update_mode, marker);
        // SAFETY: `update` matches the kernel's struct mxcfb_update_data
        // (72 bytes, checked at compile time).
        let r = unsafe { libc::ioctl(fd, req.send as _, &mut update as *mut MxcfbUpdateData) };
        if r < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }

    /// Waits for `marker` to finish. The kernel's wait has its own timeout;
    /// it returns ETIMEDOUT when that expires (or EINTR if interrupted), and
    /// the error is passed on unchanged.
    fn wait_update(fd: RawFd, wait_ioctl: u32, marker: u32) -> Result<(), HalError> {
        let mut wait = MxcfbMarkerData {
            update_marker: marker,
            collision_test: 0,
        };
        // SAFETY: `wait` matches the kernel's struct mxcfb_update_marker_data
        // (8 bytes, checked at compile time).
        let r = unsafe { libc::ioctl(fd, wait_ioctl as _, &mut wait as *mut MxcfbMarkerData) };
        if r < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }

    impl Display for KindleFb {
        fn size(&self) -> (u32, u32) {
            (self.width, self.height)
        }

        fn take_note(&mut self) -> Option<String> {
            self.seq.take_note()
        }

        fn wait_idle(&mut self) -> Result<(), HalError> {
            let wait_ioctl = require(
                MXCFB_IOCTL_WAIT_UPDATE_COMPLETE,
                "MXCFB_IOCTL_WAIT_UPDATE_COMPLETE",
            )?;
            let fd = self.file.as_raw_fd();
            self.seq
                .wait_idle(|marker| wait_update(fd, wait_ioctl, marker))
        }

        fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
            let (w, h) = (self.width, self.height);
            if gray.len() != w as usize * h as usize {
                return Err(HalError::Format(format!(
                    "frame has {} bytes, expected {}",
                    gray.len(),
                    w as usize * h as usize
                )));
            }

            // Check every fact before anything is written or sent.
            let bpp = require(FB_BITS_PER_PIXEL, "FB_BITS_PER_PIXEL")?;
            let inverted = require(FB_INVERTED, "FB_INVERTED")?;
            // Only 4 bpp needs the nibble order. 8 bpp ignores it.
            let high_nibble_first = if bpp == 4 {
                require(FB_4BPP_HIGH_NIBBLE_FIRST, "FB_4BPP_HIGH_NIBBLE_FIRST")?
            } else {
                false
            };
            let req = UpdateRequests {
                send: require(MXCFB_IOCTL_SEND_UPDATE, "MXCFB_IOCTL_SEND_UPDATE")?,
                wait: require(
                    MXCFB_IOCTL_WAIT_UPDATE_COMPLETE,
                    "MXCFB_IOCTL_WAIT_UPDATE_COMPLETE",
                )?,
                waveform: require(MXCFB_WAVEFORM_GC16, "MXCFB_WAVEFORM_GC16")?,
                temp: require(MXCFB_TEMP_USE_AMBIENT, "MXCFB_TEMP_USE_AMBIENT")?,
            };
            // Validate the modes this present may send before writing anything.
            let effective = self.seq.effective_mode(mode);
            let _ = update_mode_value(effective)?;
            if effective == RefreshMode::Gc16Partial {
                // A failed partial send is retried as a full one.
                let _ = update_mode_value(RefreshMode::Gc16Full)?;
            }
            if !MXCFB_LAYOUT_VERIFIED {
                return Err(HalError::Unverified("MXCFB_LAYOUT_VERIFIED"));
            }
            if bpp != self.bpp {
                return Err(HalError::Format(format!(
                    "fact says {bpp} bpp but the kernel reports {} bpp",
                    self.bpp
                )));
            }
            // At 8 bpp the kernel reports the gray order. Refuse a mismatch
            // rather than draw an inverted page.
            if bpp == 8 {
                let kernel_inverted = match self.grayscale {
                    GRAYSCALE_8BIT => false,
                    GRAYSCALE_8BIT_INVERTED => true,
                    other => {
                        return Err(HalError::Format(format!(
                            "unexpected 8 bpp grayscale value {other}"
                        )))
                    }
                };
                if kernel_inverted != inverted {
                    return Err(HalError::Format(format!(
                        "fact says inverted={inverted} but the kernel reports grayscale {}",
                        self.grayscale
                    )));
                }
            }

            let fd = self.file.as_raw_fd();
            let ptr = self.ptr;
            let map_len = self.map_len;
            let stride = self.stride;
            let format = PixelFormat {
                bpp,
                inverted,
                high_nibble_first,
            };
            let seq = &mut self.seq;
            seq.present(
                mode,
                move |marker| wait_update(fd, req.wait, marker),
                move || {
                    // SAFETY: ptr/map_len are the live mapping from open().
                    // Nothing else borrows it while this slice is alive.
                    let dst = unsafe { std::slice::from_raw_parts_mut(ptr, map_len) };
                    pack_gray(gray, w, h, stride, dst, format)
                },
                move |marker, mode| {
                    let update_mode = update_mode_value(mode)?;
                    send_update(fd, w, h, req, update_mode, marker)
                },
            )
        }
    }

    #[cfg(test)]
    mod update_tests {
        use super::*;

        fn req() -> UpdateRequests {
            UpdateRequests {
                send: 1,
                wait: 2,
                waveform: 0x2,
                temp: 0x1000,
            }
        }

        #[test]
        fn full_and_partial_modes_map_to_their_kernel_values() {
            assert_eq!(update_mode_value(RefreshMode::Gc16Full).unwrap(), 0x1);
            assert_eq!(update_mode_value(RefreshMode::Gc16Partial).unwrap(), 0x0);
        }

        #[test]
        fn partial_update_covers_the_whole_screen_with_gc16_and_the_partial_mode() {
            let u = build_update(600, 800, req(), 0x0, 7);
            assert_eq!(
                (u.update_region.left, u.update_region.top),
                (0, 0),
                "region starts at the top-left"
            );
            assert_eq!((u.update_region.width, u.update_region.height), (600, 800));
            assert_eq!(u.waveform_mode, 0x2);
            assert_eq!(u.update_mode, 0x0);
            assert_eq!(u.update_marker, 7);
            assert_eq!(u.temp, 0x1000);
        }

        #[test]
        fn full_update_differs_from_partial_only_in_the_mode() {
            let full = build_update(600, 800, req(), 0x1, 3);
            let part = build_update(600, 800, req(), 0x0, 3);
            assert_eq!(full.update_mode, 0x1);
            assert_eq!(part.update_mode, 0x0);
            assert_eq!(full.update_region.width, part.update_region.width);
            assert_eq!(full.waveform_mode, part.waveform_mode);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Linux `_IOC(dir, type, nr, size)` on ARM.
    const fn ioc(dir: u32, ty: u8, nr: u32, size: u32) -> u32 {
        (dir << 30) | (size << 16) | ((ty as u32) << 8) | nr
    }

    #[test]
    fn mxcfb_ioctl_numbers_encode_the_struct_sizes() {
        use crate::device_facts::{MXCFB_IOCTL_SEND_UPDATE, MXCFB_IOCTL_WAIT_UPDATE_COMPLETE};
        // _IOW = write (1), _IOWR = read|write (3).
        assert_eq!(MXCFB_IOCTL_SEND_UPDATE, Some(ioc(1, b'F', 0x2E, 72)));
        assert_eq!(
            MXCFB_IOCTL_WAIT_UPDATE_COMPLETE,
            Some(ioc(3, b'F', 0x2F, 8))
        );
    }

    fn fmt8(inverted: bool) -> PixelFormat {
        PixelFormat {
            bpp: 8,
            inverted,
            high_nibble_first: false,
        }
    }

    fn fmt4(inverted: bool, high: bool) -> PixelFormat {
        PixelFormat {
            bpp: 4,
            inverted,
            high_nibble_first: high,
        }
    }

    #[test]
    fn pack_8bpp_copies_rows_and_keeps_stride_padding() {
        // 3x2 page, stride 4.
        let src = [10u8, 20, 30, 40, 50, 60];
        let mut dst = [0xEEu8; 8];
        pack_gray(&src, 3, 2, 4, &mut dst, fmt8(false)).unwrap();
        assert_eq!(&dst[0..3], &[10, 20, 30]);
        assert_eq!(dst[3], 0xEE, "padding must not change");
        assert_eq!(&dst[4..7], &[40, 50, 60]);
        assert_eq!(dst[7], 0xEE);
    }

    #[test]
    fn pack_8bpp_inverted() {
        let src = [0u8, 255, 128];
        let mut dst = [0u8; 3];
        pack_gray(&src, 3, 1, 3, &mut dst, fmt8(true)).unwrap();
        assert_eq!(dst, [255, 0, 127]);
    }

    #[test]
    fn pack_4bpp_high_nibble_first() {
        // Levels per row: [0, 8, 15] and [15, 0, 8].
        let src = [0u8, 0x80, 0xFF, 0xFF, 0x00, 0x80];
        let mut dst = [0u8; 4];
        pack_gray(&src, 3, 2, 2, &mut dst, fmt4(false, true)).unwrap();
        // Row 0, high nibble first: byte0 = (px0 << 4) | px1 = (0 << 4) | 8.
        // byte1 = (px2 << 4) = 0xF0, low nibble is padding.
        assert_eq!(dst[0], 0x08);
        assert_eq!(dst[1], 0xF0);
        // Row 1: byte0 = (15 << 4) | 0 = 0xF0; byte1 = (8 << 4) = 0x80.
        assert_eq!(dst[2], 0xF0);
        assert_eq!(dst[3], 0x80);
    }

    #[test]
    fn pack_4bpp_low_nibble_first() {
        // Row: [0, 8, 15] -> low first: byte0 = 0 | (8 << 4) = 0x80, byte1 = 15.
        let src = [0u8, 0x80, 0xFF];
        let mut dst = [0u8; 2];
        pack_gray(&src, 3, 1, 2, &mut dst, fmt4(false, false)).unwrap();
        assert_eq!(dst, [0x80, 0x0F]);
    }

    #[test]
    fn pack_4bpp_inverted() {
        // Row: [0, 128, 255] -> inverted levels [15, 7, 0].
        let src = [0u8, 128, 255];
        let mut dst = [0xAAu8; 2];
        pack_gray(&src, 3, 1, 2, &mut dst, fmt4(true, true)).unwrap();
        assert_eq!(dst[0], 0xF7);
        // Odd width: the unused low nibble is written as 0.
        assert_eq!(dst[1], 0x00);
    }

    #[test]
    fn pack_4bpp_levels_round_to_nearest() {
        assert_eq!(gray_to_level4(0, false), 0);
        assert_eq!(gray_to_level4(255, false), 15);
        assert_eq!(gray_to_level4(128, false), 8);
        assert_eq!(gray_to_level4(8, false), 0);
        assert_eq!(gray_to_level4(9, false), 1);
        assert_eq!(gray_to_level4(0, true), 15);
    }

    #[test]
    fn pack_rejects_bad_inputs() {
        let src = [0u8; 6];
        let mut dst = [0u8; 8];
        // Wrong source length.
        assert!(matches!(
            pack_gray(&src[..5], 3, 2, 4, &mut dst, fmt8(false)),
            Err(HalError::Format(_))
        ));
        // Stride smaller than width.
        assert!(matches!(
            pack_gray(&src, 3, 2, 2, &mut dst, fmt8(false)),
            Err(HalError::Format(_))
        ));
        // Destination too small.
        assert!(matches!(
            pack_gray(&src, 3, 2, 4, &mut dst[..7], fmt8(false)),
            Err(HalError::Format(_))
        ));
        // Unsupported depth.
        let fmt16 = PixelFormat {
            bpp: 16,
            inverted: false,
            high_nibble_first: false,
        };
        assert!(matches!(
            pack_gray(&src, 3, 2, 4, &mut dst, fmt16),
            Err(HalError::Format(_))
        ));
        // 4 bpp stride too small for a packed row.
        assert!(matches!(
            pack_gray(&src, 3, 2, 1, &mut dst, fmt4(false, true)),
            Err(HalError::Format(_))
        ));
    }

    #[test]
    fn marker_starts_at_one_and_increases() {
        let mut m = MarkerCounter::default();
        assert_eq!(m.next_marker(), 1);
        assert_eq!(m.next_marker(), 2);
        assert_eq!(m.next_marker(), 3);
    }

    #[test]
    fn marker_skips_zero_on_wrap() {
        let mut m = MarkerCounter { next: u32::MAX - 1 };
        assert_eq!(m.next_marker(), u32::MAX - 1);
        assert_eq!(m.next_marker(), u32::MAX);
        // Wrapped: 0 is skipped.
        assert_eq!(m.next_marker(), 1);
        assert_eq!(m.next_marker(), 2);
    }

    #[test]
    fn marker_never_zero_over_many_wraps() {
        let mut m = MarkerCounter {
            next: u32::MAX - 500_000,
        };
        let mut seen_zero = false;
        for _ in 0..1_000_000 {
            if m.next_marker() == 0 {
                seen_zero = true;
            }
        }
        assert!(!seen_zero);
    }

    #[test]
    fn partial_refresh_stays_on_while_failures_are_not_in_a_row() {
        let mut p = PartialPolicy::default();
        assert!(p.enabled());
        p.failed("busy");
        p.failed("busy");
        p.succeeded();
        p.failed("busy");
        p.failed("busy");
        assert!(p.enabled());
    }

    #[test]
    fn three_failures_in_a_row_turn_partial_refresh_off_for_the_session() {
        let mut p = PartialPolicy::default();
        assert!(p.failed("busy").is_some());
        assert!(p.failed("busy").is_none());
        let off = p.failed("busy").expect("the third failure is noted");
        assert!(off.contains("off for this session"), "{off}");
        assert!(!p.enabled());
        // Once off, nothing more is noted or counted.
        assert!(p.failed("busy").is_none());
        assert!(!p.enabled());
    }

    #[test]
    fn the_first_failure_is_noted_once_per_session() {
        let mut p = PartialPolicy::default();
        assert!(p.failed("busy").is_some());
        p.succeeded();
        assert!(p.failed("busy").is_none());
        p.succeeded();
        assert!(p.enabled());
    }
}

#[cfg(test)]
mod sequencer_tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Event {
        Wait(u32),
        Pack,
        Send(u32, RefreshMode),
    }

    fn timeout_err() -> HalError {
        HalError::Format("ETIMEDOUT".into())
    }

    #[test]
    fn waits_before_packing_and_does_not_wait_after_sending() {
        let mut seq = UpdateSequencer::new();
        let events = RefCell::new(Vec::new());
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(seq.pending_marker(), Some(1));
        assert_eq!(
            *events.borrow(),
            vec![Event::Pack, Event::Send(1, RefreshMode::Gc16Partial)]
        );
        assert!(seq.take_note().is_none());

        // The next present waits for marker 1 before packing or sending.
        events.borrow_mut().clear();
        let result = seq.present(
            RefreshMode::Gc16Full,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(seq.pending_marker(), Some(2));
        assert_eq!(
            *events.borrow(),
            vec![
                Event::Wait(1),
                Event::Pack,
                Event::Send(2, RefreshMode::Gc16Full)
            ]
        );

        // wait_idle waits for marker 2, then does nothing when nothing is pending.
        events.borrow_mut().clear();
        seq.wait_idle(|m| {
            events.borrow_mut().push(Event::Wait(m));
            Ok(())
        })
        .unwrap();
        assert_eq!(seq.pending_marker(), None);
        assert_eq!(*events.borrow(), vec![Event::Wait(2)]);
        events.borrow_mut().clear();
        seq.wait_idle(|m| {
            events.borrow_mut().push(Event::Wait(m));
            Ok(())
        })
        .unwrap();
        assert!(events.borrow().is_empty());
    }

    #[test]
    fn transient_wait_timeout_retries_the_same_marker_then_proceeds() {
        let mut seq = UpdateSequencer::new();
        seq.present(RefreshMode::Gc16Full, |_| Ok(()), || Ok(()), |_, _| Ok(()))
            .unwrap();
        assert_eq!(seq.pending_marker(), Some(1));

        let events = RefCell::new(Vec::new());
        let attempts = RefCell::new(0u32);
        let result = seq.present(
            RefreshMode::Gc16Full,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                let mut n = attempts.borrow_mut();
                *n += 1;
                if *n == 1 {
                    Err(timeout_err())
                } else {
                    Ok(())
                }
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(seq.pending_marker(), Some(2));
        assert_eq!(
            *events.borrow(),
            vec![
                Event::Wait(1),
                Event::Wait(1),
                Event::Pack,
                Event::Send(2, RefreshMode::Gc16Full)
            ]
        );
        let note = seq.take_note().expect("the transient timeout is noted");
        assert!(note.contains("timed out"), "{note}");
        assert!(note.contains("retry completed"), "{note}");
    }

    #[test]
    fn lost_marker_after_retry_is_dropped_noted_and_next_frame_is_full() {
        let mut seq = UpdateSequencer::new();
        seq.present(
            RefreshMode::Gc16Partial,
            |_| Ok(()),
            || Ok(()),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(seq.pending_marker(), Some(1));

        // Both waits time out: the marker is dropped, nothing is packed or sent
        // until both waits are done, and the next frame is a full update.
        let events = RefCell::new(Vec::new());
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Err(timeout_err())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_err(), "the lost wait is still reported");
        assert_eq!(
            *events.borrow(),
            vec![
                Event::Wait(1),
                Event::Wait(1),
                Event::Pack,
                Event::Send(2, RefreshMode::Gc16Full)
            ]
        );
        assert_eq!(seq.pending_marker(), Some(2));
        let note = seq.take_note().expect("the lost marker is noted");
        assert!(note.contains("lost after two wait failures"), "{note}");
        assert!(note.contains("full refresh"), "{note}");
        assert!(note.contains("partial refresh failed"), "{note}");

        // The panel still works: the next present waits for marker 2 and sends
        // a partial update as requested again (one failure does not disable it).
        events.borrow_mut().clear();
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(
            *events.borrow(),
            vec![
                Event::Wait(2),
                Event::Pack,
                Event::Send(3, RefreshMode::Gc16Partial)
            ]
        );
    }

    #[test]
    fn dead_display_reaches_three_consecutive_present_failures() {
        let mut seq = UpdateSequencer::new();
        seq.present(RefreshMode::Gc16Full, |_| Ok(()), || Ok(()), |_, _| Ok(()))
            .unwrap();

        // Every pending marker fails both waits: each present still returns an
        // error, so the app's MAX_PRESENT_FAILURES = 3 guard is reached.
        let mut errors = 0;
        for expected_marker in [1u32, 2, 3] {
            let events = RefCell::new(Vec::new());
            let result = seq.present(
                RefreshMode::Gc16Full,
                |m| {
                    events.borrow_mut().push(Event::Wait(m));
                    Err(timeout_err())
                },
                || {
                    events.borrow_mut().push(Event::Pack);
                    Ok(())
                },
                |m, mode| {
                    events.borrow_mut().push(Event::Send(m, mode));
                    Ok(())
                },
            );
            if result.is_err() {
                errors += 1;
            }
            assert_eq!(
                *events.borrow(),
                vec![
                    Event::Wait(expected_marker),
                    Event::Wait(expected_marker),
                    Event::Pack,
                    Event::Send(expected_marker + 1, RefreshMode::Gc16Full)
                ]
            );
            seq.take_note();
        }
        assert_eq!(errors, 3, "three presents in a row failed");
        assert_eq!(seq.pending_marker(), Some(4));
    }

    #[test]
    fn wait_idle_drops_a_lost_marker_after_retry_and_next_frame_is_full() {
        let mut seq = UpdateSequencer::new();
        seq.present(
            RefreshMode::Gc16Partial,
            |_| Ok(()),
            || Ok(()),
            |_, _| Ok(()),
        )
        .unwrap();
        let waits = RefCell::new(Vec::new());
        let err = seq
            .wait_idle(|m| {
                waits.borrow_mut().push(m);
                Err(timeout_err())
            })
            .expect_err("both waits timed out");
        assert!(format!("{err}").contains("ETIMEDOUT"));
        assert_eq!(*waits.borrow(), vec![1, 1]);
        assert_eq!(seq.pending_marker(), None);
        let note = seq.take_note().expect("the lost marker is noted");
        assert!(note.contains("lost after two wait failures"), "{note}");
        assert_eq!(
            seq.effective_mode(RefreshMode::Gc16Partial),
            RefreshMode::Gc16Full
        );

        // The next present has nothing pending to wait for and sends full.
        let events = RefCell::new(Vec::new());
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(
            *events.borrow(),
            vec![Event::Pack, Event::Send(2, RefreshMode::Gc16Full)]
        );
    }

    #[test]
    fn lost_partial_markers_still_turn_partial_off() {
        let mut seq = UpdateSequencer::new();
        let notes = RefCell::new(Vec::new());
        for _ in 0..3 {
            // Send a partial update successfully, then lose its marker.
            seq.present(
                RefreshMode::Gc16Partial,
                |_| Ok(()),
                || Ok(()),
                |_, _| Ok(()),
            )
            .unwrap();
            let result = seq.present(
                RefreshMode::Gc16Partial,
                |_| Err(timeout_err()),
                || Ok(()),
                |_, _| Ok(()),
            );
            assert!(result.is_err());
            if let Some(note) = seq.take_note() {
                notes.borrow_mut().push(note);
            }
        }
        assert!(notes
            .borrow()
            .iter()
            .any(|n| n.contains("off for this session")));
        assert_eq!(
            seq.effective_mode(RefreshMode::Gc16Partial),
            RefreshMode::Gc16Full
        );

        // With partial off, a partial request sends full directly.
        let events = RefCell::new(Vec::new());
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        let events = events.borrow();
        assert!(events.contains(&Event::Pack));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Event::Send(_, RefreshMode::Gc16Partial))));
    }

    #[test]
    fn partial_send_failure_retries_as_full_on_the_same_frame() {
        let mut seq = UpdateSequencer::new();
        let events = RefCell::new(Vec::new());
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                if mode == RefreshMode::Gc16Partial {
                    Err(HalError::Format("EBUSY".into()))
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_ok());
        assert_eq!(
            *events.borrow(),
            vec![
                Event::Pack,
                Event::Send(1, RefreshMode::Gc16Partial),
                Event::Send(2, RefreshMode::Gc16Full)
            ]
        );
        assert_eq!(seq.pending_marker(), Some(2));
        let note = seq.take_note().expect("partial failure is noted");
        assert!(note.contains("partial refresh failed"), "{note}");

        // One failure does not disable partial yet; the next partial waits on
        // marker 2 and sends partial as requested.
        events.borrow_mut().clear();
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        assert_eq!(
            *events.borrow(),
            vec![
                Event::Wait(2),
                Event::Pack,
                Event::Send(3, RefreshMode::Gc16Partial)
            ]
        );
    }

    #[test]
    fn repeated_partial_send_failures_turn_partial_off() {
        let mut seq = UpdateSequencer::new();
        let events = RefCell::new(Vec::new());
        let notes = RefCell::new(Vec::new());
        for _ in 0..3 {
            events.borrow_mut().clear();
            let result = seq.present(
                RefreshMode::Gc16Partial,
                |m| {
                    events.borrow_mut().push(Event::Wait(m));
                    Ok(())
                },
                || {
                    events.borrow_mut().push(Event::Pack);
                    Ok(())
                },
                |m, mode| {
                    events.borrow_mut().push(Event::Send(m, mode));
                    if mode == RefreshMode::Gc16Partial {
                        Err(HalError::Format("EBUSY".into()))
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(result.is_ok());
            assert!(events
                .borrow()
                .iter()
                .any(|e| matches!(e, Event::Send(_, RefreshMode::Gc16Full)),));
            if let Some(note) = seq.take_note() {
                notes.borrow_mut().push(note);
            }
        }
        assert!(notes
            .borrow()
            .iter()
            .any(|n| n.contains("off for this session")));
        assert_eq!(
            seq.effective_mode(RefreshMode::Gc16Partial),
            RefreshMode::Gc16Full
        );

        // With partial off, a partial request sends full directly.
        events.borrow_mut().clear();
        let result = seq.present(
            RefreshMode::Gc16Partial,
            |m| {
                events.borrow_mut().push(Event::Wait(m));
                Ok(())
            },
            || {
                events.borrow_mut().push(Event::Pack);
                Ok(())
            },
            |m, mode| {
                events.borrow_mut().push(Event::Send(m, mode));
                Ok(())
            },
        );
        assert!(result.is_ok());
        let events = events.borrow();
        assert!(events.contains(&Event::Pack));
        assert!(events
            .iter()
            .any(|e| matches!(e, Event::Send(_, RefreshMode::Gc16Full))));
        assert!(!events
            .iter()
            .any(|e| matches!(e, Event::Send(_, RefreshMode::Gc16Partial))));
    }

    #[test]
    fn drop_waits_for_a_pending_update_and_ignores_errors() {
        let mut seq = UpdateSequencer::new();
        seq.present(
            RefreshMode::Gc16Partial,
            |_| Ok(()),
            || Ok(()),
            |_, _| Ok(()),
        )
        .unwrap();
        assert_eq!(seq.pending_marker(), Some(1));
        let waited = RefCell::new(Vec::new());
        // First wait times out, one retry also times out: two waits, error
        // ignored, pending cleared.
        seq.wait_before_drop(|m| {
            waited.borrow_mut().push(m);
            Err(timeout_err())
        });
        assert_eq!(*waited.borrow(), vec![1, 1]);
        assert_eq!(seq.pending_marker(), None);

        // First wait times out, the retry succeeds: still two waits.
        seq.present(RefreshMode::Gc16Full, |_| Ok(()), || Ok(()), |_, _| Ok(()))
            .unwrap();
        waited.borrow_mut().clear();
        let attempts = RefCell::new(0u32);
        seq.wait_before_drop(|m| {
            waited.borrow_mut().push(m);
            let mut n = attempts.borrow_mut();
            *n += 1;
            if *n == 1 {
                Err(timeout_err())
            } else {
                Ok(())
            }
        });
        assert_eq!(*waited.borrow(), vec![2, 2]);
        assert_eq!(seq.pending_marker(), None);

        // A first wait that succeeds is not repeated.
        seq.present(RefreshMode::Gc16Full, |_| Ok(()), || Ok(()), |_, _| Ok(()))
            .unwrap();
        waited.borrow_mut().clear();
        seq.wait_before_drop(|m| {
            waited.borrow_mut().push(m);
            Ok(())
        });
        assert_eq!(*waited.borrow(), vec![3]);
        assert_eq!(seq.pending_marker(), None);

        // Nothing pending: no wait.
        waited.borrow_mut().clear();
        seq.wait_before_drop(|m| {
            waited.borrow_mut().push(m);
            Ok(())
        });
        assert!(waited.borrow().is_empty());
    }
}

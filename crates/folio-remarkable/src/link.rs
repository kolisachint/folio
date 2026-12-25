//! The socket plus the shared mmap frame, behind a trait so tests use
//! memory. On the device the shell creates the frame file and the
//! listening socket; the core connects and maps the frame shared.

use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use folio_layout::Canvas;

use crate::proto::{decode, encode, Msg, PEN, PHASE_UP};

/// Set by the SIGTERM handler; the run loop polls it (and recv slices are
/// short) so it can save and exit within 2 s.
pub static SIGTERM: AtomicBool = AtomicBool::new(false);

extern "C" fn on_sigterm(_sig: libc::c_int) {
    SIGTERM.store(true, Ordering::SeqCst);
}

pub fn install_sigterm_handler() {
    unsafe {
        libc::signal(libc::SIGTERM, on_sigterm as *const () as libc::sighandler_t);
    }
}

#[derive(Debug)]
pub enum Recv {
    Msg(Msg),
    /// Nothing arrived within the timeout.
    Timeout,
    /// The shell closed the socket (EOF, possibly mid-message).
    Eof,
}

pub trait Link {
    fn send_msg(&mut self, m: &Msg) -> io::Result<()>;
    fn recv_msg_timeout(&mut self, timeout: Duration) -> io::Result<Recv>;
    /// True when a message is already waiting to be read (queued in
    /// the socket or in a partial-read buffer), without waiting.
    /// The present timeout is only declared when this is false, so a
    /// slow handler cannot lose against a PRESENTED the shell already
    /// sent. The default assumes data may be waiting (fail-safe: the
    /// timeout is simply never declared).
    fn poll_ready(&mut self) -> bool {
        true
    }
    /// Map/size the frame for a `w` x `h` screen.
    fn init_frame(&mut self, w: usize, h: usize) -> io::Result<()>;
    fn frame_mut(&mut self) -> &mut [u8];
    fn frame_len(&self) -> usize;
    /// PEN ups handed out by `recv_msg_timeout` so far. A PRESENT carries
    /// it, so the shell knows which strokes the picture already holds and
    /// draws the later ones over it again.
    fn pen_ups(&self) -> u32 {
        0
    }
}

fn is_pen_up(m: &Msg) -> bool {
    m.ty == PEN && m.f[0] == PHASE_UP
}

/// In-memory link for tests: queued incoming messages, recorded sends,
/// and a plain `Vec<u8>` frame.
pub struct MemoryLink {
    pub incoming: VecDeque<Msg>,
    pub sent: Vec<Msg>,
    frame: Vec<u8>,
    pen_ups: u32,
}

impl MemoryLink {
    pub fn new(w: usize, h: usize) -> Self {
        MemoryLink {
            incoming: VecDeque::new(),
            sent: Vec::new(),
            frame: vec![255; w * h],
            pen_ups: 0,
        }
    }
    pub fn push(&mut self, m: Msg) {
        self.incoming.push_back(m);
    }
}

impl Link for MemoryLink {
    fn send_msg(&mut self, m: &Msg) -> io::Result<()> {
        self.sent.push(*m);
        Ok(())
    }
    fn recv_msg_timeout(&mut self, _timeout: Duration) -> io::Result<Recv> {
        Ok(match self.incoming.pop_front() {
            Some(m) => {
                self.pen_ups = self.pen_ups.wrapping_add(is_pen_up(&m) as u32);
                Recv::Msg(m)
            }
            None => Recv::Timeout,
        })
    }
    fn poll_ready(&mut self) -> bool {
        !self.incoming.is_empty()
    }
    fn init_frame(&mut self, w: usize, h: usize) -> io::Result<()> {
        self.frame = vec![255; w * h];
        Ok(())
    }
    fn frame_mut(&mut self) -> &mut [u8] {
        &mut self.frame
    }
    fn frame_len(&self) -> usize {
        self.frame.len()
    }
    fn pen_ups(&self) -> u32 {
        self.pen_ups
    }
}

enum FrameBuf {
    Mem(Vec<u8>),
    Mmap {
        ptr: *mut u8,
        len: usize,
        fd: libc::c_int,
    },
}

// The mapping is owned by this struct and only touched through it.
unsafe impl Send for FrameBuf {}

pub struct UnixLink {
    stream: UnixStream,
    frame_path: PathBuf,
    frame: FrameBuf,
    /// Bytes read from the socket but not yet a whole message.
    read_buf: Vec<u8>,
    pen_ups: u32,
}

impl UnixLink {
    /// Connects to the shell's socket at `socket_path`; the frame is
    /// mapped later, once READY has given the dimensions.
    pub fn connect(socket_path: &str, frame_path: impl Into<PathBuf>) -> io::Result<Self> {
        let stream = UnixStream::connect(socket_path)?;
        Ok(Self::from_stream(stream, frame_path))
    }

    pub fn from_stream(stream: UnixStream, frame_path: impl Into<PathBuf>) -> Self {
        UnixLink {
            stream,
            frame_path: frame_path.into(),
            frame: FrameBuf::Mem(Vec::new()),
            read_buf: Vec::new(),
            pen_ups: 0,
        }
    }

    /// The next whole message already read from the socket.
    fn take_msg(&mut self) -> Option<Msg> {
        let b: [u8; 32] = self.read_buf.get(..32)?.try_into().ok()?;
        self.read_buf.drain(..32);
        let m = decode(&b);
        self.pen_ups = self.pen_ups.wrapping_add(is_pen_up(&m) as u32);
        Some(m)
    }
}

impl Link for UnixLink {
    fn send_msg(&mut self, m: &Msg) -> io::Result<()> {
        self.stream.write_all(&encode(m))
    }

    fn recv_msg_timeout(&mut self, timeout: Duration) -> io::Result<Recv> {
        if let Some(m) = self.take_msg() {
            return Ok(Recv::Msg(m));
        }
        let fd = self.stream.as_raw_fd();
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
        let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
        if rc < 0 {
            let e = io::Error::last_os_error();
            // SIGTERM lands here: the run loop checks its flag next.
            return match e.kind() {
                io::ErrorKind::Interrupted => Ok(Recv::Timeout),
                _ => Err(e),
            };
        }
        if rc == 0 {
            return Ok(Recv::Timeout);
        }
        if pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) == 0 {
            return Ok(Recv::Timeout);
        }
        let mut chunk = [0u8; 4096];
        match self.stream.read(&mut chunk) {
            Ok(0) => Ok(Recv::Eof),
            Ok(n) => {
                self.read_buf.extend_from_slice(&chunk[..n]);
                // A partial message: report timeout and keep the bytes; the
                // next call polls again. EOF mid-message is Eof above on
                // the following read.
                Ok(self.take_msg().map_or(Recv::Timeout, Recv::Msg))
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(Recv::Timeout),
            // Linux reports a reset, not EOF, when the shell closes with
            // messages of ours unread. It is gone either way.
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => Ok(Recv::Eof),
            Err(e) => Err(e),
        }
    }

    fn init_frame(&mut self, w: usize, h: usize) -> io::Result<()> {
        let len = w
            .checked_mul(h)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "zero frame"));
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.frame_path)?;
        let meta_len = file.metadata()?.len() as usize;
        if meta_len != len {
            file.set_len(len as u64)?;
        }
        let fd = file.as_raw_fd();
        // Keep the fd in the mapping; `file` closes its own handle on drop
        // but the mapping keeps the file alive through this fd. Dup it so
        // the munmap/close pairing is exact.
        let dup_fd = unsafe { libc::dup(fd) };
        if dup_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                dup_fd,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            unsafe { libc::close(dup_fd) };
            return Err(io::Error::last_os_error());
        }
        self.frame = FrameBuf::Mmap {
            ptr: ptr as *mut u8,
            len,
            fd: dup_fd,
        };
        Ok(())
    }

    fn frame_mut(&mut self) -> &mut [u8] {
        match &mut self.frame {
            FrameBuf::Mem(v) => v,
            FrameBuf::Mmap { ptr, len, .. } => {
                // SAFETY: this link owns the mapping of exactly `len` bytes.
                unsafe { std::slice::from_raw_parts_mut(*ptr, *len) }
            }
        }
    }

    fn frame_len(&self) -> usize {
        match &self.frame {
            FrameBuf::Mem(v) => v.len(),
            FrameBuf::Mmap { len, .. } => *len,
        }
    }

    fn pen_ups(&self) -> u32 {
        self.pen_ups
    }

    fn poll_ready(&mut self) -> bool {
        if self.read_buf.len() >= 32 {
            return true;
        }
        let fd = self.stream.as_raw_fd();
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
        rc > 0 && pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0
    }
}

impl Drop for UnixLink {
    fn drop(&mut self) {
        if let FrameBuf::Mmap { ptr, len, fd } = &self.frame {
            unsafe {
                libc::munmap(*ptr as *mut _, *len);
                libc::close(*fd);
            }
        }
    }
}

/// One screen waiting to be shown. `rect` is `(x, y, w, h)` for a
/// partial PRESENT (only that rectangle is copied out of the frame);
/// `None` presents the whole canvas.
#[derive(Debug, Clone)]
pub struct PendingScreen {
    pub canvas: Canvas,
    pub mode: i32,
    pub rect: Option<(i32, i32, i32, i32)>,
}

impl PendingScreen {
    pub fn full(canvas: Canvas, mode: i32) -> Self {
        PendingScreen {
            canvas,
            mode,
            rect: None,
        }
    }
    /// A partial content PRESENT of `rect` (x, y, w, h), mode 0.
    pub fn partial(canvas: Canvas, rect: (i32, i32, i32, i32)) -> Self {
        PendingScreen {
            canvas,
            mode: crate::proto::MODE_CONTENT,
            rect: Some(rect),
        }
    }
}

/// Smallest rectangle covering both `(x, y, w, h)` rectangles.
pub fn rect_union(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let x = a.0.min(b.0);
    let y = a.1.min(b.1);
    let r = (a.0 + a.2).max(b.0 + b.2);
    let bot = (a.1 + a.3).max(b.1 + b.3);
    (x, y, (r - x).max(0), (bot - y).max(0))
}

/// Writes frames and PRESENTs, honouring the frame rule: the frame is
/// not touched again between a PRESENT and its PRESENTED; only the
/// newest pending screen is kept.
pub struct Presenter<L: Link> {
    pub link: L,
    seq: u32,
    outstanding: Option<(u32, Instant)>,
    pending: Option<PendingScreen>,
    /// PEN ups received when the pending screen was made.
    pending_ups: u32,
}

impl<L: Link> Presenter<L> {
    pub fn new(link: L) -> Self {
        Presenter {
            link,
            seq: 0,
            outstanding: None,
            pending: None,
            pending_ups: 0,
        }
    }

    pub fn has_outstanding(&self) -> bool {
        self.outstanding.is_some()
    }

    /// The PRESENT that is not confirmed yet.
    pub fn waits_for(&self) -> Option<u32> {
        self.outstanding.map(|(seq, _)| seq)
    }

    /// True when a PRESENTED is more than `limit` overdue.
    pub fn timed_out(&self, limit: Duration) -> bool {
        self.outstanding.is_some_and(|(_, at)| at.elapsed() > limit)
    }

    /// Timed out only when nothing is left to read: a PRESENTED that
    /// already arrived (queued while the core was busy) must be read
    /// and honoured first.
    pub fn timed_out_after(&self, limit: Duration, has_data: bool) -> bool {
        !has_data && self.timed_out(limit)
    }

    /// Show `screen` now, or keep it as the (only) pending screen while a
    /// PRESENT is outstanding. A partial screen queued behind a partial
    /// merges into the union rectangle, so no skipped rectangle is lost;
    /// a full screen (or a partial behind a full one) is sent whole.
    pub fn present(&mut self, screen: PendingScreen) -> io::Result<()> {
        let ups = self.link.pen_ups();
        match self.outstanding {
            Some(_) => {
                self.pending_ups = ups;
                self.pending = Some(match (self.pending.take(), screen) {
                    (Some(mut old), new)
                        if old.rect.is_some()
                            && new.rect.is_some()
                            && old.canvas.width == new.canvas.width
                            && old.canvas.height == new.canvas.height =>
                    {
                        old.rect = Some(rect_union(old.rect.unwrap(), new.rect.unwrap()));
                        old.canvas = new.canvas;
                        old.mode = new.mode;
                        old
                    }
                    // A partial behind a never-sent full screen goes out
                    // whole, or the full screen's other rectangles would
                    // never reach the panel.
                    (Some(old), new) if old.rect.is_none() && new.rect.is_some() => {
                        PendingScreen::full(new.canvas, new.mode)
                    }
                    (_, new) => new,
                });
                Ok(())
            }
            None => self.send_now(screen, ups),
        }
    }

    /// Present only `rect` (x, y, w, h) of `canvas`, mode 0.
    pub fn present_partial(
        &mut self,
        canvas: Canvas,
        rect: (i32, i32, i32, i32),
    ) -> io::Result<()> {
        self.present(PendingScreen::partial(canvas, rect))
    }

    /// Present `canvas` without taking or cloning it, when nothing is
    /// outstanding: its rectangle is copied into the frame at once, so
    /// the caller may change it as soon as the PRESENTED arrives (it
    /// must not before). While one is outstanding the screen is queued
    /// as an owned copy, as in [`Presenter::present`]. A movement that
    /// changes one picture step by step (the Sweep, a falling book)
    /// presents this way instead of cloning the page every step.
    pub fn present_ref(
        &mut self,
        canvas: &Canvas,
        rect: Option<(i32, i32, i32, i32)>,
        mode: i32,
    ) -> io::Result<()> {
        if self.outstanding.is_some() {
            return self.present(PendingScreen {
                canvas: canvas.clone(),
                mode,
                rect,
            });
        }
        let ups = self.link.pen_ups();
        self.write_frame(canvas, rect, mode, ups)
    }

    fn send_now(&mut self, screen: PendingScreen, pen_ups: u32) -> io::Result<()> {
        self.write_frame(&screen.canvas, screen.rect, screen.mode, pen_ups)
    }

    fn write_frame(
        &mut self,
        canvas: &Canvas,
        rect: Option<(i32, i32, i32, i32)>,
        mode: i32,
        pen_ups: u32,
    ) -> io::Result<()> {
        let (w, h) = (canvas.width, canvas.height);
        let (px, py, pw, ph) = match rect {
            Some((x, y, rw, rh)) => {
                let x0 = x.max(0);
                let y0 = y.max(0);
                let x1 = (x + rw).min(w as i32).max(x0);
                let y1 = (y + rh).min(h as i32).max(y0);
                (x0, y0, x1 - x0, y1 - y0)
            }
            None => (0, 0, w as i32, h as i32),
        };
        {
            let frame = self.link.frame_mut();
            let stride = w as usize;
            for row in 0..ph.max(0) as u32 {
                let cy = (py as u32 + row) as usize;
                let src = cy * stride + px as usize;
                let dst = src;
                let len = pw as usize;
                if src + len <= canvas.pixels.len() && dst + len <= frame.len() {
                    frame[dst..dst + len].copy_from_slice(&canvas.pixels[src..src + len]);
                }
            }
        }
        self.seq = self.seq.wrapping_add(1);
        if self.seq == 0 {
            self.seq = 1;
        }
        let seq = self.seq;
        self.link
            .send_msg(&Msg::present(seq as i32, px, py, pw, ph, mode).with_pen_ups(pen_ups))?;
        self.outstanding = Some((seq, Instant::now()));
        Ok(())
    }

    /// A PRESENTED arrived. If it matches and a newer screen is pending,
    /// that screen is written and presented now.
    pub fn on_presented(&mut self, seq: i32) -> io::Result<()> {
        let matches = self.outstanding.is_some_and(|(s, _)| s as i32 == seq);
        if !matches {
            return Ok(());
        }
        self.outstanding = None;
        if let Some(screen) = self.pending.take() {
            self.send_now(screen, self.pending_ups)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PRESENT, PRESENTED};

    fn canvas(v: u8) -> Canvas {
        let mut c = Canvas::new(4, 3);
        c.fill(v);
        c
    }

    #[test]
    fn frame_rule_no_write_between_present_and_presented() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen {
            canvas: canvas(10),
            mode: 0,
            rect: None,
        })
        .unwrap();
        assert_eq!(p.link.sent.len(), 1);
        assert_eq!(p.link.sent[0].ty, PRESENT);
        assert_eq!(p.link.frame_mut(), &[10u8; 12][..], "first screen in frame");
        let seq1 = p.link.sent[0].f[0];

        // A newer screen while outstanding: kept pending, frame untouched,
        // no second PRESENT.
        p.present(PendingScreen {
            canvas: canvas(20),
            mode: 0,
            rect: None,
        })
        .unwrap();
        assert_eq!(p.link.sent.len(), 1, "no PRESENT while one is outstanding");
        assert_eq!(p.link.frame_mut(), &[10u8; 12][..], "frame not rewritten");

        // A wrong-seq PRESENTED does not release it.
        p.on_presented(seq1 + 99).unwrap();
        assert_eq!(p.link.sent.len(), 1);
        assert_eq!(p.link.frame_mut(), &[10u8; 12][..]);

        // The matching PRESENTED releases the pending screen.
        p.on_presented(seq1).unwrap();
        assert_eq!(p.link.sent.len(), 2);
        assert_eq!(p.link.sent[1].ty, PRESENT);
        assert_ne!(p.link.sent[1].f[0], seq1);
        assert_eq!(p.link.frame_mut(), &[20u8; 12][..]);
        assert!(p.has_outstanding());
    }

    #[test]
    fn only_newest_pending_screen_is_kept() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen {
            canvas: canvas(1),
            mode: 0,
            rect: None,
        })
        .unwrap();
        let seq1 = p.link.sent[0].f[0];
        p.present(PendingScreen {
            canvas: canvas(2),
            mode: 0,
            rect: None,
        })
        .unwrap();
        p.present(PendingScreen {
            canvas: canvas(3),
            mode: 0,
            rect: None,
        })
        .unwrap();
        p.on_presented(seq1).unwrap();
        assert_eq!(p.link.frame_mut(), &[3u8; 12][..], "newest pending wins");
    }

    #[test]
    fn a_present_says_how_many_strokes_its_picture_holds() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        let mut up = Msg::new(PEN);
        up.f[0] = PHASE_UP;
        let stroke = |p: &mut Presenter<MemoryLink>| {
            p.link.push(up);
            p.link.recv_msg_timeout(Duration::ZERO).unwrap();
        };
        stroke(&mut p);
        p.present(PendingScreen::full(canvas(1), 0)).unwrap();
        assert_eq!(p.link.sent[0].f[6], 1);
        // Drawn after the second stroke, sent only after the third.
        stroke(&mut p);
        p.present(PendingScreen::full(canvas(2), 0)).unwrap();
        stroke(&mut p);
        p.on_presented(p.link.sent[0].f[0]).unwrap();
        assert_eq!(p.link.sent[1].f[6], 2);
    }

    #[test]
    fn present_timeout_detected() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        assert!(!p.timed_out(Duration::ZERO));
        p.present(PendingScreen {
            canvas: canvas(9),
            mode: 1,
            rect: None,
        })
        .unwrap();
        assert!(!p.timed_out(Duration::from_secs(60)));
        assert!(p.timed_out(Duration::ZERO));
        let seq = p.link.sent[0].f[0];
        p.on_presented(seq).unwrap();
        assert!(!p.has_outstanding());
        assert!(!p.timed_out(Duration::ZERO));
    }

    #[test]
    fn memory_link_queues_and_records() {
        let mut l = MemoryLink::new(2, 2);
        l.push(Msg::quit());
        assert!(matches!(
            l.recv_msg_timeout(Duration::ZERO).unwrap(),
            Recv::Msg(Msg {
                ty: crate::proto::QUIT,
                ..
            })
        ));
        assert!(matches!(
            l.recv_msg_timeout(Duration::ZERO).unwrap(),
            Recv::Timeout
        ));
        l.send_msg(&Msg::quit()).unwrap();
        assert_eq!(l.sent.len(), 1);
        assert_eq!(l.frame_len(), 4);
    }

    #[test]
    fn partial_present_copies_only_its_rectangle_mode0() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen::full(canvas(10), 0)).unwrap();
        let seq1 = p.link.sent[0].f[0];
        p.on_presented(seq1).unwrap();
        p.present_partial(canvas(20), (1, 1, 2, 1)).unwrap();
        let m = p.link.sent[1];
        assert_eq!(m.ty, PRESENT);
        assert_eq!(m.f[1..6], [1, 1, 2, 1, 0], "rect and mode 0: {m:?}");
        let mut expect = [10u8; 12];
        expect[5] = 20;
        expect[6] = 20;
        assert_eq!(p.link.frame_mut(), &expect[..], "only the rect changed");
    }

    #[test]
    fn pending_partials_cover_the_union_of_skipped_rectangles() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen::full(canvas(1), 0)).unwrap();
        let seq1 = p.link.sent[0].f[0];
        // Two partials while the full PRESENT is outstanding: neither is
        // sent yet, and the frame still holds the first screen.
        p.present_partial(canvas(2), (0, 0, 1, 1)).unwrap();
        p.present_partial(canvas(3), (2, 2, 1, 1)).unwrap();
        assert_eq!(p.link.sent.len(), 1);
        assert_eq!(p.link.frame_mut(), &[1u8; 12][..]);
        p.on_presented(seq1).unwrap();
        let m = p.link.sent[1];
        assert_eq!(m.f[1..6], [0, 0, 3, 3, 0], "union rect: {m:?}");
        // Inside the union the newest canvas landed; outside it the old.
        assert_eq!(p.link.frame_mut()[0], 3);
        assert_eq!(p.link.frame_mut()[10], 3);
        assert_eq!(p.link.frame_mut()[3], 1, "right of the union untouched");
        assert_eq!(p.link.frame_mut()[11], 1);
    }

    #[test]
    fn partial_behind_a_pending_full_goes_out_whole() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen::full(canvas(1), 0)).unwrap();
        let seq1 = p.link.sent[0].f[0];
        p.present(PendingScreen::full(canvas(2), 1)).unwrap();
        p.present_partial(canvas(3), (1, 1, 1, 1)).unwrap();
        p.on_presented(seq1).unwrap();
        let m = p.link.sent[1];
        assert_eq!(m.f[1..5], [0, 0, 4, 3], "whole frame: {m:?}");
        assert_eq!(p.link.frame_mut(), &[3u8; 12][..]);
    }

    #[test]
    fn timed_out_only_when_nothing_left_to_read() {
        // A PRESENTED queued while the core was busy must win over
        // the timeout: with data waiting there is no timeout.
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen::full(canvas(9), 1)).unwrap();
        assert!(p.timed_out_after(Duration::ZERO, false));
        assert!(
            !p.timed_out_after(Duration::ZERO, true),
            "data waiting: read it first"
        );
        // MemoryLink reports its queue truthfully.
        assert!(!p.link.poll_ready());
        p.link.push(Msg {
            ty: PRESENTED,
            f: [1, 0, 0, 0, 0, 0, 0],
        });
        assert!(p.link.poll_ready());
    }

    #[test]
    fn unix_poll_ready_sees_socket_data() {
        let (a, b) = UnixStream::pair().unwrap();
        let mut link = UnixLink::from_stream(a, "/nonexistent/folio-frame");
        assert!(!link.poll_ready(), "nothing sent yet");
        use std::io::Write as _;
        let mut b = b;
        b.write_all(&crate::proto::encode(&Msg::quit())).unwrap();
        assert!(link.poll_ready(), "a whole message is waiting");
        // A partial message in the read buffer is not yet poll-ready
        // via the >=32 path, but the socket still has the rest coming.
        let m = link.recv_msg_timeout(Duration::from_secs(1)).unwrap();
        assert!(matches!(m, Recv::Msg(_)));
        assert!(!link.poll_ready());
    }

    #[test]
    fn partial_union_and_timeout_only_when_empty() {
        // Meeting point: partial-rectangle union (highlights) and
        // the empty-socket timeout (core fixes) together. While a
        // partial is pending behind an outstanding PRESENT, an
        // overdue deadline with data waiting is not a timeout, and
        // the union still goes out whole once PRESENTED lands.
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen::full(canvas(1), 0)).unwrap();
        let seq1 = p.link.sent[0].f[0];
        p.present_partial(canvas(2), (0, 0, 1, 1)).unwrap();
        p.present_partial(canvas(3), (2, 0, 1, 2)).unwrap();
        assert!(p.timed_out_after(Duration::ZERO, false));
        assert!(
            !p.timed_out_after(Duration::ZERO, true),
            "data waiting wins"
        );
        p.on_presented(seq1).unwrap();
        let m = p.link.sent[1];
        assert_eq!(m.f[1..6], [0, 0, 3, 2, 0], "union rect: {m:?}");
        assert_eq!(p.link.frame_mut()[0], 3);
        assert_eq!(p.link.frame_mut()[2], 3);
    }

    #[test]
    fn present_ref_copies_the_rect_at_once_and_queues_while_outstanding() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen::full(canvas(10), 0)).unwrap();
        let seq1 = p.link.sent[0].f[0];
        p.on_presented(seq1).unwrap();
        // Nothing outstanding: the rectangle lands in the frame at once,
        // from the caller's canvas, which keeps its own pixels.
        let mut c = canvas(20);
        p.present_ref(&c, Some((1, 1, 2, 1)), 3).unwrap();
        let m = p.link.sent[1];
        assert_eq!(m.f[1..6], [1, 1, 2, 1, 3], "rect and mode: {m:?}");
        let mut expect = [10u8; 12];
        expect[5] = 20;
        expect[6] = 20;
        assert_eq!(p.link.frame_mut(), &expect[..]);
        // The caller may not change the frame yet, but its own canvas is
        // a different buffer: changing it touches nothing in the frame.
        c.fill(30);
        assert_eq!(p.link.frame_mut(), &expect[..]);
        // While that PRESENT is outstanding, a by-reference present is
        // queued as a copy and sent whole when PRESENTED lands.
        p.present_ref(&c, Some((0, 0, 1, 1)), 3).unwrap();
        assert_eq!(p.link.sent.len(), 2, "nothing sent yet");
        p.on_presented(p.link.sent[1].f[0]).unwrap();
        let m = p.link.sent[2];
        assert_eq!(m.f[1..6], [0, 0, 1, 1, 3], "queued rect: {m:?}");
        assert_eq!(p.link.frame_mut()[0], 30, "the queued copy landed");
        assert_eq!(p.link.frame_mut()[5], 20, "outside the rect untouched");
    }

    #[test]
    fn presented_shape_is_usable() {
        // PRESENTED is a shell message; the presenter just consumes its seq.
        let m = Msg {
            ty: PRESENTED,
            f: [5, 0, 0, 0, 0, 0, 0],
        };
        assert_eq!(m.f[0], 5);
    }
}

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

use crate::proto::{decode, encode, Msg};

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
}

/// In-memory link for tests: queued incoming messages, recorded sends,
/// and a plain `Vec<u8>` frame.
pub struct MemoryLink {
    pub incoming: VecDeque<Msg>,
    pub sent: Vec<Msg>,
    frame: Vec<u8>,
}

impl MemoryLink {
    pub fn new(w: usize, h: usize) -> Self {
        MemoryLink {
            incoming: VecDeque::new(),
            sent: Vec::new(),
            frame: vec![255; w * h],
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
            Some(m) => Recv::Msg(m),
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
        }
    }
}

impl Link for UnixLink {
    fn send_msg(&mut self, m: &Msg) -> io::Result<()> {
        self.stream.write_all(&encode(m))
    }

    fn recv_msg_timeout(&mut self, timeout: Duration) -> io::Result<Recv> {
        if self.read_buf.len() >= 32 {
            let mut b = [0u8; 32];
            b.copy_from_slice(&self.read_buf[..32]);
            self.read_buf.drain(..32);
            return Ok(Recv::Msg(decode(&b)));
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
                if self.read_buf.len() >= 32 {
                    let mut b = [0u8; 32];
                    b.copy_from_slice(&self.read_buf[..32]);
                    self.read_buf.drain(..32);
                    Ok(Recv::Msg(decode(&b)))
                } else {
                    // A partial message: report timeout and keep the bytes;
                    // the next call polls again. EOF mid-message is Eof
                    // above on the following read.
                    Ok(Recv::Timeout)
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(Recv::Timeout),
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

/// One screen waiting to be shown.
#[derive(Debug, Clone)]
pub struct PendingScreen {
    pub canvas: Canvas,
    pub mode: i32,
}

/// Writes frames and PRESENTs, honouring the frame rule: the frame is
/// not touched again between a PRESENT and its PRESENTED; only the
/// newest pending screen is kept.
pub struct Presenter<L: Link> {
    pub link: L,
    seq: u32,
    outstanding: Option<(u32, Instant)>,
    pending: Option<PendingScreen>,
}

impl<L: Link> Presenter<L> {
    pub fn new(link: L) -> Self {
        Presenter {
            link,
            seq: 0,
            outstanding: None,
            pending: None,
        }
    }

    pub fn has_outstanding(&self) -> bool {
        self.outstanding.is_some()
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
    /// PRESENT is outstanding.
    pub fn present(&mut self, screen: PendingScreen) -> io::Result<()> {
        match self.outstanding {
            Some(_) => {
                self.pending = Some(screen);
                Ok(())
            }
            None => self.send_now(screen),
        }
    }

    fn send_now(&mut self, screen: PendingScreen) -> io::Result<()> {
        let (w, h) = (screen.canvas.width as usize, screen.canvas.height as usize);
        let frame = self.link.frame_mut();
        let n = w
            .saturating_mul(h)
            .min(frame.len())
            .min(screen.canvas.pixels.len());
        frame[..n].copy_from_slice(&screen.canvas.pixels[..n]);
        self.seq = self.seq.wrapping_add(1);
        if self.seq == 0 {
            self.seq = 1;
        }
        let seq = self.seq;
        self.link.send_msg(&crate::proto::Msg::present(
            seq as i32,
            0,
            0,
            w as i32,
            h as i32,
            screen.mode,
        ))?;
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
            self.send_now(screen)?;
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
        })
        .unwrap();
        let seq1 = p.link.sent[0].f[0];
        p.present(PendingScreen {
            canvas: canvas(2),
            mode: 0,
        })
        .unwrap();
        p.present(PendingScreen {
            canvas: canvas(3),
            mode: 0,
        })
        .unwrap();
        p.on_presented(seq1).unwrap();
        assert_eq!(p.link.frame_mut(), &[3u8; 12][..], "newest pending wins");
    }

    #[test]
    fn present_timeout_detected() {
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        assert!(!p.timed_out(Duration::ZERO));
        p.present(PendingScreen {
            canvas: canvas(9),
            mode: 1,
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
    fn timed_out_only_when_nothing_left_to_read() {
        // A PRESENTED queued while the core was busy must win over
        // the timeout: with data waiting there is no timeout.
        let mut p = Presenter::new(MemoryLink::new(4, 3));
        p.present(PendingScreen {
            canvas: canvas(9),
            mode: 1,
        })
        .unwrap();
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
    fn presented_shape_is_usable() {
        // PRESENTED is a shell message; the presenter just consumes its seq.
        let m = Msg {
            ty: PRESENTED,
            f: [5, 0, 0, 0, 0, 0, 0],
        };
        assert_eq!(m.f[0], 5);
    }
}

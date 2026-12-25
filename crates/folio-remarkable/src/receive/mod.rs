//! "Add books": a small web server that takes books from a phone while
//! the Add books screen is open.
//!
//! Everything runs on its own threads: one waits for connections and at
//! most [`MAX_CONNECTIONS`] more answer them. The screen only calls
//! [`Session::poll`]. A session has its own key (in the QR code) and code
//! (typed by hand); either gives the phone a cookie, and nothing else is
//! accepted without that cookie. Files are written to `tmp/`, checked
//! there, and only then appear in `books/`.

mod check;
mod disk;
mod http;
mod names;
mod out;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use names::Kind;
pub use out::OutFile;

/// Why a book was not added, in the words both screens show.
pub mod reason {
    pub const KIND: &str = "Folio cannot read this kind of file";
    pub const DAMAGED: &str = "This file is damaged or locked";
    pub const TOO_BIG: &str = "This file is too big for Folio";
    /// The Add books screen shows its "No space left" card for this one.
    pub const NO_SPACE: &str = "No space left on the tablet";
    pub const SHELF: &str = "That shelf cannot be used";
    pub const LOST: &str = "The phone stopped sending";
    pub const NOT_SAVED: &str = "The tablet could not save this file";
    pub const WRONG_CODES: &str = "The wrong code was typed five times";
    pub const FAILED: &str = "Folio could not go on listening";
}

const MAX_CONNECTIONS: usize = 4;
const MAX_WRONG_CODES: u32 = 5;
const MAX_BOOK_BYTES: u64 = 128 << 20;
/// The reader's own limit for a text book, so a file the phone may send
/// is never one the reader then refuses. The phone page carries the same
/// number for its own pre-check.
const MAX_TEXT_BYTES: u64 = crate::book::MAX_TEXT_BYTES;
/// Always left free on the tablet.
const RESERVE_BYTES: u64 = 200 << 20;
/// Written data goes to the disk, and free space is read again, this often.
const SYNC_EVERY: u64 = 8 << 20;
const CHUNK: usize = 64 * 1024;
/// How long dropping a session may wait for its threads.
const STOP_WAIT: Duration = Duration::from_millis(500);
/// Uploads remembered, so that a repeated one is not stored twice.
const REMEMBERED: usize = 256;

const PAGE: &str = include_str!("../../assets/phone.html");

pub struct Config {
    /// Folio's data folder: holds `books/` and `tmp/`.
    pub root: PathBuf,
    /// The only address listened on, from [`wifi_address`].
    pub addr: Ipv4Addr,
    /// Tried first; any free port is used when it is taken.
    pub port: u16,
    /// Give out this file and take none.
    pub out: Option<OutFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The tablet has no address on a home network.
    NoWifi,
    Busy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A phone did something: renews the 10 minute limit.
    Active,
    /// At most every 10 percent, from 0. Followed by `Arrived` or `Refused`.
    Progress { id: u64, name: String, percent: u8 },
    /// `rel` and `shelf` are inside `books/`.
    Arrived {
        id: u64,
        rel: String,
        shelf: Option<String>,
    },
    /// See [`reason`].
    Refused {
        id: u64,
        name: String,
        reason: String,
    },
    /// The phone has the whole of [`Config::out`].
    Sent,
    /// The server stopped by itself.
    Closed { reason: String },
}

/// The private IPv4 address of the Wi-Fi, if it has one. Only `wlan0`
/// counts: the USB network has a private address too.
pub fn wifi_address() -> Option<Ipv4Addr> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `list` is a valid place for the answer.
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return None;
    }
    let mut found = None;
    let mut at = list;
    while !at.is_null() && found.is_none() {
        // SAFETY: `at` is an item of the list, alive until freeifaddrs.
        let item = unsafe { &*at };
        at = item.ifa_next;
        if item.ifa_addr.is_null() || item.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a C string and ifa_addr a sockaddr, both
        // owned by the list.
        let (name, family) = unsafe {
            (
                std::ffi::CStr::from_ptr(item.ifa_name),
                i32::from((*item.ifa_addr).sa_family),
            )
        };
        if name.to_bytes() != b"wlan0" || family != libc::AF_INET {
            continue;
        }
        // SAFETY: AF_INET says that this is a sockaddr_in. It is copied
        // without assuming its alignment.
        let sin: libc::sockaddr_in =
            unsafe { std::ptr::read_unaligned(item.ifa_addr.cast::<libc::sockaddr_in>()) };
        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
        found = ip.is_private().then_some(ip);
    }
    // SAFETY: `list` came from getifaddrs and is not used after this.
    unsafe { libc::freeifaddrs(list) };
    found
}

/// Starts listening. Quick: it only opens a socket and empties `tmp/`.
pub fn start(cfg: Config) -> Result<Session, StartError> {
    start_with(cfg, free_bytes, http::Times::default())
}

fn free_bytes(path: &Path) -> io::Result<u64> {
    // check_states.py: a computer whose disk is not full.
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var("FOLIO_FREE")
        .ok()
        .and_then(|n| n.parse().ok())
    {
        return Ok(n);
    }
    disk::free_bytes(path)
}

type Free = fn(&Path) -> io::Result<u64>;

fn start_with(cfg: Config, free: Free, times: http::Times) -> Result<Session, StartError> {
    if !(cfg.addr.is_private() || cfg.addr.is_loopback()) {
        return Err(StartError::NoWifi);
    }
    let busy = |e: io::Error| StartError::Busy(e.to_string());
    let (books, tmp) = (cfg.root.join("books"), cfg.root.join("tmp"));
    let secrets = Secrets::new().map_err(busy)?;
    fs::create_dir_all(&books).map_err(busy)?;
    disk::empty_tmp(&tmp).map_err(busy)?;
    let listener = TcpListener::bind((cfg.addr, cfg.port))
        .or_else(|e| match e.kind() {
            ErrorKind::AddrInUse | ErrorKind::PermissionDenied => TcpListener::bind((cfg.addr, 0)),
            _ => Err(e),
        })
        .map_err(|e| match e.kind() {
            ErrorKind::AddrNotAvailable => StartError::NoWifi,
            _ => busy(e),
        })?;
    listener.set_nonblocking(true).map_err(busy)?;
    let addr = listener.local_addr().map_err(busy)?;
    let (wake, woken) = UnixStream::pair().map_err(busy)?;
    wake.set_nonblocking(true).map_err(busy)?;
    woken.set_nonblocking(true).map_err(busy)?;
    let (tx, events) = mpsc::channel();
    let shared = Arc::new(Shared {
        books,
        tmp,
        addr,
        secrets,
        out: cfg.out,
        free,
        times,
        tx,
        wake,
        active: AtomicBool::new(false),
        stop: AtomicBool::new(false),
        why: Mutex::new(Why::Open),
        next: AtomicU64::new(1),
        wrong: Mutex::new(0),
        open: Mutex::new(HashMap::new()),
        placing: Mutex::new(VecDeque::new()),
    });
    let sh = Arc::clone(&shared);
    let thread = thread::Builder::new()
        .name("add-books".into())
        .spawn(move || {
            listen(&listener, &woken, &sh);
            // Who hears that the server closed may rely on it: the port is
            // given back before that is said.
            drop(listener);
            sh.say_closed();
        })
        .map_err(busy)?;
    Ok(Session {
        shared,
        events,
        thread: Some(thread),
    })
}

/// A running server. Dropping it stops the server: an upload that is not
/// finished by then leaves nothing in `books/`.
pub struct Session {
    shared: Arc<Shared>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    /// The address for the QR code. It holds the key.
    pub fn url(&self) -> String {
        let page = self.page();
        format!(
            "http://{}{page}?k={}",
            self.shared.addr, self.shared.secrets.key
        )
    }

    pub fn address(&self) -> String {
        let page = self.page();
        format!("{}{}", self.shared.addr, page.trim_end_matches('/'))
    }

    fn page(&self) -> &'static str {
        match self.shared.out {
            Some(_) => out::PATH,
            None => "/",
        }
    }

    /// Four digits, to type on the phone.
    pub fn code(&self) -> String {
        self.shared.secrets.code.clone()
    }

    /// What happened since the last call. Never blocks.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        if self.shared.active.swap(false, Ordering::SeqCst) {
            out.push(Event::Active);
        }
        if self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
            // Nothing more is said when the thread ended as it should.
            self.shared.close(reason::FAILED);
            self.shared.say_closed();
        }
        out.extend(self.events.try_iter());
        out
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.halt();
        // The sockets are shut, so the threads end at once unless one is
        // inside a slow disk write. That one is left to end by itself: it
        // can no longer put anything into `books/`.
        let until = Instant::now() + STOP_WAIT;
        let busy = |s: &Session| {
            !lock(&s.shared.open).is_empty() || s.thread.as_ref().is_some_and(|t| !t.is_finished())
        };
        while busy(self) && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        // The process exits right after a STOP or SIGTERM, so a thread
        // still finishing a slow write would leave its part file behind
        // if it were only removed when that thread unwinds. Nothing is
        // being placed any more (halt holds `placing` while stopping),
        // so empty `tmp/` here: no part files outlive the session.
        let _ = disk::empty_tmp(&self.shared.tmp);
    }
}

struct Secrets {
    /// In the QR address.
    key: String,
    code: String,
    /// In the cookie.
    pass: String,
}

impl Secrets {
    fn new() -> io::Result<Secrets> {
        // Below 60000 every four-digit code is equally likely.
        let code = loop {
            let mut b = [0u8; 2];
            random(&mut b)?;
            let n = u16::from_ne_bytes(b);
            if n < 60_000 {
                break n % 10_000;
            }
        };
        Ok(Secrets {
            key: token()?,
            code: format!("{code:04}"),
            pass: token()?,
        })
    }
}

/// 128 random bits in URL-safe letters.
fn token() -> io::Result<String> {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut b = [0u8; 16];
    random(&mut b)?;
    let n = u128::from_ne_bytes(b);
    Ok((0..22)
        .map(|i| SET[(n >> (6 * i) & 63) as usize] as char)
        .collect())
}

#[cfg(target_os = "linux")]
fn random(buf: &mut [u8]) -> io::Result<()> {
    // SAFETY: the pointer and length describe `buf`.
    let n = unsafe { libc::getrandom(buf.as_mut_ptr().cast(), buf.len(), libc::GRND_NONBLOCK) };
    if usize::try_from(n) == Ok(buf.len()) {
        Ok(())
    } else {
        Err(io::Error::other("no random numbers"))
    }
}

/// For tests on a Mac.
#[cfg(not(target_os = "linux"))]
fn random(buf: &mut [u8]) -> io::Result<()> {
    // SAFETY: the pointer and length describe `buf`.
    if unsafe { libc::getentropy(buf.as_mut_ptr().cast(), buf.len()) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Compares without telling by the time taken how much was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && std::hint::black_box(a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y))) == 0
}

/// A panic elsewhere must not stop the others: the data stays usable.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Shared {
    books: PathBuf,
    tmp: PathBuf,
    addr: SocketAddr,
    secrets: Secrets,
    out: Option<OutFile>,
    free: Free,
    times: http::Times,
    tx: Sender<Event>,
    /// Wakes the listening thread.
    wake: UnixStream,
    active: AtomicBool,
    stop: AtomicBool,
    why: Mutex<Why>,
    next: AtomicU64,
    /// Wrong codes so far, over all clients.
    wrong: Mutex<u32>,
    /// Connections being answered.
    open: Mutex<HashMap<u64, TcpStream>>,
    /// Held while a file is put into `books/`, and while `stop` is set, so
    /// that nothing appears there after a stop. Holds the uploads done:
    /// the phone's id for it, and what we answered.
    placing: Mutex<VecDeque<(String, String)>>,
}

/// Why the server stopped by itself, and whether the tablet was told.
enum Why {
    Open,
    Closing(String),
    Told,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn halt(&self) {
        {
            let _placing = lock(&self.placing);
            self.stop.store(true, Ordering::SeqCst);
        }
        self.wake();
        for s in lock(&self.open).values() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// Stops the server. The first reason counts. The tablet is told by
    /// the listening thread once the port is closed.
    fn close(&self, reason: &str) {
        {
            let mut why = lock(&self.why);
            if matches!(*why, Why::Open) {
                *why = Why::Closing(reason.into());
            }
        }
        self.halt();
    }

    fn say_closed(&self) {
        let mut why = lock(&self.why);
        if let Why::Closing(reason) = std::mem::replace(&mut *why, Why::Told) {
            self.send(Event::Closed { reason });
        }
    }

    fn wake(&self) {
        // A full pipe is as good as one more byte.
        let _ = (&self.wake).write(&[1]);
    }

    fn send(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    fn active(&self) {
        self.active.store(true, Ordering::SeqCst);
    }
}

/// Waits for connections without any timer. While all places are taken,
/// new ones wait in the kernel's queue.
fn listen(listener: &TcpListener, mut woken: &UnixStream, sh: &Arc<Shared>) {
    let mut failures = 0;
    while !sh.stopped() {
        let full = lock(&sh.open).len() >= MAX_CONNECTIONS;
        let wait = |fd, on| libc::pollfd {
            fd: if on { fd } else { -1 },
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [
            wait(woken.as_raw_fd(), true),
            wait(listener.as_raw_fd(), !full),
        ];
        // SAFETY: `fds` is an array of two pollfd; both sockets are open.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if n < 0 && io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            break;
        }
        if n <= 0 {
            continue;
        }
        if fds[0].revents != 0 {
            let _ = woken.read(&mut [0u8; 64]);
        }
        if fds[1].revents == 0 {
            continue;
        }
        match listener.accept() {
            Ok((s, _)) => {
                failures = 0;
                // A connection we cannot serve is closed by dropping it.
                let _ = serve(s, sh);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::ConnectionAborted
                ) => {}
            Err(_) => {
                failures += 1;
                if failures > 20 {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    if !sh.stopped() {
        sh.close(reason::FAILED);
    }
}

fn serve(s: TcpStream, sh: &Arc<Shared>) -> io::Result<()> {
    s.set_nonblocking(false)?;
    let id = sh.next.fetch_add(1, Ordering::SeqCst);
    {
        let mut open = lock(&sh.open);
        if sh.stopped() {
            return Ok(());
        }
        open.insert(id, s.try_clone()?);
    }
    let gone = Gone(Arc::clone(sh), id);
    // Dropping `gone`, also when no thread starts, gives the place back.
    thread::Builder::new()
        .name("add-books-phone".into())
        .stack_size(1 << 20)
        .spawn(move || {
            answer(&s, &gone.0);
            drop(s);
            drop(gone);
        })?;
    Ok(())
}

struct Gone(Arc<Shared>, u64);

impl Drop for Gone {
    fn drop(&mut self) {
        lock(&self.0.open).remove(&self.1);
        self.0.wake();
    }
}

const JSON: &str = "application/json";
const TEXT: &str = "text/plain; charset=utf-8";

fn answer(s: &TcpStream, sh: &Shared) {
    let mut req = match http::read_head(s, &sh.times) {
        Ok(r) => r,
        Err(Some(status)) => return http::reply(s, status, TEXT, "", ""),
        Err(None) => return,
    };
    let mut body = http::Body::new(s, &mut req, sh.times);
    let no = |status| http::reply(s, status, TEXT, "", "");
    // Another name for our address means a web site is trying to reach us
    // through the phone's browser.
    let host = sh.addr.to_string();
    if req.header("host") != Some(host.as_str()) {
        no(421);
        return body.drain(CHUNK as u64);
    }
    let known = req
        .cookies("folio")
        .fold(false, |ok, c| ok | same(c, &sh.secrets.pass));
    let own = req
        .header("origin")
        .is_none_or(|o| o.strip_prefix("http://") == Some(host.as_str()));
    if let Some(file) = &sh.out {
        return out::answer(s, sh, file, &req, &mut body, (known, own));
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => {
            let by_key = matches!(req.param("k"), Ok(Some(k)) if same(&k, &sh.secrets.key));
            // Strangers on the Wi-Fi must not keep the session open.
            if known || by_key {
                sh.active();
            }
            page(s, sh, PAGE, known || by_key, by_key);
        }
        ("POST", "/api/code") if own => code(s, sh, &req, &mut body),
        ("GET", "/api/shelves" | "/api/alive") | ("PUT", "/api/book") if !known || !own => {
            no(403);
            body.drain(CHUNK as u64);
        }
        ("GET", "/api/alive") => no(204),
        ("GET", "/api/shelves") => {
            sh.active();
            let list = serde_json::json!({ "shelves": disk::shelves(&sh.books) });
            http::reply(s, 200, JSON, "", &list.to_string());
        }
        ("PUT", "/api/book") => book(s, sh, &req, &mut body),
        (_, "/" | "/api/code" | "/api/shelves" | "/api/alive" | "/api/book") => {
            no(if own { 405 } else { 403 });
            body.drain(CHUNK as u64);
        }
        _ => {
            no(404);
            body.drain(CHUNK as u64);
        }
    }
}

fn cookie(sh: &Shared) -> String {
    format!(
        "Set-Cookie: folio={}; Path=/; HttpOnly; SameSite=Strict\r\n",
        sh.secrets.pass
    )
}

/// A phone page. Without the cookie, only its code form.
fn page(s: &TcpStream, sh: &Shared, text: &str, known: bool, by_key: bool) {
    let Ok(nonce) = token() else {
        return http::reply(s, 500, TEXT, "", "");
    };
    let mut html = String::with_capacity(text.len() + 256);
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--known-->") {
        let (inside, after) = after.split_once("<!--/known-->").unwrap_or((after, ""));
        html.push_str(before);
        if known {
            html.push_str(inside);
        }
        rest = after;
    }
    html.push_str(rest);
    let html = html
        .replace("<style>", &format!("<style nonce=\"{nonce}\">"))
        .replace("<script>", &format!("<script nonce=\"{nonce}\">"));
    let mut extra = format!(
        "Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; \
         style-src 'nonce-{nonce}'; connect-src 'self'; form-action 'self'; \
         base-uri 'none'; frame-ancestors 'none'\r\n"
    );
    if by_key {
        extra.push_str(&cookie(sh));
    }
    http::reply(s, 200, "text/html; charset=utf-8", &extra, &html);
}

/// The typed code, as the whole body.
fn code(s: &TcpStream, sh: &Shared, req: &http::Request, body: &mut http::Body) {
    let mut typed = String::new();
    if req.length().is_none_or(|n| n == 0 || n > 16) || body.read_to_string(&mut typed).is_err() {
        return http::reply(s, 400, TEXT, "", "");
    }
    // Held for the whole comparison: guesses sent at the same moment are
    // counted one by one.
    let mut wrong = lock(&sh.wrong);
    if *wrong >= MAX_WRONG_CODES {
        return http::reply(s, 403, TEXT, "", "");
    }
    if same(typed.trim(), &sh.secrets.code) {
        drop(wrong);
        sh.active();
        return http::reply(s, 204, TEXT, &cookie(sh), "");
    }
    *wrong += 1;
    let last = *wrong >= MAX_WRONG_CODES;
    drop(wrong);
    http::reply(s, 403, TEXT, "", "");
    if last {
        sh.close(reason::WRONG_CODES);
    }
}

/// Why an upload failed: the status for the page, the words for the tablet.
#[derive(Debug, Clone, Copy)]
struct Fail(u16, &'static str);

const KIND: Fail = Fail(415, reason::KIND);
const DAMAGED: Fail = Fail(422, reason::DAMAGED);
const TOO_BIG: Fail = Fail(413, reason::TOO_BIG);
const NO_SPACE: Fail = Fail(507, reason::NO_SPACE);
const SHELF: Fail = Fail(409, reason::SHELF);
const LOST: Fail = Fail(400, reason::LOST);
const NOT_SAVED: Fail = Fail(500, reason::NOT_SAVED);

fn disk_fail(e: io::Error) -> Fail {
    match e.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => NO_SPACE,
        _ => NOT_SAVED,
    }
}

/// Tells the tablet that an upload ended without a book, also when its
/// thread panics, and removes its file.
struct Upload<'a> {
    sh: &'a Shared,
    id: u64,
    name: String,
    part: PathBuf,
    why: Fail,
    done: bool,
}

impl Drop for Upload<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let _ = fs::remove_file(&self.part);
        self.sh.send(Event::Refused {
            id: self.id,
            name: std::mem::take(&mut self.name),
            reason: self.why.1.into(),
        });
    }
}

fn book(s: &TcpStream, sh: &Shared, req: &http::Request, body: &mut http::Body) {
    sh.active();
    let Some(size) = req.length() else {
        return http::reply(s, 411, TEXT, "", "");
    };
    let raw = match req.param("name") {
        Ok(Some(n)) => n,
        _ => {
            http::reply(s, 400, TEXT, "", "");
            return body.drain(CHUNK as u64);
        }
    };
    let id = sh.next.fetch_add(1, Ordering::SeqCst);
    let mut up = Upload {
        sh,
        id,
        name: names::for_display(&raw),
        // The key part keeps a late thread of an older session away.
        part: sh.tmp.join(format!("{}-{id}.part", &sh.secrets.pass[..8])),
        why: NOT_SAVED,
        done: false,
    };
    match receive(&mut up, req, body, &raw, size) {
        Ok(answer) => http::reply(s, 200, JSON, "", &answer),
        Err(why) => {
            up.why = why;
            drop(up);
            http::reply(s, why.0, TEXT, "", why.1);
            if why.0 != LOST.0 {
                body.drain(MAX_BOOK_BYTES);
            }
        }
    }
}

fn receive(
    up: &mut Upload,
    req: &http::Request,
    body: &mut http::Body,
    raw: &str,
    size: u64,
) -> Result<String, Fail> {
    let sh = up.sh;
    let name = names::clean_file(raw).ok_or(KIND)?;
    let kind = names::kind_of(&name).ok_or(KIND)?;
    up.name.clone_from(&name);
    let asked = req.param("shelf").map_err(|()| SHELF)?.unwrap_or_default();
    disk::find_shelf(&sh.books, &asked).ok_or(SHELF)?;
    let most = match kind {
        Kind::Text => MAX_TEXT_BYTES,
        Kind::Epub | Kind::Pdf => MAX_BOOK_BYTES,
    };
    if size > most {
        return Err(TOO_BIG);
    }
    if size == 0 {
        return Err(DAMAGED);
    }
    let room = |more: u64| match (sh.free)(&sh.tmp) {
        Ok(free) if free >= more + RESERVE_BYTES => Ok(()),
        Ok(_) => Err(NO_SPACE),
        Err(_) => Err(NOT_SAVED),
    };
    room(size)?;

    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&up.part)
        .map_err(disk_fail)?;
    if sh.stopped() {
        return Err(LOST);
    }
    write_body(up, body, &file, size, &room)?;
    file.sync_all().map_err(disk_fail)?;
    drop(file);
    check::check(&up.part, kind, &|| sh.stopped()).map_err(|bad| match bad {
        check::Bad::Kind => KIND,
        check::Bad::Damaged => DAMAGED,
        check::Bad::TooBig => TOO_BIG,
        check::Bad::Stopped => LOST,
    })?;

    // The page repeats an upload when the answer to it got lost.
    let tag = req.param("id").ok().flatten().unwrap_or_default();
    let mut done = lock(&sh.placing);
    if sh.stopped() {
        return Err(LOST);
    }
    if let Some((_, answer)) = done.iter().find(|(t, _)| !tag.is_empty() && *t == tag) {
        let answer = answer.clone();
        let _ = fs::remove_file(&up.part);
        up.done = true;
        // The book is on the list already; this row was a second try.
        let v: serde_json::Value = serde_json::from_str(&answer).unwrap_or_default();
        let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        sh.send(arrived(up.id, &text("shelf"), &text("file")));
        return Ok(answer);
    }
    let place = disk::find_shelf(&sh.books, &asked).ok_or(SHELF)?;
    if place.new {
        fs::create_dir(&place.dir).map_err(disk_fail)?;
    }
    let file = disk::put(&up.part, &place.dir, &name).map_err(|e| {
        if place.new {
            let _ = fs::remove_dir(&place.dir);
        }
        disk_fail(e)
    })?;
    up.done = true;
    let answer = serde_json::json!({
        "name": names::stem(&file),
        "renamed": file != name,
        "shelf": place.shelf,
        "file": file,
    })
    .to_string();
    if !tag.is_empty() && tag.len() <= 64 {
        if done.len() >= REMEMBERED {
            done.pop_front();
        }
        done.push_back((tag, answer.clone()));
    }
    sh.send(arrived(up.id, &place.shelf, &file));
    drop(done);
    disk::sync_dir(&place.dir);
    if place.new {
        disk::sync_dir(&sh.books);
    }
    Ok(answer)
}

fn arrived(id: u64, shelf: &str, file: &str) -> Event {
    Event::Arrived {
        id,
        rel: if shelf.is_empty() {
            file.to_string()
        } else {
            format!("{shelf}/{file}")
        },
        shelf: (!shelf.is_empty()).then(|| shelf.to_string()),
    }
}

fn write_body(
    up: &Upload,
    body: &mut http::Body,
    mut file: &File,
    size: u64,
    room: &dyn Fn(u64) -> Result<(), Fail>,
) -> Result<(), Fail> {
    let progress = |percent| {
        up.sh.send(Event::Progress {
            id: up.id,
            name: up.name.clone(),
            percent,
        });
    };
    progress(0);
    let mut buf = vec![0u8; CHUNK];
    let (mut got, mut synced, mut told) = (0u64, 0u64, 0u8);
    loop {
        let n = body.read(&mut buf).map_err(|_| LOST)?;
        if n == 0 {
            return Ok(());
        }
        if up.sh.stopped() {
            return Err(LOST);
        }
        file.write_all(&buf[..n]).map_err(disk_fail)?;
        up.sh.active();
        got += n as u64;
        if got - synced >= SYNC_EVERY {
            file.sync_data().map_err(disk_fail)?;
            synced = got;
            room(size - got)?;
        }
        let tenth = (got * 10 / size) as u8;
        if tenth > told {
            told = tenth;
            progress(tenth * 10);
        }
    }
}

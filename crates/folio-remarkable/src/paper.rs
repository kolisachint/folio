//! The newspaper (`newspaper/` in the repo): one PDF in `books/` that a
//! computer on the same Wi-Fi makes and gives away. Here is only the errand:
//! find the computer, ask, take the file, put it in place of the old one.
//! When to go, and the radio, are the app's (`app/paper.rs`).
//!
//! `paper.json`, beside `books/`, names the file and the computer. It is
//! written over USB by `newspaper/refresh`; without it there is no newspaper.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// What is asked of everyone on the network, and how the answer begins.
const CALL: &[u8] = b"folio-paper?";
const ANSWER: &[u8] = b"folio-paper!";
/// The computer is called this often, and given up after [`CALLS`].
const CALL_EVERY: Duration = Duration::from_millis(600);
const CALLS: u32 = 2;
const CONNECT: Duration = Duration::from_secs(3);
/// A neighbour that takes longer to answer is not at home.
const KNOCK: Duration = Duration::from_millis(700);
const KNOCKERS: u8 = 32;
/// The whole errand. The computer may gather the news first.
pub const ERRAND: Duration = Duration::from_secs(120);
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_HEAD: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Conf {
    /// The name in `books/`.
    pub file: String,
    pub token: String,
    pub port: u16,
    /// Where the computer was last.
    pub host: Option<Ipv4Addr>,
}

impl Conf {
    pub fn load(root: &Path) -> Option<Conf> {
        let c: Conf = serde_json::from_slice(&fs::read(root.join("paper.json")).ok()?).ok()?;
        let plain =
            |s: &str| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\0', '\n']);
        let token = !c.token.is_empty() && c.token.bytes().all(|b| b.is_ascii_alphanumeric());
        (plain(&c.file) && c.file.ends_with(".pdf") && token && c.port != 0).then_some(c)
    }
}

/// `state/paper.json`: what came of the errands so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The day, as year * 10000 + month * 100 + day, of the last good one.
    pub day: i64,
    /// Seconds since 1970 of the last one of its own accord.
    pub tried: i64,
    pub tag: String,
    /// Where the computer was found last.
    pub host: Option<Ipv4Addr>,
    /// The size of text the owner reads it in, counted from the smallest.
    pub size: Option<usize>,
}

impl Kept {
    fn path(root: &Path) -> PathBuf {
        root.join("state").join("paper.json")
    }
    pub fn load(root: &Path) -> Kept {
        let read = fs::read(Kept::path(root)).ok();
        read.and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub fn save(&self, root: &Path) {
        let to = Kept::path(root);
        let part = to.with_extension("json.part");
        let done = serde_json::to_vec(self)
            .map_err(io::Error::other)
            .and_then(|b| fs::write(&part, b))
            .and_then(|()| fs::rename(&part, &to));
        if let Err(e) = done {
            eprintln!("folio-remarkable: paper: {e}");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A new paper is in `books/`; its tag, and where it came from.
    New(String, Option<Ipv4Addr>),
    /// The one that is there is the newest.
    Same,
    /// Nobody answered.
    NoComputer,
    Failed(String),
}

/// An errand under way on its own thread. Dropped, it stops by itself and
/// leaves the old paper.
pub struct Errand {
    stop: Arc<AtomicBool>,
    done: Receiver<Outcome>,
}

impl Drop for Errand {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Errand {
    /// `now`: the owner asks, so the news is to be gathered afresh. `own` is
    /// the tablet's address.
    pub fn start(
        root: &Path,
        conf: &Conf,
        kept: &Kept,
        own: Option<Ipv4Addr>,
        now: bool,
    ) -> io::Result<Errand> {
        let stop = Arc::new(AtomicBool::new(false));
        let (to, done) = channel();
        let (root, conf, kept) = (root.to_path_buf(), conf.clone(), kept.clone());
        let stopped = stop.clone();
        std::thread::Builder::new()
            .name("paper".into())
            .spawn(move || {
                let run = Run {
                    root: &root,
                    conf: &conf,
                    kept: &kept,
                    own,
                    stop: &stopped,
                    until: Instant::now() + ERRAND,
                };
                let _ = to.send(run.go(now));
            })?;
        Ok(Errand { stop, done })
    }

    pub fn poll(&self) -> Option<Outcome> {
        match self.done.try_recv() {
            Ok(o) => Some(o),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome::Failed("the errand broke off".into())),
        }
    }
}

/// Where a paper lies until all of it is here.
fn part(root: &Path) -> PathBuf {
    root.join("state").join("paper.part")
}

/// Takes away what a crash or an empty battery left.
pub fn tidy(root: &Path) {
    let _ = fs::remove_file(part(root));
}

struct Run<'a> {
    root: &'a Path,
    conf: &'a Conf,
    kept: &'a Kept,
    own: Option<Ipv4Addr>,
    stop: &'a AtomicBool,
    until: Instant,
}

impl Run<'_> {
    /// The last place first, then a call to everyone, then door to door: a
    /// computer may not hear the call, and its address changes.
    fn go(&self, now: bool) -> Outcome {
        let mut last = Outcome::NoComputer;
        let mut known = vec![];
        for host in self.kept.host.into_iter().chain(self.conf.host) {
            if !known.contains(&host) {
                known.push(host);
                if let Some(s) = self.knock(host, CONNECT) {
                    last = self.ask(s, now);
                    if !matches!(last, Outcome::Failed(_)) {
                        return last;
                    }
                }
            }
        }
        let called = self.call().and_then(|h| self.knock(h, CONNECT));
        for s in called.into_iter().chain(self.door_to_door()) {
            last = self.ask(s, now);
            if !matches!(last, Outcome::Failed(_)) {
                break;
            }
        }
        last
    }

    fn knock(&self, host: Ipv4Addr, wait: Duration) -> Option<TcpStream> {
        self.check().ok()?;
        TcpStream::connect_timeout(&SocketAddr::from((host, self.conf.port)), wait).ok()
    }

    /// Everyone among the 254 nearest addresses who opens. Runs only if it is
    /// asked for something, which is when nothing else has worked.
    fn door_to_door(&self) -> impl Iterator<Item = TcpStream> + '_ {
        let own = self.own.filter(Ipv4Addr::is_private);
        own.into_iter().flat_map(move |own| {
            let [a, b, c, me] = own.octets();
            std::thread::scope(|scope| {
                let walks: Vec<_> = (0..KNOCKERS)
                    .map(|k| {
                        scope.spawn(move || {
                            (1..255u8)
                                .filter(|d| d % KNOCKERS == k && *d != me)
                                .filter_map(|d| self.knock(Ipv4Addr::new(a, b, c, d), KNOCK))
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                walks
                    .into_iter()
                    .flat_map(|w| w.join().unwrap_or_default())
                    .collect::<Vec<_>>()
            })
        })
    }

    fn ask(&self, s: TcpStream, now: bool) -> Outcome {
        let part = part(self.root);
        let got = self.fetch(s, now, &part);
        if !matches!(got, Ok(Outcome::New(..))) {
            let _ = fs::remove_file(&part);
        }
        got.unwrap_or_else(|e| Outcome::Failed(e.to_string()))
    }

    fn check(&self) -> io::Result<()> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(io::Error::other("stopped"));
        }
        if Instant::now() >= self.until {
            return Err(io::Error::other("it took too long"));
        }
        Ok(())
    }

    fn call(&self) -> Option<Ipv4Addr> {
        let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
        s.set_broadcast(true).ok()?;
        s.set_read_timeout(Some(CALL_EVERY)).ok()?;
        for _ in 0..CALLS {
            self.check().ok()?;
            let _ = s.send_to(CALL, (Ipv4Addr::BROADCAST, self.conf.port));
            let mut b = [0; 64];
            let since = Instant::now();
            while since.elapsed() < CALL_EVERY {
                match s.recv_from(&mut b) {
                    Ok((n, from)) if b[..n].starts_with(ANSWER) => match from.ip() {
                        IpAddr::V4(ip) => return Some(ip),
                        IpAddr::V6(_) => {}
                    },
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        }
        None
    }

    /// Reads what is there, looking at the clock and `stop` every second.
    fn read(&self, s: &mut TcpStream, b: &mut [u8]) -> io::Result<usize> {
        loop {
            self.check()?;
            match s.read(b) {
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                r => return r,
            }
        }
    }

    fn fetch(&self, mut s: TcpStream, now: bool, part: &Path) -> io::Result<Outcome> {
        let bad = |why: &str| io::Error::other(why.to_string());
        s.set_read_timeout(Some(Duration::from_secs(1)))?;
        s.set_write_timeout(Some(CONNECT))?;
        let ask = if now { "?now" } else { "" };
        let (token, tag) = (&self.conf.token, &self.kept.tag);
        let host = match s.peer_addr()?.ip() {
            IpAddr::V4(ip) => Some(ip),
            IpAddr::V6(_) => None,
        };
        // In one piece: `write!` on the socket would send it in many.
        let request = format!("GET /{token}{ask} HTTP/1.0\r\nIf-None-Match: {tag}\r\n\r\n");
        s.write_all(request.as_bytes())?;

        let mut head = Vec::new();
        let mut b = vec![0; 64 * 1024];
        let body = loop {
            let n = self.read(&mut s, &mut b)?;
            head.extend(&b[..n]);
            if let Some(i) = head.windows(4).position(|w| w == b"\r\n\r\n") {
                break head.split_off(i + 4);
            }
            if n == 0 || head.len() > MAX_HEAD {
                return Err(bad("no proper answer"));
            }
        };
        let head = String::from_utf8_lossy(&head).into_owned();
        let field = |name: &str| {
            head.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
            })
        };
        match head.split_whitespace().nth(1) {
            Some("200") => {}
            Some("304") => return Ok(Outcome::Same),
            code => {
                return Err(bad(&format!(
                    "the computer said {}",
                    code.unwrap_or("nothing")
                )))
            }
        }
        let size: u64 = field("Content-Length")
            .and_then(|v| v.parse().ok())
            .filter(|n| (1..=MAX_BYTES).contains(n))
            .ok_or_else(|| bad("no proper size"))?;
        let tag = field("ETag").unwrap_or_default();
        if tag.len() > 100 || !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(bad("no proper tag"));
        }

        if !body.starts_with(b"%PDF-") && body.len() >= 5 {
            return Err(bad("not a PDF"));
        }
        let mut f = File::create(part)?;
        let mut have = body.len() as u64;
        f.write_all(&body)?;
        while have < size {
            let n = self.read(&mut s, &mut b)?;
            if n == 0 {
                return Err(bad("it broke off"));
            }
            have += n as u64;
            if have > size {
                break;
            }
            f.write_all(&b[..n])?;
        }
        if have != size {
            return Err(bad("more than was announced"));
        }
        f.sync_all()?;
        drop(f);
        // A file that does not open never takes the place of one that does.
        folio_pdf::Pdf::open(part).map_err(|e| bad(&e.to_string()))?;
        self.check()?;
        fs::rename(part, self.root.join("books").join(&self.conf.file))?;
        Ok(Outcome::New(tag, host))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::net::TcpListener;
    use tempfile::tempdir;

    /// A computer that answers calls on a free port and gives every visitor
    /// `reply`. It lives as long as the test.
    pub(crate) fn computer(root: &Path, reply: Vec<u8>, hold: Duration) -> Conf {
        fs::create_dir_all(root.join("state")).unwrap();
        fs::create_dir_all(root.join("books")).unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = tcp.local_addr().unwrap().port();
        let udp = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        std::thread::spawn(move || {
            let mut b = [0; 64];
            while let Ok((n, from)) = udp.recv_from(&mut b) {
                if &b[..n] == CALL {
                    let _ = udp.send_to(ANSWER, from);
                }
            }
        });
        std::thread::spawn(move || {
            for s in tcp.incoming() {
                let mut s = s.unwrap();
                let mut b = [0; 1024];
                let _ = s.read(&mut b);
                std::thread::sleep(hold);
                let _ = s.write_all(&reply);
            }
        });
        let conf =
            format!(r#"{{"file":"News.pdf","token":"abc1","port":{port},"host":"127.0.0.1"}}"#);
        fs::write(root.join("paper.json"), conf).unwrap();
        Conf::load(root).unwrap()
    }

    pub(crate) fn ok(body: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\nETag: t2\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend(body);
        r
    }

    fn outcome(root: &Path, c: &Conf) -> Outcome {
        let e = Errand::start(root, c, &Kept::default(), None, true).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(o) = e.poll() {
                return o;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_new_paper_takes_the_place_of_the_old_one() {
        let d = tempdir().unwrap();
        let pdf = crate::pdf_reader::full_pdf(2);
        let c = computer(d.path(), ok(&pdf), Duration::ZERO);
        let at = d.path().join("books/News.pdf");
        fs::write(&at, "old").unwrap();
        assert_eq!(
            outcome(d.path(), &c),
            Outcome::New("t2".into(), Some(Ipv4Addr::LOCALHOST))
        );
        assert_eq!(fs::read(&at).unwrap(), pdf);
        assert!(!part(d.path()).exists());
    }

    #[test]
    fn whatever_goes_wrong_the_old_paper_stays() {
        let pdf = crate::pdf_reader::full_pdf(2);
        let mut short = ok(&pdf);
        short.truncate(short.len() - 100);
        let mut long = ok(&pdf);
        long.extend(b"more");
        let replies: [(&str, Vec<u8>); 7] = [
            ("cut off", short),
            ("too long", long),
            ("no PDF", ok(b"<html>log in to this Wi-Fi</html>")),
            ("a broken PDF", ok(b"%PDF-1.7 and then nothing of use")),
            ("refused", b"HTTP/1.0 404 No\r\n\r\n".to_vec()),
            ("no size", b"HTTP/1.0 200 OK\r\n\r\n%PDF-1.7".to_vec()),
            ("nothing", Vec::new()),
        ];
        for (what, reply) in replies {
            let d = tempdir().unwrap();
            let c = computer(d.path(), reply, Duration::ZERO);
            let at = d.path().join("books/News.pdf");
            fs::write(&at, "old").unwrap();
            let o = outcome(d.path(), &c);
            assert!(matches!(o, Outcome::Failed(_)), "{what}: {o:?}");
            assert_eq!(fs::read(&at).unwrap(), b"old", "{what}");
            assert!(!part(d.path()).exists(), "{what}");
        }
    }

    #[test]
    fn the_same_paper_is_not_sent_again() {
        let d = tempdir().unwrap();
        let c = computer(
            d.path(),
            b"HTTP/1.0 304 Same\r\n\r\n".to_vec(),
            Duration::ZERO,
        );
        assert_eq!(outcome(d.path(), &c), Outcome::Same);
    }

    #[test]
    fn nobody_there_and_a_stopped_errand_end() {
        let d = tempdir().unwrap();
        let mut c = computer(d.path(), Vec::new(), Duration::ZERO);
        c.port = 9; // nobody
        assert_eq!(outcome(d.path(), &c), Outcome::NoComputer);
        let slow = tempdir().unwrap();
        let pdf = crate::pdf_reader::full_pdf(2);
        let c = computer(slow.path(), ok(&pdf), Duration::from_millis(1500));
        let e = Errand::start(slow.path(), &c, &Kept::default(), None, false).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        drop(e);
        std::thread::sleep(Duration::from_millis(3000));
        assert!(!slow.path().join("books/News.pdf").exists());
        assert!(!part(slow.path()).exists());
    }

    #[test]
    fn a_computer_with_a_new_address_is_found_from_the_last_place() {
        let d = tempdir().unwrap();
        let mut c = computer(
            d.path(),
            ok(&crate::pdf_reader::full_pdf(2)),
            Duration::ZERO,
        );
        // What came over USB is old; where it was found last is not.
        c.host = Some(Ipv4Addr::new(127, 0, 0, 77));
        let kept = Kept {
            host: Some(Ipv4Addr::LOCALHOST),
            ..Kept::default()
        };
        kept.save(d.path());
        assert_eq!(Kept::load(d.path()), kept);
        let e = Errand::start(d.path(), &c, &kept, None, true).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while e.poll().is_none() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(d.path().join("books/News.pdf").exists());
    }

    #[test]
    fn a_strange_paper_json_is_no_newspaper() {
        let d = tempdir().unwrap();
        assert_eq!(Conf::load(d.path()), None);
        for bad in [
            "{",
            r#"{"file":"../state/x.pdf","token":"a","port":1,"host":null}"#,
            r#"{"file":"x.epub","token":"a","port":1,"host":null}"#,
            r#"{"file":"x.pdf","token":"a b\r\n","port":1,"host":null}"#,
            r#"{"file":"x.pdf","token":"a","port":0,"host":null}"#,
        ] {
            fs::write(d.path().join("paper.json"), bad).unwrap();
            assert_eq!(Conf::load(d.path()), None, "{bad}");
        }
    }
}

//! The whole flow over real sockets on 127.0.0.1.

use super::*;
use std::io::Cursor;
use zip::write::{SimpleFileOptions, ZipWriter};

const LONG: Duration = Duration::from_secs(10);

struct Fx {
    dir: tempfile::TempDir,
    s: Option<Session>,
    web: Web,
    seen: Vec<Event>,
}

/// The phone's side. Can be used from several threads.
struct Web {
    addr: String,
    cookie: String,
    wrong: String,
}

impl std::ops::Deref for Fx {
    type Target = Web;
    fn deref(&self) -> &Web {
        &self.web
    }
}

fn plenty(_: &Path) -> io::Result<u64> {
    Ok(10 << 30)
}

fn fx() -> Fx {
    fx_with(plenty, http::Times::default())
}

fn fx_with(free: Free, times: http::Times) -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let s = start_with(cfg(dir.path()), free, times).unwrap();
    let right: u32 = s.code().parse().unwrap();
    Fx {
        web: Web {
            addr: s.address(),
            cookie: format!("Cookie: folio={}\r\n", s.shared.secrets.pass),
            wrong: format!("{:04}", (right + 1) % 10_000),
        },
        s: Some(s),
        dir,
        seen: Vec::new(),
    }
}

fn cfg(root: &Path) -> Config {
    Config {
        root: root.to_path_buf(),
        addr: Ipv4Addr::LOCALHOST,
        port: 0,
        out: None,
    }
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| format!("%{b:02X}")).collect()
}

fn status(answer: &str) -> u16 {
    answer
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

impl Web {
    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(&self.addr).unwrap();
        s.set_read_timeout(Some(LONG)).unwrap();
        s
    }

    fn raw(&self, head: &str, body: &[u8]) -> String {
        let mut s = self.connect();
        s.write_all(head.as_bytes()).unwrap();
        let _ = s.write_all(body);
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    /// A request with the right Host; `extra` is more header lines.
    fn ask(&self, line: &str, extra: &str, body: &[u8]) -> String {
        let head = format!(
            "{line} HTTP/1.1\r\nHost: {}\r\n{extra}Content-Length: {}\r\n\r\n",
            self.addr,
            body.len()
        );
        self.raw(&head, body)
    }

    fn put(&self, name: &str, shelf: &str, body: &[u8]) -> String {
        let line = format!("PUT /api/book?name={}&shelf={}", enc(name), enc(shelf));
        self.ask(&line, &self.cookie, body)
    }

    fn code(&self, code: &str) -> String {
        self.ask("POST /api/code", "", code.as_bytes())
    }

    fn wrong_code(&self) -> String {
        self.code(&self.wrong)
    }
}

impl Fx {
    fn books(&self) -> PathBuf {
        self.dir.path().join("books")
    }

    /// Waits for the first event that `f` accepts.
    fn until(&mut self, f: impl Fn(&Event) -> bool) -> Event {
        let end = Instant::now() + LONG;
        loop {
            self.seen.extend(self.s.as_mut().unwrap().poll());
            if let Some(e) = self.seen.iter().find(|e| f(e)) {
                return e.clone();
            }
            assert!(Instant::now() < end, "events: {:?}", self.seen);
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn refusal(&mut self) -> String {
        match self.until(|e| matches!(e, Event::Refused { .. })) {
            Event::Refused { reason, .. } => reason,
            _ => unreachable!(),
        }
    }

    /// All paths under `books/` and `tmp/`.
    fn files(&self) -> Vec<String> {
        fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                out.push(p.strip_prefix(root).unwrap().display().to_string());
                if p.is_dir() && !p.is_symlink() {
                    walk(root, &p, out);
                }
            }
        }
        let mut out = Vec::new();
        for d in ["books", "tmp"] {
            walk(self.dir.path(), &self.dir.path().join(d), &mut out);
        }
        out.sort();
        out
    }
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in files {
        w.start_file(*name, SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

const CONTAINER: &[u8] = br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#;
const OPF: &[u8] = br#"<package><metadata><title>T</title></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#;

fn epub(more: &[(&str, &[u8])]) -> Vec<u8> {
    let mut files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", CONTAINER),
        ("c.opf", OPF),
        ("a.xhtml", b"<html><body><p>Hi</p></body></html>"),
    ];
    files.extend(more);
    zip_of(&files)
}

#[test]
fn from_qr_code_to_book_on_a_new_shelf() {
    let mut fx = fx();
    let url = fx.s.as_ref().unwrap().url();
    let key = url.rsplit("/?k=").next().unwrap().to_string();
    assert_eq!(url, format!("http://{}/?k={key}", fx.addr));
    assert_eq!(key.len(), 22);

    let page = fx.ask(&format!("GET /?k={key}"), "", b"");
    assert_eq!(status(&page), 200);
    assert!(page.contains("HttpOnly; SameSite=Strict"));
    assert!(page.contains("id=\"files\""));
    let cookie = page
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .unwrap();
    assert!(!cookie.contains(&key));
    let cookie = format!("Cookie: a=b; {}\r\n", cookie.split(';').next().unwrap());
    fx.until(|e| *e == Event::Active);

    let book = epub(&[]);
    let line = format!(
        "PUT /api/book?name={}&shelf={}",
        enc("श्यामची आई.epub"),
        enc("मराठी")
    );
    let a = fx.ask(&line, &cookie, &book);
    assert_eq!(status(&a), 200, "{a}");
    assert!(a.contains("\"name\":\"श्यामची आई\"") && a.contains("\"renamed\":false"));
    let e = fx.until(|e| matches!(e, Event::Arrived { .. }));
    let Event::Arrived { id, rel, shelf } = e else {
        unreachable!()
    };
    assert_eq!(rel, "मराठी/श्यामची आई.epub");
    assert_eq!(shelf.as_deref(), Some("मराठी"));
    assert_eq!(fs::read(fx.books().join(&rel)).unwrap(), book);
    assert!(fx.seen.contains(&Event::Progress {
        id,
        name: "श्यामची आई.epub".into(),
        percent: 100
    }));
    let list = fx.ask("GET /api/shelves", &cookie, b"");
    assert!(list.ends_with("{\"shelves\":[\"मराठी\"]}"), "{list}");
    assert_eq!(fx.files().len(), 2, "{:?}", fx.files());
}

#[test]
fn secrets_are_new_each_time() {
    let (a, b) = (fx(), fx());
    let (a, b) = (a.s.as_ref().unwrap(), b.s.as_ref().unwrap());
    assert_ne!(a.url().split("k=").nth(1), b.url().split("k=").nth(1));
    assert_ne!(a.shared.secrets.pass, b.shared.secrets.pass);
    assert_ne!(a.shared.secrets.pass, a.shared.secrets.key);
    assert!(a.code().len() == 4 && a.code().bytes().all(|c| c.is_ascii_digit()));
    assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
}

#[test]
fn without_the_cookie_only_the_code_form() {
    let fx = fx();
    for (line, extra) in [
        ("GET /", ""),
        ("GET /?k=AAAAAAAAAAAAAAAAAAAAAA", ""),
        ("GET /", "Cookie: folio=AAAAAAAAAAAAAAAAAAAAAA\r\n"),
    ] {
        let page = fx.ask(line, extra, b"");
        assert_eq!(status(&page), 200);
        assert!(page.contains("id=\"code\"") && !page.contains("id=\"files\""));
        assert!(!page.contains("Set-Cookie") && !page.contains("/api/book?name="));
    }
    for line in [
        "GET /api/shelves",
        "GET /api/alive",
        "PUT /api/book?name=a.txt",
    ] {
        assert_eq!(status(&fx.ask(line, "", b"hello")), 403, "{line}");
    }
    assert!(fx.files().is_empty());

    let ok = fx.code(&fx.s.as_ref().unwrap().code());
    assert_eq!(status(&ok), 204);
    assert!(ok.contains(&fx.s.as_ref().unwrap().shared.secrets.pass));
    assert_eq!(status(&fx.ask("GET /api/alive", &fx.cookie, b"")), 204);
}

#[test]
fn strangers_do_not_keep_the_session_open() {
    let mut fx = fx();
    let cookie = fx.cookie.clone();
    let code = fx.s.as_ref().unwrap().code();
    let key = fx.s.as_ref().unwrap().shared.secrets.key.clone();
    fx.ask("GET /", "", b"");
    fx.ask("GET /?k=AAAAAAAAAAAAAAAAAAAAAA", "", b"");
    fx.wrong_code();
    assert!(!fx.s.as_mut().unwrap().poll().contains(&Event::Active));

    fx.code(&code);
    assert!(fx.s.as_mut().unwrap().poll().contains(&Event::Active));
    fx.ask("GET /", &cookie, b"");
    assert!(fx.s.as_mut().unwrap().poll().contains(&Event::Active));
    fx.ask(&format!("GET /?k={key}"), "", b"");
    assert!(fx.s.as_mut().unwrap().poll().contains(&Event::Active));
}

#[test]
fn five_wrong_codes_close_the_session() {
    let mut fx = fx();
    // At the same moment from several clients: still counted one by one.
    let web = &fx.web;
    let codes: Vec<u16> = thread::scope(|t| {
        let all: Vec<_> = (0..4)
            .map(|_| t.spawn(|| status(&web.wrong_code())))
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(codes, [403; 4]);
    let good = fx.s.as_ref().unwrap().code();
    assert_eq!(status(&fx.code(&good)), 204, "a right code still works");
    assert_eq!(
        status(&fx.wrong_code()),
        403,
        "and does not reset the count"
    );
    let e = fx.until(|e| matches!(e, Event::Closed { .. }));
    assert_eq!(
        e,
        Event::Closed {
            reason: reason::WRONG_CODES.into()
        }
    );
    fx.until(|_| true);
    let end = Instant::now() + LONG;
    while TcpStream::connect(&fx.addr).is_ok() {
        assert!(Instant::now() < end, "still listening");
        thread::sleep(Duration::from_millis(5));
    }
    fx.seen.clear();
    assert!(fx.s.as_mut().unwrap().poll().is_empty(), "closed once");
}

#[test]
fn other_hosts_and_sites_are_refused() {
    let fx = fx();
    let good = fx.s.as_ref().unwrap().code();
    for host in ["", "Host: evil.example\r\n", "Host: 127.0.0.1\r\n"] {
        let head = format!(
            "PUT /api/book?name=a.txt HTTP/1.1\r\n{host}{}Content-Length: 2\r\n\r\n",
            fx.cookie
        );
        assert_eq!(status(&fx.raw(&head, b"hi")), 421, "{host:?}");
        let head = format!("GET / HTTP/1.1\r\n{host}\r\n");
        assert_eq!(status(&fx.raw(&head, b"")), 421, "{host:?}");
    }
    let from = |o: &str| format!("Origin: {o}\r\n{}", fx.cookie);
    for o in ["http://evil.example", "null", "https://evil.example"] {
        let a = fx.ask("PUT /api/book?name=a.txt", &from(o), b"hi");
        assert_eq!(status(&a), 403);
        // Neither can another site use up the five tries.
        for _ in 0..6 {
            assert_eq!(status(&fx.ask("POST /api/code", &from(o), b"xxxx")), 403);
        }
    }
    assert!(fx.files().is_empty());
    let own = from(&format!("http://{}", fx.addr));
    assert_eq!(
        status(&fx.ask("POST /api/code", &own, good.as_bytes())),
        204
    );
    let a = fx.ask("PUT /api/book?name=a.txt", &own, b"hi");
    assert_eq!(status(&a), 200);
}

#[test]
fn every_answer_has_the_safety_headers() {
    let fx = fx();
    for (line, extra) in [
        ("GET /", ""),
        ("GET /api/shelves", fx.cookie.as_str()),
        ("GET /nothing", ""),
        ("PUT /api/book", ""),
        ("OPTIONS /api/book", ""),
    ] {
        let a = fx.ask(line, extra, b"");
        for h in [
            "Content-Security-Policy: default-src 'none'",
            "frame-ancestors 'none'",
            "X-Content-Type-Options: nosniff",
            "X-Frame-Options: DENY",
            "Cache-Control: no-store",
        ] {
            assert!(a.contains(h), "{line}: {h}");
        }
        assert!(!a.to_lowercase().contains("access-control"), "{line}");
    }
    assert_eq!(status(&fx.ask("GET /../etc/passwd", "", b"")), 404);
    assert_eq!(status(&fx.ask("DELETE /api/book", &fx.cookie, b"")), 405);
}

#[test]
fn the_page_is_small_and_self_contained() {
    assert!(PAGE.len() < 25 * 1024);
    assert!(!PAGE.contains("innerHTML") && !PAGE.contains("FAKE"));
    assert!(!PAGE.contains("http://") && !PAGE.contains("https://"));
    assert!(!PAGE.contains("style=\""), "the page's own rules forbid it");
    let fx = fx();
    let a = fx.ask("GET /", &fx.cookie, b"");
    let nonce = a
        .split("'nonce-")
        .nth(1)
        .unwrap()
        .split('\'')
        .next()
        .unwrap();
    assert_eq!(a.matches("<script").count(), 2);
    assert_eq!(a.matches(&format!("<script nonce=\"{nonce}\">")).count(), 2);
    assert_eq!(a.matches(&format!("<style nonce=\"{nonce}\">")).count(), 1);
}

#[test]
fn bad_names_and_shelves_cannot_leave_books() {
    let mut fx = fx();
    let outside = fx.dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(fx.books().join("A/B/C/D")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.books().join("Link")).unwrap();
    fs::write(fx.books().join("file"), b"x").unwrap();
    let before = fx.files();
    for shelf in [
        "..",
        "../outside",
        "A/..",
        "A/../..",
        "/A",
        "A/",
        "A//B",
        ".hidden",
        "Link",
        "Link/x",
        "New/Deep",
        "A/New",
        "A/B/C/D",
        "file",
        "a\\b",
        "x\0y",
        "x\ny",
    ] {
        let a = fx.put("a.txt", shelf, b"hi");
        assert_eq!(status(&a), 409, "{shelf:?}");
    }
    assert_eq!(fx.refusal(), reason::SHELF);
    assert_eq!(fx.files(), before);
    assert!(fs::read_dir(&outside).unwrap().next().is_none());

    assert_eq!(status(&fx.put("../../../x.txt", "A/B/C", b"hi")), 200);
    assert!(fx.books().join("A/B/C/x.txt").exists());
    assert_eq!(status(&fx.put("..\\..\\.y.txt", "", b"hi")), 200);
    assert!(fx.books().join("y.txt").exists());
    // Same shelf in other letters: no second folder.
    assert_eq!(status(&fx.put("z.txt", "a", b"hi")), 200);
    assert!(fx.books().join("A/z.txt").exists());
    // Broken percent codes and names that are not UTF-8.
    let a = fx.ask("PUT /api/book?name=%FF.txt", &fx.cookie, b"hi");
    assert_eq!(status(&a), 400);
}

#[test]
fn shelves_are_listed_as_the_library_sees_them() {
    let fx = fx();
    for d in ["Hindi/Stories", "A/B/C/D", ".git", "__MACOSX", "Trip/img"] {
        fs::create_dir_all(fx.books().join(d)).unwrap();
    }
    fs::write(fx.books().join("Trip/guide.md"), b"# Trip").unwrap();
    fs::create_dir(fx.books().join("Notes")).unwrap();
    fs::write(fx.books().join("Notes/one.md"), b"# One").unwrap();
    assert_eq!(
        disk::shelves(&fx.books()),
        ["A", "A/B", "A/B/C", "Hindi", "Hindi/Stories", "Notes"]
    );
    assert_eq!(status(&fx.put("two.md", "Trip", b"# Two")), 409);
    assert_eq!(status(&fx.put("two.md", "Notes", b"# Two")), 200);
}

#[test]
fn a_taken_name_gets_a_number() {
    let fx = fx();
    assert_eq!(status(&fx.put("Heidi.txt", "", b"one")), 200);
    let a = fx.put("Heidi.txt", "", b"two");
    assert!(a.contains("\"name\":\"Heidi (2)\"") && a.contains("\"renamed\":true"));
    assert!(fx.put("HEIDI.txt", "", b"three").contains("HEIDI (3)"));
    assert_eq!(fs::read(fx.books().join("Heidi.txt")).unwrap(), b"one");
    assert_eq!(fs::read(fx.books().join("Heidi (2).txt")).unwrap(), b"two");
    // Several at once never share a name.
    thread::scope(|t| {
        for i in 0..8 {
            let web = &fx.web;
            t.spawn(move || assert_eq!(status(&web.put("same.txt", "New", &[b'a' + i])), 200));
        }
    });
    assert_eq!(fs::read_dir(fx.books().join("New")).unwrap().count(), 8);
}

#[test]
fn a_repeated_upload_is_stored_once() {
    let fx = fx();
    let line = "PUT /api/book?name=a.txt&shelf=&id=abc";
    let first = fx.ask(line, &fx.cookie, b"hi");
    assert_eq!(first, fx.ask(line, &fx.cookie, b"hi"));
    assert_eq!(fx.files(), ["books/a.txt"]);
}

#[test]
fn content_is_checked() {
    let mut fx = fx();
    let good = epub(&[]);
    let mut cut = good.clone();
    cut.truncate(good.len() / 2);
    let drm = epub(&[(
        "META-INF/encryption.xml",
        br#"<encryption><EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/><CipherData><CipherReference URI="a.xhtml"/></CipherData></EncryptedData></encryption>"#,
    )]);
    let plain = zip_of(&[("a.txt", b"x")]);
    for (name, body, want) in [
        ("a.exe", &b"MZ"[..], 415),
        ("noending", b"x", 415),
        (".epub", b"x", 415),
        ("a.epub", b"not a zip", 422),
        ("a.epub", &cut, 422),
        ("a.epub", &plain, 422),
        ("a.epub", &drm, 422),
        ("a.pdf", b"hello", 422),
        ("a.txt", b"", 422),
        ("a.txt", b"a\0b", 415),
        ("a.md", &good, 415),
    ] {
        assert_eq!(status(&fx.put(name, "Shelf", body)), want, "{name} {want}");
    }
    assert!(fx.files().is_empty(), "no file and no empty shelf");
    assert_eq!(fx.refusal(), reason::KIND);
    for (name, body) in [
        ("a.epub", &good[..]),
        ("a.pdf", b"%PDF-1.4\n"),
        ("a.txt", b"caf\xe9"),
        ("a.md", "# हिंदी\n".as_bytes()),
    ] {
        assert_eq!(status(&fx.put(name, "", body)), 200, "{name}");
    }
}

#[test]
fn zip_bombs_are_refused() {
    let mut fx = fx();
    let zeros = vec![0u8; 20 << 20];
    let bomb = epub(&[("big.xhtml", &zeros)]);
    assert!(bomb.len() < 100 << 10);
    assert_eq!(status(&fx.put("a.epub", "", &bomb)), 413);
    assert_eq!(fx.refusal(), reason::TOO_BIG);

    // A list of files far longer than the file: refused before it is read.
    let mut lie = epub(&[]);
    let at = lie.len() - 22;
    lie[at + 10..at + 12].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(status(&fx.put("a.epub", "", &lie)), 413);
    let mut lie = epub(&[]);
    lie[at + 12..at + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(status(&fx.put("a.epub", "", &lie)), 413);
    // Sizes that lie: the list claims little, the opener has its own limit.
    let mut big = CONTAINER.to_vec();
    big.resize(12 << 20, b' ');
    let mut lie = zip_of(&[("META-INF/container.xml", &big)]);
    let entry = lie.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    lie[entry + 24..entry + 28].copy_from_slice(&100u32.to_le_bytes());
    assert_ne!(status(&fx.put("a.epub", "", &lie)), 200);
    assert!(fx.files().is_empty());
}

#[test]
fn too_big_is_refused_before_it_is_read() {
    let mut fx = fx();
    for (name, size) in [
        ("a.txt", MAX_TEXT_BYTES + 1),
        ("a.epub", MAX_BOOK_BYTES + 1),
        ("a.pdf", u64::MAX),
    ] {
        let head = format!(
            "PUT /api/book?name={name} HTTP/1.1\r\nHost: {}\r\n{}Expect: 100-continue\r\nContent-Length: {size}\r\n\r\n",
            fx.addr, fx.cookie
        );
        let a = fx.raw(&head, b"");
        assert_eq!(status(&a), 413, "{name}");
    }
    assert_eq!(fx.refusal(), reason::TOO_BIG);
    let head = format!(
        "PUT /api/book?name=a.txt HTTP/1.1\r\nHost: {}\r\n{}\r\n",
        fx.addr, fx.cookie
    );
    assert_eq!(status(&fx.raw(&head, b"")), 411);
}

#[test]
fn a_full_tablet_is_said_so() {
    fn just_short(_: &Path) -> io::Result<u64> {
        Ok(RESERVE_BYTES + 4)
    }
    let mut fx = fx_with(just_short, http::Times::default());
    assert_eq!(status(&fx.put("a.txt", "New", b"12345")), 507);
    assert_eq!(fx.refusal(), reason::NO_SPACE);
    assert!(fx.files().is_empty());
    assert_eq!(status(&fx.put("a.txt", "", b"1234")), 200);
}

#[test]
fn space_is_read_again_while_writing() {
    use std::sync::atomic::AtomicU32;
    static ASKED: AtomicU32 = AtomicU32::new(0);
    fn shrinking(_: &Path) -> io::Result<u64> {
        Ok(match ASKED.fetch_add(1, Ordering::SeqCst) {
            0 => 10 << 30,
            _ => RESERVE_BYTES,
        })
    }
    let mut fx = fx_with(shrinking, http::Times::default());
    // Under the 10 MB text limit, past the 8 MB point where free space
    // is read again.
    let text = vec![b'a'; 9 << 20];
    assert_eq!(status(&fx.put("a.txt", "", &text)), 507);
    assert_eq!(fx.refusal(), reason::NO_SPACE);
    assert!(fx.files().is_empty());
}

/// Sends the head of an upload of `size` bytes and the first `part` of it.
fn begin(fx: &Fx, size: usize, part: &[u8]) -> TcpStream {
    let mut s = fx.connect();
    let head = format!(
        "PUT /api/book?name=half.txt&shelf=New HTTP/1.1\r\nHost: {}\r\n{}Content-Length: {size}\r\n\r\n",
        fx.addr, fx.cookie
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(part).unwrap();
    s
}

fn half(e: &Event) -> bool {
    matches!(e, Event::Progress { percent, .. } if *percent >= 50)
}

#[test]
fn a_broken_upload_leaves_nothing() {
    let mut fx = fx();
    let s = begin(&fx, 1000, &[b'a'; 500]);
    fx.until(half);
    assert!(!fx.books().join("New").exists());
    assert_eq!(fx.files().len(), 1, "only in tmp: {:?}", fx.files());
    drop(s);
    assert_eq!(fx.refusal(), reason::LOST);
    assert!(fx.files().is_empty());
}

#[test]
fn progress_comes_at_most_every_ten_percent() {
    let mut fx = fx();
    let mut s = begin(&fx, 1000, b"");
    for _ in 0..1000 {
        s.write_all(b"a").unwrap();
    }
    fx.until(|e| matches!(e, Event::Arrived { .. }));
    let told: Vec<u8> = fx
        .seen
        .iter()
        .filter_map(|e| match e {
            Event::Progress { percent, .. } => Some(*percent),
            _ => None,
        })
        .collect();
    assert!(told.len() <= 11 && told[0] == 0, "{told:?}");
    assert!(told.windows(2).all(|w| w[0] + 10 <= w[1]), "{told:?}");
}

#[test]
fn slow_clients_lose_their_place() {
    let ms = Duration::from_millis;
    let times = http::Times {
        head: ms(300),
        idle: ms(300),
        window: ms(300),
        min_bytes: 1000,
    };
    let mut fx = fx_with(plenty, times);
    // All four places taken by clients that say nothing.
    let quiet: Vec<_> = (0..4).map(|_| fx.connect()).collect();
    let a = fx.ask("GET /api/alive", &fx.cookie, b"");
    assert_eq!(status(&a), 204);
    drop(quiet);
    // Headers that come letter by letter do not get more time.
    let mut s = fx.connect();
    let began = Instant::now();
    while s.write_all(b"G").is_ok() && began.elapsed() < LONG {
        thread::sleep(ms(20));
    }
    assert!(began.elapsed() < Duration::from_secs(3));
    // A body that stops, and one that only drips.
    let _stopped = begin(&fx, 1000, b"abc");
    assert_eq!(fx.refusal(), reason::LOST);
    fx.seen.clear();
    let mut s = begin(&fx, 1000, b"abc");
    let began = Instant::now();
    while s.write_all(b"a").is_ok() && began.elapsed() < LONG {
        thread::sleep(ms(20));
    }
    assert!(began.elapsed() < Duration::from_secs(3));
    assert_eq!(fx.refusal(), reason::LOST);
    assert!(fx.files().is_empty());
}

#[test]
fn at_most_four_at_once() {
    let fx = fx();
    let _busy: Vec<_> = (0..6).map(|_| fx.connect()).collect();
    thread::sleep(Duration::from_millis(100));
    assert_eq!(lock(&fx.s.as_ref().unwrap().shared.open).len(), 4);
}

#[test]
fn stopping_during_an_upload_is_quick_and_clean() {
    let mut fx = fx();
    let mut s = begin(&fx, 1000, &[b'a'; 500]);
    let _quiet = fx.connect();
    fx.until(half);
    let began = Instant::now();
    fx.s = None;
    assert!(began.elapsed() < Duration::from_secs(1));
    let _ = s.write_all(&[b'a'; 500]);
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    assert!(!String::from_utf8_lossy(&out).contains("200 OK"));
    assert!(fx.files().is_empty(), "{:?}", fx.files());
    assert!(TcpStream::connect(&fx.addr).is_err());
}

#[test]
fn start_empties_tmp_and_checks_the_address() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join("tmp/old")).unwrap();
    fs::write(d.path().join("tmp/x.part"), b"x").unwrap();
    let a = start(cfg(d.path())).unwrap();
    assert_eq!(fs::read_dir(d.path().join("tmp")).unwrap().count(), 0);
    // The port is taken: another one is used.
    let port = a.shared.addr.port();
    let e = tempfile::tempdir().unwrap();
    let b = start(Config {
        port,
        ..cfg(e.path())
    })
    .unwrap();
    assert_ne!(b.shared.addr.port(), port);
    assert!(b.address().starts_with("127.0.0.1:"));

    for addr in [Ipv4Addr::UNSPECIFIED, Ipv4Addr::new(203, 0, 113, 9)] {
        let r = start(Config {
            addr,
            ..cfg(e.path())
        });
        assert_eq!(r.err(), Some(StartError::NoWifi));
    }
    // tmp must be a real folder: emptying must not reach anywhere else.
    let f = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(e.path(), f.path().join("tmp")).unwrap();
    assert!(matches!(start(cfg(f.path())), Err(StartError::Busy(_))));
}

/// A session that gives out one file.
fn out_fx() -> (Fx, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let pdf: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    let path = dir.path().join("गणित, answered.pdf");
    fs::write(&path, &pdf).unwrap();
    let mut c = cfg(dir.path());
    c.out = Some(OutFile {
        path,
        title: "गणित, answered".into(),
        pages: 4,
    });
    let s = start_with(c, plenty, http::Times::default()).unwrap();
    let right: u32 = s.code().parse().unwrap();
    let f = Fx {
        web: Web {
            addr: s.shared.addr.to_string(),
            cookie: format!("Cookie: folio={}\r\n", s.shared.secrets.pass),
            wrong: format!("{:04}", (right + 1) % 10_000),
        },
        s: Some(s),
        dir,
        seen: Vec::new(),
    };
    (f, pdf)
}

#[test]
fn the_exported_file_goes_to_a_phone_with_the_key_only() {
    let (mut f, pdf) = out_fx();
    let s = f.s.as_ref().unwrap();
    let url = s.url();
    assert!(s.address().ends_with("/out") && url.contains("/out?k="));
    // A stranger sees the code form, and not what is given out.
    let page = f.ask("GET /out", "", b"");
    assert_eq!(status(&page), 200);
    assert!(!page.contains("गणित") && !page.contains("/out/file\""));
    assert_eq!(status(&f.ask("GET /out/file", "", b"")), 403);
    let key = url.rsplit_once('=').unwrap().1;
    let page = f.ask(&format!("GET /out?k={key}"), "", b"");
    assert!(page.contains("Set-Cookie: folio=") && page.contains("गणित, answered"));
    assert!(page.contains("PDF, 4 pages"));
    let mut c = f.connect();
    let head = format!(
        "GET /out/file?save=1 HTTP/1.1\r\nHost: {}\r\n{}\r\n",
        f.addr, f.cookie
    );
    c.write_all(head.as_bytes()).unwrap();
    let mut got = Vec::new();
    c.read_to_end(&mut got).unwrap();
    drop(c);
    let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(got[..at].to_vec()).unwrap();
    assert_eq!(got[at + 4..], pdf[..]);
    assert!(head.contains("Content-Disposition: attachment; filename=\"Folio.pdf\""));
    assert!(head.contains("filename*=UTF-8''%E0%A4%97"));
    f.until(|e| *e == Event::Sent);
}

#[test]
fn a_session_that_gives_takes_nothing() {
    let (mut f, _) = out_fx();
    assert_eq!(status(&f.put("a.txt", "", b"hello")), 404);
    let cookie = f.cookie.clone();
    for path in [
        "/api/shelves",
        "/api/alive",
        "/out/../state.json",
        "/out/",
        "/x",
    ] {
        let a = f.ask(&format!("GET {path}"), &cookie, b"");
        assert_eq!(status(&a), 404, "{path}");
    }
    assert_eq!(status(&f.ask("PUT /out/file", &cookie, b"x")), 405);
    // Another web page in the phone's browser cannot fetch it.
    let foreign = format!("{cookie}Origin: http://evil.example\r\n");
    assert_eq!(status(&f.ask("GET /out/file", &foreign, b"")), 403);
    // HEAD tells the size and is no download.
    let a = f.ask("HEAD /out/file", &cookie, b"");
    assert!(a.contains("Content-Length: 300000") && a.ends_with("\r\n\r\n"));
    assert!(f
        .s
        .as_mut()
        .unwrap()
        .poll()
        .iter()
        .all(|e| *e != Event::Sent));
    assert!(f.files().is_empty());
    for _ in 0..MAX_WRONG_CODES {
        assert_eq!(status(&f.wrong_code()), 403);
    }
    f.until(|e| matches!(e, Event::Closed { .. }));
}

#[test]
fn a_file_cut_short_was_not_sent() {
    let (mut f, _) = out_fx();
    let big = f.dir.path().join("गणित, answered.pdf");
    fs::write(&big, vec![7u8; 40 << 20]).unwrap();
    let mut c = f.connect();
    let head = format!(
        "GET /out/file HTTP/1.1\r\nHost: {}\r\n{}\r\n",
        f.addr, f.cookie
    );
    c.write_all(head.as_bytes()).unwrap();
    c.read_exact(&mut [0u8; 1000]).unwrap();
    drop(c);
    thread::sleep(Duration::from_millis(300));
    assert!(f
        .s
        .as_mut()
        .unwrap()
        .poll()
        .iter()
        .all(|e| *e != Event::Sent));
    // The next phone gets it.
    let a = f.ask("GET /out/file", &f.cookie.clone(), b"");
    assert_eq!(status(&a), 200);
    f.until(|e| *e == Event::Sent);
}

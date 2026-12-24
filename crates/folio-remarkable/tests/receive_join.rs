//! End-to-end on localhost through the joined receiver: the server the
//! app starts (`receiver::server`, which connects `receive`) takes a
//! page fetch by QR key, two uploads onto a shelf, five wrong codes
//! closing it, and a drop (what STOP does in the app) closing the port
//! with nothing left in `tmp/`.

use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};

use folio_remarkable::library;
use folio_remarkable::receiver::{server, Config, Event, Session};
use folio_remarkable::state::State;
use tempfile::tempdir;

const LONG: Duration = Duration::from_secs(10);

/// One request on a fresh connection; the server closes after replying.
fn request(addr: &str, head: &str, body: &[u8]) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(LONG)).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

fn status(resp: &str) -> u16 {
    resp.split_whitespace()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// The `folio=` cookie from a `Set-Cookie` line.
fn cookie_of(resp: &str) -> String {
    let at = resp.find("folio=").expect("cookie set");
    let rest = &resp[at + "folio=".len()..];
    let pass: String = rest
        .chars()
        .take_while(|c| !matches!(c, ';' | '\r' | '\n'))
        .collect();
    format!("Cookie: folio={pass}\r\n")
}

fn epub_with_title(title: &str) -> Vec<u8> {
    use zip::write::{SimpleFileOptions, ZipWriter};
    let mut w = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut put = |name: &str, data: &str| {
        w.start_file(name, SimpleFileOptions::default()).unwrap();
        w.write_all(data.as_bytes()).unwrap();
    };
    put("mimetype", "application/epub+zip");
    put(
        "META-INF/container.xml",
        r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#,
    );
    put(
        "c.opf",
        &format!(
            "<package><metadata><title>{title}</title></metadata><manifest><item id=\"a\" href=\"a.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"a\"/></spine></package>"
        ),
    );
    put("a.xhtml", "<html><body><p>Hi</p></body></html>");
    w.finish().unwrap().into_inner()
}

fn port_open(addr: &str) -> bool {
    TcpStream::connect(addr).is_ok()
}

/// Polls the session until `want` matches an event, collecting arrivals.
fn until(session: &mut Box<dyn Session>, mut want: impl FnMut(&Event) -> bool) -> Vec<String> {
    let mut arrived = Vec::new();
    let end = Instant::now() + LONG;
    loop {
        for e in session.poll() {
            if let Event::Arrived { rel, .. } = &e {
                arrived.push(rel.clone());
            }
            if want(&e) {
                return arrived;
            }
        }
        assert!(Instant::now() < end, "timed out waiting for an event");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn phone_to_shelf_to_port_closed() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("books/Hindi/Stories")).unwrap();

    let receiver = server();
    let mut session = receiver
        .start(Config {
            out: None,
            root: root.to_path_buf(),
            addr: Ipv4Addr::LOCALHOST,
            port: 0,
        })
        .expect("session starts on localhost");
    let addr = session.address();
    let key = session
        .url()
        .rsplit("?k=")
        .next()
        .expect("key in QR address")
        .to_string();
    assert_eq!(key.len(), 22);
    let code: u32 = session.code().parse().unwrap();
    let wrong = format!("{:04}", (code + 1) % 10_000);

    // The page by QR key: the send part is in it and the cookie is set.
    let page = request(
        &addr,
        &format!("GET /?k={key} HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
        b"",
    );
    assert_eq!(status(&page), 200);
    assert!(
        page.contains("id=\"send\""),
        "known phone sees the send part"
    );
    let cookie = cookie_of(&page);

    // An EPUB and a Markdown book onto the shelf.
    let up = |name: &str, body: &[u8]| {
        request(
            &addr,
            &format!(
                "PUT /api/book?name={name}&shelf=Hindi/Stories HTTP/1.1\r\nHost: {addr}\r\n{cookie}Content-Length: {}\r\n\r\n",
                body.len()
            ),
            body,
        )
    };
    assert_eq!(status(&up("Heidi.epub", &epub_with_title("Heidi"))), 200);
    assert_eq!(status(&up("notes.md", b"# Real Notes\n\nhello\n")), 200);

    let arrived = until(
        &mut session,
        |e| matches!(e, Event::Arrived { rel, .. } if rel == "Hindi/Stories/notes.md"),
    );
    assert!(
        arrived.contains(&"Hindi/Stories/Heidi.epub".to_string()),
        "{arrived:?}"
    );
    assert!(
        arrived.contains(&"Hindi/Stories/notes.md".to_string()),
        "{arrived:?}"
    );

    // Both books list on their shelf at once, with their titles.
    let entries = library::scan(&root.join("books"), &State::default());
    let rels: Vec<&str> = entries.iter().map(|e| e.rel.as_str()).collect();
    assert!(rels.contains(&"Hindi/Stories/Heidi.epub"), "{rels:?}");
    assert!(rels.contains(&"Hindi/Stories/notes.md"), "{rels:?}");
    let notes = entries
        .iter()
        .find(|e| e.rel == "Hindi/Stories/notes.md")
        .unwrap();
    assert_eq!(notes.title, "Real Notes");

    // Five wrong codes close the session.
    for _ in 0..5 {
        let resp = request(
            &addr,
            &format!(
                "POST /api/code HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\n\r\n",
                wrong.len()
            ),
            wrong.as_bytes(),
        );
        assert_eq!(status(&resp), 403);
    }
    until(
        &mut session,
        |e| matches!(e, Event::Closed { reason } if reason == "The wrong code was typed five times"),
    );
    assert!(!port_open(&addr), "closed session refuses new phones");

    // A fresh session, then the STOP drop: port closed, tmp empty,
    // the arrived books untouched.
    let again = receiver
        .start(Config {
            out: None,
            root: root.to_path_buf(),
            addr: Ipv4Addr::LOCALHOST,
            port: 0,
        })
        .expect("second session starts");
    let addr2 = again.address();
    assert!(port_open(&addr2));
    drop(again);
    let end = Instant::now() + Duration::from_secs(5);
    while port_open(&addr2) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !port_open(&addr2),
        "STOP (dropping the session) closes the port"
    );
    let leftovers: Vec<_> = fs::read_dir(root.join("tmp"))
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(leftovers.is_empty(), "no part files left: {leftovers:?}");
    let entries = library::scan(&root.join("books"), &State::default());
    assert_eq!(entries.len(), 2, "arrived books survive the stop");
}

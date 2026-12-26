//! End-to-end: a fake shell on a socketpair drives the real core
//! (`run_with_link` over a unix socket and a shared frame file), at the
//! size of the real panel. It opens books, turns pages, uses the tools and
//! the pen, and quits; the frame and the saved state are checked.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use folio_layout::Fonts;
use folio_remarkable::app::run_with_link;
use folio_remarkable::book::Book;
use folio_remarkable::highlights::HighlightStore;
use folio_remarkable::kit::{self, Rect, H, W};
use folio_remarkable::link::UnixLink;
use folio_remarkable::proto::{
    decode, encode, Msg, HELLO, INK, INK_STYLE_HIGHLIGHTER, MODE_CONTENT, MODE_FULL, MODE_UI, PEN,
    PHASE_DOWN, PHASE_MOVE, PHASE_UP, PRESENT, PRESENTED, QUIT, READY, STOP, TOUCH, TOUCHAREAS,
};
use folio_remarkable::reader::Reader;
use folio_remarkable::screens::{home, submenu, Act};
use folio_remarkable::state::State;
use tempfile::tempdir;

/// The display program's side of the socket.
struct Shell {
    s: UnixStream,
    frame: PathBuf,
    core: Option<JoinHandle<i32>>,
}

impl Shell {
    /// Starts the core on `root` and shakes hands.
    fn start(root: &Path) -> Shell {
        let frame = root.join("frame.bin");
        fs::write(&frame, vec![255u8; (W * H) as usize]).unwrap();
        let (core_end, s) = UnixStream::pair().unwrap();
        let link = UnixLink::from_stream(core_end, frame.clone());
        let root = root.to_path_buf();
        let core = std::thread::spawn(move || run_with_link(link, &root));
        let mut shell = Shell {
            s,
            frame,
            core: Some(core),
        };
        shell.wait_at_most(20_000);
        let hello = shell.read();
        assert_eq!((hello.ty, hello.f[0]), (HELLO, 1));
        shell.send(READY, [1, W, H, 226, 0, 0, 0]);
        assert_eq!(shell.ink().f[0], 0, "no live ink before a page is open");
        shell
    }

    fn wait_at_most(&mut self, ms: u64) {
        let t = Some(Duration::from_millis(ms));
        self.s.set_read_timeout(t).unwrap();
    }

    fn send(&mut self, ty: u32, f: [i32; 7]) {
        self.s.write_all(&encode(&Msg { ty, f })).unwrap();
    }

    fn read(&mut self) -> Msg {
        let mut b = [0u8; 32];
        self.s.read_exact(&mut b).expect("a message from the core");
        decode(&b)
    }

    /// The next PRESENT, answered. INK and TOUCHAREAS before it are passed over.
    fn present(&mut self) -> Msg {
        loop {
            let m = self.read();
            if m.ty == PRESENT {
                self.send(PRESENTED, [m.f[0], 0, 0, 0, 0, 0, 0]);
                return m;
            }
            assert!(m.ty == INK || m.ty == TOUCHAREAS, "{m:?}");
        }
    }

    fn ink(&mut self) -> Msg {
        loop {
            let m = self.read();
            if m.ty == TOUCHAREAS {
                continue; // touch areas ride along with INK, before it
            }
            assert_eq!(m.ty, INK, "{m:?}");
            return m;
        }
    }

    /// Reads until the core is quiet. Returns the last INK. Longer than the
    /// second after input in which no pages are counted: the count then
    /// draws the footer.
    fn settle(&mut self) -> Option<Msg> {
        self.wait_at_most(2000);
        let mut ink = None;
        let mut b = [0u8; 32];
        while self.s.read_exact(&mut b).is_ok() {
            let m = decode(&b);
            match m.ty {
                INK => ink = Some(m),
                TOUCHAREAS => {}
                PRESENT => self.send(PRESENTED, [m.f[0], 0, 0, 0, 0, 0, 0]),
                _ => panic!("unexpected {m:?}"),
            }
        }
        self.wait_at_most(20_000);
        ink
    }

    fn tap(&mut self, (x, y): (i32, i32), t: i32) {
        self.send(TOUCH, [PHASE_DOWN, 1, x, y, t, 0, 0]);
        self.send(TOUCH, [PHASE_UP, 1, x, y, t + 120, 0, 0]);
    }

    fn frame(&self) -> Vec<u8> {
        fs::read(&self.frame).unwrap()
    }

    /// STOP: the core saves, says QUIT and ends with 0.
    fn stop(mut self) {
        self.send(STOP, [0; 7]);
        while self.read().ty != QUIT {}
        assert_eq!(self.core.take().unwrap().join().unwrap(), 0);
    }
}

/// A library with one book; the first-book page was seen.
fn library(root: &Path) -> PathBuf {
    let books = root.join("books");
    fs::create_dir_all(&books).unwrap();
    let mut state = State::default();
    state.set.tip_seen = true;
    state.save(root).unwrap();
    books
}

/// Where the lead book on Home is.
fn lead() -> (i32, i32) {
    let d = home::HomeData {
        lead: Some(home::Lead {
            book: Default::default(),
            state: home::State::New,
            share: 0.0,
            written: false,
        }),
        ..Default::default()
    };
    let h = home::draw(&mut Fonts::new(), &d).hits;
    let book = h.iter().find(|h| matches!(h.act, Act::Open(_)));
    book.expect("the lead book").rect.centre()
}

/// Where a button of a sheet is.
fn button(hits: &folio_remarkable::screens::Hits, act: submenu::Act) -> (i32, i32) {
    let r: Rect = hits.of(&Act::Menus(act)).expect("the button");
    r.centre()
}

fn fixture(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    dir.join("../folio-app/tests/fixtures").join(name)
}

#[test]
fn a_hindi_book_opens_turns_and_changes_its_size() {
    let d = tempdir().unwrap();
    let books = library(d.path());
    fs::copy(fixture("hindi-epub3.epub"), books.join("hindi.epub")).unwrap();
    let mut shell = Shell::start(d.path());

    let p = shell.present();
    assert_eq!(p.f[5], MODE_FULL, "the first picture is a full clean");
    assert_eq!(shell.ink().f[0], 0);
    assert!(shell.frame().iter().any(|&v| v < 128), "Home has ink");
    // Its cover lands in a moment.
    shell.settle();

    shell.tap(lead(), 1000);
    let p = shell.present();
    assert_eq!(p.f[5], MODE_FULL, "opening a book is a full clean");
    let first = shell.frame();
    assert!(first.iter().any(|&v| v < 128), "a Hindi page has ink");
    shell.settle();

    // Right: the next page. Left: back.
    shell.tap((1100, 900), 2000);
    assert_eq!(shell.present().f[5], MODE_CONTENT);
    assert_ne!(first, shell.frame());
    shell.tap((160, 900), 3000);
    shell.present();
    shell.settle();

    // Top: the tools, in the fast mode, with no live ink under them.
    shell.tap((700, 60), 4000);
    assert_eq!(shell.present().f[5], MODE_UI);
    assert_eq!(shell.settle().expect("INK").f[0], 0);
    let mut fonts = Fonts::new();
    let mut c = kit::page();
    let tools = submenu::tools(&mut fonts, &mut c, &Default::default());
    let text = tools.of(&Act::Menu(folio_remarkable::screens::Tab::Text));
    shell.tap(text.expect("Text").centre(), 5000);
    assert_eq!(shell.present().f[5], MODE_UI);
    let data = submenu::TextData {
        kind: submenu::Kind::Text,
        set: Default::default(),
        tab: 0,
        zoom: 1.0,
        zoom_name: String::new(),
    };
    let menu = submenu::text_menu(&mut fonts, &mut c, &data);
    let bigger = button(&menu, submenu::Act::Set(submenu::Set::Size(1)));
    let small = shell.frame();
    shell.tap(bigger, 6000);
    assert_eq!(shell.present().f[5], MODE_CONTENT);
    assert_ne!(small, shell.frame(), "the page is set anew under the sheet");

    // A pen that comes down on the sheet says nothing back.
    shell.settle();
    shell.send(PEN, [PHASE_DOWN, 100, 100, 500, 7000, 0, 0]);
    shell.wait_at_most(300);
    assert!(shell.s.read(&mut [0u8; 32]).is_err());
    shell.wait_at_most(20_000);
    shell.stop();

    let state = State::load(d.path());
    assert_eq!(state.set.size, 3, "one step up from 2");
    assert_eq!(state.last_opened().as_deref(), Some("hindi.epub"));
}

#[test]
fn cargo_toml_has_no_kindle_crates() {
    let toml =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    // Dependencies section only (the crate must not link the Kindle
    // app or HAL, which carry the suspend code).
    let deps = toml
        .split("[dependencies]")
        .nth(1)
        .and_then(|s| s.split('[').next())
        .unwrap_or("");
    assert!(
        !deps.contains("folio-hal"),
        "must not depend on folio-hal:\n{deps}"
    );
    assert!(
        !deps.contains("folio-app"),
        "must not depend on folio-app:\n{deps}"
    );
    assert!(deps.contains("folio-doc"));
    assert!(deps.contains("folio-parse"));
    assert!(deps.contains("folio-layout"));
}

#[test]
fn the_end_of_the_socket_saves_and_ends_with_zero() {
    let d = tempdir().unwrap();
    fs::create_dir_all(d.path().join("books")).unwrap();
    let mut shell = Shell::start(d.path());
    shell.present();
    let core = shell.core.take().unwrap();
    drop(shell);
    assert_eq!(core.join().unwrap(), 0);
    assert!(d.path().join("state/state.json").exists());
}

/// A stroke over the second to fourth words of the first line, from the
/// layout the core will use.
fn over_words(books: &Path) -> (i32, i32, i32) {
    let mut fonts = Fonts::new();
    let set = Default::default();
    let book = Book::open_safe(books, "long.txt").unwrap();
    let mut r = Reader::open(book, &mut fonts, &set, &Default::default()).unwrap();
    let lines = r.page(&mut fonts, &set).text_lines();
    let l = &lines[0];
    let x = l.spans[0].x as i32;
    (x + 120, x + 420, (l.y_top + l.height / 2.0) as i32)
}

#[test]
fn a_highlight_is_kept_and_removed_again() {
    let d = tempdir().unwrap();
    let books = library(d.path());
    let mut text = String::new();
    for i in 0..20 {
        text.push_str(&format!(
            "Paragraph {i}. The quick brown fox jumps over the lazy dog while the library keeps its folders in order and every page turn is clean. Folio remembers the place. "
        ));
        text.push_str(&"Some repeated words to fill the page out to the edges here. ".repeat(4));
        text.push_str("\n\n");
    }
    fs::write(books.join("long.txt"), text).unwrap();
    let (x1, x2, y) = over_words(&books);
    // Glyph edges are of the same gray as a band here and there; a band is
    // thousands of pixels.
    let gray = |f: &[u8]| f.iter().filter(|&&v| v == 204).count();

    let mut shell = Shell::start(d.path());
    shell.present();
    assert_eq!(shell.ink().f[0], 0, "no ink on Home");
    shell.settle();
    shell.tap(lead(), 1000);
    shell.present();
    let ink = shell.settle().expect("INK");
    assert_eq!((ink.f[0], ink.f[5]), (1, INK_STYLE_HIGHLIGHTER));
    let before = gray(&shell.frame());
    for (phase, x, t) in [
        (PHASE_DOWN, x1, 10_000),
        (PHASE_MOVE, (x1 + x2) / 2, 10_100),
        (PHASE_UP, x2, 10_200),
    ] {
        shell.send(PEN, [phase, x, y, 900, t, 0, 0]);
    }
    let p = shell.present();
    assert_eq!(p.f[5], MODE_CONTENT);
    assert!(p.f[4] < H, "only a part of the page: {p:?}");
    assert_eq!(shell.ink().f[0], 1, "ink stays on after a stroke");
    assert!(gray(&shell.frame()) > before + 3000, "the band is drawn");
    shell.stop();
    assert_eq!(HighlightStore::count_for(d.path(), "long.txt"), 1);

    // A new start goes to Home; the book opens at its page, with the band.
    // A tap on it, Remove.
    let mut shell = Shell::start(d.path());
    shell.present();
    shell.settle();
    shell.tap(lead(), 20_000);
    shell.present();
    assert_eq!(shell.settle().expect("INK").f[0], 1);
    assert!(gray(&shell.frame()) > before + 3000);
    shell.tap((x1 + 60, y), 21_000);
    assert_eq!(shell.present().f[5], MODE_UI);
    assert_eq!(shell.ink().f[0], 0, "no ink under the sheet");
    let mut c = kit::page();
    let quote = HighlightStore::load(d.path(), "long.txt").highlights[0]
        .quote
        .clone();
    let hits = submenu::highlight(&mut Fonts::new(), &mut c, 0, &quote);
    shell.tap(button(&hits, submenu::Act::RemoveHighlight(0)), 22_000);
    assert_eq!(shell.present().f[5], MODE_CONTENT);
    assert_eq!(shell.ink().f[0], 1);
    assert!(gray(&shell.frame()) < before + 3000, "the band is gone");
    shell.stop();
    assert_eq!(HighlightStore::count_for(d.path(), "long.txt"), 0);
}

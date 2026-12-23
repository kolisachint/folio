//! End-to-end: a fake shell on a socketpair drives the real core
//! (`run_with_link` over a unix socket + a shared frame file). It
//! opens the Hindi EPUB fixture, turns pages, opens the bar, changes
//! the font size and quits with STOP; the saved state is checked.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use folio_layout::Fonts;
use folio_remarkable::app::run_with_link;
use folio_remarkable::app::Reader;
use folio_remarkable::book::Book;
use folio_remarkable::highlights::HighlightStore;
use folio_remarkable::link::UnixLink;
use folio_remarkable::proto::{
    decode, encode, Msg, HELLO, INK, INK_STYLE_HIGHLIGHTER, MODE_FULL, MODE_UI, PEN, PHASE_DOWN,
    PHASE_MOVE, PHASE_UP, PRESENT, PRESENTED, QUIT, READY, STOP, TOUCH,
};
use folio_remarkable::state::State;
use folio_remarkable::ui;
use tempfile::tempdir;

const W: u32 = 700;
const H: u32 = 900;

fn read_msg(s: &mut UnixStream) -> Msg {
    let mut b = [0u8; 32];
    s.read_exact(&mut b).expect("read message");
    decode(&b)
}

fn send(s: &mut UnixStream, m: &Msg) {
    s.write_all(&encode(m)).expect("send message");
}

/// Reads the next PRESENT, skipping any INK message queued with it.
fn read_present(s: &mut UnixStream) -> Msg {
    loop {
        let m = read_msg(s);
        if m.ty != INK {
            return m;
        }
    }
}

fn read_ink(s: &mut UnixStream) -> Msg {
    let m = read_msg(s);
    assert_eq!(m.ty, INK, "expected INK, got {m:?}");
    m
}

/// Answers every PRESENT until nothing arrives for a while. Returns the
/// last INK message.
fn settle(s: &mut UnixStream) -> Option<Msg> {
    s.set_read_timeout(Some(Duration::from_millis(500)))
        .unwrap();
    let mut ink = None;
    let mut b = [0u8; 32];
    while s.read_exact(&mut b).is_ok() {
        let m = decode(&b);
        match m.ty {
            INK => ink = Some(m),
            PRESENT => send(
                s,
                &Msg {
                    ty: PRESENTED,
                    f: [m.f[0], 0, 0, 0, 0, 0, 0],
                },
            ),
            _ => panic!("unexpected {m:?}"),
        }
    }
    ink
}

fn tap(s: &mut UnixStream, x: i32, y: i32, t: i32) {
    send(
        s,
        &Msg {
            ty: TOUCH,
            f: [PHASE_DOWN, 1, x, y, t, 0, 0],
        },
    );
    send(
        s,
        &Msg {
            ty: TOUCH,
            f: [PHASE_UP, 1, x, y, t + 120, 0, 0],
        },
    );
}

#[test]
fn fake_shell_opens_hindi_book_turns_pages_and_quits() {
    let d = tempdir().unwrap();
    let root = d.path();
    let books = root.join("books");
    fs::create_dir_all(&books).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../folio-app/tests/fixtures/hindi-epub3.epub");
    fs::copy(&fixture, books.join("hindi.epub")).expect("copy fixture");

    let frame_path = root.join("frame.bin");
    fs::write(&frame_path, vec![255u8; (W * H) as usize]).unwrap();

    let (core_end, mut shell) = UnixStream::pair().unwrap();
    shell
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let core_link = UnixLink::from_stream(core_end, frame_path.clone());
    let root2 = root.to_path_buf();
    let core = std::thread::spawn(move || run_with_link(core_link, &root2));

    // Handshake.
    let hello = read_msg(&mut shell);
    assert_eq!(hello.ty, HELLO);
    assert_eq!(hello.f[0], 1);
    send(
        &mut shell,
        &Msg {
            ty: READY,
            f: [1, W as i32, H as i32, 226, 0, 0, 0],
        },
    );
    let ink = read_msg(&mut shell);
    assert_eq!(ink.ty, INK);
    assert_eq!(ink.f[0], 0, "live ink disabled before a book is open");

    // Library screen.
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], MODE_FULL, "first presentation is a full clean");
    let frame = fs::read(&frame_path).unwrap();
    assert_eq!(frame.len(), (W * H) as usize);
    assert!(frame.iter().any(|&v| v < 128), "library has ink");
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // Tap the only book row -> reader, full clean on opening.
    // The open book on Home.
    let (cx, cy) = (235, 377);
    tap(&mut shell, cx, cy, 1000);
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], MODE_FULL, "opening a book is a full clean");
    let frame1 = fs::read(&frame_path).unwrap();
    assert!(frame1.iter().any(|&v| v < 128), "Hindi page has ink");
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // Right-hand tap: next page (content mode, frame changes).
    tap(&mut shell, 550, 450, 2000);
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], 0, "ordinary page turn is content mode");
    let frame2 = fs::read(&frame_path).unwrap();
    assert_ne!(frame1, frame2, "next page differs");
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // Left-hand tap: previous page.
    tap(&mut shell, 80, 450, 3000);
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // Top strip: the bar, fast UI mode.
    tap(&mut shell, 350, 40, 4000);
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], MODE_UI, "the bar is mode 2");
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // A+ in the tools strip: bigger text, still mode 2.
    let (px, py) = ((W * 614 / 700) as i32, (H - 27) as i32);
    tap(&mut shell, px, py, 5000);
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], MODE_UI);
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // Let the core go quiet: the INK-off queued with the strip, and the
    // page number once the book is counted at the new size. Then a lone
    // PEN down (the strip is open) produces nothing back.
    let ink = settle(&mut shell).expect("ink state sent");
    assert_eq!(ink.f[0], 0, "ink off while the strip is open");
    send(
        &mut shell,
        &Msg {
            ty: PEN,
            f: [PHASE_DOWN, 100, 100, 500, 6000, 0, 0],
        },
    );
    shell
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    let mut one = [0u8; 32];
    assert!(
        shell.read(&mut one).is_err(),
        "PEN produced no message back"
    );
    shell
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();

    // STOP: the core saves and exits 0 (sending QUIT first).
    send(&mut shell, &Msg::new(STOP));
    let q = read_msg(&mut shell);
    assert_eq!(q.ty, QUIT);
    let code = core.join().expect("core thread");
    assert_eq!(code, 0);

    // The place and the font size were saved.
    let state = State::load(root);
    assert_eq!(state.font_pt, 12, "A+ bumped 11 -> 12");
    assert_eq!(state.last_opened().as_deref(), Some("hindi.epub"));
    assert!(root.join("state/state.json").exists());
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
    let _ = PRESENTED;
    let _ = PRESENT;
}

#[test]
fn socket_eof_saves_and_exits_zero() {
    let d = tempdir().unwrap();
    let root = d.path().to_path_buf();
    fs::create_dir_all(root.join("books")).unwrap();
    let frame_path = root.join("frame.bin");
    fs::write(&frame_path, vec![255u8; (W * H) as usize]).unwrap();
    let (core_end, mut shell) = UnixStream::pair().unwrap();
    shell
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let core_link = UnixLink::from_stream(core_end, frame_path.clone());
    let root2 = root.clone();
    let core = std::thread::spawn(move || run_with_link(core_link, &root2));
    assert_eq!(read_msg(&mut shell).ty, HELLO);
    send(
        &mut shell,
        &Msg {
            ty: READY,
            f: [1, W as i32, H as i32, 226, 0, 0, 0],
        },
    );
    assert_eq!(read_msg(&mut shell).ty, INK);
    let p = read_present(&mut shell);
    assert_eq!(p.ty, PRESENT);
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );
    drop(shell); // EOF
    let code = core.join().expect("core thread");
    assert_eq!(code, 0);
    assert!(root.join("state/state.json").exists(), "EOF still saved");
}

/// Pixel points for a stroke over words 2-4 of the first line of
/// `long.txt`, computed from the same layout the core will use.
fn stroke_points(books: &Path) -> (i32, i32, i32) {
    let mut fonts = Fonts::new();
    let settings = ui::reader_settings(W, H, 11);
    let book = Book::open_safe(books, "long.txt").unwrap();
    let mut reader = Reader::open(book, &mut fonts, &settings, &Default::default()).unwrap();
    let page = reader.page(&mut fonts, &settings);
    let lines = page.text_lines();
    let line = &lines[0];
    let x_for_char = |fonts: &mut Fonts, ci: u32| -> i32 {
        for span in &line.spans {
            let n = span.text.chars().count() as u32;
            if ci >= span.char && ci <= span.char + n {
                let adv = fonts.byte_advances(span.face, span.size, &span.text);
                let byte = span
                    .text
                    .char_indices()
                    .nth((ci - span.char) as usize)
                    .map(|(b, _)| b)
                    .unwrap_or(span.text.len());
                return (span.x + adv[..byte].iter().sum::<f32>()) as i32;
            }
        }
        line.spans.last().unwrap().end_x as i32
    };
    // Inside "quick" (chars 4..9) to inside "fox" (16..19).
    let x1 = (x_for_char(&mut fonts, 5) + x_for_char(&mut fonts, 8)) / 2;
    let x2 = (x_for_char(&mut fonts, 17) + x_for_char(&mut fonts, 18)) / 2;
    let y = (line.y_top + line.height / 2.0) as i32;
    (x1, x2, y)
}

#[test]
fn fake_shell_highlights_reopens_and_removes() {
    let d = tempdir().unwrap();
    let root = d.path();
    let books = root.join("books");
    fs::create_dir_all(&books).unwrap();
    let mut text = String::new();
    for i in 0..20 {
        text.push_str(&format!(
            "Paragraph {i}. The quick brown fox jumps over the lazy dog while the library keeps its folders in order and every page turn is clean. Folio remembers the place. "
        ));
        text.push_str(&"Some repeated words to fill the page out to the edges here. ".repeat(4));
        text.push_str("\n\n");
    }
    fs::write(books.join("long.txt"), text).unwrap();
    let (x1, x2, y) = stroke_points(&books);
    let frame_path = root.join("frame.bin");
    fs::write(&frame_path, vec![255u8; (W * H) as usize]).unwrap();

    // ---- first run: open, stroke a highlight, stop.
    {
        let (core_end, mut shell) = UnixStream::pair().unwrap();
        shell
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let core_link = UnixLink::from_stream(core_end, frame_path.clone());
        let root2 = root.to_path_buf();
        let core = std::thread::spawn(move || run_with_link(core_link, &root2));
        assert_eq!(read_msg(&mut shell).ty, HELLO);
        send(
            &mut shell,
            &Msg {
                ty: READY,
                f: [1, W as i32, H as i32, 226, 0, 0, 0],
            },
        );
        assert_eq!(read_ink(&mut shell).f[0], 0);
        let p = read_present(&mut shell);
        assert_eq!(p.f[5], MODE_FULL);
        // INK off in the library (skipped by read_present only if
        // queued before it; here it follows the PRESENT).
        let ink = read_ink(&mut shell);
        assert_eq!(ink.f[0], 0, "ink off in library");
        send(
            &mut shell,
            &Msg {
                ty: PRESENTED,
                f: [p.f[0], 0, 0, 0, 0, 0, 0],
            },
        );

        // The open book on Home.
        let (cx, cy) = (235, 377);
        tap(&mut shell, cx, cy, 1000);
        let p = read_present(&mut shell);
        assert_eq!(p.f[5], MODE_FULL, "opening is a full clean");
        let ink = read_ink(&mut shell);
        assert_eq!(ink.f[0], 1, "ink on while reading");
        assert_eq!(ink.f[5], INK_STYLE_HIGHLIGHTER, "highlighter style");
        assert_eq!(ink.f[1..5], [81, 60, 538, 788], "text-area rect");
        send(
            &mut shell,
            &Msg {
                ty: PRESENTED,
                f: [p.f[0], 0, 0, 0, 0, 0, 0],
            },
        );

        // Pen stroke over "quick brown fox".
        for (phase, x, t) in [
            (PHASE_DOWN, x1, 10_000),
            (PHASE_MOVE, (x1 + x2) / 2, 10_100),
            (PHASE_UP, x2, 10_200),
        ] {
            send(
                &mut shell,
                &Msg {
                    ty: PEN,
                    f: [phase, x, y, 900, t, 0, 0],
                },
            );
        }
        let p = read_present(&mut shell);
        assert_eq!(p.ty, PRESENT);
        assert_eq!(p.f[5], 0, "highlight present is content mode");
        assert!(
            p.f[3] > 0 && p.f[1] >= 0 && p.f[1] + p.f[3] <= W as i32,
            "partial rect {p:?}"
        );
        assert!(
            p.f[3] < W as i32 || p.f[1] > 0,
            "not a full-width present: {p:?}"
        );
        let frame = fs::read(&frame_path).unwrap();
        assert!(frame.contains(&204), "gray 200 band in the frame");
        assert!(frame.contains(&0), "text still black");
        let ink = read_ink(&mut shell);
        assert_eq!(ink.f[0], 1, "ink stays on after a stroke");
        send(
            &mut shell,
            &Msg {
                ty: PRESENTED,
                f: [p.f[0], 0, 0, 0, 0, 0, 0],
            },
        );

        send(&mut shell, &Msg::new(STOP));
        assert_eq!(read_msg(&mut shell).ty, QUIT);
        assert_eq!(core.join().unwrap(), 0);
    }
    assert_eq!(
        HighlightStore::count_for(root, "long.txt"),
        1,
        "one highlight saved"
    );

    // ---- second run: reopen (highlight redrawn), tap it, Remove.
    {
        let (core_end, mut shell) = UnixStream::pair().unwrap();
        shell
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let core_link = UnixLink::from_stream(core_end, frame_path.clone());
        let root2 = root.to_path_buf();
        let core = std::thread::spawn(move || run_with_link(core_link, &root2));
        assert_eq!(read_msg(&mut shell).ty, HELLO);
        send(
            &mut shell,
            &Msg {
                ty: READY,
                f: [1, W as i32, H as i32, 226, 0, 0, 0],
            },
        );
        assert_eq!(read_ink(&mut shell).f[0], 0);
        // Start goes straight at the last book's current page.
        let p = read_present(&mut shell);
        assert_eq!(p.f[5], MODE_FULL, "last book opens full-clean at start");
        let ink = read_ink(&mut shell);
        assert_eq!(ink.f[0], 1);
        let frame = fs::read(&frame_path).unwrap();
        assert!(frame.contains(&204), "highlight redrawn on reopen");
        let band_before = frame.iter().filter(|&&v| v == 204).count();
        send(
            &mut shell,
            &Msg {
                ty: PRESENTED,
                f: [p.f[0], 0, 0, 0, 0, 0, 0],
            },
        );

        // Finger tap on the highlight (right side: would turn the page).
        tap(&mut shell, x1 + 30, y, 21_000);
        let p = read_present(&mut shell);
        assert_eq!(p.f[5], MODE_UI, "remove bar is a UI presentation");
        let ink = read_ink(&mut shell);
        assert_eq!(ink.f[0], 0, "ink off while the remove bar is open");
        send(
            &mut shell,
            &Msg {
                ty: PRESENTED,
                f: [p.f[0], 0, 0, 0, 0, 0, 0],
            },
        );

        // Remove button on the quote panel.
        let mut fonts = folio_layout::Fonts::new();
        let mut dummy = folio_layout::Canvas::new(W, H);
        let hits = folio_remarkable::reader_view::draw_quote_panel(
            &mut fonts,
            &mut dummy,
            W,
            H,
            "quick brown fox",
            "page 1",
        );
        let (rx, ry) = hits.remove.centre();
        tap(&mut shell, rx, ry, 22_000);
        let p = read_present(&mut shell);
        assert_eq!(p.f[5], 0, "removal re-presents partially, mode 0");
        let ink = read_ink(&mut shell);
        assert_eq!(ink.f[0], 1, "ink back on after removal");
        let frame = fs::read(&frame_path).unwrap();
        // Glyph anti-aliasing leaves a few hundred stray pixels at
        // the band gray (204 is a common AA level); the band itself
        // (thousands of pixels) must be gone.
        let band_after = frame.iter().filter(|&&v| v == 204).count();
        assert!(
            band_after < 500 && band_after * 10 < band_before,
            "band gone from the frame: {band_before} -> {band_after}"
        );
        send(
            &mut shell,
            &Msg {
                ty: PRESENTED,
                f: [p.f[0], 0, 0, 0, 0, 0, 0],
            },
        );

        send(&mut shell, &Msg::new(STOP));
        assert_eq!(read_msg(&mut shell).ty, QUIT);
        assert_eq!(core.join().unwrap(), 0);
    }
    assert_eq!(
        HighlightStore::count_for(root, "long.txt"),
        0,
        "highlight removed"
    );
}

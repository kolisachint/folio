//! End-to-end: a fake shell on a socketpair drives the real core
//! (`run_with_link` over a unix socket + a shared frame file). It
//! opens the Hindi EPUB fixture, turns pages, opens the bar, changes
//! the font size and quits with STOP; the saved state is checked.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use folio_remarkable::app::run_with_link;
use folio_remarkable::link::UnixLink;
use folio_remarkable::proto::{
    decode, encode, Msg, HELLO, INK, MODE_FULL, MODE_UI, PHASE_DOWN, PHASE_UP, PRESENT, PRESENTED,
    QUIT, READY, STOP, TOUCH,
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
    assert_eq!(ink.f[0], 0, "live ink disabled in milestone 1");

    // Library screen.
    let p = read_msg(&mut shell);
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
    let layout = ui::library_layout(W, H, 1, None, 0);
    let (cx, cy) = layout.rows[0].1.centre();
    tap(&mut shell, cx, cy, 1000);
    let p = read_msg(&mut shell);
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
    let p = read_msg(&mut shell);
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
    let p = read_msg(&mut shell);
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
    let p = read_msg(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], MODE_UI, "the bar is mode 2");
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // A+ in the bar: bigger text, still mode 2.
    let bar = ui::bar_layout(W, H);
    let (px, py) = bar.plus.centre();
    tap(&mut shell, px, py, 5000);
    let p = read_msg(&mut shell);
    assert_eq!(p.ty, PRESENT);
    assert_eq!(p.f[5], MODE_UI);
    send(
        &mut shell,
        &Msg {
            ty: PRESENTED,
            f: [p.f[0], 0, 0, 0, 0, 0, 0],
        },
    );

    // A PEN message is ignored (no PRESENT follows from it).
    send(
        &mut shell,
        &Msg {
            ty: folio_remarkable::proto::PEN,
            f: [0, 100, 100, 500, 6000, 0, 0],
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
    let p = read_msg(&mut shell);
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

//! Shared helpers for the `App` tests (test displays, taps and the library helpers), and the
//! tests for start, present failures, shutdown and the exit button. The other files hold the
//! tests for their area: `power`, `library`, `reader` and `upload`.

mod library;
mod power;
mod reader;
mod upload;

use super::*;
use crate::zones::Key;
use crate::zones::{LIB_ACTION_W, LIB_LIST_TOP, LIB_ROW_H};
use folio_hal::mock::{MockDisplay, MockInput, MockPower, MockUsb, MockWifi};
use folio_hal::Input;
use std::cell::Cell;
use std::fs;
use std::rc::Rc;
use tempfile::{tempdir, TempDir};

type TestApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

/// A display that wraps `MockDisplay`. While `fail` is set, every present errors.
struct FlakyDisplay {
    inner: MockDisplay,
    fail: Rc<Cell<bool>>,
}

impl Display for FlakyDisplay {
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
        if self.fail.get() {
            return Err(HalError::Format("panel offline".into()));
        }
        self.inner.present(gray, mode)
    }
}

/// A display that wraps `MockDisplay`. While `panic` is set, every present panics.
struct PanicDisplay {
    inner: MockDisplay,
    panic: Rc<Cell<bool>>,
}

impl Display for PanicDisplay {
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
        if self.panic.get() {
            panic!("panel exploded");
        }
        self.inner.present(gray, mode)
    }
}

fn panic_app(panic: Rc<Cell<bool>>) -> (TempDir, App<PanicDisplay, MockPower, MockWifi, MockUsb>) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    let display = PanicDisplay {
        inner: MockDisplay::new(600, 800),
        panic,
    };
    let app = App::new(
        display,
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    (dir, app)
}

fn flaky_app(fail: Rc<Cell<bool>>) -> (TempDir, App<FlakyDisplay, MockPower, MockWifi, MockUsb>) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    let display = FlakyDisplay {
        inner: MockDisplay::new(600, 800),
        fail,
    };
    let app = App::new(
        display,
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    (dir, app)
}

/// Writes a small EPUB with `chapters` chapters, each longer than the last.
fn write_epub(path: &std::path::Path, chapters: usize) {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    let mut put = |name: &str, data: String| {
        w.start_file(name, o).unwrap();
        w.write_all(data.as_bytes()).unwrap();
    };
    put("mimetype", "application/epub+zip".to_string());
    put(
        "META-INF/container.xml",
        r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
            .to_string(),
    );
    let items: String = (0..chapters)
        .map(|i| {
            format!(r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    let refs: String = (0..chapters)
        .map(|i| format!(r#"<itemref idref="c{i}"/>"#))
        .collect();
    put(
        "OEBPS/content.opf",
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">n1</dc:identifier><dc:title>Novel</dc:title><dc:language>en</dc:language></metadata><manifest>{items}</manifest><spine>{refs}</spine></package>"#
        ),
    );
    for i in 0..chapters {
        let body = "lorem ipsum dolor sit amet ".repeat(120 * (i + 1));
        put(
            &format!("OEBPS/c{i}.xhtml"),
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title></head><body><p>{body}</p></body></html>"#
            ),
        );
    }
    let bytes = w.finish().unwrap().into_inner();
    fs::write(path, bytes).unwrap();
}

fn words(n: usize) -> String {
    (0..n)
        .map(|i| {
            if i % 12 == 11 {
                format!("word{i}\n")
            } else {
                format!("word{i} ")
            }
        })
        .collect()
}

fn setup() -> (TempDir, TestApp) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    fs::write(paths.books.join("short.txt"), words(20)).unwrap();
    let app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    (dir, app)
}

fn row_index(app: &TestApp, rel: &str) -> i32 {
    app.listing.iter().position(|i| i.rel() == rel).unwrap() as i32
}

/// Centre of a row's body (x 300), a little below its top edge.
fn row_y(app: &TestApp, rel: &str) -> i32 {
    LIB_LIST_TOP + row_index(app, rel) * LIB_ROW_H + 10
}

fn tap_row(app: &TestApp, rel: &str) -> Gesture {
    Gesture::Tap {
        x: 300,
        y: row_y(app, rel),
    }
}

fn long_press_row(app: &TestApp, rel: &str) -> Gesture {
    Gesture::LongPress {
        x: 300,
        y: row_y(app, rel),
    }
}

fn select_box(app: &TestApp, rel: &str) -> Gesture {
    Gesture::Tap {
        x: 50,
        y: row_y(app, rel),
    }
}

fn next() -> Gesture {
    Gesture::Tap { x: 550, y: 400 }
}

fn prev() -> Gesture {
    Gesture::Tap { x: 50, y: 400 }
}

/// Tap on the library action row: 0 Back, 1 + Folder, 2 Move, 3 Delete.
fn action(i: i32) -> Gesture {
    Gesture::Tap {
        x: i * LIB_ACTION_W + 75,
        y: 140,
    }
}

fn library_message(app: &TestApp) -> Option<String> {
    match app.screen() {
        Screen::Library { message, .. } => message.clone(),
        _ => None,
    }
}

fn library_modal(app: &TestApp) -> Option<Modal> {
    match app.screen() {
        Screen::Library { modal, .. } => modal.clone(),
        _ => None,
    }
}

fn library_folder(app: &TestApp) -> String {
    match app.screen() {
        Screen::Library { folder, .. } => folder.clone(),
        _ => panic!("not in the library"),
    }
}

fn library_selected(app: &TestApp) -> Option<String> {
    match app.screen() {
        Screen::Library { selected, .. } => selected.clone(),
        _ => None,
    }
}

#[test]
fn first_present_failure_makes_start_fail() {
    let (_dir, mut app) = flaky_app(Rc::new(Cell::new(true)));
    assert!(app.start().is_err());
}

#[test]
fn repeated_present_failures_in_loop_make_check_fail() {
    let fail = Rc::new(Cell::new(false));
    let (_dir, mut app) = flaky_app(fail.clone());
    app.start().unwrap();

    fail.set(true);
    app.go_library(String::new(), 0, None, None);
    app.go_library(String::new(), 0, None, None);
    assert!(app.check_display().is_ok(), "two failures are tolerated");
    app.go_library(String::new(), 0, None, None);
    assert!(
        app.check_display().is_err(),
        "third failure in a row is fatal"
    );
}

#[test]
fn success_resets_present_failure_count() {
    let fail = Rc::new(Cell::new(false));
    let (_dir, mut app) = flaky_app(fail.clone());
    app.start().unwrap();

    fail.set(true);
    app.go_library(String::new(), 0, None, None);
    app.go_library(String::new(), 0, None, None);
    fail.set(false);
    app.go_library(String::new(), 0, None, None);
    fail.set(true);
    app.go_library(String::new(), 0, None, None);
    app.go_library(String::new(), 0, None, None);
    assert!(
        app.check_display().is_ok(),
        "count restarted after a success"
    );
}

#[test]
fn start_version_line_is_held_while_exported_and_written_on_eject() {
    let (_dir, mut app) = setup();
    app.usb.state = UsbState::Configured;
    app.set_version_line("folio 0.0-test".to_string());
    app.start().unwrap();
    assert!(app.usb_exported);
    assert!(
        !log_text(&app).contains("folio 0.0-test"),
        "nothing is written while the Mac has the drive"
    );
    unplug(&mut app);
    assert!(
        log_text(&app).contains("folio 0.0-test"),
        "the held version line is written on eject; log was {}",
        log_text(&app)
    );
}

#[test]
fn start_shows_library() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(app.display.present_count() >= 1);
}

#[test]
fn shutdown_stops_upload_turns_wifi_off_and_saves_library() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    assert!(app.wifi.enabled);
    let _ = fs::remove_file(&app.paths.library);

    app.shutdown();
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());
    assert!(app.paths.library.exists());
}

#[test]
fn shutdown_saves_and_stops_upload_even_if_the_exit_frame_panics() {
    let explode = Rc::new(Cell::new(false));
    let (_dir, mut app) = panic_app(explode.clone());
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.open_book("long.txt");
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    app.on_gesture(Gesture::Tap { x: 350, y: 40 }); // Wi-Fi Upload
    assert!(app.upload.is_some());
    assert!(app.wifi.enabled);
    let _ = fs::remove_file(&app.paths.library);

    // The exit-frame render panics: shutdown must still save first,
    // stop the upload, turn Wi-Fi off, and catch the panic.
    explode.set(true);
    app.shutdown();
    assert!(
        app.paths.library.exists(),
        "library saved even though the exit frame panicked"
    );
    assert!(app.upload.is_none(), "upload stopped");
    assert!(!app.wifi.enabled, "Wi-Fi off");
    assert!(app.exit_frame_drawn);
}

#[test]
fn shutdown_saves_the_reading_position() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.open_book("long.txt");
    assert!(matches!(app.screen(), Screen::Reader { .. }));
    let _ = fs::remove_file(&app.paths.library);

    app.shutdown();
    assert!(app.paths.library.exists());
}

fn log_text(app: &TestApp) -> String {
    fs::read_to_string(&app.paths.log).unwrap_or_default()
}

#[test]
fn exit_button_quits() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let outcome = app.on_gesture(Gesture::Tap { x: 550, y: 40 });
    assert_eq!(outcome, Outcome::Exit);
}

#[test]
fn exit_button_and_shutdown_show_the_exit_frame_once() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let presents = app.display.present_count();
    // The Exit button's shutdown shows "Returning to Kindle…".
    assert_eq!(
        app.on_gesture(Gesture::Tap { x: 550, y: 40 }),
        Outcome::Exit
    );
    assert_eq!(app.display.present_count(), presents + 1);
    // The caller's second shutdown (main.rs) must not refresh it again.
    app.shutdown();
    assert_eq!(app.display.present_count(), presents + 1);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn shutdown_draws_no_exit_frame_while_the_mac_has_the_drive() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    plug_in(&mut app);
    assert!(app.usb_exported);
    let presents = app.display.present_count();
    app.shutdown();
    assert_eq!(
        app.display.present_count(),
        presents,
        "the drive belongs to the Mac: no frame, and no writes"
    );
    assert_eq!(app.power.suspend_count, 0);
}

/// Sends one `.txt` file to the upload server as a multipart POST.
fn post_txt(port: u16, name: &str, content: &str) {
    const B: &str = "folioTestBoundary";
    let body = format!(
        "--{B}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n{content}\r\n--{B}--\r\n"
    );
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
         Content-Type: multipart/form-data; boundary={B}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body.as_bytes()).unwrap();
    let mut out = Vec::new();
    let _ = std::io::Read::read_to_end(&mut s, &mut out);
}

fn upload_received(app: &TestApp) -> Vec<String> {
    match &app.upload_view {
        UploadView::Ready { received, .. } => received.clone(),
        _ => Vec::new(),
    }
}

/// Opens the Upload screen on the loopback server and returns its port.
fn open_upload(app: &mut TestApp) -> u16 {
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    let url = match &app.upload_view {
        UploadView::Ready { url, .. } => url.clone(),
        _ => panic!("expected Ready"),
    };
    url.rsplit(':').next().unwrap().parse().unwrap()
}

/// Ticks until an upload received on the server leaves its pending toast.
fn tick_until_upload_toast(app: &mut TestApp) {
    for _ in 0..100 {
        app.on_tick();
        if app.pending_toast.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(app.pending_toast.is_some(), "the upload left a toast");
}

// ----- USB drive mode (DESIGN §7.9) -----

/// The Mac mounts the drive: the gadget reports CONFIGURED.
fn plug_in(app: &mut TestApp) {
    app.usb.state = UsbState::Configured;
    app.on_tick();
}

/// The Mac ejects the drive: the gadget leaves CONFIGURED.
fn unplug(app: &mut TestApp) {
    app.usb.state = UsbState::Disconnected;
    app.on_tick();
}

fn file_bytes(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

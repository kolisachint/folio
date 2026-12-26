//! Shared helpers for the `App` tests (test displays, taps and the library helpers), and the
//! tests for start, present failures, shutdown and the exit button. The other files hold the
//! tests for their area: `power`, `library`, `reader` and `upload`.

mod ahead;
mod audit;
mod hindi;
mod library;
mod monkey;
mod power;
mod reader;
mod upload;

use super::*;
use crate::scene::Action;
use folio_hal::mock::{MockDisplay, MockPower, MockUsb, MockWifi};
use folio_hal::RefreshMode;
use std::cell::{Cell, RefCell};
use std::fs;
use std::rc::Rc;
use tempfile::{tempdir, TempDir};

/// Held by every test that starts an upload server. Two servers that bind at
/// once could reuse a port freed by another test, so a test that checks its
/// own server has stopped holds this lock for its whole length.
static SERVER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes the server lock. A poisoned lock is still usable.
pub(super) fn server_lock() -> std::sync::MutexGuard<'static, ()> {
    SERVER_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

type TestApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

/// A display that wraps `MockDisplay`. While `fail` is set, every present errors.
pub(super) struct FlakyDisplay {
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

/// `(present count, library.json text)` recorded at each `wait_idle`.
type WaitSnapshots = Rc<RefCell<Vec<(u32, String)>>>;

/// A display that wraps `MockDisplay`. On each `wait_idle` it records what
/// `library.json` holds and how many frames were presented, so a test can
/// check the saves and the frame came before the panel wait. While `fail`
/// is set, `wait_idle` errors.
pub(super) struct WaitWatchDisplay {
    inner: MockDisplay,
    library: std::path::PathBuf,
    fail: Rc<Cell<bool>>,
    seen: WaitSnapshots,
}

impl WaitWatchDisplay {
    pub(super) fn new(library: std::path::PathBuf, fail: Rc<Cell<bool>>) -> (Self, WaitSnapshots) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        (
            WaitWatchDisplay {
                inner: MockDisplay::new(600, 800),
                library,
                fail,
                seen: seen.clone(),
            },
            seen,
        )
    }

    pub(super) fn present_count(&self) -> u32 {
        self.inner.present_count()
    }
}

impl Display for WaitWatchDisplay {
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }

    fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
        self.inner.present(gray, mode)
    }

    fn wait_idle(&mut self) -> Result<(), HalError> {
        let saved = fs::read_to_string(&self.library).unwrap_or_default();
        self.seen
            .borrow_mut()
            .push((self.inner.present_count(), saved));
        self.inner.wait_idle()?;
        if self.fail.get() {
            return Err(HalError::Format("panel wait timed out".into()));
        }
        Ok(())
    }
}

/// A display that wraps `MockDisplay`. While `panic` is set, every present panics.
pub(super) struct PanicDisplay {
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

pub(super) fn panic_app(
    panic: Rc<Cell<bool>>,
) -> (TempDir, App<PanicDisplay, MockPower, MockWifi, MockUsb>) {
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

pub(super) fn flaky_app(
    fail: Rc<Cell<bool>>,
) -> (TempDir, App<FlakyDisplay, MockPower, MockWifi, MockUsb>) {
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
pub(super) fn write_epub(path: &std::path::Path, chapters: usize) {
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

pub(super) fn words(n: usize) -> String {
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

pub(super) fn setup() -> (TempDir, TestApp) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    fs::write(paths.books.join("short.txt"), words(20)).unwrap();
    // The first-run tip would cover the page and take the taps; tests that
    // need it set `tip` themselves.
    let mut config = Config::default();
    config.ui.tip_seen = true;
    let app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    (dir, app)
}

/// Taps the centre of the enabled area of `action` on the frame on screen.
pub(super) fn tap_action<D: Display, P: Power, W: Wifi, U: Usb>(
    app: &mut App<D, P, W, U>,
    action: &Action,
) {
    let g = app
        .tap_action(action)
        .unwrap_or_else(|| panic!("{action:?} is not on screen"));
    app.on_gesture(g);
}

/// True when `action` is an enabled area on the frame on screen.
pub(super) fn on_screen(app: &TestApp, action: &Action) -> bool {
    app.find_hot(action).is_some()
}

/// Long-presses the centre of the enabled area of `action`.
pub(super) fn long_press_action(app: &mut TestApp, action: &Action) {
    let g = match app.tap_action(action) {
        Some(Gesture::Tap { x, y }) => Gesture::LongPress { x, y },
        _ => panic!("{action:?} is not on screen"),
    };
    app.on_gesture(g);
}

/// The listing index of the item `rel` on Home.
pub(super) fn tile_index(app: &TestApp, rel: &str) -> usize {
    app.listing.iter().position(|i| i.rel() == rel).unwrap()
}

/// Turns Home to the page that shows the tile at `index`.
pub(super) fn go_to_tile_page(app: &mut TestApp, index: usize) {
    let page = index / crate::scene::TILES_PER_PAGE;
    while app.lib_page < page {
        tap_action(app, &Action::LibNext);
    }
}

/// Taps the tile of the book or folder `rel` on the page that shows it.
pub(super) fn tap_tile(app: &mut TestApp, rel: &str) {
    let index = tile_index(app, rel);
    go_to_tile_page(app, index);
    tap_action(app, &Action::Tile(index));
}

/// Long-presses the tile of `rel` (opens its item sheet).
pub(super) fn long_press_tile(app: &mut TestApp, rel: &str) {
    let index = tile_index(app, rel);
    go_to_tile_page(app, index);
    long_press_action(app, &Action::Tile(index));
}

/// Opens the Menu sheet and taps Exit to Kindle.
pub(super) fn exit_from_menu(app: &mut TestApp) -> Outcome {
    tap_action(app, &Action::Menu);
    let g = app
        .tap_action(&Action::Exit)
        .expect("Exit is on the Menu sheet");
    app.on_gesture(g)
}

/// Taps the logical point (x, y) of the screen, in the panel's orientation.
pub(super) fn tap_at(app: &mut TestApp, x: i32, y: i32) {
    let g = app.tap_at(x, y);
    app.on_gesture(g);
}

/// Opens the reading menu with a bare tap on the top band of the page.
pub(super) fn open_menu(app: &mut TestApp) {
    tap_at(app, 300, 40);
}

/// Shows Home at its root, first page, with no sheet (a full refresh).
pub(super) fn show_home<D: Display, P: Power, W: Wifi, U: Usb>(app: &mut App<D, P, W, U>) {
    app.set_home(String::new(), 0, None);
    app.present_full();
}

/// A point of Home that no touch area covers (a blank touch).
pub(super) fn blank_point(app: &TestApp) -> (i32, i32) {
    for y in (0..800).step_by(10) {
        for x in (0..600).step_by(10) {
            let hit = app.scene().at(x, y).map(|h| h.action.clone());
            if hit.is_none() || hit == Some(Action::Nothing) {
                return (x, y);
            }
        }
    }
    panic!("no blank point on Home");
}

/// A blank touch on Home: hits nothing, but it still clears a toast.
pub(super) fn touch_blank(app: &mut TestApp) {
    let (x, y) = blank_point(app);
    tap_at(app, x, y);
}

/// Clears the toast with a blank touch. Returns whether one was showing.
pub(super) fn clear_library_toast(app: &mut TestApp) -> bool {
    if app.toast.is_none() {
        return false;
    }
    touch_blank(app);
    true
}

/// Soft-sleeps the app through the idle timer. The Power button never sleeps.
pub(super) fn soft_sleep(app: &mut TestApp) {
    let late = app.last_input + Duration::from_secs(3600);
    app.check_idle_at(late);
    assert!(app.sleeping, "idle sleep");
}

/// Any tap wakes a sleeping app (and is consumed by the wake).
pub(super) fn wake(app: &mut TestApp) {
    app.on_gesture(next());
}

/// Leaves the reader for Home through the reading menu's Books button.
pub(super) fn return_home(app: &mut TestApp) {
    open_menu(app);
    tap_action(app, &Action::Books);
}

pub(super) fn library_message(app: &TestApp) -> Option<String> {
    app.toast.clone()
}

pub(super) fn library_modal(app: &TestApp) -> Option<Sheet> {
    app.sheet.clone()
}

pub(super) fn library_folder(app: &TestApp) -> String {
    app.folder.clone()
}

pub(super) fn next() -> Gesture {
    Gesture::Tap { x: 550, y: 400 }
}

pub(super) fn prev() -> Gesture {
    Gesture::Tap { x: 50, y: 400 }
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
    show_home(&mut app);
    show_home(&mut app);
    assert!(app.check_display().is_ok(), "two failures are tolerated");
    show_home(&mut app);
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
    show_home(&mut app);
    show_home(&mut app);
    fail.set(false);
    show_home(&mut app);
    fail.set(true);
    show_home(&mut app);
    show_home(&mut app);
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
    assert!(matches!(app.screen(), Screen::Home));
    assert!(app.display.present_count() >= 1);
}

#[test]
fn shutdown_stops_upload_turns_wifi_off_and_saves_library() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    assert!(app.wifi.enabled);
    let _ = fs::remove_file(&app.paths.library);

    app.shutdown();
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());
    assert!(app.paths.library.exists());
}

#[test]
fn shutdown_saves_and_stops_upload_even_if_the_exit_frame_panics() {
    let _server = server_lock();
    let explode = Rc::new(Cell::new(false));
    let (_dir, mut app) = panic_app(explode.clone());
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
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
    assert!(matches!(app.screen(), Screen::Reader));
    let _ = fs::remove_file(&app.paths.library);

    app.shutdown();
    assert!(app.paths.library.exists());
}

fn wait_watch_app(
    fail: Rc<Cell<bool>>,
) -> (
    TempDir,
    App<WaitWatchDisplay, MockPower, MockWifi, MockUsb>,
    WaitSnapshots,
) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    let mut config = Config::default();
    config.ui.tip_seen = true;
    let (display, seen) = WaitWatchDisplay::new(paths.library.clone(), fail);
    let app = App::new(
        display,
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    (dir, app, seen)
}

#[test]
fn shutdown_saves_before_the_exit_frame_wait() {
    let (_dir, mut app, seen) = wait_watch_app(Rc::new(Cell::new(false)));
    app.start().unwrap();
    app.open_book("long.txt");
    app.on_gesture(next());
    assert!(app.pos_dirty, "page turn deferred the save");
    let _ = fs::remove_file(&app.paths.library);

    app.shutdown();

    let seen = seen.borrow();
    assert_eq!(seen.len(), 1, "the exit frame is waited on once");
    let (presents, saved) = &seen[0];
    assert_eq!(
        *presents,
        app.display.present_count(),
        "the exit frame was sent first"
    );
    assert_eq!(
        saved,
        &fs::read_to_string(&app.paths.library).unwrap(),
        "library.json was written before wait_idle"
    );
    let (lib, _) = Library::load(&app.paths.library);
    let pos = lib.books["long.txt"].pos;
    assert!(
        pos.block > 0 || pos.char > 0,
        "position saved before wait: {pos:?}"
    );
}

#[test]
fn soft_sleep_saves_before_the_sleep_frame_wait() {
    let (_dir, mut app, seen) = wait_watch_app(Rc::new(Cell::new(false)));
    app.start().unwrap();
    app.open_book("long.txt");
    app.on_gesture(next());
    assert!(app.pos_dirty, "page turn deferred the save");
    let _ = fs::remove_file(&app.paths.library);

    app.do_sleep();

    assert!(app.sleeping);
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1, "the sleep frame is waited on once");
    let (presents, saved) = &seen[0];
    assert_eq!(
        *presents,
        app.display.present_count(),
        "the sleep frame was sent first"
    );
    assert_eq!(
        saved,
        &fs::read_to_string(&app.paths.library).unwrap(),
        "library.json was written before wait_idle"
    );
    let (lib, _) = Library::load(&app.paths.library);
    let pos = lib.books["long.txt"].pos;
    assert!(
        pos.block > 0 || pos.char > 0,
        "position saved before wait: {pos:?}"
    );
}

#[test]
fn usb_connect_waits_for_its_frame() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let waits = app.display.wait_idle_count();
    plug_in(&mut app);
    assert_eq!(app.display.wait_idle_count(), waits + 1);
}

#[test]
fn wait_idle_error_is_logged_and_not_a_present_failure() {
    let (_dir, mut app, seen) = wait_watch_app(Rc::new(Cell::new(true)));
    app.start().unwrap();
    app.open_book("long.txt");
    app.shutdown();
    assert_eq!(seen.borrow().len(), 1);
    assert_eq!(
        app.present_failures, 0,
        "a wait error is not a present failure"
    );
    assert!(
        app.display_fault.is_none(),
        "a wait error does not fault the display"
    );
    let log = String::from_utf8_lossy(&fs::read(&app.paths.log).unwrap_or_default()).into_owned();
    assert!(
        log.contains("display wait:"),
        "the wait error is logged:\n{log}"
    );
    assert!(
        !log.contains("present ("),
        "not logged as a present failure:\n{log}"
    );
}

pub(super) fn log_text(app: &TestApp) -> String {
    fs::read_to_string(&app.paths.log).unwrap_or_default()
}

#[test]
fn exit_button_quits() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let outcome = exit_from_menu(&mut app);
    assert_eq!(outcome, Outcome::Exit);
}

#[test]
fn exit_button_and_shutdown_show_the_exit_frame_once() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    let presents = app.display.present_count();
    // The Exit button's shutdown shows "Returning to Kindle…".
    let g = app
        .tap_action(&Action::Exit)
        .expect("Exit on the Menu sheet");
    assert_eq!(app.on_gesture(g), Outcome::Exit);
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
pub(super) fn post_txt(port: u16, name: &str, content: &str) {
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

pub(super) fn upload_received(app: &TestApp) -> Vec<String> {
    match &app.upload_state {
        UploadState::Ready { received, .. } => received.clone(),
        _ => Vec::new(),
    }
}

/// Opens the Upload screen on the loopback server and returns its port.
pub(super) fn open_upload(app: &mut TestApp) -> u16 {
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    tap_action(app, &Action::Wifi);
    let url = match &app.upload_state {
        UploadState::Ready { url, .. } => url.clone(),
        _ => panic!("expected Ready"),
    };
    url.rsplit(':').next().unwrap().parse().unwrap()
}

/// Ticks until an upload received on the server leaves its pending toast.
pub(super) fn tick_until_upload_toast(app: &mut TestApp) {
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
pub(super) fn plug_in(app: &mut TestApp) {
    app.usb.state = UsbState::Configured;
    app.on_tick();
}

/// The Mac ejects the drive: the gadget leaves CONFIGURED.
pub(super) fn unplug(app: &mut TestApp) {
    app.usb.state = UsbState::Disconnected;
    app.on_tick();
}

pub(super) fn file_bytes(path: &Path) -> Option<Vec<u8>> {
    fs::read(path).ok()
}

//! Screenshot driver for `folio render --screens`, `--landscape` and `--formats`
//! (dev tool).
//!
//! Each shot boots the real app with the mock HAL on a throwaway library,
//! drives it by the touch areas it draws (`App::tap_action`), and writes what
//! the display showed to a PNG.

use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use folio_hal::mock::{MockDisplay, MockPower, MockUsb, MockWifi};
use folio_hal::usb::UsbState;

use crate::app::{App, Screen};
use crate::book::sample_pdf;
use crate::config::{Config, Orientation};
use crate::library;
use crate::scene::Action;
use crate::storage::Paths;

type MockApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

/// Books for the format shots: `(file in tests/fixtures, tag for its PNGs)`.
const FORMAT_BOOKS: [(&str, &str); 8] = [
    ("alice-epub2.epub", "epub2"),
    ("hindi-epub3.epub", "hindi"),
    ("moby-epub3.epub", "epub3"),
    ("three-page.pdf", "pdf"),
    ("utf8-long.txt", "txt"),
    ("sample.md", "md"),
    ("latin1.txt", "latin1"),
    ("crlf.txt", "crlf"),
];

/// Sample text used for the seeded `.txt` books.
fn lorem(title: &str, paragraphs: usize) -> String {
    let mut out = format!("{title}\n\n");
    let base = "The quick brown fox jumps over the lazy dog while the library keeps its \
                 folders in order. Every book keeps its place when it is moved, and every \
                 page turn is a full refresh on the panel.";
    for i in 0..paragraphs {
        out.push_str(&format!("{base} Paragraph {}.\n\n", i + 1));
    }
    out
}

/// Creates the throwaway library under `root/books` and returns the paths.
fn seed(root: &Path) -> Result<Paths, String> {
    if root.exists() {
        fs::remove_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    let paths = Paths::new(root);
    paths.prepare().map_err(|e| e.to_string())?;
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/sample-book/README.md");
    let md = fs::read_to_string(&sample).map_err(|e| format!("{}: {e}", sample.display()))?;
    let b = &paths.books;
    fs::write(b.join("sample.md"), md).map_err(|e| e.to_string())?;
    fs::write(b.join("notes.txt"), lorem("Notes", 6)).map_err(|e| e.to_string())?;
    fs::write(b.join("poems.txt"), lorem("Poems", 4)).map_err(|e| e.to_string())?;
    fs::write(b.join("letters.txt"), lorem("Letters", 3)).map_err(|e| e.to_string())?;
    fs::write(b.join("short.txt"), lorem("A short story", 2)).map_err(|e| e.to_string())?;
    fs::create_dir_all(b.join("Fiction")).map_err(|e| e.to_string())?;
    fs::write(b.join("Fiction/Dune.txt"), lorem("Dune", 8)).map_err(|e| e.to_string())?;
    fs::write(b.join("Fiction/Emma.txt"), lorem("Emma", 5)).map_err(|e| e.to_string())?;
    fs::write(
        b.join("Manual.pdf"),
        sample_pdf("Manual", &["First page of the manual", "Second page"]),
    )
    .map_err(|e| e.to_string())?;
    fs::create_dir_all(b.join("Reference")).map_err(|e| e.to_string())?;
    fs::write(b.join("Reference/Ten Notes.txt"), lorem("Ten Notes", 2))
        .map_err(|e| e.to_string())?;
    // A tall page of text lines, so a fit-width view can scroll down it. The
    // lines are joined inside the page's one text string: each `) Tj` moves
    // down 40 points and starts the next line.
    let lines: Vec<String> = (1..=14)
        .map(|i| format!("Line {i} of the long manual"))
        .collect();
    fs::write(
        b.join("Long.pdf"),
        sample_pdf("Long manual", &[&lines.join(") Tj 0 -40 Td (")]),
    )
    .map_err(|e| e.to_string())?;
    // An EPUB with a contents list (NCX), for the Contents sheet.
    let alice = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/alice-epub2.epub");
    fs::copy(&alice, b.join("Alice.epub")).map_err(|e| format!("{}: {e}", alice.display()))?;
    Ok(paths)
}

/// Boots the app on `paths` in `orientation`, with the tip already seen so
/// shots show the reader without it unless a shot asks for it.
fn boot(paths: Paths, orientation: Orientation, tip: bool) -> Result<MockApp, String> {
    let mut config = Config::default();
    config.display.orientation = orientation;
    config.ui.tip_seen = !tip;
    // The v6 shots show a battery at 82 percent.
    let power = MockPower {
        battery: Some(82),
        ..MockPower::default()
    };
    let mut app = App::new(
        MockDisplay::new(600, 800),
        power,
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    app.upload_addr = "127.0.0.1:0".to_string();
    app.start().map_err(|e| format!("start: {e:?}"))?;
    Ok(app)
}

/// Taps the enabled area of `action` on the frame on screen.
fn act(app: &mut MockApp, action: Action) -> Result<(), String> {
    let g = app
        .tap_action(&action)
        .ok_or_else(|| format!("{action:?} is not on screen"))?;
    app.on_gesture(g);
    Ok(())
}

/// Writes the display's last frame as a grey PNG, the way the screen shows
/// it (in landscape, turned back from the panel's layout).
fn snap(app: &MockApp, out: &Path, name: &str, made: &mut Vec<PathBuf>) -> Result<(), String> {
    let frame = app
        .logical_frame(app.display.last_frame())
        .ok_or("frame size")?;
    let (w, h) = app.screen_size();
    let img = image::GrayImage::from_raw(w, h, frame).ok_or("frame size")?;
    let path = out.join(format!("{name}.png"));
    img.save(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    made.push(path);
    Ok(())
}

/// The Home action that opens the item `name` of folder `folder` ("" is the
/// root), turning to its page first. Folders come first in the listing.
fn open_item(app: &mut MockApp, root: &Path, folder: &str, name: &str) -> Result<(), String> {
    let items = library::list_folder(&root.join("books"), folder).map_err(|e| e.to_string())?;
    let index = items
        .iter()
        .position(|i| i.name() == name)
        .ok_or_else(|| format!("{name} not in the library"))?;
    for _ in 0..index / crate::scene::TILES_PER_PAGE {
        act(app, Action::LibNext)?;
    }
    act(app, Action::Tile(index))
}

/// A bare tap right of the reader's text: the next page (portrait).
fn forward(app: &mut MockApp) {
    let g = app.tap_at(550, 400);
    app.on_gesture(g);
}

/// A bare tap on the reader's top band: opens the reading menu.
fn open_menu(app: &mut MockApp) {
    let g = app.tap_at(300, 40);
    app.on_gesture(g);
}

/// Render every portrait screen into `out` and return the PNG paths written.
pub fn render_all(out: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let root = out.join("lib-root");
    let mut made = Vec::new();
    let fresh =
        |tip: bool| -> Result<MockApp, String> { boot(seed(&root)?, Orientation::Portrait, tip) };

    snap(&fresh(false)?, out, "home", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Menu)?;
    snap(&app, out, "home-menu", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Menu)?;
    act(&mut app, Action::PickOn)?;
    act(&mut app, Action::Tile(0))?;
    snap(&app, out, "home-item", &mut made)?;
    act(&mut app, Action::ItemMove)?;
    snap(&app, out, "home-move", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Menu)?;
    act(&mut app, Action::PickOn)?;
    act(&mut app, Action::Tile(0))?;
    act(&mut app, Action::ItemDelete)?;
    snap(&app, out, "home-delete", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Menu)?;
    act(&mut app, Action::NewFolder)?;
    snap(&app, out, "home-newfolder", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Menu)?;
    act(&mut app, Action::KidsOn)?;
    snap(&app, out, "home-kids-ask", &mut made)?;
    act(&mut app, Action::KidsOk)?;
    snap(&app, out, "home-kids", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Tile(0))?;
    snap(&app, out, "home-folder", &mut made)?;

    let mut app = fresh(false)?;
    open_item(&mut app, &root, "", "notes.txt")?;
    snap(&app, out, "reader", &mut made)?;
    open_menu(&mut app);
    snap(&app, out, "reader-menu", &mut made)?;
    act(&mut app, Action::Letters)?;
    snap(&app, out, "reader-letters", &mut made)?;

    // Home after reading: the keep-reading card shows the last book.
    let mut app = fresh(false)?;
    open_item(&mut app, &root, "", "notes.txt")?;
    open_menu(&mut app);
    act(&mut app, Action::Books)?;
    snap(&app, out, "home-keep-reading", &mut made)?;

    // An EPUB with contents: the list, and a chapter opened from it.
    let mut app = fresh(false)?;
    open_item(&mut app, &root, "", "Alice.epub")?;
    open_menu(&mut app);
    act(&mut app, Action::Toc)?;
    snap(&app, out, "epub-contents", &mut made)?;
    act(&mut app, Action::Goto(1))?;
    open_menu(&mut app);
    snap(&app, out, "epub-menu", &mut made)?;

    let mut app = fresh(true)?;
    open_item(&mut app, &root, "", "poems.txt")?;
    snap(&app, out, "reader-tip", &mut made)?;

    let mut app = fresh(false)?;
    open_item(&mut app, &root, "", "Manual.pdf")?;
    snap(&app, out, "pdf", &mut made)?;
    open_menu(&mut app);
    snap(&app, out, "pdf-menu", &mut made)?;

    // Zoomed in by a pinch: the corner map shows the place in the page.
    let mut app = fresh(false)?;
    open_item(&mut app, &root, "", "Manual.pdf")?;
    app.on_gesture(folio_hal::Gesture::PinchEnd {
        ratio: 2000,
        cx: 300,
        cy: 400,
    });
    snap(&app, out, "pdf-zoomed", &mut made)?;

    let mut app = fresh(false)?;
    app.wifi.address = Some(Ipv4Addr::new(192, 168, 1, 50));
    app.wifi_iface = "lo0".to_string();
    act(&mut app, Action::Wifi)?;
    for _ in 0..3 {
        app.on_tick();
    }
    snap(&app, out, "upload", &mut made)?;
    act(&mut app, Action::Done)?;

    let mut app = fresh(false)?;
    app.wifi.address = None;
    app.wifi_timeout = Duration::ZERO;
    act(&mut app, Action::Wifi)?;
    for _ in 0..3 {
        app.on_tick();
    }
    snap(&app, out, "upload-nowifi", &mut made)?;

    let mut app = fresh(false)?;
    open_item(&mut app, &root, "", "short.txt")?;
    for _ in 0..400 {
        if matches!(app.screen(), Screen::EndOfBook) {
            break;
        }
        forward(&mut app);
    }
    snap(&app, out, "end", &mut made)?;

    let mut app = fresh(false)?;
    act(&mut app, Action::Menu)?;
    act(&mut app, Action::Sleep)?;
    snap(&app, out, "sleep", &mut made)?;

    let mut app = fresh(false)?;
    app.usb.state = UsbState::Configured;
    app.on_tick();
    snap(&app, out, "usb", &mut made)?;
    Ok(made)
}

/// The landscape screens (800 by 600): Home, the reader and its menu, the
/// PDF scrolled, and the Upload screen.
pub fn render_landscape(out: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let root = out.join("lib-land-root");
    let mut made = Vec::new();
    let fresh = || -> Result<MockApp, String> { boot(seed(&root)?, Orientation::Landscape, false) };

    snap(&fresh()?, out, "land-home", &mut made)?;

    let mut app = fresh()?;
    act(&mut app, Action::Menu)?;
    snap(&app, out, "land-home-menu", &mut made)?;

    let mut app = fresh()?;
    open_item(&mut app, &root, "", "notes.txt")?;
    snap(&app, out, "land-reader", &mut made)?;
    open_menu(&mut app);
    snap(&app, out, "land-reader-menu", &mut made)?;

    // The tall page: fit to the width, it is taller than the view, so a tap
    // scrolls it a screen (and the page stays).
    let mut app = fresh()?;
    open_item(&mut app, &root, "", "Long.pdf")?;
    snap(&app, out, "land-pdf", &mut made)?;
    let g = app.tap_at(750, 300);
    app.on_gesture(g);
    let (page, pan) = app.reader_page_and_pan().ok_or("no book open")?;
    if page != 0 || pan <= 0.0 {
        return Err(format!(
            "the landscape PDF did not scroll: page {page}, pan {pan}"
        ));
    }
    snap(&app, out, "land-pdf-scrolled", &mut made)?;

    let mut app = fresh()?;
    app.wifi.address = Some(Ipv4Addr::new(192, 168, 1, 50));
    app.wifi_iface = "lo0".to_string();
    act(&mut app, Action::Wifi)?;
    for _ in 0..3 {
        app.on_tick();
    }
    snap(&app, out, "land-upload", &mut made)?;
    Ok(made)
}

/// Each sample format: the first page, a later page, and the reader menu.
/// `folio render --formats DIR`.
pub fn render_formats(out: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let root = out.join("formats-root");
    if root.exists() {
        fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    let paths = Paths::new(&root);
    paths.prepare().map_err(|e| e.to_string())?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for file in FORMAT_BOOKS.iter().map(|b| b.0) {
        let src = fixtures.join(file);
        fs::copy(&src, paths.books.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    let mut made = Vec::new();
    let mut app = boot(paths, Orientation::Portrait, false)?;
    for (file, tag) in FORMAT_BOOKS {
        open_item(&mut app, &root, "", file)?;
        snap(&app, out, &format!("{tag}-p1"), &mut made)?;
        forward(&mut app);
        snap(&app, out, &format!("{tag}-p2"), &mut made)?;
        open_menu(&mut app);
        snap(&app, out, &format!("{tag}-menu"), &mut made)?;
        // The menu's Books button leaves the book for the next format.
        act(&mut app, Action::Books)?;
    }
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_list_names_existing_fixtures() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for (file, _) in FORMAT_BOOKS {
            assert!(fixtures.join(file).exists(), "{file} is missing");
        }
    }
}

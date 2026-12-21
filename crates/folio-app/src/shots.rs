//! Screenshot driver for `folio render --screens` (spec: dev tool).
//!
//! Seeds a throwaway library, then drives the real app with the mock HAL
//! and taps, and writes what the display showed to one PNG per screen.

use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use folio_hal::mock::{MockDisplay, MockPower, MockUsb, MockWifi};
use folio_hal::{Gesture, Rotation};

use crate::app::{App, Screen};
use crate::book::sample_pdf;
use crate::config::{Config, Orientation};
use crate::library;
use crate::storage::Paths;
use crate::zones::{Geom, LIB_ACTION_W, LIB_LIST_TOP, LIB_ROW_H};

type MockApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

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
    Ok(paths)
}

/// Writes the display's last frame as a grey PNG, the way the reader sees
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

/// Tap centre of library row `i` on the list (body, x 300).
fn row(i: i32) -> Gesture {
    Gesture::Tap {
        x: 300,
        y: LIB_LIST_TOP + i * LIB_ROW_H + 50,
    }
}

/// Tap the select box of row `i`.
fn select(i: i32) -> Gesture {
    Gesture::Tap {
        x: 50,
        y: LIB_LIST_TOP + i * LIB_ROW_H + 50,
    }
}

/// Tap an action cell (0 Back, 1 + Folder, 2 Move, 3 Delete).
fn action(i: i32) -> Gesture {
    Gesture::Tap {
        x: i * LIB_ACTION_W + 75,
        y: 140,
    }
}

/// Opens a root-level book by file name: pages to its page, then taps its row.
fn open_book(app: &mut MockApp, root: &Path, name: &str) -> Result<(), String> {
    let items = library::list_folder(&root.join("books"), "").map_err(|e| e.to_string())?;
    let index = items
        .iter()
        .position(|i| i.rel() == name)
        .ok_or_else(|| format!("{name} not in the library"))?;
    let want = index / crate::zones::LIB_ROWS_PER_PAGE;
    let cur = match app.screen() {
        Screen::Library { page, .. } => *page,
        _ => 0,
    };
    for _ in cur..want {
        app.on_gesture(Gesture::Tap { x: 550, y: 750 }); // Next page
    }
    for _ in want..cur {
        app.on_gesture(Gesture::Tap { x: 50, y: 750 }); // Prev page
    }
    let on_page = index % crate::zones::LIB_ROWS_PER_PAGE;
    app.on_gesture(row(on_page as i32));
    Ok(())
}

/// Render every screen into `out` and return the PNG paths written.
pub fn render_all(out: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let root = out.join("lib-root");
    let paths = seed(&root)?;
    let mut made = Vec::new();

    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    app.upload_addr = "127.0.0.1:0".to_string();
    app.start().map_err(|e| format!("start: {e:?}"))?;
    snap(&app, out, "library", &mut made)?;

    // Home: Fiction and Reference come first, then the files A to Z.
    app.on_gesture(select(3)); // notes.txt
    snap(&app, out, "library-selected", &mut made)?;

    app.on_gesture(action(2)); // Move
    snap(&app, out, "move", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 10, y: 400 }); // tap outside: cancel

    app.on_gesture(action(3)); // Delete
    snap(&app, out, "delete", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 150, y: 470 }); // Cancel

    app.on_gesture(action(1)); // + Folder
    snap(&app, out, "newfolder", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 370, y: 760 }); // Cancel (keyboard row 4)

    // Open the sample book, turn two pages, then the reader menu.
    open_book(&mut app, &root, "sample.md")?;
    app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    snap(&app, out, "reader", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // centre tap: menu
    snap(&app, out, "reader-menu", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 150, y: 40 }); // Library

    // Upload: Wi-Fi from the library bar.
    app.wifi.address = Some(Ipv4Addr::new(192, 168, 1, 50));
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    for _ in 0..5 {
        app.on_tick();
        std::thread::sleep(Duration::from_millis(10));
    }
    snap(&app, out, "upload", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done

    // Wi-Fi with no address: the retry screen (the timeout has passed).
    app.wifi.address = None;
    app.wifi_timeout = Duration::ZERO;
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    for _ in 0..3 {
        app.on_tick();
    }
    snap(&app, out, "nowifi", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    app.wifi.address = Some(Ipv4Addr::new(192, 168, 1, 50));
    app.wifi_timeout = Duration::from_secs(30);

    // Sleep, then wake.
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    snap(&app, out, "sleep", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });

    // The end of a short book.
    open_book(&mut app, &root, "short.txt")?;
    for _ in 0..400 {
        if matches!(app.screen(), Screen::EndOfBook) {
            break;
        }
        app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    }
    snap(&app, out, "end", &mut made)?;

    // A PDF zoomed to 150%, with the pan pad in the menu.
    app.on_gesture(Gesture::Tap { x: 300, y: 560 }); // End screen: Library
    open_book(&mut app, &root, "Manual.pdf")?;
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    app.on_gesture(Gesture::Tap { x: 550, y: 40 }); // Zoom+
    app.on_gesture(Gesture::Tap { x: 550, y: 40 }); // Zoom+
                                                    // The menu covers the top 150 px and the bottom panel, so close it for the
                                                    // page shot; the zoomed page then shows its text at the top.
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    snap(&app, out, "pdf-zoom", &mut made)?;
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu back, with the pan pad

    // An empty folder: create it on disk, then open it from the library.
    fs::create_dir_all(root.join("books").join("Empty")).map_err(|e| e.to_string())?;
    app.on_gesture(Gesture::Tap { x: 150, y: 40 }); // Library (in the menu)
    app.on_gesture(row(0)); // "Empty" sorts first among the folders
    snap(&app, out, "empty-folder", &mut made)?;
    Ok(made)
}

/// Books for `render_formats`: one per format, from `tests/fixtures`.
const FORMAT_BOOKS: [(&str, &str); 7] = [
    ("alice-epub2.epub", "epub2"),
    ("moby-epub3.epub", "epub3"),
    ("three-page.pdf", "pdf"),
    ("utf8-long.txt", "txt"),
    ("sample.md", "md"),
    ("latin1.txt", "latin1"),
    ("crlf.txt", "crlf"),
];

/// Screens for each format: the first page, a later page and the reader menu
/// (and the zoomed PDF page). `folio render --formats DIR`.
pub fn render_formats(out: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let root = out.join("formats-root");
    if root.exists() {
        fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
    }
    let paths = Paths::new(&root);
    paths.prepare().map_err(|e| e.to_string())?;
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for file in FORMAT_BOOKS.iter().map(|b| b.0).chain(["fig.png"]) {
        let src = fixtures.join(file);
        fs::copy(&src, paths.books.join(file)).map_err(|e| format!("{}: {e}", src.display()))?;
    }
    let mut made = Vec::new();
    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    app.upload_addr = "127.0.0.1:0".to_string();
    app.start().map_err(|e| format!("start: {e:?}"))?;
    snap(&app, out, "library", &mut made)?;

    let next = Gesture::Tap { x: 550, y: 400 };
    let menu = Gesture::Tap { x: 300, y: 400 };
    let back = Gesture::Tap { x: 150, y: 40 };
    let larger = Gesture::Tap { x: 550, y: 40 };
    for (file, tag) in FORMAT_BOOKS {
        open_book(&mut app, &root, file)?;
        snap(&app, out, &format!("{tag}-p1"), &mut made)?;
        app.on_gesture(next);
        snap(&app, out, &format!("{tag}-p2"), &mut made)?;
        if tag != "pdf" {
            // A later page: three more turns.
            for _ in 0..3 {
                app.on_gesture(next);
            }
            snap(&app, out, &format!("{tag}-mid"), &mut made)?;
        }
        app.on_gesture(menu);
        snap(&app, out, &format!("{tag}-menu"), &mut made)?;
        if tag == "pdf" {
            app.on_gesture(larger);
            app.on_gesture(larger);
            app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // leave the menu
            app.on_gesture(menu);
            snap(&app, out, "pdf-zoom-menu", &mut made)?;
        }
        app.on_gesture(back);
    }
    Ok(made)
}

/// A tap at logical `(x, y)` on a landscape screen, as the panel reports it.
fn ltap(x: i32, y: i32) -> Gesture {
    let (px, py) = Rotation::Clockwise.logical_to_panel(x, y, 600, 800);
    Gesture::Tap { x: px, y: py }
}

/// Opens a root-level book by file name on the landscape Library.
fn open_book_landscape(app: &mut MockApp, root: &Path, name: &str) -> Result<(), String> {
    let g = Geom::LANDSCAPE;
    const L: Geom = Geom::LANDSCAPE;
    let items = library::list_folder(&root.join("books"), "").map_err(|e| e.to_string())?;
    let index = items
        .iter()
        .position(|i| i.rel() == name)
        .ok_or_else(|| format!("{name} not in the library"))?;
    let want = index / g.lib_rows();
    let cur = match app.screen() {
        Screen::Library { page, .. } => *page,
        _ => 0,
    };
    let nav_y = (g.lib_nav_top() + g.h) / 2;
    for _ in cur..want {
        app.on_gesture(ltap(g.w - 50, nav_y));
    }
    for _ in want..cur {
        app.on_gesture(ltap(50, nav_y));
    }
    let on_page = (index % g.lib_rows()) as i32;
    app.on_gesture(ltap(400, L.lib_list_top() + on_page * L.lib_row_h() + 50));
    Ok(())
}

/// `folio render --landscape DIR`: the main screens in landscape (800 x 600),
/// written as the reader sees them.
pub fn render_landscape(out: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let root = out.join("landscape-root");
    let paths = seed(&root)?;
    let mut made = Vec::new();
    let mut config = Config::default();
    config.display.orientation = Orientation::Landscape;
    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    app.upload_addr = "127.0.0.1:0".to_string();
    app.start().map_err(|e| format!("start: {e:?}"))?;
    let g = Geom::LANDSCAPE;
    const L: Geom = Geom::LANDSCAPE;
    let action = |i: i32| ltap(i * g.lib_action_w() + 75, 90);
    snap(&app, out, "library", &mut made)?;

    app.on_gesture(ltap(50, L.lib_list_top() + 2 * L.lib_row_h() + 50)); // select row 2
    snap(&app, out, "library-selected", &mut made)?;
    app.on_gesture(action(2)); // Move
    snap(&app, out, "move", &mut made)?;
    app.on_gesture(ltap(50, 300)); // outside: cancel
    app.on_gesture(action(3)); // Delete
    snap(&app, out, "delete", &mut made)?;
    app.on_gesture(ltap(20, 300)); // outside: cancel
    app.on_gesture(action(1)); // + Folder
    snap(&app, out, "newfolder", &mut made)?;
    let kb_row4 = g.kb_top() + 3 * g.kb_row_h() + 10;
    app.on_gesture(ltap(500, kb_row4)); // Cancel

    open_book_landscape(&mut app, &root, "sample.md")?;
    app.on_gesture(ltap(750, 300)); // next page
    snap(&app, out, "reader", &mut made)?;
    app.on_gesture(ltap(400, 300)); // menu
    snap(&app, out, "reader-menu", &mut made)?;
    app.on_gesture(ltap(200, 40)); // Library

    app.wifi.address = Some(Ipv4Addr::new(192, 168, 1, 50));
    app.on_gesture(ltap(g.lib_wifi_x() + 50, 40));
    for _ in 0..5 {
        app.on_tick();
        std::thread::sleep(Duration::from_millis(10));
    }
    snap(&app, out, "upload", &mut made)?;
    app.on_gesture(ltap(g.w - 60, 40)); // Done

    app.wifi.address = None;
    app.wifi_timeout = Duration::ZERO;
    app.on_gesture(ltap(g.lib_wifi_x() + 50, 40));
    for _ in 0..3 {
        app.on_tick();
    }
    snap(&app, out, "nowifi", &mut made)?;
    app.on_gesture(ltap(g.w - 60, 40)); // Done

    app.on_gesture(ltap(10, 10));
    snap(&app, out, "sleep", &mut made)?;
    app.on_gesture(ltap(400, 300));

    open_book_landscape(&mut app, &root, "short.txt")?;
    for _ in 0..400 {
        if matches!(app.screen(), Screen::EndOfBook) {
            break;
        }
        app.on_gesture(ltap(750, 300));
    }
    snap(&app, out, "end", &mut made)?;
    let (bx0, by0, _, _) = g.end_button();
    app.on_gesture(ltap(bx0 + 20, by0 + 20)); // Library

    open_book_landscape(&mut app, &root, "Manual.pdf")?;
    snap(&app, out, "pdf", &mut made)?;
    app.on_gesture(ltap(750, 300)); // scroll down
    snap(&app, out, "pdf-scrolled", &mut made)?;
    app.on_gesture(ltap(400, 300)); // menu
    snap(&app, out, "pdf-menu", &mut made)?;
    app.on_gesture(ltap(400, 300)); // hide the menu
    Ok(made)
}

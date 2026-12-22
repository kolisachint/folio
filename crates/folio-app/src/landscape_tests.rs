//! Landscape mode: the rotate button, the turned frame and touches, the
//! 800 x 600 layout, the reader's position across a turn, and the landscape
//! PDF scroll.
//!
//! This module is a child of `app`, so it can read the reader's state.

use super::*;
use crate::zones::{LIB_LIST_TOP, LIB_ROW_H};
use folio_hal::mock::{MockDisplay, MockPower, MockUsb, MockWifi};
use tempfile::{tempdir, TempDir};

type TestApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

const L: Geom = Geom::LANDSCAPE;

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

/// An app on the 600 x 800 mock panel with `config.toml` written from `config_text`.
fn setup(config_text: &str) -> (TempDir, TestApp) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    fs::write(paths.books.join("short.txt"), words(20)).unwrap();
    // Three pages of body text: trimmed to the text, still taller than the
    // 800 px landscape width allows in the view.
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    fs::copy(
        fixtures.join("three-page.pdf"),
        paths.books.join("manual.pdf"),
    )
    .unwrap();
    fs::write(&paths.config, config_text).unwrap();
    let (config, err) = Config::load(&paths.config);
    assert!(err.is_none(), "{err:?}");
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

fn landscape() -> (TempDir, TestApp) {
    setup("[display]\norientation = \"landscape\"\n")
}

/// A tap at logical `(x, y)` on the landscape screen, as the panel reports it.
fn ltap(x: i32, y: i32) -> Gesture {
    let (px, py) = Rotation::Clockwise.logical_to_panel(x, y, 600, 800);
    Gesture::Tap { x: px, y: py }
}

/// The last frame as the reader sees it.
fn logical(app: &TestApp) -> Vec<u8> {
    app.logical_frame(app.display.last_frame()).unwrap()
}

fn px(frame: &[u8], w: u32, x: i32, y: i32) -> u8 {
    frame[(y as u32 * w + x as u32) as usize]
}

/// Opens `rel` from Home on the landscape Library (it must be on page 1).
fn open_landscape(app: &mut TestApp, rel: &str) {
    let i = app.listing.iter().position(|it| it.rel() == rel).unwrap() as i32;
    assert!((i as usize) < L.lib_rows(), "{rel} is on a later page");
    app.on_gesture(ltap(400, L.lib_list_top() + i * L.lib_row_h() + 50));
    assert!(matches!(app.screen(), Screen::Reader { bar: false }));
}

fn config_orientation(app: &TestApp) -> Orientation {
    Config::load(&app.paths.config).0.display.orientation
}

#[test]
fn rotate_button_toggles_saves_and_is_restored_at_start() {
    let (_dir, mut app) = setup("[reader]\nsize = 30\n");
    app.start().unwrap();
    assert_eq!(app.screen_size(), (600, 800));
    // Portrait: the rotate button is left of Wi-Fi, x 300..400.
    app.on_gesture(Gesture::Tap { x: 350, y: 50 });
    assert_eq!(app.orientation(), Orientation::Landscape);
    assert_eq!(app.screen_size(), (800, 600));
    assert_eq!(config_orientation(&app), Orientation::Landscape);
    assert_eq!(
        Config::load(&app.paths.config).0.reader.size,
        30.0,
        "other keys kept"
    );
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
    assert!(matches!(app.screen(), Screen::Library { .. }));

    // A fresh start reads it back.
    let config = Config::load(&app.paths.config).0;
    let mut again = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        Paths::new(app.paths.books.parent().unwrap()),
        config,
    );
    again.start().unwrap();
    assert_eq!(again.screen_size(), (800, 600));

    // Landscape: the rotate button is at logical x 500..600. Back to portrait.
    app.on_gesture(ltap(550, 50));
    assert_eq!(app.orientation(), Orientation::Portrait);
    assert_eq!(app.screen_size(), (600, 800));
    assert_eq!(config_orientation(&app), Orientation::Portrait);
}

#[test]
fn landscape_frame_is_turned_clockwise_for_the_panel() {
    let (_dir, mut app) = landscape();
    app.start().unwrap();
    let panel = app.display.last_frame().to_vec();
    assert_eq!(panel.len(), 600 * 800, "the panel always gets 600 x 800");
    let frame = logical(&app);
    // The frame is exactly the logical canvas turned clockwise.
    assert_eq!(
        Rotation::Clockwise.to_panel(&frame, 600, 800).unwrap(),
        panel
    );
    // The moon (logical top-left) is at the panel's bottom-left, by the USB port.
    let ink = |x0: i32, y0: i32, x1: i32, y1: i32| {
        (y0..y1).any(|y| (x0..x1).any(|x| panel[(y * 600 + x) as usize] < 128))
    };
    assert!(ink(0, 700, 100, 800), "moon at the panel's bottom-left");
    // Logical (50, 50) is panel (50, 749).
    assert_eq!(
        px(&frame, 800, 50, 50),
        panel[(749 * 600 + 50) as usize],
        "same pixel"
    );
}

#[test]
fn landscape_touches_are_turned_back_before_the_hit_test() {
    let (_dir, mut app) = landscape();
    app.start().unwrap();
    // The panel's top-left is the logical top-right: the Exit button.
    assert_eq!(app.on_gesture(Gesture::Tap { x: 5, y: 5 }), Outcome::Exit);

    let (_dir, mut app) = landscape();
    app.start().unwrap();
    // The panel's bottom-left is the logical top-left: the sleep corner.
    app.on_gesture(Gesture::Tap { x: 10, y: 790 });
    assert!(app.is_sleeping());
}

#[test]
fn landscape_library_fills_800_by_600_without_overflow() {
    let (_dir, mut app) = landscape();
    for i in 0..4 {
        fs::write(app.paths.books.join(format!("extra{i}.txt")), words(50)).unwrap();
    }
    app.start().unwrap();
    let f = logical(&app);
    assert_eq!(f.len(), 800 * 600);
    let at = |x, y| px(&f, 800, x, y);
    // The Next button's right edge and the nav row's bottom edge are on screen.
    assert_eq!(at(798, 550), 0, "Next right edge");
    assert_eq!(at(700, 598), 0, "nav bottom edge");
    assert_eq!(at(400, L.lib_nav_top() - 2), 0, "rule above the nav row");
    // Rotate, Wi-Fi and Exit frames sit at the right of the top bar.
    assert_eq!(at(509, 30), 0, "rotate button frame");
    assert_eq!(at(609, 30), 0, "Wi-Fi button frame");
    assert_eq!(at(790, 30), 0, "Exit button frame");
    // Row text never reaches the right edge: only the row rules are there.
    for y in L.lib_list_top()..L.lib_list_bottom() {
        let in_rule = (y - L.lib_list_top()) % L.lib_row_h() >= L.lib_row_h() - 4;
        if in_rule {
            continue;
        }
        for x in 780..800 {
            assert_eq!(at(x, y), 255, "ink at {x},{y}");
        }
    }
    // Five rows a page, as in portrait.
    assert_eq!(L.lib_rows(), 5);
    assert_eq!(app.page_count(), app.listing.len().div_ceil(5));
}

#[test]
fn landscape_reader_text_stays_inside_the_margins() {
    let (_dir, mut app) = landscape();
    app.start().unwrap();
    open_landscape(&mut app, "long.txt");
    for _ in 0..3 {
        let f = logical(&app);
        assert_eq!(f.len(), 800 * 600);
        let mut ink = 0;
        // Above the footer band (FOOTER_PX, 30 px); 12 px side margins, a
        // few px of glyph overhang allowed.
        for y in 0..570 {
            for x in 0..800 {
                if px(&f, 800, x, y) < 128 {
                    ink += 1;
                    assert!((8..792).contains(&x), "ink at {x},{y} in the margin");
                }
            }
        }
        assert!(ink > 1000, "the page has text");
        app.on_gesture(ltap(750, 300));
    }
    // The page is laid out at 800 x 600, and the footer's progress bar is
    // on screen at the top of its band.
    assert_eq!((app.settings.width, app.settings.height), (800, 600));
    let f = logical(&app);
    assert!(px(&f, 800, 2, 570) < 200, "progress bar at y 570");
}

/// The text offset of the page on screen.
fn page_start(app: &TestApp) -> Pos {
    let r = app.reader.as_ref().unwrap();
    r.starts[r.page]
}

/// True when the page on screen shows `pos`.
fn page_shows(app: &TestApp, pos: Pos) -> bool {
    let r = app.reader.as_ref().unwrap();
    let start = r.starts[r.page];
    let end = r.starts.get(r.page + 1).copied();
    start <= pos && end.is_none_or(|e| pos < e)
}

#[test]
fn reader_keeps_its_position_across_a_turn() {
    let (_dir, mut app) = setup("");
    app.start().unwrap();
    let i = app
        .listing
        .iter()
        .position(|it| it.rel() == "long.txt")
        .unwrap() as i32;
    app.on_gesture(Gesture::Tap {
        x: 300,
        y: LIB_LIST_TOP + i * LIB_ROW_H + 50,
    });
    for _ in 0..6 {
        app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    }
    let pos = page_start(&app);
    let portrait_pages = app.reader.as_ref().unwrap().starts.len();

    // Turned while the book is open (as a config reload would).
    app.orientation = Orientation::Landscape;
    app.apply_screen_size();
    assert!(page_shows(&app, pos), "landscape page shows the old text");
    let landscape_pages = app.reader.as_ref().unwrap().starts.len();
    assert_ne!(portrait_pages, landscape_pages, "laid out again");
    // Back again: the page shows the text the landscape page started with.
    let pos = page_start(&app);
    app.orientation = Orientation::Portrait;
    app.apply_screen_size();
    assert!(page_shows(&app, pos), "and back");
}

#[test]
fn reopened_book_keeps_its_place_after_the_library_turn() {
    let (_dir, mut app) = setup("");
    app.start().unwrap();
    let i = app
        .listing
        .iter()
        .position(|it| it.rel() == "long.txt")
        .unwrap() as i32;
    app.on_gesture(Gesture::Tap {
        x: 300,
        y: LIB_LIST_TOP + i * LIB_ROW_H + 50,
    });
    for _ in 0..5 {
        app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    }
    let pos = page_start(&app);
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    app.on_gesture(Gesture::Tap { x: 150, y: 40 }); // Library
    app.on_gesture(Gesture::Tap { x: 350, y: 50 }); // rotate
    assert_eq!(app.orientation(), Orientation::Landscape);
    // Back to Home page 1 to find the book.
    app.go_library(String::new(), 0, None, None);
    open_landscape(&mut app, "long.txt");
    assert!(page_shows(&app, pos), "same text on screen in landscape");
}

/// The landscape PDF's chapter (page) and top offset in the view.
fn pdf_place(app: &mut TestApp) -> (usize, i32, i32) {
    let (y, lo, _) = app.pdf_scroll_state().expect("landscape PDF at Fit");
    (app.reader.as_ref().unwrap().chapter_idx, y, lo)
}

#[test]
fn landscape_pdf_scrolls_a_screen_then_turns_the_page() {
    let (_dir, mut app) = landscape();
    app.start().unwrap();
    open_landscape(&mut app, "manual.pdf");
    let next = ltap(750, 300);
    let back = ltap(50, 300);

    // Fit-width: the page is taller than the view and starts at its top.
    let (page, y, lo) = pdf_place(&mut app);
    assert_eq!((page, y), (0, 0));
    assert!(lo < 0, "taller than the view");
    let step = app.pdf_scroll_state().unwrap().2;
    assert_eq!(step, app.pdf_view_size().1 as i32 - PDF_SCROLL_OVERLAP);

    // Down a screen at a time to the page's bottom, then the next page's top.
    let mut want = 0;
    while want > lo {
        want = (want - step).max(lo);
        app.on_gesture(next);
        assert_eq!(pdf_place(&mut app), (0, want, lo), "down one screen");
    }
    app.on_gesture(next);
    assert_eq!(pdf_place(&mut app).0, 1, "next page");
    assert_eq!(pdf_place(&mut app).1, 0, "at its top");

    // Back: the previous page at its bottom, then up a screen at a time.
    app.on_gesture(back);
    let (page, y, lo) = pdf_place(&mut app);
    assert_eq!((page, y), (0, lo), "previous page, at its bottom");
    let mut want = lo;
    while want < 0 {
        want = (want + step).min(0);
        app.on_gesture(back);
        assert_eq!(pdf_place(&mut app), (0, want, lo), "up one screen");
    }
    app.on_gesture(back);
    assert_eq!(
        pdf_place(&mut app),
        (0, 0, lo),
        "first page: nothing before"
    );

    // 1:1 crisp render at the full width: the raster is exactly 800 wide.
    let r = app.reader.as_mut().unwrap();
    let img = r
        .book
        .pdf_view_image(0, 800, u32::from(u16::MAX), 100)
        .unwrap();
    assert_eq!(img.w, 800, "fit-width raster, no upscaling");

    // The page fills the 800 px width: ink near both sides is possible, and
    // the frame is 800 x 600.
    assert_eq!(logical(&app).len(), 800 * 600);
}

#[test]
fn portrait_pdf_still_turns_a_whole_page_per_tap() {
    let (_dir, mut app) = setup("");
    app.start().unwrap();
    let i = app
        .listing
        .iter()
        .position(|it| it.rel() == "manual.pdf")
        .unwrap() as i32;
    app.on_gesture(Gesture::Tap {
        x: 300,
        y: LIB_LIST_TOP + i * LIB_ROW_H + 50,
    });
    assert!(app.pdf_scroll_state().is_none());
    app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 1);
    assert_eq!(app.reader.as_ref().unwrap().pan, None);
}

#[test]
fn landscape_screens_draw_at_800_by_600() {
    let (_dir, mut app) = landscape();
    app.start().unwrap();
    // Sleep frame, wake, the exit frame: all logical 800 x 600.
    app.on_gesture(ltap(10, 10));
    assert!(app.is_sleeping());
    let f = logical(&app);
    assert!(f.iter().any(|&p| p < 128));
    app.on_gesture(ltap(400, 300));
    assert!(!app.is_sleeping());
    // New folder keyboard: Cancel on row 4 (x 480..640 at 80 px keys).
    app.on_gesture(ltap(L.lib_action_w() + 75, 90));
    assert!(matches!(
        app.screen(),
        Screen::Library {
            modal: Some(Modal::NewFolder { .. }),
            ..
        }
    ));
    app.on_gesture(ltap(560, L.kb_top() + 3 * L.kb_row_h() + 10));
    assert!(matches!(app.screen(), Screen::Library { modal: None, .. }));
    let before = app.display.present_count();
    app.shutdown();
    assert_eq!(app.display.present_count(), before + 1, "exit frame drawn");
    let f = logical(&app);
    assert!(f.iter().any(|&p| p < 128));
}

#[test]
fn old_default_margins_are_migrated_at_start() {
    let (_dir, mut app) = setup("[reader]\nsize = 30\nmargins = 40\n");
    assert_eq!(app.settings.margin_px, 12, "read as 12");
    app.start().unwrap();
    let (c, _) = Config::load(&app.paths.config);
    assert_eq!((c.reader.margins, c.reader.size), (12, 30.0));
    assert!(c.reader.margins_v2, "marker written");
    // A 40 chosen after that is kept.
    fs::write(
        &app.paths.config,
        "[reader]\nmargins = 40\nmargins_v2 = true\n",
    )
    .unwrap();
    app.reload_config();
    assert_eq!(app.settings.margin_px, 40);
}

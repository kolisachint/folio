//! Landscape mode: the rotate button, the turned frame and touches, the
//! 800 x 600 layout, the reader's position across a turn, and the landscape
//! PDF scroll.
//!
//! This module is a child of `app`, so it can read the reader's state.

use super::reader::PDF_SCROLL_OVERLAP;
use super::tests::*;
use super::*;
use crate::scene::Action;
use folio_hal::mock::{MockDisplay, MockPower, MockUsb, MockWifi};
use folio_hal::RefreshMode;
use tempfile::{tempdir, TempDir};

type TestApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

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
    // The first-run tip would cover the page and take the taps.
    fs::write(
        &paths.config,
        format!("{config_text}\n[ui]\ntip_seen = true\n"),
    )
    .unwrap();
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

/// Opens the Menu sheet from Home.
fn open_menu_sheet(app: &mut TestApp) {
    tap_action(app, &Action::Menu);
}

/// The last frame as the reader sees it.
fn logical(app: &TestApp) -> Vec<u8> {
    app.logical_frame(app.display.last_frame()).unwrap()
}

fn px(frame: &[u8], w: u32, x: i32, y: i32) -> u8 {
    frame[(y as u32 * w + x as u32) as usize]
}

/// Opens `rel` from Home by its tile, in the current orientation.
fn open_landscape(app: &mut TestApp, rel: &str) {
    tap_tile(app, rel);
    assert!(matches!(app.screen(), Screen::Reader));
}

fn config_orientation(app: &TestApp) -> Orientation {
    Config::load(&app.paths.config).0.display.orientation
}

#[test]
fn rotate_button_toggles_saves_and_is_restored_at_start() {
    let (_dir, mut app) = setup("[reader]\nsize = 30\n");
    app.start().unwrap();
    assert_eq!(app.screen_size(), (600, 800));
    tap_action(&mut app, &Action::Turn);
    assert_eq!(app.orientation(), Orientation::Landscape);
    assert_eq!(app.screen_size(), (800, 600));
    assert_eq!(config_orientation(&app), Orientation::Landscape);
    assert_eq!(
        Config::load(&app.paths.config).0.reader.size,
        30.0,
        "other keys kept"
    );
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
    assert!(matches!(app.screen(), Screen::Home));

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

    // Landscape: the same Turn button turns back to portrait.
    tap_action(&mut app, &Action::Turn);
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
    // The Turn button is found in logical coordinates and tapped at the panel's point.
    tap_action(&mut app, &Action::Turn);
    assert_eq!(app.orientation(), Orientation::Portrait);
    tap_action(&mut app, &Action::Turn);
    assert_eq!(app.orientation(), Orientation::Landscape);
}

#[test]
fn landscape_home_has_a_touch_area_for_every_tile_on_its_page() {
    let (_dir, mut app) = landscape();
    for i in 0..4 {
        fs::write(app.paths.books.join(format!("extra{i}.txt")), words(50)).unwrap();
    }
    app.start().unwrap();
    let f = logical(&app);
    assert_eq!(f.len(), 800 * 600);
    let shown = app.listing.len().min(crate::scene::TILES_PER_PAGE);
    for i in 0..shown {
        let hot = app
            .find_hot(&Action::Tile(i))
            .unwrap_or_else(|| panic!("tile {i} has no touch area"));
        let r = hot.rect;
        assert!(r.x >= 0 && r.y >= 0, "tile {i} starts on screen");
        assert!(r.x + r.w as i32 <= 800, "tile {i} fits the width");
        assert!(r.y + r.h as i32 <= 600, "tile {i} fits the height");
    }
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
    // The page is laid out at 800 x 600. The footer is drawn by the views
    // and has its own layout tests.
    assert_eq!((app.settings.width, app.settings.height), (800, 600));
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
    tap_tile(&mut app, "long.txt");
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
    tap_tile(&mut app, "long.txt");
    for _ in 0..5 {
        app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    }
    let pos = page_start(&app);
    open_menu(&mut app);
    tap_action(&mut app, &Action::Books);
    tap_action(&mut app, &Action::Turn);
    assert_eq!(app.orientation(), Orientation::Landscape);
    // Home is back at its first page: find the book and open it.
    show_home(&mut app);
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
    tap_tile(&mut app, "manual.pdf");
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
    soft_sleep(&mut app);
    assert!(app.is_sleeping());
    let f = logical(&app);
    assert!(f.iter().any(|&p| p < 128));
    wake(&mut app);
    assert!(!app.is_sleeping());
    // The New folder sheet: Cancel closes it.
    open_menu_sheet(&mut app);
    tap_action(&mut app, &Action::NewFolder);
    assert!(matches!(app.sheet, Some(Sheet::NewFolder { .. })));
    tap_action(&mut app, &Action::Close);
    assert_eq!(app.sheet, None);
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

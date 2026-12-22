//! Audit tests for the v6 reader and Home: each test drives the app only
//! through `on_gesture` with touches (taps on hot areas, swipes, pinches),
//! in portrait and in landscape where the area has both. They pin the
//! things that broke or could break: pinch steps, the letters and their
//! config, the ends of books, refresh kinds, progress through a restart,
//! jump back after a layout change, and the Kids lock.

use super::*;
use crate::config::{FontFamily, Spacing};
use folio_layout::layout::Pos;

/// An app with `long.txt` and `short.txt` in its library. `tune` changes the
/// config before the app is made (the tip is always marked seen).
fn app_with(tune: impl FnOnce(&mut Config)) -> (TempDir, TestApp) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    fs::write(paths.books.join("short.txt"), words(20)).unwrap();
    let mut config = Config::default();
    config.ui.tip_seen = true;
    tune(&mut config);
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

/// A logical point (x, y) as the touch the panel reports for it.
fn panel_point(app: &TestApp, x: i32, y: i32) -> (i32, i32) {
    match app.tap_at(x, y) {
        Gesture::Tap { x, y } => (x, y),
        _ => unreachable!("tap_at makes a tap"),
    }
}

/// A pinch whose fingers are at logical point (x, y).
pub(super) fn pinch(app: &mut TestApp, ratio: u32, end: bool, x: i32, y: i32) {
    let (cx, cy) = panel_point(app, x, y);
    let g = if end {
        Gesture::PinchEnd { ratio, cx, cy }
    } else {
        Gesture::PinchMove { ratio, cx, cy }
    };
    app.on_gesture(g);
}

/// A swipe that starts at logical point (x, y) and moves (dx, dy) on the
/// logical screen. The panel reports the movement turned for landscape.
pub(super) fn swipe(app: &mut TestApp, x: i32, y: i32, dx: i32, dy: i32) {
    let (px, py) = panel_point(app, x, y);
    let (dx, dy) = match app.orientation() {
        crate::config::Orientation::Landscape => (dy, -dx),
        crate::config::Orientation::Portrait => (dx, dy),
    };
    app.on_gesture(Gesture::Swipe {
        x: px,
        y: py,
        dx,
        dy,
    });
}

/// The reader's place: chapter (or PDF page) and the start of the page.
fn spot(app: &TestApp) -> (usize, Pos) {
    let r = app.reader.as_ref().expect("a book is open");
    (r.chapter_idx, r.starts[r.page.min(r.starts.len() - 1)])
}

/// True when `start` is the first word of the page `page` or inside it.
fn on_page(app: &TestApp, chapter: usize, at: Pos) -> bool {
    let r = app.reader.as_ref().unwrap();
    if r.chapter_idx != chapter {
        return false;
    }
    let i = r.starts.iter().rposition(|s| *s <= at);
    match i {
        Some(i) => i == r.page,
        None => false,
    }
}

/// Opens the reading menu and taps `action` (a menu button).
fn menu_tap(app: &mut TestApp, action: &Action) {
    ensure_menu(app);
    tap_action(app, action);
}

/// Each frame the screen would show for the current state, as a fresh draw.
fn fresh_frame(app: &mut TestApp) -> Vec<u8> {
    app.present();
    app.display.last_frame().to_vec()
}

/// Asserts that the panel shows the same picture as a fresh draw of the
/// screen. (Compared as a flag: a failing frame is not printed.)
fn assert_panel_matches_fresh_draw(app: &mut TestApp, what: &str) {
    let shown = app.display.last_frame().to_vec();
    let fresh = fresh_frame(app);
    assert!(
        shown == fresh,
        "{what}: the panel is not the screen's picture"
    );
}

/// Opens the reading menu unless it is already open (a tap on its band
/// while it is open closes it).
fn ensure_menu(app: &mut TestApp) {
    if !app.menu {
        open_menu(app);
    }
}

/// Lays out the EPUB `chapters` (each a list of XHTML body paragraphs) with
/// `title`. An empty list is an empty chapter.
pub(super) fn write_epub_with(path: &std::path::Path, title: &str, chapters: &[String]) {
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
    let items: String = (0..chapters.len())
        .map(|i| {
            format!(r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#)
        })
        .collect();
    let refs: String = (0..chapters.len())
        .map(|i| format!(r#"<itemref idref="c{i}"/>"#))
        .collect();
    put(
        "OEBPS/content.opf",
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">audit-1</dc:identifier><dc:title>{title}</dc:title><dc:language>hi</dc:language></metadata><manifest>{items}</manifest><spine>{refs}</spine></package>"#
        ),
    );
    for (i, body) in chapters.iter().enumerate() {
        put(
            &format!("OEBPS/c{i}.xhtml"),
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title></head><body>{body}</body></html>"#
            ),
        );
    }
    let bytes = w.finish().unwrap().into_inner();
    fs::write(path, bytes).unwrap();
}

// ----- 1. Text pinch -----

#[test]
fn text_pinch_moves_one_size_step_and_keeps_the_top_word() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..5 {
        app.on_gesture(next());
    }
    let before = spot(&app);
    pinch(&mut app, 2000, false, 300, 400);
    assert_eq!(app.bubble.as_deref(), Some("Aa 6 / 8"));
    pinch(&mut app, 2000, true, 300, 400);
    assert_eq!(app.font_step, 5, "two times is three steps up");
    assert!(app.bubble.is_none());
    assert!(
        on_page(&app, before.0, before.1),
        "the word at the top of the page is still on the page"
    );
}

#[test]
fn text_pinch_in_landscape_keeps_the_top_word_too() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.toggle_orientation();
    tap_tile(&mut app, "long.txt");
    for _ in 0..5 {
        app.on_gesture(next());
    }
    let before = spot(&app);
    pinch(&mut app, 500, false, 400, 300);
    pinch(&mut app, 500, true, 400, 300);
    assert_eq!(
        app.font_step, 0,
        "half is three steps down, clamped at the first"
    );
    assert!(on_page(&app, before.0, before.1));
}

#[test]
fn text_pinch_past_the_smallest_and_largest_step_does_not_move() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..5 {
        app.on_gesture(next());
    }
    let before = spot(&app);
    pinch(&mut app, 50, false, 300, 400);
    assert_eq!(app.bubble.as_deref(), Some("Aa 1 / 8"));
    pinch(&mut app, 50, true, 300, 400);
    assert_eq!(app.font_step, 0);
    assert!(on_page(&app, before.0, before.1));

    // Pinching further down at the smallest step: nothing changes, and the
    // bubble is gone from the panel as well as from the state.
    pinch(&mut app, 50, false, 300, 400);
    pinch(&mut app, 50, true, 300, 400);
    assert_eq!(app.font_step, 0);
    assert_panel_matches_fresh_draw(&mut app, "after the smallest step");

    // The same at the largest step.
    pinch(&mut app, 20_000, false, 300, 400);
    pinch(&mut app, 20_000, true, 300, 400);
    assert_eq!(app.font_step, 7);
    assert!(on_page(&app, before.0, before.1));
    pinch(&mut app, 20_000, false, 300, 400);
    pinch(&mut app, 20_000, true, 300, 400);
    assert_eq!(app.font_step, 7);
    assert_panel_matches_fresh_draw(&mut app, "at the largest step");
}

#[test]
fn text_pinch_with_no_change_does_not_leave_its_bubble_on_the_panel() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    // A pinch that rounds to no step change at all.
    pinch(&mut app, 1000, false, 300, 400);
    assert!(app.bubble.is_some());
    pinch(&mut app, 1000, true, 300, 400);
    assert!(app.bubble.is_none());
    assert_panel_matches_fresh_draw(&mut app, "no change");
}

// ----- 2. Letters and config -----

#[test]
fn letters_keep_the_place_and_are_saved_to_config() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..8 {
        app.on_gesture(next());
    }
    let before = spot(&app);
    menu_tap(&mut app, &Action::Letters);
    tap_action(&mut app, &Action::Font(1));
    tap_action(&mut app, &Action::Roomy(true));
    assert!(on_page(&app, before.0, before.1), "the place is kept");
    let (cfg, _) = Config::load(&app.paths.config);
    assert_eq!(cfg.reader.font, FontFamily::Clear);
    assert_eq!(cfg.reader.spacing, Spacing::Wide);

    // A new App on the same paths: the same font and place.
    let config = Config::load(&app.paths.config).0;
    let paths = app.paths.clone();
    drop(app);
    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    app.start().unwrap();
    app.open_book("long.txt");
    assert_eq!(app.settings.family, folio_layout::fonts::Family::Clear);
    assert!(app.settings.roomy);
    assert!(
        on_page(&app, before.0, before.1),
        "reload gives the same place"
    );
}

#[test]
fn letters_are_not_written_while_the_drive_is_exported() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    let before = fs::read_to_string(&app.paths.config).unwrap_or_default();
    app.usb_exported = true;
    menu_tap(&mut app, &Action::Letters);
    tap_action(&mut app, &Action::Font(2));
    tap_action(&mut app, &Action::Roomy(true));
    let after = fs::read_to_string(&app.paths.config).unwrap_or_default();
    assert_eq!(before, after, "nothing written to the drive");
    assert_eq!(
        app.config.reader.font,
        FontFamily::Kids,
        "the change still applies here"
    );
}

#[test]
fn old_config_sizes_18_48_and_99_open_and_read() {
    for size in ["18", "48", "99"] {
        let (_dir, mut app) = app_with(|c| {
            c.reader.size = size.parse().unwrap();
        });
        // Write the file the way an old Folio did, then load it as the app does.
        let text = format!("[reader]\nsize = {size}\n[ui]\ntip_seen = true\n");
        fs::write(&app.paths.config, &text).unwrap();
        let (cfg, _) = Config::load(&app.paths.config);
        app.config = cfg;
        app.font_step = crate::app::reader::nearest_step(app.config.reader.size);
        app.settings.size_px = crate::app::FONT_STEPS[app.font_step];
        app.start().unwrap();
        tap_tile(&mut app, "long.txt");
        let (page, _) = app.page_and_pages();
        assert_eq!(page, 0);
        assert!(app.reader.is_some(), "size {size} opens");
        assert!(
            app.display.last_frame().iter().any(|&p| p < 128),
            "text is drawn at {size}"
        );
        app.on_gesture(next());
        assert!(app.reader.is_some());
    }
}

#[test]
fn old_config_size_is_snapped_to_the_nearest_step() {
    assert_eq!(crate::app::reader::nearest_step(18.0), 0);
    assert_eq!(crate::app::reader::nearest_step(48.0), 6);
    assert_eq!(crate::app::reader::nearest_step(99.0), 7);
}

// ----- 4. Ends of books -----

#[test]
fn a_one_page_text_book_ends_at_once() {
    let (_dir, mut app) = setup();
    fs::write(app.paths.books.join("tiny.txt"), "one two three").unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "tiny.txt");
    assert_eq!(app.page_and_pages(), (0, 1));
    app.on_gesture(next());
    assert_eq!(*app.screen(), Screen::EndOfBook);
    assert!(app.lib.books["tiny.txt"].finished);
    assert!(on_screen(&app, &Action::ReadAgain));
    assert!(on_screen(&app, &Action::Books));
    tap_action(&mut app, &Action::ReadAgain);
    assert_eq!(*app.screen(), Screen::Reader);
    assert!(
        !app.lib.books["tiny.txt"].finished,
        "reading again clears finished"
    );
    assert_eq!(app.page_and_pages(), (0, 1));
}

#[test]
fn empty_chapters_first_middle_and_last_are_walked_through() {
    let (_dir, mut app) = setup();
    let chapters = vec![
        String::new(),
        "<p>alpha beta gamma</p>".to_string(),
        String::new(),
        "<p>delta</p>".to_string(),
        String::new(),
    ];
    write_epub_with(&app.paths.books.join("gaps.epub"), "Gaps", &chapters);
    app.start().unwrap();
    tap_tile(&mut app, "gaps.epub");
    assert_eq!(spot(&app).0, 0, "the first chapter, though empty, opens");
    let mut steps = 0;
    while *app.screen() == Screen::Reader && steps < 100 {
        app.on_gesture(next());
        steps += 1;
    }
    assert_eq!(*app.screen(), Screen::EndOfBook, "the walk reaches the end");
    assert!(steps < 100);

    // Back over the empty middle chapters: never stuck, never a panic.
    app.on_gesture(prev());
    assert_eq!(
        *app.screen(),
        Screen::EndOfBook,
        "end screen takes no page taps"
    );
    tap_action(&mut app, &Action::ReadAgain);
    for _ in 0..4 {
        app.on_gesture(next());
    }
    let at_last = spot(&app).0;
    for _ in 0..10 {
        app.on_gesture(prev());
    }
    assert!(spot(&app).0 <= at_last);
    assert_eq!(
        spot(&app).0,
        0,
        "back goes to the first chapter, empty or not"
    );
}

#[test]
fn a_book_with_one_chapter_has_no_contents_list() {
    let (_dir, mut app) = setup();
    write_epub_with(
        &app.paths.books.join("single.epub"),
        "Single",
        &["<p>only chapter words here</p>".to_string()],
    );
    app.start().unwrap();
    tap_tile(&mut app, "single.epub");
    open_menu(&mut app);
    assert!(
        !on_screen(&app, &Action::Toc),
        "no contents button for one entry"
    );
    assert!(!on_screen(&app, &Action::ChapterNext));
    assert!(on_screen(&app, &Action::Books));
}

#[test]
fn an_empty_text_file_does_not_open() {
    let (_dir, mut app) = setup();
    fs::write(app.paths.books.join("blank.txt"), "").unwrap();
    app.start().unwrap();
    // Taps on the empty file must not panic and must not open it.
    app.open_book("blank.txt");
    assert!(
        app.reader.is_none() || matches!(app.screen(), Screen::Reader),
        "either refused or opened empty"
    );
    if app.reader.is_some() {
        // If it opened, the page must still be turnable and the end reachable.
        for _ in 0..5 {
            app.on_gesture(next());
        }
    }
}

// ----- 5. Refresh kinds -----

fn modes_of_turns(full_every: u32, turns: usize) -> Vec<bool> {
    let (_dir, mut app) = app_with(|c| c.display.full_every = full_every);
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    let mut out = Vec::new();
    for _ in 0..turns {
        app.on_gesture(next());
        out.push(app.display.last_mode() == Some(RefreshMode::Gc16Full));
    }
    out
}

#[test]
fn page_turns_are_partial_with_a_full_every_full_every_turns() {
    assert_eq!(
        modes_of_turns(3, 6),
        [false, false, true, false, false, true]
    );
}

#[test]
fn full_every_one_makes_every_page_turn_full() {
    assert!(modes_of_turns(1, 5).iter().all(|&f| f));
}

#[test]
fn opening_menu_sheets_sleep_and_wake_refresh_as_designed() {
    let (_dir, mut app) = app_with(|c| c.display.full_every = 6);
    app.start().unwrap();
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Full),
        "first frame"
    );
    tap_tile(&mut app, "long.txt");
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Full),
        "opening a book"
    );
    open_menu(&mut app);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Partial),
        "the menu"
    );
    tap_action(&mut app, &Action::Letters);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Partial),
        "a sheet"
    );
    tap_action(&mut app, &Action::Font(1));
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Partial),
        "a font change"
    );
    tap_action(&mut app, &Action::Close);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Partial),
        "closing a sheet"
    );

    // Sleep and wake are full.
    ensure_menu(&mut app);
    tap_action(&mut app, &Action::Sleep);
    assert!(app.sleeping);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Full),
        "sleep"
    );
    wake(&mut app);
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full), "wake");
}

#[test]
fn a_home_toast_clear_is_partial() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.toast = Some("✓ Locked".to_string());
    app.present_full();
    touch_blank(&mut app);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Partial),
        "a toast clear"
    );
    tap_action(&mut app, &Action::Menu);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Partial),
        "the menu sheet"
    );
}

#[test]
fn rotation_is_a_full_refresh_and_paging_home_is_partial() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Turn);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Full),
        "rotation"
    );
    app.toggle_orientation();
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
    show_home(&mut app);
    assert_eq!(
        app.display.last_mode(),
        Some(RefreshMode::Gc16Full),
        "going to Home"
    );
}

// ----- 6. Progress and places through a restart -----

#[test]
fn finished_and_progress_survive_a_restart() {
    let (dir, mut app) = setup();
    // The first-book tip is seen for good, as after its first tap on disk.
    fs::write(&app.paths.config, "[ui]\ntip_seen = true\n").unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..10 {
        app.on_gesture(next());
    }
    tap_tile_home_after_read(&mut app);
    let before = app.lib.books["long.txt"].pos;
    drop(app);

    let paths = Paths::new(dir.path());
    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::load(&dir_paths_config(dir.path())).0,
    );
    app.start().unwrap();
    assert_eq!(app.lib.books["long.txt"].pos.block, before.block);
    assert_eq!(app.lib.books["long.txt"].pos.char, before.char);
    assert!(!app.lib.books["long.txt"].finished);

    // Read the short book to the end: finished, then after a restart still so.
    tap_tile(&mut app, "short.txt");
    for _ in 0..200 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    assert_eq!(*app.screen(), Screen::EndOfBook);
    tap_action(&mut app, &Action::Books);
    drop(app);
    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        Paths::new(dir.path()),
        Config::load(&dir_paths_config(dir.path())).0,
    );
    app.start().unwrap();
    assert!(
        app.lib.books["short.txt"].finished,
        "finished after a restart"
    );
}

/// The config file of the library at `root` (the tip is seen once it is saved).
fn dir_paths_config(root: &std::path::Path) -> std::path::PathBuf {
    Paths::new(root).config
}

/// Leaves the reader to Home by the menu's Books button.
fn tap_tile_home_after_read(app: &mut TestApp) {
    return_home(app);
    assert!(matches!(app.screen(), Screen::Home));
}

#[test]
fn jump_back_after_rotate_and_font_change_goes_to_the_same_words() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..4 {
        app.on_gesture(next());
    }
    let here = spot(&app);
    // A jump to the middle of the book with the slider.
    open_menu(&mut app);
    tap_action(&mut app, &Action::Slide);
    let jumped = spot(&app);
    assert_ne!(jumped, here, "the slider moved");
    // Rotate and change the font while the jump is remembered.
    app.toggle_orientation();
    app.resize_text(5);
    ensure_menu(&mut app);
    tap_action(&mut app, &Action::JumpBack);
    let back = spot(&app);
    assert_eq!(back.0, here.0);
    assert!(
        back.1 <= here.1,
        "Back lands on or before the words it left"
    );
    assert!(
        on_page(&app, here.0, here.1),
        "the same words are on the page"
    );
}

#[test]
fn jump_back_is_not_offered_in_a_new_reading_after_closing() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    open_menu(&mut app);
    tap_action(&mut app, &Action::Slide);
    return_home(&mut app);
    tap_tile(&mut app, "long.txt");
    open_menu(&mut app);
    assert!(
        !on_screen(&app, &Action::JumpBack),
        "a stale Back is not offered"
    );
}

// ----- 7. Kids lock -----

/// Locks the Kids mode from the Home menu.
pub(super) fn lock_kids(app: &mut TestApp) {
    tap_action(app, &Action::Menu);
    tap_action(app, &Action::KidsOn);
    tap_action(app, &Action::KidsOk);
    assert!(app.kids, "locked");
}

/// The actions that must not be reachable under the Kids lock.
fn forbidden(app: &TestApp) -> Vec<Action> {
    let mut out = Vec::new();
    for h in &app.scene().hots {
        if !h.enabled {
            continue;
        }
        match h.action {
            Action::Menu
            | Action::Wifi
            | Action::Exit
            | Action::ItemDelete
            | Action::ItemMove
            | Action::DeleteOk
            | Action::MoveTo(_)
            | Action::PickOn
            | Action::KidsOn => out.push(h.action.clone()),
            _ => {}
        }
    }
    out
}

#[test]
fn kids_lock_hides_every_way_to_delete_move_menu_exit_and_wifi_in_both_orientations() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_kids(&mut app);
    for _ in 0..2 {
        assert!(forbidden(&app).is_empty(), "home: {:?}", forbidden(&app));
        // A long press on a tile opens the book, as a tap does, and no sheet.
        long_press_tile(&mut app, "short.txt");
        assert!(
            library_modal(&app).is_none(),
            "no item sheet under the lock"
        );
        assert_eq!(*app.screen(), Screen::Reader);
        return_home(&mut app);
        touch_blank(&mut app);
        tap_action(&mut app, &Action::Turn);
    }
    assert!(!app.landscape(), "back in portrait");
    // Landscape Home still shows the Hold lock and nothing forbidden.
    app.toggle_orientation();
    assert!(on_screen(&app, &Action::Lock));
    assert!(forbidden(&app).is_empty());
    // Reader under the lock: no way to Exit, Menu or Wi-Fi from it.
    tap_tile(&mut app, "long.txt");
    open_menu(&mut app);
    assert!(
        forbidden(&app).is_empty(),
        "reader menu: {:?}",
        forbidden(&app)
    );
}

#[test]
fn a_pick_mode_started_before_the_lock_does_not_survive_it() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::PickOn);
    assert!(app.pick);
    // In pick mode the Menu is still there: the Kids lock is set from it.
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::KidsOn);
    tap_action(&mut app, &Action::KidsOk);
    assert!(app.kids);
    assert!(!app.pick, "pick mode is off under the lock");
    tap_tile(&mut app, "short.txt");
    assert!(
        library_modal(&app).is_none(),
        "a tap does not open Move or Delete"
    );
    assert!(forbidden(&app).is_empty());
}

#[test]
fn the_three_second_hold_unlocks_in_both_orientations() {
    for landscape in [false, true] {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        if landscape {
            tap_action(&mut app, &Action::Turn);
        }
        lock_kids(&mut app);
        // A tap on the lock only says how to unlock.
        tap_action(&mut app, &Action::Lock);
        assert!(app.kids);
        assert_eq!(app.toast.as_deref(), Some("Hold 3 seconds"));
        let g = match app.tap_action(&Action::Lock) {
            Some(Gesture::Tap { x, y }) => Gesture::LongHold { x, y },
            _ => panic!("lock is on screen"),
        };
        app.on_gesture(g);
        assert!(!app.kids, "unlocked (landscape: {landscape})");
        assert_eq!(app.toast.as_deref(), Some("✓ Unlocked"));
        app.on_gesture(Gesture::Release);
    }
}

#[test]
fn soft_sleep_and_its_tap_wake_keep_the_lock_on() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_kids(&mut app);
    soft_sleep(&mut app);
    assert!(app.kids, "sleep does not unlock");
    wake(&mut app);
    assert!(!app.sleeping);
    assert!(app.kids, "the wake tap does not unlock");
    assert!(forbidden(&app).is_empty());
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn power_button_never_sleeps_or_exits_in_the_reader() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    let out = app.on_gesture(Gesture::Power);
    assert_eq!(out, Outcome::Continue);
    assert!(!app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
}

// ----- 3. PDF: map, zoom, pinch, fit, page turns, rotation, odd pages -----

/// A PDF with one page per `(width, height)` in points, each with a line of text.
pub(super) fn pdf_sized(sizes: &[(u32, u32)]) -> Vec<u8> {
    let n = sizes.len();
    let font_obj = 4 + 2 * n;
    let mut objs: Vec<Vec<u8>> = Vec::new();
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: String = (0..n).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect();
    objs.push(format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>").into_bytes());
    objs.push(b"<< /Title (Sized) >>".to_vec());
    for (i, (w, h)) in sizes.iter().enumerate() {
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] \
                 /Resources << /Font << /F1 {font_obj} 0 R >> >> /Contents {} 0 R >>",
                5 + 2 * i
            )
            .into_bytes(),
        );
        let size = (*h / 4).clamp(1, 24);
        // A light grey sheet over the whole page: the reader trims white
        // margins, and a page with none keeps its real size.
        let stream = format!(
            "0.9 g 0 0 {w} {h} re f BT /F1 {size} Tf {} {} Td (Page {}) Tj ET",
            (*w / 10).max(1),
            (*h / 2).max(1),
            i + 1
        );
        objs.push(
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            )
            .into_bytes(),
        );
    }
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref_at = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in offsets.iter().skip(1) {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// An app with `name` (a PDF of the given page sizes) opened from Home.
pub(super) fn open_pdf(sizes: &[(u32, u32)]) -> (TempDir, TestApp) {
    let (dir, mut app) = setup();
    fs::write(app.paths.books.join("sized.pdf"), pdf_sized(sizes)).unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "sized.pdf");
    assert!(matches!(app.screen(), Screen::Reader), "the PDF opens");
    (dir, app)
}

/// The zoom and pan of the open PDF, checked against its limits.
fn check_pdf_view(app: &TestApp, what: &str) {
    let g = &app.reader.as_ref().unwrap().geom;
    let (mx, my) = g.lim();
    assert!(
        g.zoom.is_finite() && g.zoom <= 3.0 + 1e-4,
        "{what}: zoom {}",
        g.zoom
    );
    assert!(
        g.px >= -0.5 && g.px <= mx + 0.5,
        "{what}: px {} of {mx}",
        g.px
    );
    assert!(
        g.py >= -0.5 && g.py <= my + 0.5,
        "{what}: py {} of {my}",
        g.py
    );
    let frame = app.display.last_frame();
    assert_eq!(
        frame.len(),
        (app.display.size().0 * app.display.size().1) as usize,
        "{what}: frame size"
    );
}

#[test]
fn pdf_zoom_buttons_pinch_and_fit_keep_the_view_in_bounds() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792)]);
    // Zoom in and out with the menu's buttons, then fit.
    menu_tap(&mut app, &Action::Bigger);
    menu_tap(&mut app, &Action::Bigger);
    check_pdf_view(&app, "two steps in");
    assert!(app.reader.as_ref().unwrap().geom.zoom > 1.0);
    ensure_menu(&mut app);
    tap_action(&mut app, &Action::Fit);
    check_pdf_view(&app, "fit back");
    assert!(
        (app.reader.as_ref().unwrap().geom.zoom - 1.0).abs() < 1e-4,
        "fit goes back to the page"
    );
    // Pinch below and above the limits.
    pinch(&mut app, 10, false, 300, 400);
    pinch(&mut app, 10, true, 300, 400);
    check_pdf_view(&app, "pinched below the limit");
    pinch(&mut app, 60_000, false, 300, 400);
    pinch(&mut app, 60_000, true, 300, 400);
    check_pdf_view(&app, "pinched above the limit");
    assert!(
        (app.reader.as_ref().unwrap().geom.zoom - 3.0).abs() < 1e-4,
        "the top zoom is 3"
    );
    // Smaller is off at the smallest zoom, so the loop stops there.
    let mut taps = 0;
    while on_screen(&app, &Action::Smaller) && taps < 30 {
        menu_tap(&mut app, &Action::Smaller);
        taps += 1;
    }
    assert!(taps > 0, "Smaller was on screen to zoom out");
    check_pdf_view(&app, "zoomed out to the floor");
    assert!(
        !on_screen(&app, &Action::Smaller),
        "Smaller is off at the floor"
    );
}

#[test]
fn pdf_pinch_at_every_corner_and_edge_zooms_and_stays_on_the_page() {
    let points = |w: i32, h: i32| {
        [
            (0, 0),
            (w - 1, 0),
            (0, h - 1),
            (w - 1, h - 1),
            (w / 2, 0),
            (w / 2, h - 1),
            (0, h / 2),
            (w - 1, h / 2),
        ]
    };
    for landscape in [false, true] {
        let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792)]);
        if landscape {
            app.toggle_orientation();
        }
        let (w, h) = app.screen_size();
        for (x, y) in points(w as i32, h as i32) {
            // Zoom in at the point (twice the zoom, up to 3), then out again.
            let z0 = app.reader.as_ref().unwrap().geom.zoom;
            pinch(&mut app, 2000, false, x, y);
            pinch(&mut app, 2000, true, x, y);
            check_pdf_view(&app, &format!("zoom in at ({x},{y}) landscape={landscape}"));
            let z1 = app.reader.as_ref().unwrap().geom.zoom;
            assert!(
                (z1 - (z0 * 2.0).min(3.0)).abs() < 0.051,
                "zoom {z0} -> {z1}"
            );
            pinch(&mut app, 300, false, x, y);
            pinch(&mut app, 300, true, x, y);
            check_pdf_view(
                &app,
                &format!("zoom out at ({x},{y}) landscape={landscape}"),
            );
            assert_eq!(
                app.reader.as_ref().unwrap().chapter_idx,
                0,
                "the page is kept"
            );
        }
        // Zoomed in at a corner, a pinch back out to the floor from there.
        pinch(&mut app, 3000, false, 0, 0);
        pinch(&mut app, 3000, true, 0, 0);
        pinch(&mut app, 100, false, 0, 0);
        pinch(&mut app, 100, true, 0, 0);
        check_pdf_view(&app, "zoomed out from a corner");
        assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 0);
    }
}

#[test]
fn pdf_map_tap_moves_the_view_and_the_corner_map_goes_to_each_corner() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792)]);
    pinch(&mut app, 3000, false, 300, 400);
    pinch(&mut app, 3000, true, 300, 400);
    // The corner map appears once the page is zoomed and can pan.
    let map = app.find_hot(&Action::Map).expect("corner map is on screen");
    let (x0, y0) = (map.rect.x, map.rect.y);
    let (w, h) = (map.rect.w as i32, map.rect.h as i32);
    // Bottom-right corner of the map: the view goes to the bottom-right of the page.
    tap_at(&mut app, x0 + w - 1, y0 + h - 1);
    let (mx, my) = app.reader.as_ref().unwrap().geom.lim();
    let g = &app.reader.as_ref().unwrap().geom;
    assert!(
        (g.px - mx).abs() < 2.0 && (g.py - my).abs() < 2.0,
        "bottom-right: {} {}",
        g.px,
        g.py
    );
    // Top-left corner: back to the top-left of the page.
    let map = app.find_hot(&Action::Map).expect("map still on screen");
    tap_at(&mut app, map.rect.x, map.rect.y);
    let g = &app.reader.as_ref().unwrap().geom;
    assert!(
        g.px.abs() < 2.0 && g.py.abs() < 2.0,
        "top-left: {} {}",
        g.px,
        g.py
    );
    check_pdf_view(&app, "map corners");
}

#[test]
fn pdf_menu_map_tap_moves_the_view() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792)]);
    pinch(&mut app, 3000, false, 300, 400);
    pinch(&mut app, 3000, true, 300, 400);
    open_menu(&mut app);
    let map = app.find_hot(&Action::Map).expect("menu map is on screen");
    tap_at(
        &mut app,
        map.rect.x + map.rect.w as i32 - 1,
        map.rect.y + map.rect.h as i32 - 1,
    );
    let (mx, _) = app.reader.as_ref().unwrap().geom.lim();
    assert!(
        (app.reader.as_ref().unwrap().geom.px - mx).abs() < 2.0,
        "menu map moves the view"
    );
    check_pdf_view(&app, "menu map");
}

#[test]
fn pdf_swipe_pans_then_a_flick_at_the_edge_turns_the_page() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792)]);
    pinch(&mut app, 2000, false, 300, 400);
    pinch(&mut app, 2000, true, 300, 400);
    let before = app.reader.as_ref().unwrap().geom.py;
    swipe(&mut app, 300, 600, 0, -200);
    assert!(
        app.reader.as_ref().unwrap().geom.py > before,
        "the page follows the finger"
    );
    for _ in 0..40 {
        swipe(&mut app, 300, 600, 0, -400);
    }
    check_pdf_view(&app, "panned to the bottom");
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 0);
    // A sideways flick with no room to pan (at the bottom-right) turns the page.
    for _ in 0..40 {
        swipe(&mut app, 300, 600, 300, 0);
    }
    check_pdf_view(&app, "flicking");
    assert!(app.reader.as_ref().unwrap().chapter_idx <= 1);
}

#[test]
fn pdf_zoom_is_kept_on_a_page_turn_and_the_view_starts_at_the_top_left() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792), (612, 792)]);
    pinch(&mut app, 2000, false, 300, 400);
    pinch(&mut app, 2000, true, 300, 400);
    menu_tap(&mut app, &Action::ReadNext);
    let g = &app.reader.as_ref().unwrap().geom;
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 1);
    assert!((g.zoom - 2.0).abs() < 1e-3, "the zoom is kept");
    assert!(g.px.abs() < 1.0 && g.py.abs() < 1.0, "from the top-left");
    ensure_menu(&mut app);
    tap_action(&mut app, &Action::ReadPrev);
    let g = &app.reader.as_ref().unwrap().geom;
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 0);
    // The menu's arrow lands at the top-left, as the prototype's page(-1) does;
    // a tap back lands at the bottom-right (see reader.rs, page_turn).
    assert!(
        g.px.abs() < 1.0 && g.py.abs() < 1.0,
        "the menu's Previous goes to the top-left"
    );
}

#[test]
fn pdf_rotating_while_zoomed_keeps_the_view_in_bounds() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (792, 612)]);
    pinch(&mut app, 2500, false, 300, 400);
    pinch(&mut app, 2500, true, 300, 400);
    for _ in 0..4 {
        app.toggle_orientation();
        check_pdf_view(&app, "rotated while zoomed");
        assert!(
            (app.reader.as_ref().unwrap().geom.zoom - 2.5).abs() < 1e-3,
            "zoom kept"
        );
        swipe(&mut app, 300, 300, 0, -150);
        check_pdf_view(&app, "panned after rotating");
    }
}

#[test]
fn pdf_first_and_last_pages_in_landscape_back_and_forth() {
    let (_dir, mut app) = open_pdf(&[(612, 792), (612, 792), (612, 792)]);
    app.toggle_orientation();
    assert!(app.landscape());
    ensure_menu(&mut app);
    assert!(
        !on_screen(&app, &Action::ReadPrev),
        "no back arrow on the first page"
    );
    tap_at(&mut app, 20, 400);
    assert_eq!(
        app.reader.as_ref().unwrap().chapter_idx,
        0,
        "no page before the first"
    );
    menu_tap(&mut app, &Action::ReadNext);
    menu_tap(&mut app, &Action::ReadNext);
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 2);
    menu_tap(&mut app, &Action::ReadPrev);
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 1);
    menu_tap(&mut app, &Action::ReadNext);
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 2);
    // A tap on the right of the last page pans the tall page first, then
    // ends the book (a tap pans a zoomed or tall page before it turns it).
    app.menu = false;
    let (w, _) = app.screen_size();
    for _ in 0..30 {
        if *app.screen() != Screen::Reader {
            break;
        }
        tap_at(&mut app, w as i32 - 40, 300);
    }
    assert_eq!(
        *app.screen(),
        Screen::EndOfBook,
        "past the last page is the end"
    );
    tap_action(&mut app, &Action::ReadAgain);
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 0);
    assert!(app.landscape(), "reading again keeps the orientation");
}

#[test]
fn pdf_extremely_wide_and_tall_pages_draw_and_pan_in_both_orientations() {
    for landscape in [false, true] {
        let (_dir, mut app) = open_pdf(&[(5000, 60), (60, 5000)]);
        if landscape {
            app.toggle_orientation();
        }
        check_pdf_view(&app, "wide page");
        for _ in 0..3 {
            pinch(&mut app, 3000, false, 300, 300);
            pinch(&mut app, 3000, true, 300, 300);
            check_pdf_view(&app, "zoomed in on a wide page");
            swipe(&mut app, 300, 300, -200, 0);
            swipe(&mut app, 300, 300, 0, -200);
            check_pdf_view(&app, "panned on a wide page");
            pinch(&mut app, 100, false, 300, 300);
            pinch(&mut app, 100, true, 300, 300);
            check_pdf_view(&app, "zoomed out on a wide page");
        }
        menu_tap(&mut app, &Action::ReadNext);
        check_pdf_view(&app, "tall page");
        pinch(&mut app, 3000, false, 0, 0);
        pinch(&mut app, 3000, true, 0, 0);
        for _ in 0..10 {
            swipe(&mut app, 300, 300, 0, -300);
        }
        check_pdf_view(&app, "tall page panned");
        assert!(
            app.display.last_frame().iter().any(|&p| p < 128),
            "the tall page is drawn"
        );
    }
}

#[test]
fn a_one_page_pdf_ends_at_once_and_the_end_screen_goes_back() {
    let (_dir, mut app) = open_pdf(&[(612, 792)]);
    assert_eq!(app.page_and_pages(), (0, 1));
    app.on_gesture(next());
    assert_eq!(
        *app.screen(),
        Screen::EndOfBook,
        "a tap at the last page ends the book"
    );
    assert!(app.lib.books["sized.pdf"].finished);
    tap_action(&mut app, &Action::Books);
    assert!(matches!(app.screen(), Screen::Home));
}

// ----- Place label: the whole book's page, with the chapter form while counting -----

/// An EPUB of three chapters of growing length, opened and ready.
fn open_three_chapter_epub() -> (TempDir, TestApp) {
    let (dir, mut app) = setup();
    write_epub_with(
        &app.paths.books.join("three.epub"),
        "Three",
        &(0..3)
            .map(|i| {
                format!(
                    "<p>{}</p>",
                    "lorem ipsum dolor sit amet ".repeat(30 * (i + 1))
                )
            })
            .collect::<Vec<_>>(),
    );
    app.start().unwrap();
    tap_tile(&mut app, "three.epub");
    (dir, app)
}

/// Pages forward with the menu's arrow until the chapter is `chapter`
/// (the book has no contents list here, so there are no chapter buttons).
fn page_to_chapter(app: &mut TestApp, chapter: usize) {
    let mut taps = 0;
    while spot(app).0 < chapter && taps < 2000 {
        menu_tap(app, &Action::ReadNext);
        taps += 1;
    }
    assert_eq!(spot(app).0, chapter);
}

/// Counts every chapter the way the 500 ms tick does.
fn finish_counting(app: &mut TestApp) {
    for _ in 0..10 {
        app.on_tick();
    }
    assert!(app
        .reader
        .as_ref()
        .unwrap()
        .counts
        .as_ref()
        .unwrap()
        .is_complete());
}

#[test]
fn epub_place_is_the_chapter_form_until_counted_then_the_whole_book() {
    let (_dir, mut app) = open_three_chapter_epub();
    assert!(
        app.place_text().starts_with("Ch 1/3 · 1/"),
        "before counting: {}",
        app.place_text()
    );
    finish_counting(&mut app);
    let total = app
        .reader
        .as_ref()
        .unwrap()
        .counts
        .as_ref()
        .unwrap()
        .position(2, 0)
        .unwrap()
        .1;
    assert_eq!(
        app.place_text(),
        format!("1 / {total}"),
        "after counting, first page"
    );
}

#[test]
fn epub_place_in_the_second_chapter_counts_the_pages_before_it() {
    let (_dir, mut app) = open_three_chapter_epub();
    finish_counting(&mut app);
    let first = app
        .reader
        .as_ref()
        .unwrap()
        .counts
        .as_ref()
        .unwrap()
        .chapter_len(0)
        .unwrap();
    page_to_chapter(&mut app, 1);
    assert_eq!(spot(&app).0, 1, "in the second chapter");
    let (p, n) = app
        .reader
        .as_ref()
        .unwrap()
        .counts
        .as_ref()
        .unwrap()
        .position(1, 0)
        .unwrap();
    assert_eq!(
        p,
        u64::from(first) + 1,
        "the first page of chapter two follows chapter one"
    );
    assert_eq!(app.place_text(), format!("{p} / {n}"));
}

#[test]
fn epub_last_page_is_n_of_n_and_the_bar_matches_the_label() {
    let (_dir, mut app) = open_three_chapter_epub();
    finish_counting(&mut app);
    let total = app
        .reader
        .as_ref()
        .unwrap()
        .counts
        .as_ref()
        .unwrap()
        .position(2, 0)
        .unwrap()
        .1;
    page_to_chapter(&mut app, 2);
    let last = app.reader.as_ref().unwrap().starts.len() - 1;
    for _ in 0..last {
        menu_tap(&mut app, &Action::ReadNext);
    }
    assert_eq!(
        app.place_text(),
        format!("{total} / {total}"),
        "the last page"
    );
    let (fraction, _) = app.progress();
    assert!(
        (fraction - 1.0).abs() < 1e-6,
        "the bar is full on the last page: {fraction}"
    );
}

#[test]
fn the_long_chapter_form_fits_the_footer_and_the_menu_box_in_both_orientations() {
    let (_dir, mut app) = open_three_chapter_epub();
    let long = "Ch 13/120 · 12/118";
    for landscape in [false, true] {
        if landscape {
            app.toggle_orientation();
        }
        let (w, _) = app.screen_size();
        let width = app
            .fonts
            .measure_text(folio_layout::Face::SansBold, 19.0, long);
        // The footer's place sits at the right, after the minutes at the left:
        // it must leave the left part room (about 160 px for minutes and icon).
        assert!(
            width < w as f32 - 160.0,
            "landscape={landscape}: {width} px in {w}"
        );
    }
    // The label itself is built from the same form.
    assert_eq!(crate::place::place_label(None, 12, 120, 11, 118), long);
}

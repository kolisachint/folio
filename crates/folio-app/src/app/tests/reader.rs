//! Tests for reading a book: positions, page counts, text size and end of book.

use super::*;

#[test]
fn reading_saves_progress_and_turns_pages() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    assert!(matches!(app.screen(), Screen::Reader));
    assert!(!app.menu);

    for _ in 0..3 {
        app.on_gesture(next());
    }
    let (lib, _) = Library::load(&app.paths.library);
    let entry = lib.books["long.txt"].clone();
    assert!(entry.pos.block > 0 || entry.pos.char > 0);

    let before = app.reader.as_ref().unwrap().page;
    app.on_gesture(prev());
    assert_eq!(app.reader.as_ref().unwrap().page, before - 1);
}

#[test]
fn epub_page_counts_fill_in_then_are_cached() {
    let (_dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 3);
    app.start().unwrap();
    app.open_book("novel.epub");
    let r = app.reader.as_ref().unwrap();
    assert!(!r.counts.as_ref().unwrap().is_complete());
    for _ in 0..3 {
        app.on_tick();
    }
    let r = app.reader.as_ref().unwrap();
    assert!(r.counts.as_ref().unwrap().is_complete());
    let cached = app.lib.books["novel.epub"].pages.clone().unwrap();
    assert_eq!(cached.pages.len(), 3);
    assert!(
        cached.pages[0] < cached.pages[2],
        "later chapters are longer"
    );
    // Reopening at the same size uses the cached counts at once.
    app.reader = None;
    app.open_book("novel.epub");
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
fn epub_font_size_change_counts_again() {
    let (_dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 2);
    app.start().unwrap();
    app.open_book("novel.epub");
    for _ in 0..3 {
        app.on_tick();
    }
    let before = app.reader.as_ref().unwrap().counts.as_ref().unwrap().key();
    let step = app.font_step;
    app.resize_text(if step > 0 { step - 1 } else { step + 1 });
    let r = app.reader.as_ref().unwrap();
    assert!(
        !r.counts.as_ref().unwrap().is_complete(),
        "counts are made again, lazily"
    );
    assert_ne!(r.counts.as_ref().unwrap().key(), before);
    assert!(
        app.lib.books["novel.epub"].pages.is_none(),
        "the old cache is dropped"
    );
    for _ in 0..3 {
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
    assert!(app.lib.books["novel.epub"].pages.is_some());
}

#[test]
fn end_of_book_then_books_goes_home() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "short.txt");
    for _ in 0..200 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    assert_eq!(*app.screen(), Screen::EndOfBook);
    assert!(
        app.lib.books["short.txt"].finished,
        "reaching the end marks the book finished"
    );
    // A tap on the page of the end screen does nothing.
    app.on_gesture(next());
    assert_eq!(*app.screen(), Screen::EndOfBook);
    tap_action(&mut app, &Action::Books);
    assert!(matches!(app.screen(), Screen::Home));
}

#[test]
fn a_finished_book_opens_again_from_the_start() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "short.txt");
    for _ in 0..200 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    tap_action(&mut app, &Action::ReadAgain);
    assert!(matches!(app.screen(), Screen::Reader));
    assert_eq!(app.reader.as_ref().unwrap().page, 0);
    assert!(!app.lib.books["short.txt"].finished);
}

#[test]
fn the_menu_shows_on_a_top_tap_and_books_returns_home() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "short.txt");
    open_menu(&mut app);
    assert!(app.menu, "a tap on the top band opens the menu");
    tap_action(&mut app, &Action::Books);
    assert!(matches!(app.screen(), Screen::Home));
    assert!(!app.menu, "Books closes the menu");
}

#[test]
fn a_tap_on_the_page_closes_the_open_menu() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "short.txt");
    open_menu(&mut app);
    let page = app.reader.as_ref().unwrap().page;
    app.on_gesture(next());
    assert!(!app.menu, "a bare tap closes the menu");
    assert_eq!(app.reader.as_ref().unwrap().page, page, "and turns no page");
}

/// Where the reader is: (chapter, page within it).
fn spot(app: &TestApp) -> (usize, usize) {
    let r = app.reader.as_ref().expect("a book is open");
    (r.chapter_idx, r.page)
}

/// True when `action` is on the frame and enabled (a greyed-out button still
/// takes the touch, so the enabled flag is what says it works).
fn enabled(app: &TestApp, action: &Action) -> bool {
    app.find_hot(action).is_some_and(|h| h.enabled)
}

#[test]
fn slider_tap_jumps_records_a_jump_back_and_undo_returns() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    open_menu(&mut app);
    assert!(!enabled(&app, &Action::JumpBack), "nothing to undo yet");

    let start = spot(&app);
    let track = app
        .find_hot(&Action::Slide)
        .expect("slider on the menu")
        .rect;
    // Four fifths along the track.
    let x = track.x + (track.w as i32 * 4) / 5;
    let y = track.y + track.h as i32 / 2;
    tap_at(&mut app, x, y);
    let jumped = spot(&app);
    assert_ne!(jumped, start, "the slider moves the reader");
    assert!(jumped.1 > start.1, "forward, to later in the book");
    assert!(enabled(&app, &Action::JumpBack), "the jump is recorded");

    tap_action(&mut app, &Action::JumpBack);
    assert_eq!(spot(&app), start, "undo goes back to where the jump began");
    assert!(
        !enabled(&app, &Action::JumpBack),
        "nothing left to undo, so the button is off"
    );
}

#[test]
fn contents_jump_is_recorded_and_undoes_to_the_last_place() {
    // Alice has an NCX contents list; the plain test EPUB has none.
    let (_dir, mut app) = setup();
    let book = app.paths.books.join("alice.epub");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/alice-epub2.epub"),
        &book,
    )
    .unwrap();
    app.start().unwrap();
    app.open_book("alice.epub");
    assert_eq!(spot(&app).0, 0);

    open_menu(&mut app);
    tap_action(&mut app, &Action::Toc);
    tap_action(&mut app, &Action::Goto(1));
    assert_eq!(spot(&app).0, 1, "the contents entry opens its chapter");
    assert!(
        enabled(&app, &Action::JumpBack),
        "a contents jump is recorded"
    );

    open_menu(&mut app);
    tap_action(&mut app, &Action::JumpBack);
    assert_eq!(spot(&app).0, 0, "undo returns to the chapter it came from");
}

#[test]
fn first_run_tip_shows_on_the_first_book_and_its_off_button_saves_it() {
    let (_dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 2);
    app.start().unwrap();
    app.config.ui.tip_seen = false;
    app.open_book("novel.epub");
    assert!(app.tip, "the tip covers the first book opened");

    tap_action(&mut app, &Action::TipOff);
    assert!(!app.tip, "the tip goes away");
    let (saved, _) = Config::load(&app.paths.config);
    assert!(
        saved.ui.tip_seen,
        "and it is saved, so it does not come back"
    );
}

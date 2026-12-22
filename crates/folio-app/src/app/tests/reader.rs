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

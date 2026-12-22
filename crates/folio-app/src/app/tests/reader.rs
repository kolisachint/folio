//! Tests for reading a book: positions, page counts, font size, PDF and end of book.

use super::*;

#[test]
fn reading_saves_progress_and_turns_pages() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let g = tap_row(&app, "long.txt");
    app.on_gesture(g);
    assert!(matches!(app.screen(), Screen::Reader { bar: false }));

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
    // Until every chapter is counted, the footer shows the chapter and the page in it.
    let info = reader_info(r, app.font_step);
    assert!(
        info.footer_right.starts_with("Ch 1/3 · 1/"),
        "{}",
        info.footer_right
    );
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
    let total: u32 = cached.pages.iter().sum();
    let info = reader_info(r, app.font_step);
    assert_eq!(info.footer_right, format!("1 / {total}"));
    assert!(
        info.panel.starts_with(&format!("Page 1 of {total} · ")),
        "{}",
        info.panel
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
fn footer_left_falls_back_to_the_book_title() {
    // This EPUB has no TOC and no headings in its chapters.
    let (_dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 2);
    app.start().unwrap();
    app.open_book("novel.epub");
    let r = app.reader.as_ref().unwrap();
    assert_eq!(reader_info(r, app.font_step).footer_left, "Novel");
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
    app.set_font_step(if step > 0 { step - 1 } else { step + 1 });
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
fn end_of_book_then_library() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let g = tap_row(&app, "short.txt");
    app.on_gesture(g);
    for _ in 0..200 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    assert_eq!(*app.screen(), Screen::EndOfBook);
    app.on_gesture(next());
    assert!(matches!(app.screen(), Screen::Library { .. }));
}

#[test]
fn bar_shows_and_library_button_returns() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let g = tap_row(&app, "short.txt");
    app.on_gesture(g);
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    assert_eq!(*app.screen(), Screen::Reader { bar: true });
    app.on_gesture(Gesture::Tap { x: 150, y: 40 });
    assert!(matches!(app.screen(), Screen::Library { .. }));
}

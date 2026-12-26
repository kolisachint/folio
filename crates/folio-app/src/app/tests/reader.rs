//! Tests for reading a book: positions, page counts, text size and end of book.

use super::*;
use crate::library::Position;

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
    // The turn shows at once; the position is applied in memory and only
    // written by the deferred flush, so the file still has the old place.
    let entry = app.lib.books["long.txt"].clone();
    assert!(entry.pos.block > 0 || entry.pos.char > 0, "in memory");
    assert!(app.pos_dirty, "write deferred");
    let (lib, _) = Library::load(&app.paths.library);
    assert_eq!(
        lib.books["long.txt"].pos,
        Position::default(),
        "not yet on disk"
    );
    // A tick once the flush is due writes it.
    app.pos_dirty_at = Some(Instant::now() - Duration::from_secs(10));
    app.on_tick();
    let (lib, _) = Library::load(&app.paths.library);
    let entry = lib.books["long.txt"].clone();
    assert!(entry.pos.block > 0 || entry.pos.char > 0, "flushed on tick");
    assert!(!app.pos_dirty);

    let before = app.reader.as_ref().unwrap().page;
    app.on_gesture(prev());
    assert_eq!(app.reader.as_ref().unwrap().page, before - 1);
}

fn app_at_contrast(level: u8) -> (TempDir, TestApp) {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    let mut config = Config::default();
    config.ui.tip_seen = true;
    config.reader.contrast = level;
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

#[test]
fn contrast_curves_reader_body_text_only() {
    let frames = |level: u8| {
        let (_dir, mut app) = app_at_contrast(level);
        app.start().unwrap();
        let home = app.display.last_frame().to_vec();
        app.open_book("long.txt");
        let reader = app.display.last_frame().to_vec();
        (home, reader)
    };
    let (home0, reader0) = frames(0);
    let (home3, reader3) = frames(3);
    assert_eq!(home0, home3, "the library screen ignores the setting");
    assert!(
        reader3.iter().zip(&reader0).all(|(c, p)| c <= p),
        "no reader pixel gets lighter"
    );
    assert!(
        reader3.iter().zip(&reader0).any(|(c, p)| c < p),
        "body text darkens at level 3"
    );
}

fn disk_pos(app: &TestApp, rel: &str) -> Position {
    let (lib, _) = Library::load(&app.paths.library);
    lib.books[rel].pos
}

#[test]
fn deferred_position_flushes_on_shutdown_sleep_close_and_usb() {
    // Shutdown.
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    assert!(app.pos_dirty);
    app.shutdown();
    assert!(!app.pos_dirty);
    assert!(
        disk_pos(&app, "long.txt").block > 0 || disk_pos(&app, "long.txt").char > 0,
        "shutdown flushes"
    );

    // Soft sleep.
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    app.do_sleep();
    assert!(!app.pos_dirty);
    assert!(
        disk_pos(&app, "long.txt").block > 0 || disk_pos(&app, "long.txt").char > 0,
        "sleep flushes"
    );

    // Book close (the Books button goes Home).
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    return_home(&mut app);
    assert!(!app.pos_dirty);
    assert!(
        disk_pos(&app, "long.txt").block > 0 || disk_pos(&app, "long.txt").char > 0,
        "close flushes"
    );

    // USB export: the flush lands before the drive becomes the Mac's.
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    assert!(app.pos_dirty);
    plug_in(&mut app);
    assert!(!app.pos_dirty, "export flushed");
    assert!(
        disk_pos(&app, "long.txt").block > 0 || disk_pos(&app, "long.txt").char > 0,
        "export flushes"
    );
    // While exported, a forced dirty flag is never written.
    app.pos_dirty = true;
    let before = file_bytes(&app.paths.library);
    app.flush_position();
    assert_eq!(
        file_bytes(&app.paths.library),
        before,
        "writes_allowed respected"
    );
    assert!(app.pos_dirty, "still dirty while exported");
    unplug(&mut app);
    assert!(!app.pos_dirty, "eject flushes");
}

#[test]
fn flush_deadline_counts_from_the_first_unsaved_turn() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    let first = app.pos_dirty_at.expect("dirty timestamp");
    app.on_gesture(next());
    app.on_gesture(next());
    assert_eq!(
        app.pos_dirty_at,
        Some(first),
        "later turns do not push the flush deadline out"
    );
    // >3 s since the FIRST turn, with a turn just now: the tick flushes
    // the latest place. Continuous fast turning cannot defer forever.
    app.pos_dirty_at = Some(Instant::now() - Duration::from_secs(10));
    app.on_tick();
    assert!(!app.pos_dirty, "flushed on the first-turn deadline");
    let pos = disk_pos(&app, "long.txt");
    assert!(
        pos.block > 0 || pos.char > 0,
        "latest place on disk: {pos:?}"
    );
}

#[test]
fn a_failed_save_stays_dirty_and_retries_at_a_bounded_rate() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    assert!(app.pos_dirty);
    // Make the save fail: library.json replaced by a directory, so the
    // rename over it cannot succeed.
    fs::remove_file(&app.paths.library).unwrap();
    fs::create_dir(&app.paths.library).unwrap();
    let failures = |app: &TestApp| {
        String::from_utf8_lossy(&file_bytes(&app.paths.log).unwrap_or_default())
            .matches("save library:")
            .count()
    };
    app.pos_dirty_at = Some(Instant::now() - Duration::from_secs(10));
    app.on_tick();
    assert!(app.pos_dirty, "failed save stays dirty");
    let after_first = failures(&app);
    assert!(after_first >= 1, "the failure was logged");
    // No retry on the next tick: the deadline was pushed out a full
    // flush interval by the failure.
    app.on_tick();
    assert_eq!(failures(&app), after_first, "no retry next tick");
    assert!(app.pos_dirty);
    // Repaired, and due again: the retry lands the place.
    fs::remove_dir(&app.paths.library).unwrap();
    app.pos_dirty_at = Some(Instant::now() - Duration::from_secs(10));
    app.on_tick();
    assert!(!app.pos_dirty);
    let pos = disk_pos(&app, "long.txt");
    assert!(
        pos.block > 0 || pos.char > 0,
        "place landed on retry: {pos:?}"
    );
}

#[test]
fn perf_summary_is_kept_in_memory_until_the_book_closes() {
    let (_dir, mut app) = setup();
    fs::write(
        app.paths.books.join("Manual.pdf"),
        crate::book::sample_pdf("Manual", &["First page", "Second page", "Third page"]),
    )
    .unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "Manual.pdf");
    app.on_gesture(next());
    open_menu(&mut app);
    tap_action(&mut app, &Action::Bigger);
    // Nothing perf-shaped reaches the log per turn or per zoom.
    let log = String::from_utf8_lossy(&file_bytes(&app.paths.log).unwrap_or_default()).into_owned();
    assert!(!log.contains("perf:"), "log before close:\n{log}");
    // Closing the book writes one summary line per action kind. The menu
    // is still up from the zoom, so its Books button is on screen.
    tap_action(&mut app, &Action::Books);
    let log = String::from_utf8_lossy(&file_bytes(&app.paths.log).unwrap_or_default()).into_owned();
    assert!(
        log.contains("perf: turn pdf n=1"),
        "log after close:\n{log}"
    );
    assert!(
        log.contains("perf: zoom pdf n=1"),
        "log after close:\n{log}"
    );
    assert!(log.contains("wait_prev="), "summary names the wait: {log}");
    assert!(log.contains("gesture="), "summary has gesture time: {log}");
    assert!(app.perf.is_empty(), "samples cleared after the summary");
}

#[test]
fn gesture_time_runs_to_the_frame_being_sent() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.gesture_at = Some(Instant::now() - Duration::from_millis(120));
    app.present();
    assert!(
        app.perf_gesture_ms >= 100,
        "gesture time recorded: {}",
        app.perf_gesture_ms
    );
    app.gesture_at = None;
    app.perf_gesture_ms = 0;
    app.present();
    assert_eq!(app.perf_gesture_ms, 0, "no gesture driver: no gesture time");
}

#[test]
fn perf_stats_summarise_median_worst_and_stages() {
    let mut stats = PerfStats::default();
    for total in [10u64, 30, 20, 500] {
        stats.record(
            "turn pdf",
            PerfSample {
                total,
                render: total / 2,
                draw: 3,
                wait_prev: 400,
                save: 0,
                gesture: 12,
            },
        );
    }
    let lines = stats.summary_lines();
    assert_eq!(lines.len(), 1);
    // Sorted totals 10,20,30,500: median is the upper middle, worst 500.
    assert!(lines[0].contains("n=4"), "{}", lines[0]);
    assert!(lines[0].contains("median=30ms"), "{}", lines[0]);
    assert!(lines[0].contains("worst=500ms"), "{}", lines[0]);
    assert!(lines[0].contains("wait_prev=400ms"), "{}", lines[0]);
    assert!(!lines[0].contains("panel="), "{}", lines[0]);
    assert!(lines[0].contains("save=0ms"), "{}", lines[0]);
    assert!(lines[0].contains("gesture=12ms"), "{}", lines[0]);
}

#[test]
fn pdf_next_page_is_prefetched_on_ticks_not_while_asleep() {
    let (_dir, mut app) = setup();
    fs::write(
        app.paths.books.join("Manual.pdf"),
        crate::book::sample_pdf("Manual", &["First page", "Second page", "Third page"]),
    )
    .unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "Manual.pdf");
    let cached =
        |app: &TestApp, page: usize| app.reader.as_ref().unwrap().book.pdf_raster_cached(page);
    let prefetch = |app: &TestApp| app.reader.as_ref().unwrap().prefetch;
    let idle_tick = |app: &mut TestApp| {
        app.set_wait_idle(true);
        app.on_tick();
    };
    assert!(!cached(&app, 1), "nothing prefetched yet");
    // Asleep, even idle-flagged ticks do no background work.
    app.do_sleep();
    for _ in 0..10 {
        idle_tick(&mut app);
    }
    assert!(!cached(&app, 1), "no prefetch while soft-asleep");
    assert_eq!(prefetch(&app), None, "no prefetch started asleep");
    // Awake: the waking gesture's own tick (not idle) starts nothing.
    app.on_gesture(next()); // wakes; the gesture itself does nothing else
    app.set_wait_idle(false); // as the run loop does for a gesture tick
    app.on_tick();
    assert_eq!(prefetch(&app), None, "no prefetch on a post-gesture tick");
    // Idle ticks warm the trim boxes one per tick, then rasterise page 1
    // on its own tick: after the first idle tick there is still no raster.
    idle_tick(&mut app);
    assert_eq!(prefetch(&app), Some((1, 1)), "one trim box warmed");
    assert!(
        !cached(&app, 1),
        "raster is a later tick than the trim boxes"
    );
    for _ in 0..12 {
        idle_tick(&mut app);
    }
    assert!(cached(&app, 1), "page 1 prefetched");
    assert_eq!(prefetch(&app), Some((1, 4)), "prefetch finished");
    assert!(!cached(&app, 2), "at most one page of prefetch");
    // Done: further idle ticks do no more work.
    for _ in 0..5 {
        idle_tick(&mut app);
    }
    assert_eq!(prefetch(&app), Some((1, 4)));
    assert!(!cached(&app, 2));
    // Turning to page 1 prefetches page 2 in turn, on idle ticks.
    app.set_wait_idle(false);
    app.on_gesture(next());
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 1);
    for _ in 0..12 {
        idle_tick(&mut app);
    }
    assert!(cached(&app, 2), "page 2 prefetched after the turn");
}

#[test]
fn quick_page_turns_do_no_prefetch_render_between_them() {
    let (_dir, mut app) = setup();
    fs::write(
        app.paths.books.join("Manual.pdf"),
        crate::book::sample_pdf(
            "Manual",
            &["First page", "Second page", "Third page", "Fourth"],
        ),
    )
    .unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "Manual.pdf");
    let cached =
        |app: &TestApp, page: usize| app.reader.as_ref().unwrap().book.pdf_raster_cached(page);
    // Turn, tick (post-gesture), turn, tick: no idle tick happens, so no
    // prefetch stage runs and nothing is rendered ahead of the turns.
    // (The pages turned TO are of course rasterised by their own draws.)
    for _ in 0..2 {
        app.on_gesture(next());
        app.set_wait_idle(false);
        app.on_tick();
    }
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 2);
    assert!(
        !cached(&app, 3),
        "the page after the quick turns was not prefetched"
    );
    assert_eq!(
        app.reader.as_ref().unwrap().prefetch,
        None,
        "prefetch never started"
    );
}

#[test]
fn background_work_stays_off_while_a_finger_is_down() {
    // Prefetch: even idle-flagged ticks do nothing while touching.
    let (_dir, mut app) = setup();
    fs::write(
        app.paths.books.join("Manual.pdf"),
        crate::book::sample_pdf("Manual", &["First page", "Second page"]),
    )
    .unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "Manual.pdf");
    app.set_touching(true);
    app.set_wait_idle(true);
    for _ in 0..8 {
        app.on_tick();
    }
    assert_eq!(
        app.reader.as_ref().unwrap().prefetch,
        None,
        "no prefetch while a finger is down (a drag's waits are not idle)"
    );
    app.set_touching(false);
    for _ in 0..8 {
        app.on_tick();
    }
    assert!(
        app.reader.as_ref().unwrap().book.pdf_raster_cached(1),
        "prefetch resumes once the finger lifts"
    );
    // Counting: no slices while touching, resumes after.
    let (_dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 3);
    app.start().unwrap();
    app.open_book("novel.epub");
    app.set_touching(true);
    for _ in 0..5 {
        app.on_tick();
    }
    let r = app.reader.as_ref().unwrap();
    assert!(
        !r.counts.as_ref().unwrap().is_complete(),
        "no counting while a finger is down"
    );
    assert!(r.counting.is_none(), "no count started while touching");
    app.set_touching(false);
    for _ in 0..12 {
        app.on_tick();
    }
    assert!(
        app.reader
            .as_ref()
            .unwrap()
            .counts
            .as_ref()
            .unwrap()
            .is_complete(),
        "counting resumes after the finger lifts"
    );
}

#[test]
fn counting_slice_ends_mid_chapter_and_resumes_to_the_fresh_count() {
    let (_dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 3);
    app.start().unwrap();
    app.open_book("novel.epub");
    // A zero budget ends every slice after the first page laid out, so
    // the partial state must exist after one tick, mid-chapter.
    app.count_budget = Duration::ZERO;
    app.on_tick();
    let r = app.reader.as_ref().unwrap();
    assert!(
        r.counting.is_some(),
        "a slice really ended mid-chapter: partial count kept"
    );
    assert!(
        !r.counts.as_ref().unwrap().is_complete(),
        "not complete after one zero-budget tick"
    );
    // Resumed slices finish the book, landing on the one-go numbers.
    let mut ticks = 1;
    while !app
        .reader
        .as_ref()
        .unwrap()
        .counts
        .as_ref()
        .unwrap()
        .is_complete()
    {
        app.on_tick();
        ticks += 1;
        assert!(ticks < 1000, "counting never finishes");
    }
    assert!(ticks > 1, "resume took several slices");
    assert!(
        app.reader.as_ref().unwrap().counting.is_none(),
        "no partial count left behind"
    );
    let fresh = fresh_chapter_counts(&mut app);
    let counts = app.reader.as_ref().unwrap().counts.as_ref().unwrap();
    let got: Vec<u32> = (0..fresh.len())
        .map(|i| counts.chapter_len(i).unwrap())
        .collect();
    assert_eq!(got, fresh, "resumed count equals the one-go count");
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

// ----- One layout, an anchor word, and exact counts -----

use super::audit::{lock_kids, open_pdf, pinch, swipe, write_epub_with};
use crate::app::reader::{count_key, work};
use crate::book::Book;
use crate::place;
use folio_layout::layout::{page_starts, Pos};

/// Three chapters of 300, 600 and 900 words, as `rel` in the library.
fn three_chapters(app: &TestApp, rel: &str) {
    let chapters: Vec<String> = (1..=3)
        .map(|n| format!("<p>{}</p>", words(300 * n)))
        .collect();
    write_epub_with(&app.paths.books.join(rel), "Three", &chapters);
}

/// Opens the reading menu unless it is open, taps `action`, and closes the menu.
fn menu_action(app: &mut TestApp, action: &Action) {
    if !app.menu {
        open_menu(app);
    }
    tap_action(app, action);
    close_menu(app);
}

/// Closes the reading menu, if it is open, with a tap on the page.
fn close_menu(app: &mut TestApp) {
    if app.menu {
        tap_at(app, 300, 300);
    }
}

/// The Letters sheet, its `action` (a face or a spacing), and the sheet closed.
fn letters(app: &mut TestApp, action: Action) {
    if !app.menu {
        open_menu(app);
    }
    tap_action(app, &Action::Letters);
    tap_action(app, &action);
    tap_action(app, &Action::Close);
    close_menu(app);
}

/// Where each page of the open text chapter starts, laid out fresh at the full
/// width with the current typography.
fn fresh_starts(app: &mut TestApp) -> Vec<Pos> {
    let mut s = app.settings.clone();
    s.width = app.screen_size().0;
    let r = app.reader.as_mut().expect("a book is open");
    let ch = r.book.chapter(r.chapter_idx).unwrap();
    page_starts(&mut app.fonts, &s, &ch, &mut r.book.images())
}

/// A page turn by a tap at the left (`forward` false) or right edge of the
/// logical screen, so it works in both orientations.
fn turn_page(app: &mut TestApp, forward: bool) {
    let w = app.screen_size().0 as i32;
    let x = if forward { w - 20 } else { 20 };
    tap_at(app, x, 300);
}

/// Where each page of the open text chapter starts, read by turning back to
/// the first page and then forward to the last: every page is on the walk.
fn walked_starts(app: &mut TestApp) -> Vec<Pos> {
    close_menu(app);
    for _ in 0..2000 {
        let r = app.reader.as_ref().unwrap();
        if r.page == 0 && r.chapter_idx == 0 {
            break;
        }
        turn_page(app, false);
    }
    let mut seen = Vec::new();
    loop {
        let r = app.reader.as_ref().unwrap();
        seen.push(r.starts[r.page]);
        if r.page + 1 >= r.starts.len() {
            break;
        }
        turn_page(app, true);
    }
    seen
}

/// Each chapter of the open EPUB, laid out fresh at the full width.
fn fresh_chapter_counts(app: &mut TestApp) -> Vec<u32> {
    let mut s = app.settings.clone();
    s.width = app.screen_size().0;
    let r = app.reader.as_mut().expect("a book is open");
    (0..r.book.spine_len())
        .map(|i| {
            let ch = r.book.chapter(i).unwrap();
            page_starts(&mut app.fonts, &s, &ch, &mut r.book.images()).len() as u32
        })
        .collect()
}

/// Runs the counting ticks, then checks the counts of the open EPUB against a
/// fresh count under the current key, and the cache once it is stored.
fn assert_counts_are_fresh(app: &mut TestApp, what: &str) {
    for _ in 0..12 {
        app.on_tick();
    }
    let fresh = fresh_chapter_counts(app);
    let landscape = app.landscape();
    let r = app.reader.as_ref().expect("a book is open");
    let key = count_key(&app.settings, &r.book, &app.config.reader, landscape);
    let counts = r.counts.as_ref().expect("an EPUB has counts");
    assert_eq!(counts.key(), key, "{what}: counted under the current key");
    let got: Vec<u32> = (0..fresh.len())
        .map(|i| counts.chapter_len(i).unwrap_or(0))
        .collect();
    assert_eq!(got, fresh, "{what}: the counts are a fresh count");
    let rel = r.rel.clone();
    if let Some(cached) = app.lib.books.get(&rel).and_then(|e| e.pages.as_ref()) {
        assert_eq!(
            cached.key, key,
            "{what}: the cache is under the current key"
        );
        assert_eq!(cached.pages, fresh, "{what}: the cache is a fresh count");
    }
}

#[test]
fn every_character_is_on_a_page_after_each_layout_change() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..3 {
        app.on_gesture(next());
    }
    assert_eq!(
        walked_starts(&mut app),
        fresh_starts(&mut app),
        "at the start"
    );
    menu_action(&mut app, &Action::Bigger);
    assert_eq!(walked_starts(&mut app), fresh_starts(&mut app), "bigger");
    menu_action(&mut app, &Action::Smaller);
    menu_action(&mut app, &Action::Smaller);
    assert_eq!(
        walked_starts(&mut app),
        fresh_starts(&mut app),
        "smaller twice"
    );
    letters(&mut app, Action::Roomy(true));
    assert_eq!(walked_starts(&mut app), fresh_starts(&mut app), "roomy");
    letters(&mut app, Action::Font(1));
    assert_eq!(
        walked_starts(&mut app),
        fresh_starts(&mut app),
        "clear face"
    );
    menu_action(&mut app, &Action::Turn);
    assert_eq!(walked_starts(&mut app), fresh_starts(&mut app), "landscape");
    open_menu(&mut app);
    close_menu(&mut app);
    assert_eq!(
        walked_starts(&mut app),
        fresh_starts(&mut app),
        "landscape, menu closed again"
    );
    menu_action(&mut app, &Action::Turn);
    assert_eq!(
        walked_starts(&mut app),
        fresh_starts(&mut app),
        "portrait again"
    );
}

#[test]
fn ten_changes_and_back_show_the_same_page() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..3 {
        app.on_gesture(next());
    }
    let here = {
        let r = app.reader.as_ref().unwrap();
        (r.chapter_idx, r.starts[r.page])
    };
    let steps = [
        Action::Bigger,
        Action::Smaller,
        Action::Smaller,
        Action::Bigger,
        Action::Bigger,
        Action::Smaller,
    ];
    for step in &steps {
        menu_action(&mut app, step);
    }
    letters(&mut app, Action::Roomy(true));
    letters(&mut app, Action::Roomy(false));
    menu_action(&mut app, &Action::Turn);
    menu_action(&mut app, &Action::Turn);
    let back = {
        let r = app.reader.as_ref().unwrap();
        (r.chapter_idx, r.starts[r.page])
    };
    assert_eq!(back, here, "the same page after the changes and back");
}

#[test]
fn page_counts_are_fresh_after_every_kind_of_setting_change() {
    let (_dir, mut app) = setup();
    three_chapters(&app, "three.epub");
    app.start().unwrap();
    tap_tile(&mut app, "three.epub");
    assert_counts_are_fresh(&mut app, "opened");
    menu_action(&mut app, &Action::Bigger);
    assert_counts_are_fresh(&mut app, "bigger");
    menu_action(&mut app, &Action::Smaller);
    assert_counts_are_fresh(&mut app, "smaller");
    letters(&mut app, Action::Roomy(true));
    assert_counts_are_fresh(&mut app, "roomy");
    letters(&mut app, Action::Roomy(false));
    assert_counts_are_fresh(&mut app, "close again");
    letters(&mut app, Action::Font(1));
    assert_counts_are_fresh(&mut app, "clear face");
    letters(&mut app, Action::Font(2));
    assert_counts_are_fresh(&mut app, "kids face");
    letters(&mut app, Action::Font(0));
    assert_counts_are_fresh(&mut app, "book face");
    menu_action(&mut app, &Action::Turn);
    assert_counts_are_fresh(&mut app, "landscape");
    // Left from the landscape menu, then opened again.
    open_menu(&mut app);
    tap_action(&mut app, &Action::Books);
    tap_tile(&mut app, "three.epub");
    assert_counts_are_fresh(&mut app, "reopened from the landscape menu");
}

#[test]
fn resizing_keeps_every_chapter_count_exact() {
    let (_dir, mut app) = setup();
    three_chapters(&app, "three.epub");
    app.start().unwrap();
    tap_tile(&mut app, "three.epub");
    for n in 1..6 {
        for _ in 0..n {
            app.on_gesture(next());
        }
        let step = if n % 2 == 0 {
            Action::Smaller
        } else {
            Action::Bigger
        };
        menu_action(&mut app, &step);
        assert_counts_are_fresh(&mut app, &format!("resize {n}"));
    }
}

#[test]
fn the_narrow_panel_never_changes_the_width_the_book_is_laid_out_at() {
    let (_dir, mut app) = setup();
    three_chapters(&app, "three.epub");
    app.start().unwrap();
    tap_tile(&mut app, "three.epub");
    menu_action(&mut app, &Action::Turn);
    let full = app.screen_size().0;
    open_menu(&mut app);
    assert_eq!(app.settings.width, full, "with the landscape menu open");
    tap_action(&mut app, &Action::Books);
    assert_eq!(app.settings.width, full, "at Home");
    tap_tile(&mut app, "three.epub");
    for _ in 0..400 {
        if *app.screen() == Screen::EndOfBook {
            break;
        }
        app.on_gesture(next());
    }
    assert_eq!(*app.screen(), Screen::EndOfBook);
    assert_eq!(app.settings.width, full, "at The End");
    tap_action(&mut app, &Action::Books);
    tap_tile(&mut app, "long.txt");
    assert_eq!(app.settings.width, full, "in another book");
}

#[test]
fn landscape_menu_labels_and_slider_agree_with_the_closed_page() {
    let (_dir, mut app) = setup();
    three_chapters(&app, "three.epub");
    app.start().unwrap();
    tap_tile(&mut app, "three.epub");
    menu_action(&mut app, &Action::Turn);
    for _ in 0..12 {
        app.on_tick();
    }
    let total = place::total_pages(app.reader.as_ref().unwrap().counts.as_ref().unwrap())
        .expect("every chapter is counted");
    for fraction in [0.3f32, 0.5, 0.9] {
        open_menu(&mut app);
        let h = app.find_hot(&Action::Slide).expect("slider").rect;
        let x = h.x + (h.w as f32 * fraction) as i32;
        tap_at(&mut app, x, h.y + h.h as i32 / 2);
        let with_menu = app.place_text();
        let want_fraction = (x - h.x) as f32 / h.w as f32;
        let want_page = place::slider_index(want_fraction, total) + 1;
        assert_eq!(
            with_menu,
            format!("{want_page} / {total}"),
            "menu open, at {fraction}"
        );
        close_menu(&mut app);
        assert_eq!(app.place_text(), with_menu, "closed, at {fraction}");
    }
}

#[test]
fn a_drag_that_starts_on_the_slider_seeks_and_one_on_the_bar_does_nothing() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    open_menu(&mut app);
    let h = app.find_hot(&Action::Slide).expect("slider").rect;
    let y = h.y + h.h as i32 / 2;
    let x0 = h.x + h.w as i32 / 10;
    let x1 = h.x + h.w as i32 * 8 / 10;
    swipe(&mut app, x0, y, x1 - x0, 0);
    let pages = app.reader.as_ref().unwrap().starts.len();
    let want_fraction = (x1 - h.x) as f32 / h.w as f32;
    let want = place::slider_index(want_fraction, pages as u64) as usize;
    assert_eq!(
        app.reader.as_ref().unwrap().page,
        want,
        "the drag seeks to where it ends"
    );
    let page = app.reader.as_ref().unwrap().page;
    // A drag that starts on the top bar turns nothing.
    swipe(&mut app, 300, 30, -200, 0);
    assert_eq!(
        app.reader.as_ref().unwrap().page,
        page,
        "the bar turns no page"
    );
}

#[test]
fn minutes_left_stop_at_the_next_contents_entry_in_the_same_file() {
    let (_dir, mut app) = setup();
    let text = format!(
        "# Part one\n\n{}\n\n## Part two\n\n{}",
        words(800),
        words(3000)
    );
    fs::write(app.paths.books.join("notes.md"), text).unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "notes.md");
    let mut book = Book::open(&app.paths.books, "notes.md").unwrap();
    let ch = book.chapter(0).unwrap();
    let toc = book.toc().to_vec();
    assert_eq!(toc.len(), 2, "the two headings are the contents");
    let next_block = Book::toc_block(&ch, &toc[1]);
    let to_next = Book::words_after(&ch, 0, 0, Some(next_block));
    let to_end = Book::words_after(&ch, 0, 0, None);
    assert_ne!(
        place::minutes(to_next as u32),
        place::minutes(to_end as u32),
        "the two targets must differ for the test to tell them apart"
    );
    assert_eq!(
        app.progress().1,
        Some(place::minutes(to_next as u32)),
        "the minutes run to the next heading"
    );
}

#[test]
fn a_finished_book_keeps_its_mark_when_it_does_not_open() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.lib.mark_finished("short.txt");
    fs::remove_file(app.paths.books.join("short.txt")).unwrap();
    app.open_book("short.txt");
    assert!(
        app.lib.books["short.txt"].finished,
        "the mark goes only once the book has opened"
    );
    assert!(matches!(app.screen(), Screen::Home));
}

#[test]
fn a_closed_menu_reads_no_other_contents_chapter() {
    let (_dir, mut app) = setup();
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/alice-epub2.epub"),
        app.paths.books.join("alice.epub"),
    )
    .unwrap();
    app.start().unwrap();
    app.open_book("alice.epub");
    open_menu(&mut app);
    tap_action(&mut app, &Action::Toc);
    tap_action(&mut app, &Action::Goto(1));
    close_menu(&mut app);
    let before = work::CHAPTERS.with(|c| c.get());
    for _ in 0..5 {
        app.present();
    }
    assert_eq!(
        work::CHAPTERS.with(|c| c.get()) - before,
        0,
        "the closed reader draws without reading the first contents chapter"
    );
}

#[test]
fn opening_the_landscape_menu_lays_out_one_page_of_a_big_text() {
    let (_dir, mut app) = setup();
    fs::write(
        app.paths.books.join("big.txt"),
        "lorem ipsum dolor sit amet, consectetur adipiscing elit. ".repeat(6_000),
    )
    .unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "big.txt");
    menu_action(&mut app, &Action::Turn);
    let before = work::PAGES.with(|c| c.get());
    open_menu(&mut app);
    let laid = work::PAGES.with(|c| c.get()) - before;
    assert!(
        laid <= 2,
        "opening the landscape menu laid out {laid} pages; one page is wanted"
    );
}

#[test]
fn the_pinch_that_wakes_the_device_changes_nothing_else() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..5 {
        app.on_gesture(next());
    }
    soft_sleep(&mut app);
    let step = app.font_step;
    let anchor = app.reader.as_ref().unwrap().anchor;
    // The move wakes the device; the end of the same pinch must do nothing.
    pinch(&mut app, 2000, false, 300, 400);
    pinch(&mut app, 2000, true, 300, 400);
    assert!(!app.sleeping, "the pinch woke the device");
    assert_eq!(
        app.font_step, step,
        "the rest of that pinch does not change the size"
    );
    assert!(app.bubble.is_none(), "and shows no bubble");
    assert_eq!(
        app.reader.as_ref().unwrap().anchor,
        anchor,
        "nor moves the page"
    );
    // A pinch made after the wake is a pinch again.
    pinch(&mut app, 2000, false, 300, 400);
    pinch(&mut app, 2000, true, 300, 400);
    assert_ne!(app.font_step, step, "a new pinch changes the size");
}

/// The logical point at the centre of the hot area of `action`, as a touch.
fn touch_of(app: &mut TestApp, action: &Action) -> (i32, i32) {
    match app.tap_action(action) {
        Some(Gesture::Tap { x, y }) => (x, y),
        _ => panic!("{action:?} is not on screen"),
    }
}

#[test]
fn the_long_hold_after_a_long_press_that_woke_the_device_does_nothing() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_kids(&mut app);
    let (x, y) = touch_of(&mut app, &Action::Lock);
    soft_sleep(&mut app);
    // The press wakes the device; the hold of that same touch must not unlock.
    app.on_gesture(Gesture::LongPress { x, y });
    app.on_gesture(Gesture::LongHold { x, y });
    app.on_gesture(Gesture::Release);
    assert!(!app.sleeping, "the press woke the device");
    assert!(app.kids, "the rest of that touch leaves the lock on");
    // A hold made after the wake unlocks, as usual.
    app.on_gesture(Gesture::LongPress { x, y });
    app.on_gesture(Gesture::LongHold { x, y });
    app.on_gesture(Gesture::Release);
    assert!(!app.kids, "a new hold on the lock unlocks");
}

/// The menu's Previous lands at the top-left of the page before, as the
/// prototype's `page(-1)` does, and a tap back lands at its bottom-right. The
/// check needs a pan that is not at the origin, so it runs zoomed and turned.
fn previous_lands_top_left_and_tap_back_bottom_right(app: &mut TestApp) {
    // Page 1 -> page 3 with the menu's Next; the zoom and turn are kept.
    for _ in 0..2 {
        open_menu(app);
        tap_action(app, &Action::ReadNext);
        close_menu(app);
    }
    assert_eq!(app.reader.as_ref().unwrap().chapter_idx, 2);
    open_menu(app);
    tap_action(app, &Action::ReadPrev);
    close_menu(app);
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.chapter_idx, 1, "the menu's Previous goes back a page");
    let (mx, my) = r.geom.lim();
    assert!(
        mx > 0.0 || my > 0.0,
        "the pan has room, or the test shows nothing"
    );
    assert_eq!(
        (r.geom.px, r.geom.py),
        (0.0, 0.0),
        "the menu's Previous lands at the top-left"
    );
    // A tap on the left edge, which is a tap back, lands at the bottom-right.
    tap_at(app, 5, 300);
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.chapter_idx, 0);
    assert_eq!(
        (r.geom.px, r.geom.py),
        r.geom.lim(),
        "a tap back lands at the bottom-right"
    );
}

#[test]
fn the_pdf_menu_previous_does_the_same_in_landscape() {
    let (_dir, mut app) = open_pdf(&[(600, 800); 3]);
    menu_action(&mut app, &Action::Turn);
    previous_lands_top_left_and_tap_back_bottom_right(&mut app);
}

#[test]
fn the_pdf_menu_previous_does_the_same_when_zoomed() {
    let (_dir, mut app) = open_pdf(&[(600, 800); 3]);
    pinch(&mut app, 2000, false, 300, 400);
    pinch(&mut app, 2000, true, 300, 400);
    assert!(app.reader.as_ref().unwrap().geom.zoomed(), "zoomed");
    previous_lands_top_left_and_tap_back_bottom_right(&mut app);
}

/// The corner map's picture, drawn big, as the scene has it.
fn map_picture(app: &TestApp) -> (folio_hal::Rect, folio_hal::Rect) {
    let hots = &app.scene().hots;
    let outer = hots.iter().find(|h| h.action == Action::Map).unwrap().rect;
    let picture = hots
        .iter()
        .rev()
        .find(|h| h.action == Action::Map)
        .unwrap()
        .rect;
    (outer, picture)
}

/// The view's centre, as a fraction of the page.
fn view_centre(app: &TestApp) -> f32 {
    let (_, vy, _, vh) = app.reader.as_ref().unwrap().geom.map_view();
    vy + vh / 2.0
}

/// An open PDF zoomed in, so that its corner map is small and at rest.
fn zoomed_pdf_with_small_map() -> (TempDir, TestApp) {
    let (dir, mut app) = open_pdf(&[(600, 800); 3]);
    open_menu(&mut app);
    for _ in 0..3 {
        tap_action(&mut app, &Action::Bigger);
    }
    tap_at(&mut app, 300, 300);
    app.on_gesture(next());
    assert!(
        !app.reader.as_ref().unwrap().map_big,
        "the map is small at rest"
    );
    (dir, app)
}

#[test]
fn a_tap_on_the_small_map_only_makes_it_big() {
    let (_dir, mut app) = zoomed_pdf_with_small_map();
    let (_, picture) = map_picture(&app);
    let before = app.reader.as_ref().unwrap().geom.map_view();
    tap_at(
        &mut app,
        picture.x + picture.w as i32 / 2,
        picture.y + picture.h as i32 / 2,
    );
    assert!(app.reader.as_ref().unwrap().map_big, "the map is big now");
    assert_eq!(
        app.reader.as_ref().unwrap().geom.map_view(),
        before,
        "and the view has not moved yet"
    );
}

#[test]
fn a_touch_on_the_padding_of_the_big_map_maps_to_the_picture() {
    let (_dir, mut app) = zoomed_pdf_with_small_map();
    let (_, picture) = map_picture(&app);
    tap_at(
        &mut app,
        picture.x + picture.w as i32 / 2,
        picture.y + picture.h as i32 / 2,
    );
    // The big map has its own box and picture: take them from the scene now.
    let (outer, picture) = map_picture(&app);
    assert_ne!(outer, picture, "the map has a box around its picture");
    // Left of the picture, in its box, level with its middle.
    let x = outer.x + 4;
    let y = picture.y + picture.h as i32 / 2;
    assert!(x < picture.x, "the touch is on the padding");
    tap_at(&mut app, x, y);
    let centre = view_centre(&app);
    assert!(
        (centre - 0.5).abs() < 0.02,
        "the view moves to the picture's middle, not the box's ({centre})"
    );
}

#[test]
fn a_drag_on_the_big_map_ends_where_the_finger_lifts() {
    let (_dir, mut app) = zoomed_pdf_with_small_map();
    let (_, picture) = map_picture(&app);
    tap_at(
        &mut app,
        picture.x + picture.w as i32 / 2,
        picture.y + picture.h as i32 / 2,
    );
    let (_, picture) = map_picture(&app);
    let x = picture.x + picture.w as i32 / 2;
    let y = picture.y + picture.h as i32 / 2;
    let dx = picture.w as i32 / 4;
    swipe(&mut app, x, y, dx, 0);
    // The drag is sideways, so the view's horizontal centre is the one to read.
    let end = (x + dx - picture.x) as f32 / picture.w as f32;
    let (vx, _, vw, _) = app.reader.as_ref().unwrap().geom.map_view();
    let centre = vx + vw / 2.0;
    assert!(
        (centre - end).abs() < 0.03,
        "the view is where the drag ends ({centre}), not where it began (0.5), wanted {end}"
    );
}

#[test]
fn a_drag_that_starts_on_the_small_map_only_makes_it_big() {
    let (_dir, mut app) = zoomed_pdf_with_small_map();
    let (_, picture) = map_picture(&app);
    let before = app.reader.as_ref().unwrap().geom.map_view();
    let x = picture.x + picture.w as i32 / 2;
    let y = picture.y + picture.h as i32 / 2;
    swipe(&mut app, x, y, picture.w as i32 / 4, 0);
    assert!(app.reader.as_ref().unwrap().map_big, "the map is big now");
    assert_eq!(
        app.reader.as_ref().unwrap().geom.map_view(),
        before,
        "the drag does not move the view"
    );
}

#[test]
fn a_pinch_that_woke_the_device_does_not_eat_the_next_tap() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    soft_sleep(&mut app);
    // The move wakes the device and no end comes for it.
    pinch(&mut app, 2000, false, 300, 400);
    open_menu(&mut app);
    assert!(app.menu, "a tap works at once after a wake by a pinch move");
}

#[test]
fn a_long_press_that_woke_the_device_does_not_eat_the_next_touches() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let index = tile_index(&app, "long.txt");
    go_to_tile_page(&mut app, index);
    let (x, y) = touch_of(&mut app, &Action::Tile(index));
    soft_sleep(&mut app);
    // The press wakes the device and no release comes for it.
    app.on_gesture(Gesture::LongPress { x, y });
    long_press_action(&mut app, &Action::Tile(index));
    assert!(
        app.sheet.is_some(),
        "a long press works at once after a wake by a long press"
    );
}

#[test]
fn a_tap_that_follows_a_long_press_wake_without_release_works() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let index = tile_index(&app, "long.txt");
    go_to_tile_page(&mut app, index);
    let (x, y) = touch_of(&mut app, &Action::Tile(index));
    soft_sleep(&mut app);
    app.on_gesture(Gesture::LongPress { x, y });
    tap_action(&mut app, &Action::Tile(index));
    assert!(
        matches!(app.screen(), Screen::Reader),
        "a tap opens the book at once"
    );
}

#[test]
fn a_wake_that_is_not_followed_by_its_end_stops_eating_touches_after_five_seconds() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    soft_sleep(&mut app);
    pinch(&mut app, 2000, false, 300, 400);
    // Ten seconds on, the stale end of that touch is an ordinary pinch end.
    app.woken_touch = Some(std::time::Instant::now() - std::time::Duration::from_secs(10));
    let step = app.font_step;
    pinch(&mut app, 2000, true, 300, 400);
    assert_ne!(
        app.font_step, step,
        "the stale pinch end is handled, not swallowed"
    );
}

#[test]
fn going_to_sleep_clears_the_touch_that_woke_the_device() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    soft_sleep(&mut app);
    pinch(&mut app, 2000, false, 300, 400);
    assert!(app.woken_touch.is_some(), "the wake is remembered");
    soft_sleep(&mut app);
    assert!(app.woken_touch.is_none(), "and forgotten at the next sleep");
}

/// RUNBOOK §7.5 names one tap per screen that shows Folio works. Each must
/// change the screen, with the Kids lock on and off.
#[test]
fn the_runbook_recovery_taps_each_change_the_screen() {
    for locked in [false, true] {
        let (_dir, mut app) = setup();
        write_epub(&app.paths.books.join("novel.epub"), 2);
        app.start().unwrap();
        app.config.ui.tip_seen = false;
        if locked {
            lock_kids(&mut app);
        }
        // Home: Turn turns the screen.
        let landscape = app.landscape();
        tap_action(&mut app, &Action::Turn);
        assert_ne!(app.landscape(), landscape, "Turn (locked: {locked})");
        tap_action(&mut app, &Action::Turn);
        // The first book opens with the tip: its OK button.
        tap_tile(&mut app, "novel.epub");
        assert!(app.tip, "the tip shows (locked: {locked})");
        tap_action(&mut app, &Action::TipOff);
        assert!(!app.tip, "the tip's OK (locked: {locked})");
        // The top band opens the reading menu; a tap on the page closes it.
        open_menu(&mut app);
        assert!(app.menu, "the top band (locked: {locked})");
        app.on_gesture(next());
        assert!(!app.menu, "the page closes the menu (locked: {locked})");
        // A sheet from the reading menu closes with its Close button.
        open_menu(&mut app);
        tap_action(&mut app, &Action::Letters);
        assert!(app.sheet.is_some(), "Letters opens (locked: {locked})");
        tap_action(&mut app, &Action::Close);
        assert!(app.sheet.is_none(), "the sheet's Close (locked: {locked})");
        // The sleep picture wakes on a tap.
        soft_sleep(&mut app);
        wake(&mut app);
        assert!(!app.sleeping, "the sleep picture (locked: {locked})");
        assert_eq!(app.kids, locked, "the lock is as it was");
    }
}

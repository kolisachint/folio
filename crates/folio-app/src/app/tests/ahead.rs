//! Tests for the work done ahead on idle ticks: page starts of the chapters
//! next to this one, and the page a forward turn would show.

use super::*;
use crate::app::reader::work;
use folio_layout::layout::page_starts;
use folio_layout::Pos;

fn pages_laid() -> usize {
    work::PAGES.with(|c| c.get())
}

fn settle(app: &mut TestApp) {
    for _ in 0..2000 {
        if !app.text_work_pending() {
            return;
        }
        app.on_tick();
    }
    panic!("the work never settles");
}

fn novel() -> (TempDir, TestApp) {
    let (dir, mut app) = setup();
    write_epub(&app.paths.books.join("novel.epub"), 4);
    app.start().unwrap();
    app.open_book("novel.epub");
    (dir, app)
}

fn chapter(app: &TestApp) -> usize {
    app.reader.as_ref().unwrap().chapter_idx
}

/// Turns pages until the last page of the open chapter.
fn to_last_page(app: &mut TestApp) {
    while {
        let r = app.reader.as_ref().unwrap();
        r.page + 1 < r.starts.len()
    } {
        app.on_gesture(next());
    }
}

fn forget(app: &mut TestApp) {
    let r = app.reader.as_mut().unwrap();
    let here = r.chapter_idx;
    r.kept.retain(|&i, _| i == here);
    r.parsed = None;
    r.ready = None;
}

/// Turns with `g` and returns the frame and the pages laid out for it.
fn turn(app: &mut TestApp, g: Gesture) -> (Vec<u8>, usize) {
    let before = pages_laid();
    app.on_gesture(g);
    (app.display.last_frame().to_vec(), pages_laid() - before)
}

fn fresh_starts(app: &mut TestApp) -> Vec<Vec<Pos>> {
    let s = app.settings.clone();
    let r = app.reader.as_mut().unwrap();
    (0..r.book.spine_len())
        .map(|i| {
            let ch = r.book.chapter(i).unwrap();
            page_starts(&mut app.fonts, &s, &ch, &mut r.book.images())
        })
        .collect()
}

fn assert_kept_all(app: &mut TestApp, what: &str) {
    let fresh = fresh_starts(app);
    let kept = &app.reader.as_ref().unwrap().kept;
    for (i, starts) in fresh.iter().enumerate() {
        assert_eq!(kept.get(&i), Some(starts), "{what}: chapter {i}");
    }
}

#[test]
fn a_turn_into_a_prepared_chapter_lays_nothing_out_and_looks_the_same() {
    let (_a, mut ready) = novel();
    let (_b, mut plain) = novel();
    for app in [&mut ready, &mut plain] {
        settle(app);
        to_last_page(app);
    }
    settle(&mut ready);
    forget(&mut plain);
    let (frame, laid) = turn(&mut ready, next());
    assert_eq!(chapter(&ready), 1);
    assert_eq!(laid, 0, "forward");
    let (want, laid) = turn(&mut plain, next());
    assert!(laid > 0);
    assert!(frame == want, "forward frame differs");

    settle(&mut ready);
    forget(&mut plain);
    let (frame, _) = turn(&mut ready, prev());
    let (want, _) = turn(&mut plain, prev());
    assert_eq!(chapter(&ready), 0);
    assert!(frame == want, "back frame differs");
    // Back into a kept chapter measures nothing: only the one page is drawn.
    turn(&mut ready, next());
    assert_eq!(turn(&mut ready, prev()).1, 1);
}

#[test]
fn counting_keeps_the_starts_of_next_then_previous_then_the_rest() {
    let (_dir, mut app) = novel();
    to_last_page(&mut app);
    app.on_gesture(next());
    assert_eq!(chapter(&app), 1);
    let r = app.reader.as_mut().unwrap();
    r.kept.retain(|&i, _| i == 1);
    r.parsed = None;
    app.count_budget = Duration::ZERO;
    let mut order = Vec::new();
    for _ in 0..2000 {
        app.on_tick();
        let kept = &app.reader.as_ref().unwrap().kept;
        for i in [0, 2, 3] {
            if kept.contains_key(&i) && !order.contains(&i) {
                order.push(i);
            }
        }
    }
    // Chapter 0 was counted before the turn or not at all: it comes after 2.
    assert_eq!(order[..2], [2, 0]);
    settle(&mut app);
    assert!(!app.text_work_pending());
    let fresh = fresh_starts(&mut app);
    let kept = &app.reader.as_ref().unwrap().kept;
    for (i, starts) in kept {
        assert_eq!(starts, &fresh[*i], "chapter {i}");
    }
}

#[test]
fn every_layout_change_drops_what_was_kept() {
    let (_dir, mut app) = novel();
    settle(&mut app);
    assert_kept_all(&mut app, "at the start");
    let step = app.font_step;
    type Change = Box<dyn Fn(&mut TestApp)>;
    let changes: [(&str, Change); 4] = [
        ("resize", Box::new(move |a| a.resize_text(step + 1))),
        ("font", Box::new(|a| a.set_font(1))),
        ("spacing", Box::new(|a| a.set_roomy(true))),
        (
            "rotation",
            Box::new(|a| {
                open_menu(a);
                tap_action(a, &Action::Turn);
                tap_at(a, 300, 300);
            }),
        ),
    ];
    for (what, change) in changes {
        change(&mut app);
        let r = app.reader.as_ref().unwrap();
        assert_eq!(r.kept.len(), 1, "{what}");
        assert!(r.parsed.is_none() && r.ready.is_none(), "{what}");
        settle(&mut app);
        assert_kept_all(&mut app, what);
    }
}

#[test]
fn the_ready_next_page_with_its_picture_draws_the_same_frame() {
    let make = || {
        let (dir, mut app) = setup();
        image::GrayImage::from_fn(400, 500, |x, y| image::Luma([((x + y) % 256) as u8]))
            .save(app.paths.books.join("pic.png"))
            .unwrap();
        let text = format!("{}\n\n![p](pic.png)\n\n{}", words(100), words(900));
        fs::write(app.paths.books.join("pic.md"), text).unwrap();
        app.start().unwrap();
        app.open_book("pic.md");
        (dir, app)
    };
    let (_a, mut ready) = make();
    let (_b, mut plain) = make();
    for n in 0..3 {
        settle(&mut ready);
        assert!(ready.reader.as_ref().unwrap().ready.is_some());
        let (frame, laid) = turn(&mut ready, next());
        let (want, _) = turn(&mut plain, next());
        assert_eq!(laid, 0, "turn {n}");
        assert!(frame == want, "turn {n} differs");
    }
}

#[test]
fn settled_work_stays_settled_and_none_runs_while_unable() {
    let (_dir, mut app) = novel();
    assert!(app.text_work_pending());
    let idle = |app: &mut TestApp, what: &str| {
        let before = pages_laid();
        assert!(!app.text_work_pending(), "{what}");
        for _ in 0..5 {
            app.on_tick();
        }
        assert_eq!(pages_laid(), before, "{what}");
    };
    app.set_touching(true);
    idle(&mut app, "finger down");
    app.set_touching(false);
    soft_sleep(&mut app);
    idle(&mut app, "asleep");
    wake(&mut app);
    settle(&mut app);
    idle(&mut app, "settled");
    app.resize_text(app.font_step + 1);
    assert!(app.text_work_pending());
    plug_in(&mut app);
    idle(&mut app, "drive exported");
}

#[test]
fn laying_out_for_cached_counts_never_writes_the_library() {
    let (_dir, mut app) = novel();
    settle(&mut app);
    app.reader = None;
    app.open_book("novel.epub");
    fs::remove_file(&app.paths.library).unwrap();
    assert!(app.text_work_pending());
    settle(&mut app);
    // Only the chapter after is wanted: the counts are all known.
    let fresh = fresh_starts(&mut app);
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.kept.len(), 2);
    assert_eq!(r.kept.get(&1), Some(&fresh[1]));
    assert_eq!(r.parsed.as_ref().map(|p| p.0), Some(1));
    assert!(!app.paths.library.exists());
}

#[test]
fn a_damaged_picture_loses_no_line_between_two_pages() {
    for (w, h) in [(600, 2), (300, 500)] {
        for before in [40, 260, 420] {
            for ahead in [false, true] {
                let (_dir, mut app) = setup();
                let png = app.paths.books.join("bad.png");
                image::GrayImage::from_fn(w, h, |x, y| image::Luma([(x * 7 + y * 3) as u8]))
                    .save(&png)
                    .unwrap();
                let bytes = fs::read(&png).unwrap();
                // The header is whole, the data is not.
                fs::write(&png, &bytes[..60]).unwrap();
                let text = format!("{}\n\n![p](bad.png)\n\n{}", words(before), words(900));
                fs::write(app.paths.books.join("bad.md"), text).unwrap();
                app.start().unwrap();
                app.open_book("bad.md");
                loop {
                    if ahead {
                        settle(&mut app);
                    }
                    let r = app.reader.as_ref().unwrap();
                    if r.page + 1 >= r.starts.len() {
                        break;
                    }
                    app.on_gesture(next());
                }
                let s = app.settings.clone();
                let r = app.reader.as_mut().unwrap();
                for (i, &start) in r.starts.iter().enumerate() {
                    let page = folio_layout::layout::paginate_cached(
                        &mut app.fonts,
                        &s,
                        &r.chapter,
                        start,
                        &mut r.book.images(),
                        &mut folio_layout::layout::PageCache::new(),
                    );
                    match r.starts.get(i + 1) {
                        Some(&n) => assert_eq!(page.end, n, "{w}x{h} {before} page {i}"),
                        None => assert!(page.at_chapter_end),
                    }
                }
            }
        }
    }
}

#[test]
fn the_next_page_waits_for_a_rest_after_a_touch() {
    let (_dir, mut app) = novel();
    settle(&mut app);
    app.ready_rest = Duration::from_secs(3600);
    app.on_gesture(next());
    let start = app.reader.as_ref().unwrap().ready.as_ref().unwrap().start;
    app.on_tick();
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.ready.as_ref().unwrap().start, start, "not yet");
    app.ready_rest = Duration::ZERO;
    app.on_tick();
    let r = app.reader.as_ref().unwrap();
    assert_ne!(r.ready.as_ref().unwrap().start, start);
}

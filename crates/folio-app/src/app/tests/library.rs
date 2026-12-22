//! Tests for Home: tiles, folders, the item, move, delete and New folder sheets,
//! toasts, and the metadata that is read per visible tile.

use super::*;
use crate::keyboard::Key;
use crate::library::Position;

/// Taps a keyboard key of the New folder sheet (lower-case letters, digits and signs).
fn key_tap(app: &mut TestApp, key: Key) {
    tap_action(app, &Action::Key(key));
}

/// Types `text` on the sheet's keys. Letters are the layout's lower-case keys:
/// the app sets the case (capital only for the first letter).
fn type_text(app: &mut TestApp, text: &str) {
    for ch in text.chars() {
        if ch == ' ' {
            key_tap(app, Key::Space);
        } else {
            key_tap(app, Key::Char(ch.to_ascii_lowercase()));
        }
    }
}

fn folder_sheet_name(app: &TestApp) -> String {
    match library_modal(app) {
        Some(Sheet::NewFolder { name, .. }) => name,
        other => panic!("expected New folder, got {other:?}"),
    }
}

/// Opens the New folder sheet from the Menu sheet.
fn open_new_folder(app: &mut TestApp) {
    tap_action(app, &Action::Menu);
    tap_action(app, &Action::NewFolder);
}

#[test]
fn long_press_opens_the_item_sheet_then_delete_confirm_removes() {
    let (_dir, mut app) = setup();
    app.start().unwrap();

    long_press_tile(&mut app, "long.txt");
    assert_eq!(
        library_modal(&app),
        Some(Sheet::Item {
            rel: "long.txt".into()
        })
    );
    tap_action(&mut app, &Action::ItemDelete);
    assert_eq!(
        library_modal(&app),
        Some(Sheet::Delete {
            rel: "long.txt".into()
        })
    );
    tap_action(&mut app, &Action::DeleteOk);
    assert!(!app.paths.books.join("long.txt").exists());
    assert_eq!(library_message(&app).as_deref(), Some("✓ Deleted"));
}

#[test]
fn delete_cancel_keeps_the_book() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    long_press_tile(&mut app, "short.txt");
    tap_action(&mut app, &Action::ItemDelete);
    tap_action(&mut app, &Action::Close);
    assert_eq!(library_modal(&app), None);
    assert!(app.paths.books.join("short.txt").exists());
}

#[test]
fn a_blank_touch_on_home_clears_the_toast_with_one_redraw() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.set_home(String::new(), 0, Some("Uploaded short.txt".to_string()));
    app.present_full();
    let presents = app.display.present_count();

    let (x, y) = blank_point(&app);
    let g = app.tap_at(x, y);
    app.on_gesture(g);
    assert_eq!(library_message(&app), None);
    assert_eq!(
        app.display.present_count(),
        presents + 1,
        "a toast-only clear redraws once to erase the toast"
    );

    // With no toast showing, the same blank touch redraws nothing.
    let g = app.tap_at(x, y);
    app.on_gesture(g);
    assert_eq!(app.display.present_count(), presents + 1);
}

#[test]
fn a_long_press_clears_the_toast_and_closing_does_not_resurrect_it() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.set_home(String::new(), 0, Some("Uploaded short.txt".to_string()));
    app.present_full();
    let presents = app.display.present_count();

    long_press_tile(&mut app, "short.txt");
    assert!(library_modal(&app).is_some());
    assert_eq!(library_message(&app), None);
    assert_eq!(
        app.display.present_count(),
        presents + 1,
        "the sheet's own redraw is the only one"
    );

    tap_action(&mut app, &Action::Close);
    assert_eq!(library_modal(&app), None);
    assert_eq!(library_message(&app), None, "the toast stays cleared");
}

#[test]
fn pick_mode_turns_a_tile_tap_into_its_item_sheet() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::PickOn);
    assert!(app.pick);
    assert_eq!(library_modal(&app), None, "Move or delete closes the menu");
    tap_tile(&mut app, "long.txt");
    assert_eq!(
        library_modal(&app),
        Some(Sheet::Item {
            rel: "long.txt".into()
        })
    );
    assert!(!on_screen(&app, &Action::Menu) || app.pick);
    tap_action(&mut app, &Action::Close);
    tap_action(&mut app, &Action::PickOff);
    assert!(!app.pick);
}

#[test]
fn new_folder_typed_on_keyboard_is_created() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    open_new_folder(&mut app);
    assert_eq!(folder_sheet_name(&app), "", "the field starts empty");
    type_text(&mut app, "fiction");
    assert_eq!(folder_sheet_name(&app), "Fiction");
    tap_action(&mut app, &Action::MakeFolder);
    assert_eq!(library_modal(&app), None);
    assert!(app.paths.books.join("Fiction").is_dir());
    assert_eq!(library_message(&app).as_deref(), Some("✓ Made"));
    assert!(app
        .listing
        .iter()
        .any(|i| i.rel() == "Fiction" && i.is_folder()));
}

#[test]
fn new_folder_duplicate_gets_a_number_and_bad_name_is_refused() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    fs::create_dir(app.paths.books.join("Notes")).unwrap();
    show_home(&mut app);
    open_new_folder(&mut app);
    for _ in 0.."New folder".len() {
        key_tap(&mut app, Key::Back);
    }
    // An empty name cannot be made: the Make key is greyed out.
    assert!(
        !on_screen(&app, &Action::MakeFolder),
        "Make is disabled while the name is empty"
    );
    // A name the rules refuse (only dots) shows the reason and makes nothing.
    assert!(crate::naming::check_folder_name("...").is_err());
    key_tap(&mut app, Key::Toggle); // the 123 page has the dot
    for _ in 0..3 {
        key_tap(&mut app, Key::Char('.'));
    }
    tap_action(&mut app, &Action::MakeFolder);
    assert!(matches!(
        library_modal(&app),
        Some(Sheet::NewFolder { error: Some(_), .. })
    ));
    assert!(!app.paths.books.join("...").exists());
    // Back to the letters, a name that already exists gets a number.
    for _ in 0..3 {
        key_tap(&mut app, Key::Back);
    }
    key_tap(&mut app, Key::Toggle);
    type_text(&mut app, "notes");
    assert_eq!(folder_sheet_name(&app), "Notes");
    tap_action(&mut app, &Action::MakeFolder);
    assert!(app.paths.books.join("Notes 2").is_dir());
    assert!(app.paths.books.join("Notes").is_dir());
}

#[test]
fn new_folder_starts_empty_and_the_first_letter_is_a_capital() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    open_new_folder(&mut app);
    assert_eq!(folder_sheet_name(&app), "");
    type_text(&mut app, "a");
    assert_eq!(folder_sheet_name(&app), "A", "first letter is a capital");
    type_text(&mut app, "bc");
    assert_eq!(folder_sheet_name(&app), "Abc");

    // Backspace to empty makes the next letter a capital again.
    for _ in 0..3 {
        key_tap(&mut app, Key::Back);
    }
    assert_eq!(folder_sheet_name(&app), "");
    type_text(&mut app, "z");
    assert_eq!(folder_sheet_name(&app), "Z");
}

#[test]
fn new_folder_toggle_clears_the_error() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    open_new_folder(&mut app);
    type_text(&mut app, &"x".repeat(41));
    assert!(matches!(
        library_modal(&app),
        Some(Sheet::NewFolder {
            error: Some(_),
            numeric: false,
            ..
        })
    ));
    key_tap(&mut app, Key::Toggle);
    assert!(matches!(
        library_modal(&app),
        Some(Sheet::NewFolder {
            numeric: true,
            error: None,
            ..
        })
    ));
    key_tap(&mut app, Key::Toggle);
    assert!(matches!(
        library_modal(&app),
        Some(Sheet::NewFolder {
            numeric: false,
            error: None,
            ..
        })
    ));
}

#[test]
fn new_folder_name_is_limited_to_30_characters() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    open_new_folder(&mut app);
    type_text(&mut app, &"x".repeat(45));
    assert_eq!(folder_sheet_name(&app).chars().count(), 30);
    assert!(matches!(
        library_modal(&app),
        Some(Sheet::NewFolder {
            error: Some(ref e),
            ..
        }) if e == "That is long enough"
    ));
}

#[test]
fn keyboard_only_types_safe_characters() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    open_new_folder(&mut app);
    key_tap(&mut app, Key::Toggle);
    assert!(matches!(
        library_modal(&app),
        Some(Sheet::NewFolder { numeric: true, .. })
    ));
    // The symbol page types its punctuation as-is.
    let typed = "-_.,!()@'&#+=;";
    for ch in typed.chars() {
        key_tap(&mut app, Key::Char(ch));
    }
    assert_eq!(folder_sheet_name(&app), typed);
    assert_eq!(
        crate::naming::check_folder_name(typed),
        Ok(typed.to_string())
    );
}

#[test]
fn new_folder_trims_trailing_dots_and_accepts_30_characters() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    open_new_folder(&mut app);
    type_text(&mut app, "notes");
    key_tap(&mut app, Key::Toggle); // the 123 page has the dot
    for _ in 0..3 {
        key_tap(&mut app, Key::Char('.'));
    }
    tap_action(&mut app, &Action::MakeFolder);
    assert!(app.paths.books.join("Notes").is_dir());

    let long: String = "A".to_string() + &"a".repeat(29);
    open_new_folder(&mut app);
    type_text(&mut app, &"a".repeat(41));
    assert_eq!(folder_sheet_name(&app).chars().count(), 30);
    tap_action(&mut app, &Action::MakeFolder);
    assert!(app.paths.books.join(&long).is_dir(), "{long}");
}

#[test]
fn new_folder_at_max_depth_shows_a_toast_instead_of_the_sheet() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("A/B/C")).unwrap();
    app.start().unwrap();
    app.set_home("A/B".to_string(), 0, None);
    app.present_full();
    open_new_folder(&mut app);
    assert!(matches!(library_modal(&app), Some(Sheet::NewFolder { .. })));
    tap_action(&mut app, &Action::Close);

    app.set_home("A/B/C".to_string(), 0, None);
    app.present_full();
    open_new_folder(&mut app);
    assert_eq!(library_modal(&app), None, "no sheet at depth 3");
    assert_eq!(library_message(&app).as_deref(), Some("No more levels"));
    assert_eq!(library_folder(&app), "A/B/C", "still in the folder");
}

#[test]
fn folder_opens_and_up_returns_to_parent() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("Fiction/Classics")).unwrap();
    fs::write(app.paths.books.join("Fiction/Classics/Dune.txt"), words(5)).unwrap();
    app.start().unwrap();
    tap_tile(&mut app, "Fiction");
    assert_eq!(library_folder(&app), "Fiction");
    tap_tile(&mut app, "Fiction/Classics");
    assert_eq!(library_folder(&app), "Fiction/Classics");
    tap_action(&mut app, &Action::Up);
    assert_eq!(library_folder(&app), "Fiction");
    tap_action(&mut app, &Action::Up);
    assert_eq!(library_folder(&app), "");
}

#[test]
fn move_book_into_folder_keeps_its_position() {
    let (_dir, mut app) = setup();
    fs::create_dir(app.paths.books.join("Books")).unwrap();
    app.start().unwrap();
    app.lib.set_position(
        "short.txt",
        Position {
            spine: 0,
            block: 3,
            char: 7,
            byte: 40,
        },
    );
    long_press_tile(&mut app, "short.txt");
    tap_action(&mut app, &Action::ItemMove);
    assert_eq!(
        library_modal(&app),
        Some(Sheet::Move {
            rel: "short.txt".into(),
            page: 0
        })
    );
    // Home is not offered (it is the current folder), so "Books" is row 0.
    tap_action(&mut app, &Action::MoveTo(0));
    assert!(app.paths.books.join("Books/short.txt").is_file());
    assert_eq!(app.lib.books["Books/short.txt"].pos.block, 3);
    assert!(!app.lib.books.contains_key("short.txt"));
    assert_eq!(library_message(&app).as_deref(), Some("✓ Moved"));
}

#[test]
fn moving_into_a_folder_with_the_same_name_numbers_the_item() {
    let (_dir, mut app) = setup();
    fs::create_dir(app.paths.books.join("F")).unwrap();
    fs::write(app.paths.books.join("F/Moby.epub"), words(3)).unwrap();
    fs::write(app.paths.books.join("Moby.epub"), words(4)).unwrap();
    app.start().unwrap();
    long_press_tile(&mut app, "Moby.epub");
    tap_action(&mut app, &Action::ItemMove);
    // F is the only destination (Home is the current folder).
    tap_action(&mut app, &Action::MoveTo(0));
    assert!(app.paths.books.join("F/Moby 2.epub").is_file());
    assert!(app.paths.books.join("F/Moby.epub").is_file());
}

#[test]
fn move_picker_never_offers_a_folder_into_itself() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("A/B")).unwrap();
    fs::create_dir(app.paths.books.join("C")).unwrap();
    app.start().unwrap();
    long_press_tile(&mut app, "A");
    tap_action(&mut app, &Action::ItemMove);
    let dests = app.move_targets("", "A");
    assert_eq!(dests, vec!["C".to_string()]);
    // The first destination is C: A never moves into itself.
    tap_action(&mut app, &Action::MoveTo(0));
    assert!(app.paths.books.join("C/A").is_dir());
}

#[test]
fn a_long_press_on_a_tile_opens_its_sheet_and_close_shuts_it() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    long_press_tile(&mut app, "short.txt");
    assert_eq!(
        library_modal(&app),
        Some(Sheet::Item {
            rel: "short.txt".into()
        })
    );
    tap_action(&mut app, &Action::Close);
    assert_eq!(library_modal(&app), None);
}

#[test]
fn a_book_is_read_only_for_the_visible_tiles() {
    let (_dir, mut app) = setup();
    for i in 0..8 {
        fs::write(app.paths.books.join(format!("extra{i}.txt")), words(5)).unwrap();
    }
    book::reset_open_count();
    app.start().unwrap();
    assert!(
        book::open_count() <= crate::scene::TILES_PER_PAGE,
        "the start-up page reads at most its six tiles, read {}",
        book::open_count()
    );
    assert!(book::open_count() > 0, "the visible tiles are read");
    assert!(
        app.metadata_cache.len() <= crate::scene::TILES_PER_PAGE,
        "only the visible books are cached"
    );
}

#[test]
fn refresh_metadata_drops_removed_books_and_reads_nothing() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    book::reset_open_count();
    app.refresh_metadata();
    assert_eq!(book::open_count(), 0, "refresh reads no book");

    fs::remove_file(app.paths.books.join("long.txt")).unwrap();
    app.scan_books();
    assert!(!app.metadata_cache.contains_key("long.txt"));
    assert!(!app.lib.books.contains_key("long.txt"));
}

#[test]
fn a_changed_book_is_read_again_once_its_tile_is_drawn() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert_eq!(app.metadata_cache.len(), 2);

    fs::write(app.paths.books.join("short.txt"), words(25)).unwrap();
    book::reset_open_count();
    show_home(&mut app);
    assert_eq!(book::open_count(), 1, "only the changed book reopens");
    show_home(&mut app);
    assert_eq!(book::open_count(), 1, "and only once");
}

#[test]
fn folder_book_cache_key_uses_its_direct_files() {
    let (_dir, mut app) = setup();
    let folder = app.paths.books.join("mybook");
    fs::create_dir_all(&folder).unwrap();
    let md = folder.join("book.md");
    fs::write(&md, "# My Book\n\nsome words here\n").unwrap();
    fs::write(folder.join("note.txt"), "extra").unwrap();
    app.start().unwrap();
    assert!(app.lib.books.contains_key("mybook"), "folder book scanned");

    // The key is the direct files' total size, not the directory's.
    let cached = app.metadata_cache.get("mybook").expect("cached");
    let total: u64 = fs::read_dir(&folder)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    assert_eq!(cached.size, total);
    assert!(cached.modified.is_some());

    // Editing a direct file in place leaves the directory untouched,
    // but the key changes and the book reopens exactly once.
    fs::write(&md, "# My Book\n\nmany more words than before\n").unwrap();
    book::reset_open_count();
    show_home(&mut app);
    assert_eq!(book::open_count(), 1, "only the folder book reopens");
    let cached = app.metadata_cache.get("mybook").expect("cached");
    assert_eq!(
        cached.size,
        fs::metadata(&md).unwrap().len() + fs::metadata(folder.join("note.txt")).unwrap().len()
    );
}

#[test]
fn failed_book_metadata_is_kept_until_a_scan_or_a_change() {
    let (_dir, mut app) = setup();
    fs::write(app.paths.books.join("bad.epub"), b"not a zip").unwrap();
    app.start().unwrap();
    assert!(app.lib.books.contains_key("bad.epub"));
    assert!(
        app.metadata_cache.get("bad.epub").is_some_and(|c| c.failed),
        "a failed metadata read is cached as failed"
    );

    // Nothing changed: redraws do not open the damaged book again.
    book::reset_open_count();
    show_home(&mut app);
    show_home(&mut app);
    assert_eq!(book::open_count(), 0, "the failure is kept between redraws");

    // A scan retries it: still bad, so it is failed again, after one open.
    app.scan_books();
    book::reset_open_count();
    show_home(&mut app);
    assert_eq!(book::open_count(), 1, "a scan retries the failed book");
    assert!(app.metadata_cache.get("bad.epub").is_some_and(|c| c.failed));

    // Fixed: the change makes the entry stale, and the next draw reads it.
    write_epub(&app.paths.books.join("bad.epub"), 2);
    show_home(&mut app);
    let cached = app
        .metadata_cache
        .get("bad.epub")
        .expect("cached once valid");
    assert_eq!(cached.meta.title, "Novel");
    assert!(!cached.failed);
}

#[test]
fn folder_summary_is_kept_until_the_next_scan() {
    let (_dir, mut app) = setup();
    let shelf = app.paths.books.join("Shelf");
    fs::create_dir_all(&shelf).unwrap();
    fs::write(shelf.join("one.txt"), "one").unwrap();
    app.start().unwrap();
    let count = |app: &TestApp| {
        app.metadata_cache
            .get("Shelf")
            .and_then(|c| c.folder.as_ref())
            .map(|f| f.count)
    };
    assert_eq!(count(&app), Some(1));

    // A file added without a scan is not counted on a redraw: the summary is kept.
    fs::write(shelf.join("two.txt"), "two").unwrap();
    show_home(&mut app);
    assert_eq!(count(&app), Some(1), "kept between scans");

    app.scan_books();
    show_home(&mut app);
    assert_eq!(count(&app), Some(2), "read again after the scan");
}

#[test]
fn a_failed_listing_keeps_the_pending_toast_at_home() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.pending_toast = Some("Uploaded kept.txt".to_string());
    app.set_home("no-such-folder".to_string(), 0, None);
    assert_eq!(library_folder(&app), "");
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Uploaded kept.txt"),
        "the toast is not discarded when the folder is gone"
    );
    assert_eq!(app.pending_toast, None);
}

// ----- Kids lock: the ten taps on the padlock (RUNBOOK §7.4) -----

/// Locks the Kids mode through the Menu sheet, in the current orientation.
fn lock_here(app: &mut TestApp) {
    tap_action(app, &Action::Menu);
    tap_action(app, &Action::KidsOn);
    tap_action(app, &Action::KidsOk);
    assert!(app.kids, "locked");
}

/// One tap on the padlock.
fn lock_tap(app: &mut TestApp) {
    tap_action(app, &Action::Lock);
}

#[test]
fn ten_taps_on_the_padlock_unlock_in_both_orientations() {
    for landscape in [false, true] {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        if landscape {
            tap_action(&mut app, &Action::Turn);
        }
        lock_here(&mut app);
        for n in 1..10 {
            lock_tap(&mut app);
            assert!(app.kids, "tap {n} keeps the lock (landscape {landscape})");
        }
        lock_tap(&mut app);
        assert!(!app.kids, "the tenth tap unlocks (landscape {landscape})");
        assert_eq!(app.toast.as_deref(), Some("✓ Unlocked"));
        assert!(on_screen(&app, &Action::Menu), "the Menu is back");
        assert!(on_screen(&app, &Action::Wifi), "Wi-Fi is back");
    }
}

#[test]
fn padlock_toast_says_hold_first_then_counts_the_taps_left() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    for n in 1..=9u32 {
        lock_tap(&mut app);
        let want = if n < 5 {
            "Hold 3 seconds".to_string()
        } else if 10 - n == 1 {
            "1 more tap".to_string()
        } else {
            format!("{} more taps", 10 - n)
        };
        assert_eq!(app.toast.as_deref(), Some(want.as_str()), "after tap {n}");
    }
}

#[test]
fn padlock_taps_must_come_within_three_seconds_of_each_other() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    for _ in 0..3 {
        lock_tap(&mut app);
    }
    // A slow tap, 2.5 s after the last one, is still in the run.
    app.lock_tap_at = Some(Instant::now() - Duration::from_millis(2500));
    lock_tap(&mut app);
    assert_eq!(app.lock_taps, 4, "2.5 s is within the gap");
    // The next tap comes 4 s after the last one: the run starts again.
    app.lock_tap_at = Some(Instant::now() - Duration::from_secs(4));
    lock_tap(&mut app);
    assert_eq!(app.lock_taps, 1, "a late tap starts a new run");
    assert!(app.kids);
    for _ in 0..8 {
        lock_tap(&mut app);
    }
    assert!(app.kids, "nine taps in the new run are not ten");
    lock_tap(&mut app);
    assert!(!app.kids);
}

#[test]
fn any_other_touch_ends_the_padlock_run() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    for _ in 0..9 {
        lock_tap(&mut app);
    }
    touch_blank(&mut app);
    assert_eq!(app.lock_taps, 0, "a touch elsewhere ends the run");
    lock_tap(&mut app);
    assert!(app.kids, "the tenth tap of the old run does not unlock");
    assert_eq!(app.lock_taps, 1);
}

#[test]
fn a_long_press_on_the_padlock_is_one_touch_of_the_run() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    for _ in 0..4 {
        lock_tap(&mut app);
    }
    long_press_action(&mut app, &Action::Lock);
    app.on_gesture(Gesture::Release);
    assert_eq!(app.lock_taps, 5, "the long press counts as a touch");
    assert_eq!(
        app.toast.as_deref(),
        Some("5 more taps"),
        "and the toast counts it"
    );
    assert!(app.kids);
    for _ in 0..4 {
        lock_tap(&mut app);
    }
    assert!(app.kids, "nine touches are not ten");
    lock_tap(&mut app);
    assert!(!app.kids, "the tenth touch unlocks");
}

#[test]
fn a_slow_mix_of_taps_and_long_presses_on_the_padlock_unlocks() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    // Every touch of the run is slow: the press is a long press, not a tap.
    for n in 0..10 {
        if n % 2 == 0 {
            long_press_action(&mut app, &Action::Lock);
            app.on_gesture(Gesture::Release);
        } else {
            lock_tap(&mut app);
        }
    }
    assert!(!app.kids, "ten touches of either kind unlock");
}

#[test]
fn a_long_press_elsewhere_ends_the_padlock_run() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    for _ in 0..9 {
        lock_tap(&mut app);
    }
    let (x, y) = blank_point(&app);
    app.on_gesture(Gesture::LongPress { x, y });
    app.on_gesture(Gesture::Release);
    assert_eq!(app.lock_taps, 0, "a long press elsewhere ends the run");
    lock_tap(&mut app);
    assert!(app.kids, "the next tap starts a new run");
}

#[test]
fn the_three_second_hold_unlocks_after_a_long_press_on_the_padlock() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    let g = match app.tap_action(&Action::Lock) {
        Some(Gesture::Tap { x, y }) => (x, y),
        _ => panic!("the padlock is not on screen"),
    };
    app.on_gesture(Gesture::LongPress { x: g.0, y: g.1 });
    app.on_gesture(Gesture::LongHold { x: g.0, y: g.1 });
    assert!(!app.kids, "the hold unlocks");
}

#[test]
fn a_long_press_on_a_tile_in_kids_mode_opens_it_like_a_tap() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    lock_here(&mut app);
    long_press_tile(&mut app, "short.txt");
    assert_eq!(*app.screen(), Screen::Reader, "the book opens");
    assert!(
        library_modal(&app).is_none(),
        "no item sheet under the lock"
    );
    assert!(app.kids);
}

#[test]
fn a_long_press_on_a_folder_in_kids_mode_enters_it() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("Fiction")).unwrap();
    app.scan_books();
    show_home(&mut app);
    app.start().unwrap();
    lock_here(&mut app);
    long_press_tile(&mut app, "Fiction");
    assert_eq!(library_folder(&app), "Fiction");
    assert!(library_modal(&app).is_none());
}

#[test]
fn a_locked_child_gets_back_home_from_the_reader() {
    for landscape in [false, true] {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        if landscape {
            tap_action(&mut app, &Action::Turn);
        }
        lock_here(&mut app);
        tap_tile(&mut app, "long.txt");
        assert_eq!(*app.screen(), Screen::Reader);
        return_home(&mut app);
        assert_eq!(*app.screen(), Screen::Home, "Books leaves the reader");
        assert!(app.kids, "the lock stays on Home (landscape {landscape})");
        assert!(forbidden_actions_absent(&app));
    }
}

/// True when no action the Kids lock hides is on the frame on screen.
fn forbidden_actions_absent(app: &TestApp) -> bool {
    [Action::Menu, Action::Wifi, Action::Exit, Action::PickOn]
        .iter()
        .all(|a| !on_screen(app, a))
}

// ----- Move, Up, and the New folder keyboard -----

/// Makes `count` small books in the root and shows Home on the first page.
fn many_books(app: &mut TestApp, count: usize) {
    for i in 0..count {
        fs::write(app.paths.books.join(format!("b{i:02}.txt")), words(20)).unwrap();
    }
    app.scan_books();
    show_home(app);
}

/// Moves the book `rel` (on its page) to Fiction: the Item sheet, then Move, then the first destination.
fn move_book_to_fiction(app: &mut TestApp, rel: &str) {
    long_press_tile(app, rel);
    tap_action(app, &Action::ItemMove);
    tap_action(app, &Action::MoveTo(0));
}

#[test]
fn after_a_move_the_library_stays_on_the_same_page() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    fs::create_dir_all(app.paths.books.join("Fiction")).unwrap();
    // Fiction and eight books: two pages. Page 2 keeps books after the move.
    many_books(&mut app, 8);
    assert_eq!(app.page_count(), 2);
    let rel = app.listing[6].rel().to_string();
    move_book_to_fiction(&mut app, &rel);
    assert_eq!(app.lib_page, 1, "the same page after a move");
    assert_eq!(library_message(&app).as_deref(), Some("✓ Moved"));
    assert!(app.paths.books.join("Fiction").join(&rel).exists());
}

#[test]
fn after_a_move_that_empties_the_last_page_the_library_shows_the_page_before() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    fs::create_dir_all(app.paths.books.join("Fiction")).unwrap();
    // Fiction, the two books of the fixture and four more: seven items, two
    // pages, and page 2 holds only the last one.
    many_books(&mut app, 4);
    assert_eq!(app.page_count(), 2);
    let rel = app.listing[6].rel().to_string();
    move_book_to_fiction(&mut app, &rel);
    assert_eq!(app.page_count(), 1);
    assert_eq!(app.lib_page, 0, "clamped to the last page there is");
}

#[test]
fn going_up_a_folder_keeps_move_or_delete_mode() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    fs::create_dir_all(app.paths.books.join("Fiction/Classics")).unwrap();
    app.scan_books();
    show_home(&mut app);
    tap_tile(&mut app, "Fiction");
    assert_eq!(library_folder(&app), "Fiction");
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::PickOn);
    assert!(app.pick);
    tap_action(&mut app, &Action::Up);
    assert_eq!(library_folder(&app), "", "up to the root");
    assert!(app.pick, "Move or delete mode stays on");
}

#[test]
fn opening_a_folder_leaves_move_or_delete_mode() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    fs::create_dir_all(app.paths.books.join("Fiction")).unwrap();
    app.scan_books();
    show_home(&mut app);
    app.pick = true;
    app.enter_folder("Fiction".to_string());
    assert!(!app.pick);
}

#[test]
fn the_123_key_gives_a_capital_at_an_empty_name_as_the_prototype_does() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::NewFolder);
    let upper = |app: &TestApp| match &app.sheet {
        Some(Sheet::NewFolder { upper, .. }) => *upper,
        _ => panic!("New folder sheet"),
    };
    assert!(upper(&app), "a new name starts with a capital");
    app.press_key(Key::Shift);
    assert!(!upper(&app));
    app.press_key(Key::Toggle);
    assert!(
        upper(&app),
        "the 123 page with an empty name: capital again"
    );
    app.press_key(Key::Toggle);
    assert!(upper(&app), "back on the letters, the name is still empty");
    app.press_key(Key::Char('a'));
    app.press_key(Key::Toggle);
    assert!(!upper(&app), "a name with text keeps its case");
}

// ----- Covers: one redraw per page, and the page on screen first -----

/// Writes `count` small books `b00.txt`... into the library and rescans it.
fn write_books(app: &mut TestApp, count: usize) {
    for i in 0..count {
        fs::write(app.paths.books.join(format!("b{i:02}.txt")), words(20)).unwrap();
    }
    app.scan_books();
}

/// A cover store on the test's books, with `loader` making the pictures.
fn cover_store(
    app: &TestApp,
    dir: &Path,
    loader: crate::covers::Loader,
) -> crate::covers::CoverStore {
    crate::covers::CoverStore::new(dir.join("covers"), app.paths.books.clone(), loader)
}

/// A two-pixel picture for the fake loaders.
fn tiny_cover() -> folio_layout::GrayImage {
    folio_layout::GrayImage {
        w: 2,
        h: 2,
        pixels: vec![0, 85, 170, 255],
    }
}

fn open_loader(_: &Path, _: &str, _: u32, _: u32) -> Option<folio_layout::GrayImage> {
    Some(tiny_cover())
}

#[test]
fn a_page_of_new_covers_gives_one_redraw_when_all_of_them_are_in() {
    let (dir, mut app) = setup();
    write_books(&mut app, 4);
    app.covers = cover_store(&app, dir.path(), open_loader);
    app.start().unwrap();
    // The fixture's two books and four new ones: the first page is all of them.
    let before = app.display.present_count();
    let mut waited = 0;
    while app.covers_busy() && waited < 500 {
        app.on_tick();
        std::thread::sleep(Duration::from_millis(10));
        waited += 1;
    }
    for _ in 0..20 {
        app.on_tick();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.covers_busy(), "every cover of the page is made");
    assert_eq!(
        app.display.present_count(),
        before + 1,
        "one redraw for the page, not one per cover"
    );
}

static GATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static MADE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Records each book the worker starts, and holds the first one until `GATE` opens.
fn gated_loader(_: &Path, rel: &str, _: u32, _: u32) -> Option<folio_layout::GrayImage> {
    MADE.lock().unwrap().push(rel.to_string());
    while !GATE.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    Some(tiny_cover())
}

#[test]
fn a_page_flip_asks_for_the_new_pages_covers_first() {
    let (dir, mut app) = setup();
    // Six new books and the fixture's two: two pages, six and two.
    write_books(&mut app, 6);
    app.covers = cover_store(&app, dir.path(), gated_loader);
    app.start().unwrap();
    // Page 1 is six books: the worker takes the first and holds it at the gate.
    for _ in 0..200 {
        if !MADE.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.lib_page, 0);
    // Turn to page 2 (the last two books) while the other page-1 covers wait.
    tap_action(&mut app, &Action::LibNext);
    let page2: Vec<String> = app
        .listing
        .iter()
        .skip(TILES_PER_PAGE)
        .map(|i| i.rel().to_string())
        .collect();
    assert_eq!(page2.len(), 2);
    GATE.store(true, std::sync::atomic::Ordering::SeqCst);
    for _ in 0..400 {
        app.on_tick();
        if !app.covers_busy() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let made = MADE.lock().unwrap().clone();
    assert!(made.len() >= 3, "{made:?}");
    assert!(
        page2.contains(&made[1]),
        "after the book in progress, the page on screen goes first: {made:?} page2 {page2:?}"
    );
}

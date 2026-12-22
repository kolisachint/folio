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
    assert!(keyboard::validate("...").is_err());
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
    assert_eq!(keyboard::validate(typed), Ok(typed.to_string()));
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

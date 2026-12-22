//! Tests for the Library screen: folders, modals, selection, toasts and metadata.

use super::*;

#[test]
fn long_press_selects_then_delete_confirm_removes() {
    let (_dir, mut app) = setup();
    app.start().unwrap();

    let g = long_press_row(&app, "long.txt");
    app.on_gesture(g);
    assert_eq!(library_selected(&app).as_deref(), Some("long.txt"));
    // Delete is enabled now; tap it, then confirm.
    app.on_gesture(action(3));
    assert_eq!(
        library_modal(&app),
        Some(Modal::Delete {
            rel: "long.txt".into()
        })
    );
    app.on_gesture(Gesture::Tap { x: 450, y: 470 });
    assert!(!app.paths.books.join("long.txt").exists());
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Deleted \u{201c}long.txt\u{201d}")
    );
}

#[test]
fn delete_cancel_keeps_the_book() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(select_box(&app, "short.txt"));
    app.on_gesture(action(3));
    app.on_gesture(Gesture::Tap { x: 150, y: 470 });
    assert_eq!(library_modal(&app), None);
    assert!(app.paths.books.join("short.txt").exists());
}

#[test]
fn blank_tap_on_the_library_clears_the_toast_with_one_redraw() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.go_library(
        String::new(),
        0,
        None,
        Some("Uploaded short.txt".to_string()),
    );
    let presents = app.display.present_count();

    // The middle of the nav row hits nothing, but it is still a tap.
    app.on_gesture(Gesture::Tap { x: 300, y: 750 });
    assert_eq!(library_message(&app), None);
    assert_eq!(
        app.display.present_count(),
        presents + 1,
        "a toast-only clear redraws once to erase the toast"
    );

    // With no toast showing, the same blank tap redraws nothing.
    app.on_gesture(Gesture::Tap { x: 300, y: 750 });
    assert_eq!(app.display.present_count(), presents + 1);
}

#[test]
fn disabled_action_tap_clears_the_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.go_library(
        String::new(),
        0,
        None,
        Some("Uploaded short.txt".to_string()),
    );
    let presents = app.display.present_count();

    // Move and Delete are disabled with nothing selected; the tap still
    // clears the toast.
    app.on_gesture(action(2));
    assert_eq!(library_message(&app), None);
    assert_eq!(library_modal(&app), None);
    assert_eq!(app.display.present_count(), presents + 1);
}

#[test]
fn opening_a_modal_clears_the_toast_and_cancel_does_not_resurrect_it() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(select_box(&app, "short.txt"));
    app.go_library(
        String::new(),
        0,
        Some("short.txt".to_string()),
        Some("Uploaded short.txt".to_string()),
    );
    let presents = app.display.present_count();

    app.on_gesture(action(3)); // Delete: opens the confirm modal.
    assert!(library_modal(&app).is_some());
    assert_eq!(library_message(&app), None);
    assert_eq!(
        app.display.present_count(),
        presents + 1,
        "the modal's own redraw is the only one"
    );

    app.on_gesture(Gesture::Tap { x: 150, y: 470 }); // Cancel
    assert_eq!(library_modal(&app), None);
    assert_eq!(library_message(&app), None, "the toast stays cleared");
    assert_eq!(app.display.present_count(), presents + 2);
}

#[test]
fn disabled_actions_do_nothing_without_selection() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(2));
    app.on_gesture(action(3));
    assert_eq!(library_modal(&app), None);
    app.on_gesture(action(0));
    assert_eq!(library_folder(&app), "");
}

/// Tap on a keyboard key, found from the layout (so the test follows the zones).
fn key_tap(key: Key, numeric: bool) -> Gesture {
    for (r, row) in zones::keyboard(Geom::PORTRAIT, numeric).iter().enumerate() {
        if let Some(spec) = row.iter().find(|k| k.key == key) {
            return Gesture::Tap {
                x: spec.x + spec.w / 2,
                y: zones::KB_TOP + r as i32 * zones::KB_ROW_H + 40,
            };
        }
    }
    panic!("no key {key:?}");
}

/// Types `text` on the letter page. Letters go in as the layout's lowercase
/// keys, and the app sets the case (capital only for the first letter).
fn type_text(app: &mut TestApp, text: &str) {
    for ch in text.chars() {
        let key = if ch == ' ' {
            Key::Space
        } else {
            Key::Char(ch.to_ascii_lowercase())
        };
        app.on_gesture(key_tap(key, false));
    }
}

fn folder_modal_name(app: &TestApp) -> String {
    match library_modal(app) {
        Some(Modal::NewFolder { name, .. }) => name,
        other => panic!("expected New folder, got {other:?}"),
    }
}

#[test]
fn new_folder_typed_on_keyboard_is_created() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(1));
    assert_eq!(folder_modal_name(&app), "New folder");
    for _ in 0.."New folder".len() {
        app.on_gesture(key_tap(Key::Back, false));
    }
    type_text(&mut app, "fiction");
    assert_eq!(folder_modal_name(&app), "Fiction");
    app.on_gesture(key_tap(Key::Create, false));
    assert_eq!(library_modal(&app), None);
    assert!(app.paths.books.join("Fiction").is_dir());
    assert_eq!(library_message(&app).as_deref(), Some("Created “Fiction”"));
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
    app.go_library(String::new(), 0, None, None);
    app.on_gesture(action(1));
    for _ in 0.."New folder".len() {
        app.on_gesture(key_tap(Key::Back, false));
    }
    app.on_gesture(key_tap(Key::Create, false));
    assert!(matches!(
        library_modal(&app),
        Some(Modal::NewFolder { error: Some(_), .. })
    ));
    type_text(&mut app, "notes");
    assert_eq!(folder_modal_name(&app), "Notes");
    app.on_gesture(key_tap(Key::Create, false));
    assert!(app.paths.books.join("Notes 2").is_dir());
    assert!(app.paths.books.join("Notes").is_dir());
}

#[test]
fn new_folder_first_key_replaces_the_prefilled_name() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(1));
    assert_eq!(folder_modal_name(&app), "New folder");
    type_text(&mut app, "a");
    assert_eq!(folder_modal_name(&app), "A", "first letter is a capital");
    type_text(&mut app, "bc");
    assert_eq!(folder_modal_name(&app), "Abc");

    // Backspace also replaces the prefilled name.
    app.on_gesture(key_tap(Key::Cancel, false));
    app.on_gesture(action(1));
    app.on_gesture(key_tap(Key::Back, false));
    assert_eq!(folder_modal_name(&app), "");
}

#[test]
fn new_folder_toggle_clears_the_error() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(1));
    type_text(&mut app, &"x".repeat(41));
    assert!(matches!(
        library_modal(&app),
        Some(Modal::NewFolder {
            error: Some(_),
            numeric: false,
            ..
        })
    ));
    app.on_gesture(key_tap(Key::Toggle, false));
    assert!(matches!(
        library_modal(&app),
        Some(Modal::NewFolder {
            numeric: true,
            error: None,
            ..
        })
    ));
    app.on_gesture(key_tap(Key::Toggle, true));
    assert!(matches!(
        library_modal(&app),
        Some(Modal::NewFolder {
            numeric: false,
            error: None,
            ..
        })
    ));
}

#[test]
fn new_folder_name_is_limited_to_40_characters() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(1));
    type_text(&mut app, &"x".repeat(45));
    assert_eq!(folder_modal_name(&app).chars().count(), 40);
    assert!(matches!(
        library_modal(&app),
        Some(Modal::NewFolder {
            error: Some(ref e),
            ..
        }) if e == "Up to 40 characters"
    ));
}

#[test]
fn keyboard_only_types_safe_characters() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(1));
    app.on_gesture(key_tap(Key::Toggle, false));
    assert!(matches!(
        library_modal(&app),
        Some(Modal::NewFolder { numeric: true, .. })
    ));
    // Neither page has a slash, backslash, colon, quote or question mark.
    for numeric in [false, true] {
        for row in zones::keyboard(Geom::PORTRAIT, numeric) {
            for spec in row {
                assert!(!matches!(spec.key, Key::Char('/' | '\\' | ':' | '"' | '?')));
            }
        }
    }
    // The symbol page types its punctuation as-is, replacing the prefill.
    let typed = "-_.,!()@'&#+=;[]";
    for ch in typed.chars() {
        app.on_gesture(key_tap(Key::Char(ch), true));
    }
    assert_eq!(folder_modal_name(&app), typed);
    assert_eq!(keyboard::validate(typed), Ok(typed.to_string()));
}

#[test]
fn new_folder_trims_trailing_dots_and_accepts_40_characters() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(action(1));
    type_text(&mut app, "notes");
    app.on_gesture(key_tap(Key::Toggle, false)); // the 123 page has the dot
    for _ in 0..3 {
        app.on_gesture(key_tap(Key::Char('.'), true));
    }
    app.on_gesture(key_tap(Key::Create, true));
    assert!(app.paths.books.join("Notes").is_dir());
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Created \u{201c}Notes\u{201d}")
    );

    let long: String = "A".to_string() + &"a".repeat(39);
    app.on_gesture(action(1));
    type_text(&mut app, &"a".repeat(41));
    assert_eq!(folder_modal_name(&app).chars().count(), 40);
    app.on_gesture(key_tap(Key::Create, false));
    assert!(app.paths.books.join(&long).is_dir(), "{long}");
}

#[test]
fn new_folder_at_max_depth_shows_a_toast_instead_of_the_modal() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("A/B/C")).unwrap();
    app.start().unwrap();
    app.go_library("A/B".to_string(), 0, None, None);
    app.on_gesture(action(1));
    assert!(matches!(library_modal(&app), Some(Modal::NewFolder { .. })));
    app.on_gesture(key_tap(Key::Cancel, false));

    app.go_library("A/B/C".to_string(), 0, None, None);
    app.on_gesture(action(1));
    assert_eq!(library_modal(&app), None, "no modal at depth 3");
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Folders nest 3 levels deep at most")
    );
    assert_eq!(library_folder(&app), "A/B/C", "still in the folder");
}

#[test]
fn folder_opens_and_back_returns_to_parent() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("Fiction/Classics")).unwrap();
    fs::write(app.paths.books.join("Fiction/Classics/Dune.txt"), words(5)).unwrap();
    app.start().unwrap();
    app.on_gesture(tap_row(&app, "Fiction"));
    assert_eq!(library_folder(&app), "Fiction");
    app.on_gesture(tap_row(&app, "Fiction/Classics"));
    assert_eq!(library_folder(&app), "Fiction/Classics");
    app.on_gesture(action(0));
    assert_eq!(library_folder(&app), "Fiction");
    app.on_gesture(action(0));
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
    app.on_gesture(select_box(&app, "short.txt"));
    app.on_gesture(action(2));
    assert_eq!(
        library_modal(&app),
        Some(Modal::Move {
            rel: "short.txt".into(),
            page: 0
        })
    );
    // Home is not offered (it is the current folder), so "Books" is row 0.
    app.on_gesture(Gesture::Tap {
        x: 300,
        y: zones::move_geom(Geom::PORTRAIT, 1, false).rows_top + 40,
    });
    assert!(app.paths.books.join("Books/short.txt").is_file());
    assert_eq!(app.lib.books["Books/short.txt"].pos.block, 3);
    assert!(!app.lib.books.contains_key("short.txt"));
    assert_eq!(library_message(&app).as_deref(), Some("Moved to Books"));
}

#[test]
fn moving_into_a_folder_with_the_same_name_numbers_the_item() {
    let (_dir, mut app) = setup();
    fs::create_dir(app.paths.books.join("F")).unwrap();
    fs::write(app.paths.books.join("F/Moby.epub"), words(3)).unwrap();
    fs::write(app.paths.books.join("Moby.epub"), words(4)).unwrap();
    app.start().unwrap();
    app.on_gesture(select_box(&app, "Moby.epub"));
    app.on_gesture(action(2));
    // F is the only destination (Home is the current folder).
    app.on_gesture(Gesture::Tap {
        x: 300,
        y: zones::move_geom(Geom::PORTRAIT, 1, false).rows_top + 40,
    });
    assert!(app.paths.books.join("F/Moby 2.epub").is_file());
    assert!(app.paths.books.join("F/Moby.epub").is_file());
}

#[test]
fn move_toast_names_the_destination_folder_or_home() {
    let (_dir, mut app) = setup();
    fs::create_dir(app.paths.books.join("Fiction")).unwrap();
    app.start().unwrap();
    app.move_item("short.txt", "Fiction", "");
    assert_eq!(library_message(&app).as_deref(), Some("Moved to Fiction"));
    app.move_item("Fiction/short.txt", "", "Fiction");
    assert_eq!(library_message(&app).as_deref(), Some("Moved to Home"));
}

#[test]
fn move_picker_never_offers_a_folder_into_itself() {
    let (_dir, mut app) = setup();
    fs::create_dir_all(app.paths.books.join("A/B")).unwrap();
    fs::create_dir(app.paths.books.join("C")).unwrap();
    app.start().unwrap();
    app.on_gesture(select_box(&app, "A"));
    app.on_gesture(action(2));
    let dests = app.move_targets("", "A");
    assert_eq!(dests, vec!["C".to_string()]);
    // Tapping the first picker row moves C, never A into itself.
    app.on_gesture(Gesture::Tap {
        x: 300,
        y: zones::move_geom(Geom::PORTRAIT, 1, false).rows_top + 40,
    });
    assert!(app.paths.books.join("C/A").is_dir());
}

#[test]
fn long_press_body_toggles_selection() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(long_press_row(&app, "short.txt"));
    assert_eq!(library_selected(&app).as_deref(), Some("short.txt"));
    app.on_gesture(long_press_row(&app, "short.txt"));
    assert_eq!(library_selected(&app), None);
}

#[test]
fn refresh_metadata_opens_only_new_or_changed_books_and_drops_removed() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert_eq!(app.metadata_cache.len(), app.lib.books.len());

    book::reset_open_count();
    app.refresh_metadata();
    assert_eq!(book::open_count(), 0, "unchanged books are not reopened");

    fs::write(app.paths.books.join("short.txt"), words(25)).unwrap();
    book::reset_open_count();
    app.refresh_metadata();
    assert_eq!(book::open_count(), 1, "only the changed book reopens");
    assert_eq!(app.metadata_cache.len(), app.lib.books.len());

    fs::remove_file(app.paths.books.join("long.txt")).unwrap();
    book::reset_open_count();
    app.scan_books();
    assert_eq!(
        book::open_count(),
        0,
        "the removed book is dropped, not read"
    );
    assert!(!app.metadata_cache.contains_key("long.txt"));
    assert!(!app.lib.books.contains_key("long.txt"));
    assert_eq!(app.metadata_cache.len(), app.lib.books.len());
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
    app.refresh_metadata();
    assert_eq!(book::open_count(), 1, "only the folder book reopens");
    let cached = app.metadata_cache.get("mybook").expect("cached");
    assert_eq!(
        cached.size,
        fs::metadata(&md).unwrap().len() + fs::metadata(folder.join("note.txt")).unwrap().len()
    );
}

#[test]
fn failed_book_metadata_is_not_cached_and_is_retried() {
    let (_dir, mut app) = setup();
    fs::write(app.paths.books.join("bad.epub"), b"not a zip").unwrap();
    app.start().unwrap();
    assert!(app.lib.books.contains_key("bad.epub"));
    assert!(
        !app.metadata_cache.contains_key("bad.epub"),
        "a failed metadata read must not be cached"
    );

    // Still bad: the next refresh retries the open (counted), still uncached.
    book::reset_open_count();
    app.refresh_metadata();
    assert_eq!(book::open_count(), 1, "the failed book is retried");
    assert!(!app.metadata_cache.contains_key("bad.epub"));

    // Fixed: now it caches.
    write_epub(&app.paths.books.join("bad.epub"), 2);
    app.refresh_metadata();
    let cached = app
        .metadata_cache
        .get("bad.epub")
        .expect("cached once valid");
    assert_eq!(cached.meta.title, "Novel");
}

#[test]
fn a_failed_listing_keeps_the_pending_toast_at_home() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.pending_toast = Some("Uploaded kept.txt".to_string());
    app.go_library("no-such-folder".to_string(), 0, None, None);
    assert_eq!(library_folder(&app), "");
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Uploaded kept.txt"),
        "the toast is not discarded when the folder is gone"
    );
    assert_eq!(app.pending_toast, None);
}

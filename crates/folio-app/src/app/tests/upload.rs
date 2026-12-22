//! Tests for the Get books (Upload) screen: the upload round trip, toasts and
//! leaving the session. The screen is opened from Home only (v6).

use super::*;

/// The Ready URL's port, after Wi-Fi has come up and the server started.
fn port_of(app: &TestApp) -> u16 {
    match &app.upload_state {
        UploadState::Ready { url, .. } => url.rsplit(':').next().unwrap().parse().unwrap(),
        _ => panic!("expected Ready"),
    }
}

#[test]
fn upload_round_trip_adds_book_and_turns_wifi_off() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();

    tap_action(&mut app, &Action::Wifi);
    assert_eq!(*app.screen(), Screen::Upload);
    assert!(app.wifi.enabled);
    let port = port_of(&app);

    post_txt(port, "new.txt", "hello from the phone");
    for _ in 0..100 {
        app.on_tick();
        if !upload_received(&app).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(upload_received(&app), vec!["new.txt".to_string()]);

    tap_action(&mut app, &Action::Done);
    assert!(matches!(app.screen(), Screen::Home));
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());
    assert!(app.listing.iter().any(|i| i.rel() == "new.txt"));
}

#[test]
fn upload_done_returns_to_home_at_the_folder_and_page() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    fs::create_dir_all(app.paths.books.join("F")).unwrap();
    // Seven books: one more than fits on a page, so F has two pages.
    for i in 0..=crate::scene::TILES_PER_PAGE {
        fs::write(app.paths.books.join(format!("F/b{i}.txt")), words(3)).unwrap();
    }
    app.start().unwrap();
    tap_tile(&mut app, "F");
    tap_action(&mut app, &Action::LibNext);
    assert_eq!(app.folder, "F");
    assert_eq!(app.lib_page, 1);

    tap_action(&mut app, &Action::Wifi);
    assert_eq!(*app.screen(), Screen::Upload);
    tap_action(&mut app, &Action::Done);
    assert_eq!(*app.screen(), Screen::Home);
    assert_eq!(app.folder, "F");
    assert_eq!(app.lib_page, 1, "back on page 2 of F");
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());
}

#[test]
fn a_received_upload_rescans_and_leaves_a_home_toast() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    let port = port_of(&app);
    post_txt(port, "fresh.txt", "a new book");
    for _ in 0..100 {
        app.on_tick();
        if app.pending_toast.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        app.pending_toast.as_deref(),
        Some("Uploaded fresh.txt"),
        "the Home toast is set while the Upload screen stays up"
    );
    assert!(app.lib.books.contains_key("fresh.txt"), "library rescanned");
    assert_eq!(upload_received(&app), vec!["fresh.txt".to_string()]);

    tap_action(&mut app, &Action::Done);
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded fresh.txt"));
    assert!(app.listing.iter().any(|i| i.rel() == "fresh.txt"));
}

#[test]
fn two_uploads_in_one_tick_scan_once_and_leave_one_toast() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    // Both uploads land (and queue their events) before any tick runs,
    // so a single tick drains both.
    post_txt(port, "one.txt", "the first book");
    post_txt(port, "two.txt", "the second book");
    let scans_before = app.scan_count;

    app.on_tick();
    assert_eq!(
        app.scan_count,
        scans_before + 1,
        "one rescan for the drained batch, not one per file"
    );
    assert_eq!(app.pending_toast.as_deref(), Some("Uploaded 2 books"));
    assert_eq!(
        upload_received(&app),
        vec!["one.txt".to_string(), "two.txt".to_string()]
    );
    assert!(app.lib.books.contains_key("one.txt"));
    assert!(app.lib.books.contains_key("two.txt"));

    tap_action(&mut app, &Action::Done);
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded 2 books"));
}

#[test]
fn upload_done_without_new_uploads_does_not_rescan() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let scans_before = app.scan_count;
    let _port = open_upload(&mut app);
    tap_action(&mut app, &Action::Done);
    assert!(matches!(app.screen(), Screen::Home));
    assert_eq!(
        app.scan_count, scans_before,
        "nothing was received: Done must not rescan"
    );
}

#[test]
fn upload_done_after_a_scanned_upload_does_not_rescan_again() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "once.txt", "a book uploaded and scanned");
    tick_until_upload_toast(&mut app);
    let scans_before = app.scan_count;
    tap_action(&mut app, &Action::Done);
    assert_eq!(
        app.scan_count, scans_before,
        "the upload was already scanned on its tick"
    );
    assert!(app.listing.iter().any(|i| i.rel() == "once.txt"));
}

#[test]
fn an_upload_toast_is_shown_once_on_home_and_the_next_touch_clears_it() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    let port = port_of(&app);
    post_txt(port, "later.txt", "x");
    for _ in 0..100 {
        app.on_tick();
        if app.pending_toast.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    tap_action(&mut app, &Action::Done);
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded later.txt"));
    assert!(app.listing.iter().any(|i| i.rel() == "later.txt"));
    // The toast is shown once: the next touch clears it.
    tap_tile(&mut app, "long.txt");
    assert_eq!(library_message(&app), None);
}

#[test]
fn set_home_with_its_own_message_drops_the_pending_upload_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.pending_toast = Some("Uploaded stale.txt".to_string());
    app.set_home(
        String::new(),
        0,
        Some("USB ejected. Library updated.".to_string()),
    );
    assert_eq!(
        library_message(&app).as_deref(),
        Some("USB ejected. Library updated.")
    );
    assert_eq!(app.pending_toast, None);
    show_home(&mut app);
    assert_eq!(library_message(&app), None);
}

#[test]
fn upload_without_address_shows_no_wifi() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi.address = None;
    app.wifi_timeout = Duration::ZERO;
    app.start().unwrap();

    tap_action(&mut app, &Action::Wifi);
    app.on_tick();
    assert_eq!(*app.screen(), Screen::Upload);
    assert!(matches!(app.upload_state, UploadState::NoWifi));
    assert!(app.upload.is_none());
}

#[test]
fn a_file_that_arrives_as_done_is_pressed_is_logged_and_toasted() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "late.txt", "a late book");
    // The server thread queues its event after the response; give it time.
    std::thread::sleep(Duration::from_millis(300));
    tap_action(&mut app, &Action::Done);
    assert_eq!(*app.screen(), Screen::Home);
    assert!(
        log_text(&app).contains("uploaded: late.txt"),
        "logged like the others: {}",
        log_text(&app)
    );
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded late.txt"));
    assert!(
        app.paths.books.join("late.txt").exists(),
        "the book is in the library"
    );
}

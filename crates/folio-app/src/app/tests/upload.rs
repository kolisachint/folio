//! Tests for the Upload screen: the upload round trip, toasts and leaving the session.

use super::*;

#[test]
fn upload_round_trip_adds_book_and_turns_wifi_off() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();

    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    assert_eq!(*app.screen(), Screen::Upload);
    let url = match &app.upload_view {
        UploadView::Ready { url, .. } => url.clone(),
        _ => panic!("expected Ready"),
    };
    assert!(app.wifi.enabled);
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();

    post_txt(port, "new.txt", "hello from the phone");
    for _ in 0..100 {
        app.on_tick();
        if !upload_received(&app).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(upload_received(&app), vec!["new.txt".to_string()]);

    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());
    assert!(app.listing.iter().any(|i| i.rel() == "new.txt"));
}

#[test]
fn upload_done_returns_to_the_library_folder_and_page() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    fs::create_dir_all(app.paths.books.join("F")).unwrap();
    for i in 0..6 {
        fs::write(app.paths.books.join(format!("F/b{i}.txt")), words(3)).unwrap();
    }
    app.start().unwrap();
    app.on_gesture(tap_row(&app, "F"));
    app.on_gesture(Gesture::Tap { x: 550, y: 750 }); // Next page
    assert!(matches!(
        app.screen(),
        Screen::Library { folder, page: 1, .. } if folder == "F"
    ));

    app.on_gesture(Gesture::Tap { x: 450, y: 40 }); // Wi-Fi Upload
    assert_eq!(*app.screen(), Screen::Upload);
    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    assert!(
        matches!(
            app.screen(),
            Screen::Library { folder, page: 1, .. } if folder == "F"
        ),
        "back in F on page 2: {:?}",
        app.screen()
    );
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());
}

#[test]
fn upload_done_from_the_reader_returns_to_the_book_page_menu_hidden() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.open_book("long.txt");
    for _ in 0..3 {
        app.on_gesture(next());
    }
    let page = app.reader.as_ref().unwrap().page;
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    assert_eq!(*app.screen(), Screen::Reader { bar: true });

    app.on_gesture(Gesture::Tap { x: 350, y: 40 }); // Wi-Fi Upload
    assert_eq!(*app.screen(), Screen::Upload);
    assert!(app.reader.is_some(), "the open book is kept");

    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    assert_eq!(*app.screen(), Screen::Reader { bar: false });
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.rel, "long.txt");
    assert_eq!(r.page, page);
}

#[test]
fn a_received_upload_rescans_and_leaves_a_library_toast() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    let url = match &app.upload_view {
        UploadView::Ready { url, .. } => url.clone(),
        _ => panic!("expected Ready"),
    };
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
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
        "the Library toast is set while the Upload screen stays up"
    );
    assert!(app.lib.books.contains_key("fresh.txt"), "library rescanned");
    assert_eq!(upload_received(&app), vec!["fresh.txt".to_string()]);

    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded fresh.txt"));
    assert!(app.listing.iter().any(|i| i.rel() == "fresh.txt"));
}

#[test]
fn two_uploads_in_one_tick_scan_once_and_leave_one_toast() {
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

    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded 2 books"));
}

#[test]
fn upload_done_without_new_uploads_does_not_rescan() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let scans_before = app.scan_count;
    let _port = open_upload(&mut app);
    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert_eq!(
        app.scan_count, scans_before,
        "nothing was received: Done must not rescan"
    );
}

#[test]
fn upload_done_after_a_scanned_upload_does_not_rescan_again() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "once.txt", "a book uploaded and scanned");
    tick_until_upload_toast(&mut app);
    let scans_before = app.scan_count;
    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done
    assert_eq!(
        app.scan_count, scans_before,
        "the upload was already scanned on its tick"
    );
    assert!(app.listing.iter().any(|i| i.rel() == "once.txt"));
}

#[test]
fn an_upload_toast_waits_for_the_next_library_visit_from_the_reader() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.open_book("long.txt");
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    app.on_gesture(Gesture::Tap { x: 350, y: 40 }); // Wi-Fi Upload
    let url = match &app.upload_view {
        UploadView::Ready { url, .. } => url.clone(),
        _ => panic!("expected Ready"),
    };
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    post_txt(port, "later.txt", "x");
    for _ in 0..100 {
        app.on_tick();
        if app.pending_toast.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    app.on_gesture(Gesture::Tap { x: 525, y: 40 }); // Done: back to the book
    assert!(matches!(app.screen(), Screen::Reader { bar: false }));
    assert_eq!(
        app.pending_toast.as_deref(),
        Some("Uploaded later.txt"),
        "nothing shows it in the reader"
    );

    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    app.on_gesture(Gesture::Tap { x: 150, y: 40 }); // Library
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded later.txt"));
    assert!(app.listing.iter().any(|i| i.rel() == "later.txt"));
    // The toast is shown once: the next library action clears it.
    app.on_gesture(select_box(&app, "long.txt"));
    assert_eq!(library_message(&app), None);
}

#[test]
fn go_library_with_its_own_message_drops_the_pending_upload_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.pending_toast = Some("Uploaded stale.txt".to_string());
    app.go_library(
        String::new(),
        0,
        None,
        Some("USB ejected. Library updated.".to_string()),
    );
    assert_eq!(
        library_message(&app).as_deref(),
        Some("USB ejected. Library updated.")
    );
    assert_eq!(app.pending_toast, None);
    app.go_library(String::new(), 0, None, None);
    assert_eq!(library_message(&app), None);
}

#[test]
fn upload_without_address_shows_no_wifi() {
    let (_dir, mut app) = setup();
    app.wifi.address = None;
    app.wifi_timeout = Duration::ZERO;
    app.start().unwrap();

    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    app.on_tick();
    assert_eq!(*app.screen(), Screen::Upload);
    assert!(matches!(app.upload_view, UploadView::NoWifi));
    assert!(app.upload.is_none());
}

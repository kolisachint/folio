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

// ----- Wi-Fi off fast paths and the 3-minute idle limit -----

/// One multipart POST sent in slices, so a test can tick the app
/// between the slices (a slow upload in progress).
fn slow_post(port: u16, name: &str, slices: &[&str], pause: Duration, app: &mut TestApp) {
    use std::io::{Read as _, Write as _};
    const B: &str = "folioSlowBoundary";
    let body: String = slices.concat();
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
         Content-Type: multipart/form-data; boundary={B}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(head.as_bytes()).unwrap();
    for slice in slices {
        s.write_all(slice.as_bytes()).unwrap();
        s.flush().unwrap();
        std::thread::sleep(pause);
        app.on_tick();
    }
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
}

fn multipart_slices(name: &str, content: &str) -> Vec<String> {
    const B: &str = "folioSlowBoundary";
    let full = format!(
        "--{B}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\r\n{content}\r\n--{B}--\r\n"
    );
    let third = full.len() / 3;
    vec![
        full[..third].to_string(),
        full[third..2 * third].to_string(),
        full[2 * third..].to_string(),
    ]
}

#[test]
fn no_wifi_turns_wifi_off_at_once_and_retry_starts_a_new_wait() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi.address = None;
    app.wifi_timeout = Duration::ZERO;
    app.start().unwrap();
    let on0 = app.wifi.on_calls;
    let off0 = app.wifi.off_calls;

    tap_action(&mut app, &Action::Wifi);
    assert!(matches!(app.upload_state, UploadState::NoWifi));
    assert!(!app.wifi.enabled, "Wi-Fi off at once on NoWifi");
    assert_eq!(app.wifi.on_calls, on0 + 1);
    assert_eq!(app.wifi.off_calls, off0 + 1, "off asked once");
    assert_eq!(
        log_text(&app).matches("wifi: no address in time").count(),
        1
    );
    assert_eq!(log_text(&app).matches("wifi: on requested").count(), 1);

    // Later ticks restart nothing and ask for off no more.
    for _ in 0..3 {
        app.on_tick();
    }
    assert_eq!(app.wifi.on_calls, on0 + 1);
    assert_eq!(app.wifi.off_calls, off0 + 1);
    assert!(matches!(app.upload_state, UploadState::NoWifi));

    // Retry turns Wi-Fi on and starts a new wait (times out again at once).
    tap_action(&mut app, &Action::Retry);
    assert_eq!(app.wifi.on_calls, on0 + 2, "Retry asked for on again");
    assert!(matches!(app.upload_state, UploadState::NoWifi));
    assert!(!app.wifi.enabled);

    // An address arriving by the next Retry brings the server up.
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    tap_action(&mut app, &Action::Retry);
    assert!(matches!(app.upload_state, UploadState::Ready { .. }));
    assert!(app.wifi.enabled);
    assert!(app.upload.is_some());
}

#[test]
fn wifi_on_failure_turns_wifi_off_and_retry_recovers() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.wifi.fail_on = true;
    app.start().unwrap();
    let off0 = app.wifi.off_calls;

    tap_action(&mut app, &Action::Wifi);
    assert!(matches!(app.upload_state, UploadState::Error(_)));
    assert!(!app.wifi.enabled, "off asked at once on the error");
    assert_eq!(app.wifi.off_calls, off0 + 1);
    assert_eq!(log_text(&app).matches("wifi: error:").count(), 1);
    assert!(!log_text(&app).contains("wifi: on requested"));
    for _ in 0..3 {
        app.on_tick();
    }
    assert_eq!(app.wifi.off_calls, off0 + 1, "not asked again per tick");

    app.wifi.fail_on = false;
    tap_action(&mut app, &Action::Retry);
    assert!(matches!(app.upload_state, UploadState::Ready { .. }));
    assert!(app.wifi.enabled);
}

#[test]
fn server_start_failure_turns_wifi_off_and_retry_recovers() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "256.256.256.256:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    let off0 = app.wifi.off_calls;

    tap_action(&mut app, &Action::Wifi);
    assert!(matches!(app.upload_state, UploadState::Error(_)));
    assert!(
        !app.wifi.enabled,
        "Wi-Fi off when the server will not start"
    );
    assert_eq!(app.wifi.off_calls, off0 + 1);
    assert!(log_text(&app).contains("wifi: error: Upload server:"));

    app.upload_addr = "127.0.0.1:0".to_string();
    tap_action(&mut app, &Action::Retry);
    assert!(matches!(app.upload_state, UploadState::Ready { .. }));
    assert!(app.wifi.enabled);
}

#[test]
fn idle_limit_turns_wifi_off_shows_retry_and_retry_restarts() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_secs(60);
    app.start().unwrap();
    let _port = open_upload(&mut app);
    assert_eq!(log_text(&app).matches("wifi: server ready").count(), 1);
    let last_input_before = app.last_input;
    let off0 = app.wifi.off_calls;

    // Activity an hour... two minutes ago: past the shortened limit.
    let at = Instant::now() - Duration::from_secs(120);
    app.upload_activity = Some(at);
    app.upload_idle_tick_at(Instant::now());
    assert!(matches!(app.upload_state, UploadState::IdleOff));
    assert_eq!(*app.screen(), Screen::Upload, "stays on Get books");
    assert!(app.upload.is_none(), "server stopped");
    assert!(!app.wifi.enabled, "Wi-Fi off");
    assert_eq!(app.wifi.off_calls, off0 + 1);
    assert_eq!(app.last_input, last_input_before, "last_input untouched");
    assert!(on_screen(&app, &Action::Retry), "Try again is offered");
    assert_eq!(log_text(&app).matches("wifi: idle off").count(), 1);

    // Ticks are silent now: no repeated off, no repeated log.
    app.on_tick();
    app.on_tick();
    assert_eq!(app.wifi.off_calls, off0 + 1);
    assert_eq!(log_text(&app).matches("wifi: idle off").count(), 1);

    // Try again brings it all back.
    tap_action(&mut app, &Action::Retry);
    assert!(matches!(app.upload_state, UploadState::Ready { .. }));
    assert!(app.wifi.enabled);
    assert!(app.upload.is_some());
    assert!(app.upload_activity.is_some());
}

#[test]
fn a_touch_on_get_books_renews_the_idle_limit() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_secs(60);
    app.start().unwrap();
    let _port = open_upload(&mut app);
    let stale = Instant::now() - Duration::from_secs(300);
    app.upload_activity = Some(stale);
    let g = app.tap_at(300, 400);
    app.on_gesture(g);
    let at = app.upload_activity.expect("activity stamped by the touch");
    assert!(at > stale, "the touch renewed the limit");
    app.upload_idle_tick_at(at);
    assert!(
        matches!(app.upload_state, UploadState::Ready { .. }),
        "not off"
    );
}

#[test]
fn a_phone_page_request_renews_the_idle_limit() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_secs(60);
    app.start().unwrap();
    let port = open_upload(&mut app);
    // Stale activity: only the page load below can renew it.
    let stale = Instant::now() - Duration::from_secs(300);
    app.upload_activity = Some(stale);
    // Opening the page from the phone.
    {
        use std::io::{Read as _, Write as _};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        assert!(String::from_utf8_lossy(&out).contains("Send a book"));
    }
    app.on_tick(); // drains the Active event
    let at = app.upload_activity.expect("page load renewed activity");
    assert!(at > stale, "the page load renewed the limit");
    app.upload_idle_tick_at(at + Duration::from_secs(59));
    assert!(
        matches!(app.upload_state, UploadState::Ready { .. }),
        "59 s: on"
    );
    app.upload_idle_tick_at(at + Duration::from_secs(60));
    assert!(
        matches!(app.upload_state, UploadState::IdleOff),
        "60 s: off"
    );
}

#[test]
fn a_slow_upload_past_the_idle_limit_is_never_cut_off() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_millis(300);
    app.start().unwrap();
    let port = open_upload(&mut app);
    let slices = multipart_slices("slow.txt", &"word ".repeat(400));
    let refs: Vec<&str> = slices.iter().map(String::as_str).collect();
    // Three slices 150 ms apart: past the 300 ms limit from the start,
    // but bytes keep landing, so the limit keeps renewing.
    slow_post(
        port,
        "slow.txt",
        &refs,
        Duration::from_millis(150),
        &mut app,
    );
    assert!(
        matches!(app.upload_state, UploadState::Ready { .. }),
        "still ready after the slow upload"
    );
    assert!(app.wifi.enabled);
    for _ in 0..100 {
        app.on_tick();
        if !upload_received(&app).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(upload_received(&app), vec!["slow.txt".to_string()]);
    assert!(app.paths.books.join("slow.txt").exists());
}

#[test]
fn a_stalled_upload_is_turned_off_after_the_idle_limit() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_millis(250);
    app.start().unwrap();
    let port = open_upload(&mut app);
    // Headers and a partial body, then silence: no bytes, no finish.
    use std::io::Write as _;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let slices = multipart_slices("stuck.txt", "never finished");
    let head = format!(
        "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
         Content-Type: multipart/form-data; boundary=folioSlowBoundary\r\nContent-Length: 9999\r\n\r\n"
    );
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(slices[0].as_bytes()).unwrap();
    s.flush().unwrap();
    // Tick until the idle limit (from the last drained activity) fires.
    let mut off = false;
    for _ in 0..60 {
        app.on_tick();
        if matches!(app.upload_state, UploadState::IdleOff) {
            off = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = s.shutdown(std::net::Shutdown::Both);
    assert!(off, "a stalled connection must not keep Wi-Fi on");
    assert!(app.upload.is_none(), "server stopped");
    assert!(!app.wifi.enabled);
    assert_eq!(*app.screen(), Screen::Upload);
}

#[test]
fn an_upload_finishing_at_the_limit_is_kept_and_shown() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_secs(60);
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "just-in-time.txt", "a book at the limit");
    // Activity is past the limit, but the finished upload is queued:
    // the tick drains it first, renewing the limit, so no cut-off.
    app.upload_activity = Some(Instant::now() - Duration::from_secs(300));
    app.on_tick();
    assert!(
        matches!(app.upload_state, UploadState::Ready { .. }),
        "not cut"
    );
    assert_eq!(upload_received(&app), vec!["just-in-time.txt".to_string()]);
    assert!(app.lib.books.contains_key("just-in-time.txt"), "scanned");
    assert!(app.wifi.enabled);
}

#[test]
fn done_and_soft_sleep_still_work_after_idle_off() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_secs(60);
    app.start().unwrap();
    let _port = open_upload(&mut app);
    app.upload_activity = Some(Instant::now() - Duration::from_secs(300));
    app.upload_idle_tick_at(Instant::now());
    assert!(matches!(app.upload_state, UploadState::IdleOff));
    tap_action(&mut app, &Action::Done);
    assert!(matches!(app.screen(), Screen::Home));
    assert!(!app.wifi.enabled);
    assert!(app.upload.is_none());

    // Fresh session, idle off again, then soft sleep (10 min rule intact).
    let (_dir, mut app) = setup();
    app.wifi_idle_after = Duration::from_secs(60);
    app.start().unwrap();
    let _port = open_upload(&mut app);
    app.upload_activity = Some(Instant::now() - Duration::from_secs(300));
    app.upload_idle_tick_at(Instant::now());
    assert!(matches!(app.upload_state, UploadState::IdleOff));
    soft_sleep(&mut app);
    assert!(app.sleeping);
    assert!(!app.wifi.enabled);
    wake(&mut app);
    assert_eq!(*app.screen(), Screen::Home, "wakes on Home, not Get books");
}

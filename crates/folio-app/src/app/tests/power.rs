//! Tests for soft sleep, wake, idle, keep-awake, battery, resume detection and USB drive mode.

use super::*;

#[test]
fn blank_tap_clears_the_keep_awake_toast_and_it_stays_cleared() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert!(!app.pending_keep_awake, "shown at once, nothing pending");
    let presents = app.display.present_count();

    app.on_gesture(Gesture::Tap { x: 300, y: 750 });
    assert_eq!(library_message(&app), None);
    assert_eq!(app.display.present_count(), presents + 1);

    // The read-back is still not confirming, but it has not changed, so
    // assert_keep_awake does not queue the toast again.
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app), None);
    assert!(!app.pending_keep_awake);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn soft_sleep_on_upload_from_the_reader_wakes_back_to_the_reader() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.open_book("long.txt");
    for _ in 0..2 {
        app.on_gesture(next());
    }
    let page = app.reader.as_ref().unwrap().page;
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
    app.on_gesture(Gesture::Tap { x: 350, y: 40 }); // Wi-Fi Upload
    assert_eq!(*app.screen(), Screen::Upload);
    app.on_gesture(Gesture::Power); // soft sleep from Upload
    assert!(app.sleeping);
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // wake
    assert!(!app.sleeping);
    assert_eq!(*app.screen(), Screen::Reader { bar: false });
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.rel, "long.txt");
    assert_eq!(r.page, page);
}

#[test]
fn corner_sleep_is_soft_and_next_tap_only_wakes() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);
    assert_eq!(app.power.suspend_count, 0, "sleep must not suspend");

    let g = tap_row(&app, "long.txt");
    app.on_gesture(g);
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(app.reader.is_none());
    assert!(!app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn wake_redraws_the_previous_screen_with_full_refresh() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let before = app.display.last_frame().to_vec();

    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert_ne!(app.display.last_frame(), &before[..], "sleep frame is up");

    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert_eq!(
        app.display.last_frame(),
        &before[..],
        "previous screen is back"
    );
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
}

#[test]
fn power_press_soft_sleeps_when_awake() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let outcome = app.on_gesture(Gesture::Power);
    assert_eq!(outcome, Outcome::Continue);
    assert!(app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn power_press_wakes_when_asleep() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);

    let outcome = app.on_gesture(Gesture::Power);
    assert_eq!(outcome, Outcome::Continue);
    assert!(!app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn power_press_never_exits() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let mut input = MockInput::new();
    for _ in 0..3 {
        input.push(Gesture::Power);
        let g = input.next_event(None).unwrap().unwrap();
        assert_eq!(app.on_gesture(g), Outcome::Continue);
    }
}

#[test]
fn idle_soft_sleeps_after_the_configured_minutes() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let t0 = app.last_input;
    app.check_idle_at(t0 + Duration::from_secs(9 * 60));
    assert!(!app.sleeping);
    app.check_idle_at(t0 + Duration::from_secs(10 * 60));
    assert!(app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn gesture_resets_the_idle_timer() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.last_input = Instant::now() - Duration::from_secs(20 * 60);
    app.on_gesture(Gesture::Tap { x: 300, y: 700 });
    app.check_idle_at(Instant::now());
    assert!(!app.sleeping);
}

#[test]
fn idle_zero_means_never() {
    let (_dir, mut app) = setup();
    app.config.power.sleep_after_minutes = 0;
    app.start().unwrap();
    app.check_idle_at(app.last_input + Duration::from_secs(100 * 3600));
    assert!(!app.sleeping);
}

#[test]
fn asleep_app_makes_no_redraws_on_tick_or_idle() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    let presents = app.display.present_count();
    app.check_idle_at(app.last_input + Duration::from_secs(100 * 3600));
    app.on_tick();
    assert!(app.sleeping);
    assert_eq!(app.display.present_count(), presents);
}

#[test]
fn failing_power_backend_still_soft_sleeps() {
    // An unverified power fact must not change what the user sees.
    let (_dir, mut app) = setup();
    app.power.fail = true;
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
    app.on_gesture(Gesture::Power);
    assert!(!app.sleeping);
}

#[test]
fn power_press_on_upload_stops_wifi_and_saves_library() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    assert!(app.wifi.enabled);
    assert!(app.upload.is_some());
    let _ = fs::remove_file(&app.paths.library);

    app.on_gesture(Gesture::Power);
    assert!(app.sleeping);
    assert!(!app.wifi.enabled, "Wi-Fi must be off while asleep");
    assert!(app.upload.is_none());
    assert!(app.paths.library.exists(), "library is saved on sleep");
}

thread_local! {
    static FAKE_CLOCK: Cell<ClockSample> = Cell::new(ClockSample::default());
}

fn fake_clock() -> Option<ClockSample> {
    Some(FAKE_CLOCK.with(|c| c.get()))
}

/// Sets both fake clocks, in whole seconds.
fn set_clock(boot_s: u64, mono_s: u64) {
    FAKE_CLOCK.with(|c| {
        c.set(ClockSample {
            boottime: Duration::from_secs(boot_s),
            monotonic: Duration::from_secs(mono_s),
        })
    });
}

#[test]
fn resume_after_a_suspend_redraws_with_full_refresh() {
    let (_dir, mut app) = setup();
    app.clock_source = fake_clock;
    set_clock(100, 100);
    app.start().unwrap();
    let presents = app.display.present_count();

    set_clock(3700, 101); // boottime ran an hour ahead of monotonic
    app.on_tick();
    assert_eq!(app.display.present_count(), presents + 1);
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
}

#[test]
fn steady_ticks_do_not_redraw() {
    let (_dir, mut app) = setup();
    app.clock_source = fake_clock;
    set_clock(100, 100);
    app.start().unwrap();
    let presents = app.display.present_count();
    set_clock(101, 101);
    app.on_tick();
    set_clock(102, 102);
    app.on_tick();
    assert_eq!(app.display.present_count(), presents);
}

#[test]
fn resume_while_asleep_redraws_the_sleep_frame_and_stays_asleep() {
    let (_dir, mut app) = setup();
    app.clock_source = fake_clock;
    set_clock(100, 100);
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    let presents = app.display.present_count();

    set_clock(3700, 101);
    app.on_tick();
    assert_eq!(app.display.present_count(), presents + 1);
    assert!(app.sleeping);
}

#[test]
fn powerd_screensaver_event_reasserts_keep_awake_only() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let screen_before = app.screen().clone();

    app.on_powerd_line("resuming");
    assert_eq!(app.power.screensaver_calls, vec![true]);
    assert_eq!(app.power.wake_count, 0);

    app.on_powerd_line("goingToScreenSaver");
    assert_eq!(app.power.screensaver_calls, vec![true, true]);
    assert_eq!(app.power.wake_count, 1);
    assert_eq!(app.power.suspend_count, 0);
    assert!(!app.sleeping);
    assert_eq!(*app.screen(), screen_before);
}

#[test]
fn runtime_never_calls_suspend() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    app.on_gesture(Gesture::Power);
    app.on_gesture(Gesture::Power);
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    app.check_idle_at(app.last_input + Duration::from_secs(3600));
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    app.on_tick();
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_is_set_at_start_and_never_cleared() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert_eq!(app.power.screensaver_calls, vec![true]);
    // Exit must not reset preventScreenSaver to 0 (AGENTS.md).
    app.on_gesture(Gesture::Tap { x: 550, y: 40 });
    assert_eq!(app.power.screensaver_calls, vec![true]);
    assert!(app.power.screensaver_blocked);
}

#[test]
fn keep_awake_off_leaves_powerd_alone() {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    let mut config = Config::default();
    config.power.keep_awake = false;
    let mut app = App::new(
        MockDisplay::new(600, 800),
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    app.start().unwrap();
    assert!(app.power.screensaver_calls.is_empty());
}

#[test]
fn keep_awake_failure_does_not_stop_start() {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    let power = MockPower {
        fail: true,
        ..MockPower::default()
    };
    let mut app = App::new(
        MockDisplay::new(600, 800),
        power,
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    app.start().unwrap();
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert_eq!(app.keep_awake_ok, Some(false));
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Keep-awake not confirmed. Tap Exit.")
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_readback_confirms() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert_eq!(app.keep_awake_ok, Some(true));
    assert!(app.power.readback_count >= 1);
    assert!(log_text(&app).contains("keep awake confirmed (preventScreenSaver 1)"));
    assert_eq!(library_message(&app), None);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_stops_confirming_later_and_toasts_on_library() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert_eq!(app.keep_awake_ok, Some(true));
    assert_eq!(library_message(&app), None);
    let presents = app.display.present_count();

    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(app.keep_awake_ok, Some(false));
    assert!(!app.pending_keep_awake, "shown at once on the Library");
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert_eq!(app.display.present_count(), presents + 1);
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_toast_waits_for_the_library_when_on_the_reader() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.open_book("long.txt");
    assert!(matches!(app.screen(), Screen::Reader { .. }));
    let presents = app.display.present_count();

    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(app.keep_awake_ok, Some(false));
    assert!(app.pending_keep_awake);
    assert_eq!(
        app.display.present_count(),
        presents,
        "no redraw on the reader"
    );

    app.return_to_library();
    assert!(!app.pending_keep_awake);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_loss_while_asleep_does_not_redraw_until_wake() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);
    let presents = app.display.present_count();

    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    app.on_tick();
    assert!(app.sleeping);
    assert!(app.pending_keep_awake);
    assert_eq!(
        app.display.present_count(),
        presents,
        "no redraw while asleep"
    );

    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(!app.sleeping);
    assert!(!app.pending_keep_awake);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert_eq!(app.display.present_count(), presents + 1);
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_loss_stays_pending_while_the_mac_has_the_drive() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));

    // Confirm again, then lose it while the drive is exported.
    app.power.readback_lies = false;
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app), None);
    plug_in(&mut app);
    app.power.readback_lies = true;
    app.keep_awake_tick_at(base + 3 * KEEP_AWAKE_EVERY);
    assert!(app.pending_keep_awake);
    assert_eq!(*app.screen(), Screen::Usb);

    unplug(&mut app);
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_recovery_clears_the_toast_and_pending_flag() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    let presents = app.display.present_count();

    app.power.readback_lies = false;
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(app.keep_awake_ok, Some(true));
    assert!(!app.pending_keep_awake);
    assert_eq!(library_message(&app), None);
    assert_eq!(app.display.present_count(), presents + 1);

    // A pending toast on another screen is dropped on recovery too.
    app.open_book("long.txt");
    app.power.readback_lies = true;
    app.keep_awake_tick_at(base + 3 * KEEP_AWAKE_EVERY);
    assert!(app.pending_keep_awake);
    app.power.readback_lies = false;
    app.keep_awake_tick_at(base + 4 * KEEP_AWAKE_EVERY);
    assert!(!app.pending_keep_awake);
    app.return_to_library();
    assert_eq!(library_message(&app), None);
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_readback_lie_warns_and_toasts() {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    let power = MockPower {
        readback_lies: true,
        ..MockPower::default()
    };
    let mut app = App::new(
        MockDisplay::new(600, 800),
        power,
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    app.start().unwrap();
    assert_eq!(app.keep_awake_ok, Some(false));
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Keep-awake not confirmed. Tap Exit.")
    );
    assert!(
        log_text(&app).contains("WARNING: keep awake NOT confirmed (start): read false"),
        "log was {}",
        log_text(&app)
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_reasserts_every_60s_even_asleep_and_exported() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);
    let calls = app.power.screensaver_calls.len();
    let reads = app.power.readback_count;
    let base = app.keep_awake_at.unwrap();

    app.keep_awake_tick_at(base + Duration::from_secs(59));
    assert_eq!(app.power.screensaver_calls.len(), calls, "too early");

    app.keep_awake_tick_at(base + Duration::from_secs(60));
    assert_eq!(app.power.screensaver_calls.len(), calls + 1);
    assert_eq!(app.power.readback_count, reads + 1);
    assert_eq!(app.power.screensaver_calls.last(), Some(&true));
    assert!(app.sleeping, "the re-assert must not wake the app");

    // The Mac has the drive: keep-awake still runs (lipc writes nothing to /mnt/us).
    app.usb.state = UsbState::Configured;
    app.on_tick();
    assert!(app.usb_exported);
    app.keep_awake_tick_at(base + Duration::from_secs(120));
    assert_eq!(app.power.screensaver_calls.len(), calls + 2);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_never_passes_false() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    app.on_powerd_line("goingToScreenSaver");
    app.reload_config();
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + Duration::from_secs(60));
    assert!(!app.power.screensaver_calls.is_empty());
    assert!(
        app.power.screensaver_calls.iter().all(|&on| on),
        "calls were {:?}",
        app.power.screensaver_calls
    );
}

#[test]
fn keep_awake_lost_twice_requests_exit_after_the_first_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();

    // First unconfirmed periodic check: toast only, Folio stays.
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));

    // Second in a row: leave for the stock UI (AGENTS.md).
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(app.exit_requested());
    assert!(
        log_text(&app).contains("keep awake lost twice: exiting to the stock UI"),
        "log was {}",
        log_text(&app)
    );
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_start_failure_counts_toward_the_exit() {
    let dir = tempdir().unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    let power = MockPower {
        readback_lies: true,
        ..MockPower::default()
    };
    let mut app = App::new(
        MockDisplay::new(600, 800),
        power,
        MockWifi::default(),
        MockUsb::default(),
        paths,
        Config::default(),
    );
    app.start().unwrap();
    assert!(!app.exit_requested(), "start alone is only the first check");
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(app.exit_requested(), "start + one periodic check is two");
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_recovery_resets_the_failure_count() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    app.power.readback_lies = true;
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    app.power.readback_lies = false;
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    app.power.readback_lies = true;
    app.keep_awake_tick_at(base + 3 * KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested(), "the confirmed check reset the count");
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_lost_twice_exits_even_while_soft_asleep() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);
    let presents = app.display.present_count();
    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(app.exit_requested());
    assert!(app.sleeping, "exit does not wake/redraw the sleep frame");
    assert_eq!(app.display.present_count(), presents);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_lost_twice_exits_even_while_the_mac_has_the_drive() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    plug_in(&mut app);
    assert!(app.usb_exported);
    app.power.readback_lies = true;
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(app.exit_requested());
    assert!(app.usb_exported);
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn battery_low_toasts_on_the_library_once_per_level() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.battery = Some(15);
    let presents = app.display.present_count();
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 15%. Charge soon.")
    );
    assert_eq!(app.display.present_count(), presents + 1);
    assert!(!app.exit_requested());

    // The same level again: the toast is already up, so no redraw.
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(app.display.present_count(), presents + 1);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_recovery_clears_the_low_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    app.power.battery = Some(12);
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );
    app.power.battery = Some(80);
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app), None);
    assert!(!app.exit_requested());
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_is_logged_only_when_the_5_percent_bucket_changes() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    let battery_lines = |app: &TestApp| log_text(app).matches("battery: ").count();

    app.power.battery = Some(97);
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(log_text(&app).contains("battery: 97%"));
    assert_eq!(battery_lines(&app), 1);
    assert_eq!(library_message(&app), None);

    // Same bucket (97 and 96 are both bucket 19): no new line.
    app.power.battery = Some(96);
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(battery_lines(&app), 1);

    app.power.battery = Some(94);
    app.keep_awake_tick_at(base + 3 * KEEP_AWAKE_EVERY);
    assert_eq!(battery_lines(&app), 2);
    assert!(!app.exit_requested());
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_critical_requests_exit_to_the_stock_ui() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    app.power.battery = Some(8);
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested(), "one critical reading is not enough");
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(app.exit_requested());
    assert!(
        log_text(&app).contains("battery critical: 8%: exiting to the stock UI"),
        "log was {}",
        log_text(&app)
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn single_spurious_critical_battery_reading_does_not_exit() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    app.power.battery = Some(0);
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    // A normal reading next resets the count.
    app.power.battery = Some(50);
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    // And a later single critical reading still does not exit.
    app.power.battery = Some(0);
    app.keep_awake_tick_at(base + 3 * KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_low_toast_waits_while_asleep_and_shows_on_wake() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);
    let presents = app.display.present_count();
    app.power.battery = Some(12);
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(app.sleeping);
    assert_eq!(
        app.pending_battery_toast.as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );
    assert_eq!(
        app.display.present_count(),
        presents,
        "no redraw while asleep"
    );

    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(!app.sleeping);
    assert_eq!(app.pending_battery_toast, None);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );
    assert_eq!(app.display.present_count(), presents + 1);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn dismissed_battery_toast_stays_dismissed_until_a_lower_bucket() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    app.power.battery = Some(15);
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 15%. Charge soon.")
    );

    // The user dismisses it with a tap; the next ticks at the same
    // level must not flash it again.
    assert!(app.clear_library_toast());
    let presents = app.display.present_count();
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app), None);
    assert_eq!(app.pending_battery_toast, None);
    assert_eq!(app.display.present_count(), presents);

    // A lower 5% bucket (14% is bucket 2, 15% is bucket 3) re-shows it.
    app.power.battery = Some(14);
    app.keep_awake_tick_at(base + 3 * KEEP_AWAKE_EVERY);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 14%. Charge soon.")
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_toast_never_replaces_the_keep_awake_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.open_book("long.txt");
    let base = app.keep_awake_at.unwrap();
    // Both toasts go pending while the reader is up.
    app.power.readback_lies = true;
    app.power.battery = Some(12);
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert!(app.pending_keep_awake);
    assert_eq!(
        app.pending_battery_toast.as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );

    // Safety first: keep-awake is shown, the battery toast stays pending.
    app.return_to_library();
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert!(!app.pending_keep_awake);
    assert_eq!(
        app.pending_battery_toast.as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_checks_run_even_with_keep_awake_disabled() {
    let (_dir, mut app) = setup();
    app.config.power.keep_awake = false;
    app.start().unwrap();
    assert!(
        app.power.screensaver_calls.is_empty(),
        "keep-awake stays off"
    );
    app.power.battery = Some(12);
    let base = Instant::now();
    app.keep_awake_tick_at(base);
    assert_eq!(app.power.battery_reads, 1);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );
    // Its own 60 s schedule: not due at +59 s, due at +60 s.
    app.keep_awake_tick_at(base + Duration::from_secs(59));
    assert_eq!(app.power.battery_reads, 1);
    app.keep_awake_tick_at(base + Duration::from_secs(60));
    assert_eq!(app.power.battery_reads, 2);
    assert!(
        app.power.screensaver_calls.is_empty(),
        "keep-awake still off"
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn battery_unverified_is_logged_once_and_ignored() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let base = app.keep_awake_at.unwrap();
    // MockPower.battery is None: like an unverified device fact.
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    assert_eq!(library_message(&app), None);
    assert_eq!(log_text(&app).matches("cannot read level").count(), 1);
    assert_eq!(app.power.battery_reads, 2);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn upload_then_soft_sleep_on_upload_then_wake_shows_the_toast_once() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "sleepy.txt", "a book uploaded before sleep");
    tick_until_upload_toast(&mut app);

    app.on_gesture(Gesture::Power); // soft sleep from the Upload screen
    assert!(app.sleeping);
    // do_sleep built the Library, consuming the pending toast into it.
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Uploaded sleepy.txt")
    );
    assert_eq!(app.pending_toast, None);

    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // wake
    assert!(!app.sleeping);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Uploaded sleepy.txt")
    );

    // Shown once: the next tap clears it and it never comes back.
    app.on_gesture(Gesture::Tap { x: 300, y: 750 });
    assert_eq!(library_message(&app), None);
    app.go_library(String::new(), 0, None, None);
    assert_eq!(library_message(&app), None);
}

#[test]
fn usb_eject_after_an_upload_shows_the_eject_message_not_the_stale_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "ejected.txt", "a book uploaded before the cable");
    tick_until_upload_toast(&mut app);

    plug_in(&mut app);
    assert_eq!(*app.screen(), Screen::Usb);
    unplug(&mut app);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("USB ejected. Library updated.")
    );
    assert_eq!(app.pending_toast, None, "the upload toast was dropped");

    // And it does not surface on the next Library visit either.
    app.go_library(String::new(), 0, None, None);
    assert_eq!(library_message(&app), None);
}

#[test]
fn wake_onto_the_library_consumes_the_pending_upload_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 }); // soft sleep
    assert!(app.sleeping);
    app.pending_toast = Some("Uploaded woke.txt".to_string());
    app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // wake
    assert!(!app.sleeping);
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded woke.txt"));
    assert_eq!(app.pending_toast, None);
}

#[test]
fn usb_plug_in_while_soft_asleep_wakes_to_the_usb_screen() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping);

    plug_in(&mut app);
    assert!(!app.sleeping, "plug-in wakes the device");
    assert_eq!(*app.screen(), Screen::Usb);
    assert_eq!(
        ui::USB_CONNECTED_TEXT,
        "USB connected. Eject on the Mac to continue."
    );
    assert_eq!(app.power.suspend_count, 0, "waking never suspends");
}

#[test]
fn usb_connected_refuses_uploads_and_stops_the_server() {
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

    plug_in(&mut app);
    assert!(app.upload.is_none());
    assert!(!app.wifi.enabled);
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the upload server is stopped while connected"
    );

    // The Upload button is no longer a way in while connected.
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    assert_eq!(*app.screen(), Screen::Usb);
    assert!(app.upload.is_none());
    assert!(!app.wifi.enabled, "Wi-Fi stays off");
}

#[test]
fn usb_connected_writes_nothing_and_idle_does_not_sleep() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    // Baselines on disk, made before the cable goes in.
    app.save_library();
    app.note("before the cable");
    let lib_before = file_bytes(&app.paths.library);
    let log_before = file_bytes(&app.paths.log);
    assert!(lib_before.is_some() && log_before.is_some());

    plug_in(&mut app);
    // A change that would normally be saved, then every write path called directly.
    app.lib.record_open("short.txt");
    app.save_library();
    app.save_position();
    app.scan_books();
    app.note("note while connected");
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    app.last_input = Instant::now() - Duration::from_secs(3600);
    app.on_tick();
    app.check_idle_at(Instant::now());

    assert!(
        !app.sleeping,
        "the idle timer does not sleep while connected"
    );
    assert_eq!(*app.screen(), Screen::Usb);
    assert_eq!(
        file_bytes(&app.paths.library),
        lib_before,
        "library.json untouched"
    );
    assert_eq!(file_bytes(&app.paths.log), log_before, "log.txt untouched");
}

#[test]
fn usb_connected_power_press_and_taps_do_not_sleep_or_navigate() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    plug_in(&mut app);

    app.on_gesture(Gesture::Power);
    assert!(!app.sleeping);
    assert_eq!(app.power.suspend_count, 0);

    // A tap on a book row does not open it.
    let g = tap_row(&app, "long.txt");
    app.on_gesture(g);
    assert_eq!(*app.screen(), Screen::Usb);
    assert!(app.reader.is_none());
}

#[test]
fn usb_eject_rescans_books_applies_config_and_returns_to_library() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    plug_in(&mut app);

    // The Mac copies a book and edits config.toml while the drive is exported.
    fs::write(app.paths.books.join("from-mac.txt"), words(50)).unwrap();
    fs::write(&app.paths.config, "[reader]\nsize = 30\nmargins = 60\n").unwrap();
    assert_eq!(*app.screen(), Screen::Usb);
    assert_eq!(app.settings.size_px, FONT_STEPS[DEFAULT_FONT_STEP]);

    unplug(&mut app);
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(app.listing.iter().any(|i| i.rel() == "from-mac.txt"));
    assert!(app.lib.books.contains_key("from-mac.txt"));
    assert_eq!(app.settings.size_px, 30.0, "config size applied");
    assert_eq!(app.settings.margin_px, 60, "config margins applied");
    assert_eq!(
        library_message(&app).as_deref(),
        Some("USB ejected. Library updated.")
    );
    let saved = fs::read_to_string(&app.paths.library).unwrap();
    assert!(saved.contains("from-mac.txt"), "library saved after eject");
}

#[test]
fn usb_eject_leaves_the_upload_server_off_and_uploads_work_again() {
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    plug_in(&mut app);
    unplug(&mut app);

    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(app.upload.is_none());
    assert!(!app.wifi.enabled);

    // Opening the Upload screen again starts the server.
    app.on_gesture(Gesture::Tap { x: 450, y: 40 });
    assert_eq!(*app.screen(), Screen::Upload);
    assert!(app.upload.is_some());
    assert!(app.wifi.enabled);
}

#[test]
fn usb_log_lines_are_held_while_connected_and_written_on_eject() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.note("before the cable");
    plug_in(&mut app);
    app.note("while connected");

    let log = fs::read_to_string(&app.paths.log).unwrap();
    assert!(!log.contains("while connected"));

    unplug(&mut app);
    let log = fs::read_to_string(&app.paths.log).unwrap();
    assert!(log.contains("before the cable"));
    assert!(
        log.contains("while connected"),
        "held lines are written on eject"
    );
}

#[test]
fn usb_connected_at_start_writes_nothing_until_eject() {
    let (_dir, mut app) = setup();
    app.usb.state = UsbState::Configured;
    app.start().unwrap();
    assert_eq!(*app.screen(), Screen::Usb);
    assert!(!app.paths.log.exists());
    assert!(!app.paths.library.exists());
    assert!(!app.paths.tmp.exists(), "folder setup waits for eject");

    unplug(&mut app);
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(app.paths.tmp.exists());
    assert!(app.paths.library.exists());
}

#[test]
fn usb_state_that_cannot_be_read_never_blocks_the_device() {
    let (_dir, mut app) = setup();
    app.usb.fail = true;
    app.start().unwrap();
    app.on_tick();
    app.on_tick();
    assert!(matches!(app.screen(), Screen::Library { .. }));

    app.on_gesture(Gesture::Tap { x: 10, y: 10 });
    assert!(app.sleeping, "soft sleep still works");
    let log = fs::read_to_string(&app.paths.log).unwrap();
    assert_eq!(log.matches("USB state unknown").count(), 1, "logged once");
}

#[test]
fn unclear_usb_reads_while_exported_do_not_eject() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    plug_in(&mut app);
    assert_eq!(*app.screen(), Screen::Usb);
    // An eject rewrites the library, so a rewrite here would show as a file.
    let _ = fs::remove_file(&app.paths.library);

    for _ in 0..3 {
        app.usb.state = UsbState::Unknown;
        app.on_tick();
    }
    app.usb.fail = true;
    for _ in 0..3 {
        app.on_tick();
    }
    app.usb.fail = false;

    assert!(app.usb_exported, "the Mac still has the drive");
    assert_eq!(*app.screen(), Screen::Usb);
    assert!(
        !app.paths.library.exists(),
        "nothing is written while exported"
    );

    unplug(&mut app);
    assert!(matches!(app.screen(), Screen::Library { .. }));
    assert!(app.paths.library.exists(), "eject writes the library");
}

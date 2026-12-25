//! Tests for soft sleep, wake, idle, keep-awake, battery, resume detection and USB drive mode.

use super::audit::pinch;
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

    touch_blank(&mut app);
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
fn soft_sleep_on_upload_wakes_to_home_with_wifi_off() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    assert_eq!(*app.screen(), Screen::Upload);
    soft_sleep(&mut app);
    assert!(!app.wifi.enabled, "Wi-Fi off while asleep");
    assert!(app.upload.is_none());
    wake(&mut app);
    assert!(!app.sleeping);
    assert_eq!(*app.screen(), Screen::Home);
    assert!(!app.wifi.enabled);
}

#[test]
fn soft_sleep_in_the_reader_wakes_to_the_same_page() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    for _ in 0..2 {
        app.on_gesture(Gesture::Tap { x: 550, y: 400 });
    }
    let page = app.reader.as_ref().unwrap().page;
    soft_sleep(&mut app);
    wake(&mut app);
    assert!(!app.sleeping);
    assert_eq!(*app.screen(), Screen::Reader);
    let r = app.reader.as_ref().unwrap();
    assert_eq!(r.rel, "long.txt");
    assert_eq!(r.page, page);
}

#[test]
fn idle_sleep_is_soft_and_the_next_tap_only_wakes() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);
    assert_eq!(app.power.suspend_count, 0, "sleep must not suspend");

    // The waking tap is consumed: Home and the book list are untouched.
    wake(&mut app);
    assert!(!app.sleeping);
    assert_eq!(*app.screen(), Screen::Home);
    assert!(app.reader.is_none());
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn wake_redraws_the_previous_screen_with_full_refresh() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let before = app.display.last_frame().to_vec();

    soft_sleep(&mut app);
    assert_ne!(app.display.last_frame(), &before[..], "sleep frame is up");

    wake(&mut app);
    assert_eq!(
        app.display.last_frame(),
        &before[..],
        "previous screen is back"
    );
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
}

#[test]
fn power_press_is_logged_and_never_sleeps() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let outcome = app.on_gesture(Gesture::Power);
    assert_eq!(outcome, Outcome::Continue);
    assert!(!app.sleeping, "the Power button does not sleep");
    assert_eq!(app.power.suspend_count, 0);
    assert!(
        log_text(&app).contains("power button"),
        "the press is logged: {}",
        log_text(&app)
    );
}

#[test]
fn power_press_does_not_wake_a_soft_sleep() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);

    let outcome = app.on_gesture(Gesture::Power);
    assert_eq!(outcome, Outcome::Continue);
    assert!(app.sleeping, "only a tap wakes");
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn power_press_never_exits() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    for _ in 0..3 {
        assert_eq!(app.on_gesture(Gesture::Power), Outcome::Continue);
    }
    soft_sleep(&mut app);
    for _ in 0..3 {
        assert_eq!(app.on_gesture(Gesture::Power), Outcome::Continue);
    }
    assert!(app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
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
    soft_sleep(&mut app);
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
    soft_sleep(&mut app);
    assert!(app.sleeping);
    assert_eq!(app.power.suspend_count, 0);
    wake(&mut app);
    assert!(!app.sleeping);
}

#[test]
fn idle_sleep_on_upload_stops_wifi_and_saves_library() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    assert!(app.wifi.enabled);
    assert!(app.upload.is_some());
    let _ = fs::remove_file(&app.paths.library);

    soft_sleep(&mut app);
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
    soft_sleep(&mut app);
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
    soft_sleep(&mut app);
    app.on_gesture(Gesture::Power);
    app.on_gesture(Gesture::Power);
    wake(&mut app);
    app.check_idle_at(app.last_input + Duration::from_secs(3600));
    wake(&mut app);
    app.on_tick();
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_is_set_at_start_and_never_cleared() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    assert_eq!(app.power.screensaver_calls, vec![true]);
    // Exit must not reset preventScreenSaver to 0 (AGENTS.md).
    exit_from_menu(&mut app);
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
    assert!(matches!(app.screen(), Screen::Home));
    assert_eq!(app.keep_awake_ok, Some(false));
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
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
    assert!(matches!(app.screen(), Screen::Reader));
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

    return_home(&mut app);
    assert!(!app.pending_keep_awake);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert_eq!(app.power.suspend_count, 0);
    assert!(app.power.screensaver_calls.iter().all(|&on| on));
}

#[test]
fn keep_awake_loss_while_asleep_does_not_redraw_until_wake() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);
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

    wake(&mut app);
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
    assert!(matches!(app.screen(), Screen::Home));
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
    return_home(&mut app);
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
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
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
    soft_sleep(&mut app);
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
    soft_sleep(&mut app);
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
    soft_sleep(&mut app);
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
    soft_sleep(&mut app);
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

    wake(&mut app);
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
    assert!(clear_library_toast(&mut app));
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
    return_home(&mut app);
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
    // Start-up read the level once already.
    let reads = app.power.battery_reads;
    app.keep_awake_tick_at(base);
    assert_eq!(app.power.battery_reads, reads + 1);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Battery low: 12%. Charge soon.")
    );
    // Its own 60 s schedule: not due at +59 s, due at +60 s.
    app.keep_awake_tick_at(base + Duration::from_secs(59));
    assert_eq!(app.power.battery_reads, reads + 1);
    app.keep_awake_tick_at(base + Duration::from_secs(60));
    assert_eq!(app.power.battery_reads, reads + 2);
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
    let reads = app.power.battery_reads;
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    app.keep_awake_tick_at(base + 2 * KEEP_AWAKE_EVERY);
    assert!(!app.exit_requested());
    assert_eq!(library_message(&app), None);
    assert_eq!(log_text(&app).matches("cannot read level").count(), 1);
    assert_eq!(app.power.battery_reads, reads + 2);
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn upload_then_soft_sleep_on_upload_then_wake_shows_the_toast_once() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let port = open_upload(&mut app);
    post_txt(port, "sleepy.txt", "a book uploaded before sleep");
    tick_until_upload_toast(&mut app);

    soft_sleep(&mut app);
    // do_sleep built Home, consuming the pending toast into it.
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Uploaded sleepy.txt")
    );
    assert_eq!(app.pending_toast, None);

    wake(&mut app);
    assert!(!app.sleeping);
    assert_eq!(
        library_message(&app).as_deref(),
        Some("Uploaded sleepy.txt")
    );

    // Shown once: the next tap clears it and it never comes back.
    touch_blank(&mut app);
    assert_eq!(library_message(&app), None);
    show_home(&mut app);
    assert_eq!(library_message(&app), None);
}

#[test]
fn usb_eject_after_an_upload_shows_the_eject_message_not_the_stale_toast() {
    let _server = server_lock();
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
    show_home(&mut app);
    assert_eq!(library_message(&app), None);
}

#[test]
fn wake_onto_the_library_consumes_the_pending_upload_toast() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app); // soft sleep
    assert!(app.sleeping);
    app.pending_toast = Some("Uploaded woke.txt".to_string());
    wake(&mut app);
    assert!(!app.sleeping);
    assert_eq!(library_message(&app).as_deref(), Some("Uploaded woke.txt"));
    assert_eq!(app.pending_toast, None);
}

#[test]
fn usb_connect_clears_the_touch_that_woke_the_device() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);
    // A pinch wakes the device and leaves its rest of the touch to be ignored.
    pinch(&mut app, 2000, false, 300, 400);
    assert!(app.woken_touch.is_some(), "the wake is remembered");
    plug_in(&mut app);
    assert_eq!(*app.screen(), Screen::Usb);
    assert!(app.woken_touch.is_none(), "the Mac's connect forgets it");
}

#[test]
fn usb_plug_in_while_soft_asleep_wakes_to_the_usb_screen() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);
    assert!(app.sleeping);

    plug_in(&mut app);
    assert!(!app.sleeping, "plug-in wakes the device");
    assert_eq!(*app.screen(), Screen::Usb);
    assert_eq!(app.power.suspend_count, 0, "waking never suspends");
}

#[test]
fn usb_connected_refuses_uploads_and_stops_the_server() {
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    let url = match &app.upload_state {
        UploadState::Ready { url, .. } => url.clone(),
        _ => panic!("expected Ready"),
    };
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();

    plug_in(&mut app);
    assert!(app.upload.is_none());
    assert!(!app.wifi.enabled);
    // The port is free now, so the server of another test may get it for a
    // moment, or on Linux the socket may connect to itself. A server that was
    // not stopped answers on and on.
    let stopped = (0..50).any(
        |_| match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Err(_) => true,
            Ok(s) if s.local_addr().ok() == s.peer_addr().ok() => true,
            Ok(_) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
                false
            }
        },
    );
    assert!(stopped, "the upload server is stopped while connected");

    // The Wi-Fi button is not offered while connected, so it cannot start a server.
    assert!(!on_screen(&app, &Action::Wifi));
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

    // A tap where a book row would be does not open a book.
    app.on_gesture(Gesture::Tap { x: 300, y: 300 });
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
    assert!(matches!(app.screen(), Screen::Home));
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
    let _server = server_lock();
    let (_dir, mut app) = setup();
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.start().unwrap();
    tap_action(&mut app, &Action::Wifi);
    plug_in(&mut app);
    unplug(&mut app);

    assert!(matches!(app.screen(), Screen::Home));
    assert!(app.upload.is_none());
    assert!(!app.wifi.enabled);

    // Opening the Upload screen again starts the server.
    tap_action(&mut app, &Action::Wifi);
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
    assert!(matches!(app.screen(), Screen::Home));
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
    assert!(matches!(app.screen(), Screen::Home));

    soft_sleep(&mut app);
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
    assert!(matches!(app.screen(), Screen::Home));
    assert!(app.paths.library.exists(), "eject writes the library");
}

// ----- Sleep from the menus, and what wakes it (H1, DESIGN §7.9) -----

#[test]
fn the_sleep_button_in_the_menu_sheet_really_sleeps() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::Sleep);
    assert!(app.sleeping, "Sleep in the Menu sheet sleeps");
    assert!(app.sheet.is_none(), "no sheet is left behind");
    assert_eq!(app.power.suspend_count, 0, "a soft sleep never suspends");
}

#[test]
fn the_moon_in_the_reading_menu_really_sleeps_and_wakes_to_the_same_page() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    app.on_gesture(next());
    let page = app.reader.as_ref().unwrap().page;
    open_menu(&mut app);
    tap_action(&mut app, &Action::Sleep);
    assert!(app.sleeping, "the moon sleeps");
    assert!(!app.menu, "the reading menu closes");
    assert_eq!(app.power.suspend_count, 0);
    wake(&mut app);
    assert!(!app.sleeping);
    assert_eq!(*app.screen(), Screen::Reader);
    assert_eq!(app.reader.as_ref().unwrap().page, page);
}

#[test]
fn every_touch_gesture_wakes_a_soft_sleep() {
    let gestures = [
        Gesture::Tap { x: 300, y: 400 },
        Gesture::LongPress { x: 300, y: 400 },
        Gesture::LongHold { x: 300, y: 400 },
        Gesture::Swipe {
            x: 300,
            y: 400,
            dx: 90,
            dy: 0,
        },
        Gesture::PinchMove {
            ratio: 1400,
            cx: 300,
            cy: 400,
        },
        Gesture::PinchEnd {
            ratio: 1400,
            cx: 300,
            cy: 400,
        },
    ];
    for g in gestures {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        soft_sleep(&mut app);
        app.on_gesture(g);
        assert!(!app.sleeping, "{g:?} wakes");
        assert_eq!(app.power.suspend_count, 0);
    }
}

#[test]
fn release_and_the_power_button_do_not_wake_a_soft_sleep() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);
    app.on_gesture(Gesture::Release);
    assert!(app.sleeping, "a release does not wake");
    app.on_gesture(Gesture::Power);
    assert!(app.sleeping, "the power button does not wake");
}

#[test]
fn the_wake_gesture_does_nothing_else() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    // A long press where the Turn button is: awake, it would show its bubble
    // and not turn the screen. Asleep, it only wakes.
    let Some(press) = app.tap_action(&Action::Turn) else {
        panic!("Turn is on screen")
    };
    let Gesture::Tap { x, y } = press else {
        panic!()
    };
    let orientation = app.orientation();
    soft_sleep(&mut app);
    app.on_gesture(Gesture::LongPress { x, y });
    assert!(!app.sleeping);
    assert_eq!(app.orientation(), orientation, "Turn did not run");
    assert!(app.sheet.is_none());
    assert!(app.bubble.is_none(), "no bubble from the wake");
    assert!(!app.finger_down, "no press is held by the wake");
}

#[test]
fn no_clock_redraw_while_asleep() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    soft_sleep(&mut app);
    let presents = app.display.present_count();
    app.last_minute = Some(0);
    app.on_tick();
    app.on_tick();
    assert_eq!(app.display.present_count(), presents, "no redraw asleep");
}

#[test]
fn battery_exit_still_works_with_the_kids_lock_on() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::KidsOn);
    tap_action(&mut app, &Action::KidsOk);
    assert!(app.kids);
    app.power.battery = Some(5);
    let base = Instant::now() + Duration::from_secs(100);
    app.keep_awake_tick_at(base);
    assert!(!app.exit_requested(), "one reading does not exit");
    app.keep_awake_tick_at(base + Duration::from_secs(61));
    assert!(
        app.exit_requested(),
        "a critical battery exits under the lock"
    );
    assert_eq!(app.power.suspend_count, 0);
}

#[test]
fn keep_awake_loss_under_the_kids_lock_switches_the_lock_off_with_a_log_line() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    tap_action(&mut app, &Action::KidsOn);
    tap_action(&mut app, &Action::KidsOk);
    app.power.readback_lies = true;
    let base = app.keep_awake_at.unwrap();
    app.keep_awake_tick_at(base + KEEP_AWAKE_EVERY);
    assert_eq!(library_message(&app).as_deref(), Some(KEEP_AWAKE_TOAST));
    assert!(!app.kids, "the Menu it names is needed: the lock goes off");
    assert!(log_text(&app).contains("Kids lock off: keep-awake not confirmed"));
    assert!(on_screen(&app, &Action::Menu));
}

#[test]
fn the_safety_toasts_are_never_cut_in_either_orientation() {
    use folio_layout::Face;
    use folio_layout::Fonts;
    let mut fonts = Fonts::new();
    // Portrait: the band is 576 px wide and two lines; landscape: 210 px and four.
    for msg in [KEEP_AWAKE_TOAST, "Battery low: 15%. Charge soon."] {
        for (w, lines) in [(576.0, 2), (210.0, 4)] {
            let got = crate::kit::widgets::wrap(&mut fonts, Face::SansBold, 24.0, msg, w, lines);
            assert!(
                got.iter().all(|l| !l.ends_with('…')),
                "{msg:?} is cut at {w} px: {got:?}"
            );
        }
    }
}

// ----- The name bubble and the press state (M3) -----

#[test]
fn a_release_clears_the_name_bubble() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    long_press_action(&mut app, &Action::Turn);
    assert_eq!(app.bubble.as_deref(), Some("Turn sideways"));
    let presents = app.display.present_count();
    app.on_gesture(Gesture::Release);
    assert!(app.bubble.is_none());
    assert!(!app.finger_down);
    assert_eq!(
        app.display.present_count(),
        presents + 1,
        "redrawn without it"
    );
}

#[test]
fn a_pinch_end_on_home_leaves_no_bubble_and_no_press() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    long_press_action(&mut app, &Action::Menu);
    assert!(app.bubble.is_some());
    app.on_gesture(Gesture::PinchEnd {
        ratio: 1000,
        cx: 300,
        cy: 400,
    });
    assert!(app.bubble.is_none());
    assert!(!app.finger_down);
    app.on_gesture(Gesture::PinchEnd {
        ratio: 1400,
        cx: 300,
        cy: 400,
    });
    assert!(app.bubble.is_none() && !app.finger_down);
}

#[test]
fn a_tap_swipe_or_long_press_clears_a_stuck_bubble_and_press() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let (bx, by) = blank_point(&app);
    let gestures = [
        Gesture::Tap { x: bx, y: by },
        Gesture::Swipe {
            x: bx,
            y: by,
            dx: 1,
            dy: 0,
        },
        Gesture::LongPress { x: bx, y: by },
    ];
    for g in gestures {
        app.bubble = Some("Stuck".to_string());
        app.finger_down = true;
        app.on_gesture(g);
        if matches!(g, Gesture::LongPress { .. }) {
            // The new long press starts its own press; the old bubble is gone.
            assert_ne!(app.bubble.as_deref(), Some("Stuck"), "{g:?}");
        } else {
            assert!(app.bubble.is_none(), "{g:?} clears the bubble");
            assert!(!app.finger_down, "{g:?} ends the press");
        }
    }
}

#[test]
fn sleep_and_wake_clear_the_bubble_and_the_press() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    long_press_action(&mut app, &Action::Turn);
    soft_sleep(&mut app);
    assert!(
        app.bubble.is_none() && !app.finger_down,
        "sleep clears them"
    );
    app.bubble = Some("Stuck".to_string());
    app.finger_down = true;
    wake(&mut app);
    assert!(app.bubble.is_none() && !app.finger_down, "wake clears them");
}

#[test]
fn a_second_finger_cancelling_a_press_leaves_no_bubble_behind() {
    use folio_hal::gesture::{GestureRecognizer, TouchKind, TouchSample};
    let (_dir, mut app) = setup();
    app.start().unwrap();
    let Some(Gesture::Tap { x, y }) = app.tap_action(&Action::Turn) else {
        panic!("Turn is on screen")
    };
    let s = |t: u64, finger: u8, kind: TouchKind| TouchSample {
        t_ms: t,
        finger,
        kind,
    };
    // Finger 0 holds Turn: its LongPress fires at 600 ms (the bubble). At 700 ms
    // finger 1 lands, which cancels that press: the recogniser sends a Release.
    let xs = [
        s(0, 0, TouchKind::Down { x, y }),
        s(700, 1, TouchKind::Down { x: 500, y: 700 }),
        s(900, 1, TouchKind::Up),
        s(950, 0, TouchKind::Up),
    ];
    let mut r = GestureRecognizer::default();
    let mut got = Vec::new();
    for x in &xs {
        while let Some(g) = r.poll(x.t_ms) {
            got.push(g);
            app.on_gesture(g);
        }
        if let Some(g) = r.feed(*x) {
            got.push(g);
            app.on_gesture(g);
        }
    }
    assert!(
        got.iter().any(|g| matches!(g, Gesture::LongPress { .. })),
        "the long press fired: {got:?}"
    );
    assert!(
        got.iter().any(|g| matches!(g, Gesture::Release)),
        "the cancelled press sends a Release: {got:?}"
    );
    assert!(app.bubble.is_none(), "the cancelled press leaves no bubble");
    assert!(!app.finger_down);
}

// ----- USB connect and the USB screen (L5) -----

#[test]
fn usb_connect_clears_the_sheet_menu_bubble_pick_mode_and_tip() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_tile(&mut app, "long.txt");
    open_menu(&mut app);
    app.tip = true;
    app.sheet = Some(Sheet::Letters);
    app.bubble = Some("Menu".to_string());
    app.finger_down = true;
    app.pick = true;
    plug_in(&mut app);
    assert_eq!(*app.screen(), Screen::Usb);
    assert!(app.sheet.is_none());
    assert!(!app.menu);
    assert!(app.bubble.is_none());
    assert!(!app.finger_down);
    assert!(!app.pick);
    assert!(!app.tip);
}

#[test]
fn usb_connect_with_a_sheet_and_the_menu_open_on_home_clears_them() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    tap_action(&mut app, &Action::Menu);
    app.bubble = Some("Wi-Fi".to_string());
    plug_in(&mut app);
    assert!(app.sheet.is_none());
    assert!(app.bubble.is_none());
    assert_eq!(*app.screen(), Screen::Usb);
}

#[test]
fn a_tap_on_the_usb_screen_redraws_it() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    plug_in(&mut app);
    let presents = app.display.present_count();
    app.on_gesture(Gesture::Tap { x: 300, y: 300 });
    assert_eq!(
        app.display.present_count(),
        presents + 1,
        "the tap draws the screen"
    );
    assert_eq!(*app.screen(), Screen::Usb);
}

// ----- Real sleep: the one guarded suspend path (AGENTS.md) -----

use folio_hal::mock::MockSuspend;
use folio_hal::suspend::{NoSuspend, RealSuspend, SysfsSuspend};
use std::rc::Rc;

/// A `MockSuspend` behind shared ownership, so a test can script and
/// inspect it while the app owns the trait object.
/// (sync counter, its value when `suspend_mem` was called).
type SyncProbe = (Rc<Cell<u32>>, Rc<Cell<i64>>);

struct SharedSuspend(
    Rc<std::cell::RefCell<MockSuspend>>,
    /// (sync counter, value it held when `suspend_mem` was called):
    /// the order test's proof that the sync landed before the write.
    Option<SyncProbe>,
);

type SharedMock = Rc<std::cell::RefCell<MockSuspend>>;
type SpoilGuard = Box<dyn Fn(&mut TestApp, &SharedMock)>;

impl RealSuspend for SharedSuspend {
    fn mem_available(&mut self) -> Result<bool, HalError> {
        self.0.borrow_mut().mem_available()
    }
    fn pmic_wakeup_enabled(&mut self) -> Result<bool, HalError> {
        self.0.borrow_mut().pmic_wakeup_enabled()
    }
    fn external_power(&mut self) -> Result<bool, HalError> {
        self.0.borrow_mut().external_power()
    }
    fn pmic_interrupt_count(&mut self) -> Result<u64, HalError> {
        self.0.borrow_mut().pmic_interrupt_count()
    }
    fn suspend_mem(&mut self) -> Result<(), HalError> {
        if let Some((counter, at_write)) = &self.1 {
            at_write.set(i64::from(counter.get()));
        }
        self.0.borrow_mut().suspend_mem()
    }
}

/// A sleeper that does not wait: the settle poll counts the sleeps it
/// asks for, so tests walk the whole window instantly.
fn no_sleep(_: Duration) {}

/// The kernel release the fake pass notes are written for.
const TEST_KERNEL: &str = "6.8.0-folio-test";

fn valid_note() -> String {
    format!("v1 usb 42 {TEST_KERNEL} 2026-12-23\n")
}

fn valid_note_with_elapsed(elapsed: u32) -> String {
    format!("v1 usb {elapsed} {TEST_KERNEL} 2026-12-23\n")
}

/// Writes a pass note and a fake osrelease naming `TEST_KERNEL`, so the
/// lock validates. Generic over the display/power stand-ins.
fn unlock_app<D: Display, P: Power, W: Wifi, U: Usb>(app: &mut App<D, P, W, U>) {
    unlock_app_with_note(app, Some(&valid_note()));
}

fn unlock_app_with_note<D: Display, P: Power, W: Wifi, U: Usb>(
    app: &mut App<D, P, W, U>,
    note: Option<&str>,
) {
    if let Some(parent) = app.paths.charger_wake_note.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    if let Some(content) = note {
        fs::write(&app.paths.charger_wake_note, content).unwrap();
    }
    let osrelease = app.paths.root.join("osrelease-fake");
    fs::write(&osrelease, format!("{TEST_KERNEL}\n")).unwrap();
    app.set_osrelease_path(osrelease);
}

/// A started app in soft sleep with real sleep on, a valid pass note,
/// and a scripted suspend mock.
fn real_sleep_app(mock: MockSuspend) -> (TempDir, TestApp, Rc<std::cell::RefCell<MockSuspend>>) {
    real_sleep_app_with_note(mock, Some(&valid_note()))
}

/// As `real_sleep_app`, with the given note content (`None`: no note).
fn real_sleep_app_with_note(
    mock: MockSuspend,
    note: Option<&str>,
) -> (TempDir, TestApp, Rc<std::cell::RefCell<MockSuspend>>) {
    let (_dir, mut app) = setup();
    let dir = _dir;
    app.config.power.real_sleep = true;
    app.poll_sleep = no_sleep;
    app.charger_settle_step = Duration::from_secs(1);
    let shared = Rc::new(std::cell::RefCell::new(mock));
    app.set_real_suspend(Box::new(SharedSuspend(shared.clone(), None)));
    unlock_app_with_note(&mut app, note);
    app.start().unwrap();
    soft_sleep(&mut app);
    assert!(app.sleeping);
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    (dir, app, shared)
}

fn suspend_count(shared: &Rc<std::cell::RefCell<MockSuspend>>) -> u32 {
    shared.borrow().suspend_count
}

#[test]
fn real_sleep_off_in_config_means_no_suspend_writes_even_with_a_valid_note() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    app.config.power.real_sleep = false;
    assert!(app.sleeping);
    app.last_input = Instant::now() - Duration::from_secs(3600);
    app.real_sleep_tick_at(Instant::now());
    app.on_tick();
    assert_eq!(suspend_count(&shared), 0, "config off: zero suspends");
    assert_eq!(app.power.suspend_count, 0, "lipc suspend stays unused");
    assert!(app.sleeping);
}

#[test]
fn every_real_sleep_guard_on_its_own_blocks_the_suspend() {
    // Each case runs on a fresh app: soft-asleep, 31 minutes idle, real
    // sleep on, and exactly one guard failing.
    let cases: Vec<(&str, SpoilGuard)> = vec![
        (
            "external power present",
            Box::new(|_, m: &Rc<std::cell::RefCell<MockSuspend>>| {
                m.borrow_mut().external_power_present = true;
            }),
        ),
        (
            "pmic wakeup disabled",
            Box::new(|_, m: &Rc<std::cell::RefCell<MockSuspend>>| {
                m.borrow_mut().pmic_enabled = false;
            }),
        ),
        (
            "mem not listed",
            Box::new(|_, m: &Rc<std::cell::RefCell<MockSuspend>>| {
                m.borrow_mut().mem_available = false;
            }),
        ),
        (
            "suspend read fails",
            Box::new(|_, m: &Rc<std::cell::RefCell<MockSuspend>>| {
                m.borrow_mut().read_fail = true;
            }),
        ),
        (
            "keep awake reads 0",
            Box::new(|app: &mut TestApp, _| {
                app.power.readback_lies = true;
            }),
        ),
        (
            "finger down (touch layer)",
            Box::new(|app: &mut TestApp, _| {
                app.set_touching(true);
            }),
        ),
        (
            "finger down (press)",
            Box::new(|app: &mut TestApp, _| {
                app.finger_down = true;
            }),
        ),
    ];
    for (name, spoil) in cases {
        let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
        spoil(&mut app, &shared);
        app.real_sleep_tick_at(Instant::now());
        assert_eq!(suspend_count(&shared), 0, "{name}: no suspend write");
        assert!(app.sleeping, "{name}: stays in soft sleep");
        assert!(
            log_text(&app).contains("real sleep blocked"),
            "{name}: the block is logged:\n{}",
            log_text(&app)
        );
    }
}

#[test]
fn real_sleep_needs_soft_sleep_upload_off_drive_home_and_30_minutes() {
    // Not soft-asleep yet.
    let (dir, mut app) = setup();
    app.config.power.real_sleep = true;
    let shared = Rc::new(std::cell::RefCell::new(MockSuspend::guards_pass()));
    app.set_real_suspend(Box::new(SharedSuspend(shared.clone(), None)));
    app.start().unwrap();
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "awake: no suspend");
    assert!(shared.borrow().events.is_empty(), "awake: guards not read");
    drop(dir);

    // Only 20 minutes idle: soft-asleep, but the 30 minutes are not up,
    // and the guards are not even read.
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    app.last_input = Instant::now() - Duration::from_secs(20 * 60);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0);
    assert_eq!(
        shared.borrow().events,
        vec!["external_power"],
        "idle < 30 min: the tracking read only, guards not read"
    );

    // The drive is exported.
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    plug_in(&mut app);
    assert!(app.usb_exported);
    app.sleeping = true;
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "drive exported: no suspend");
}

#[test]
fn real_sleep_blocked_while_the_upload_server_runs() {
    let _server = server_lock();
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    // Soft sleep stopped the server; bring it back by hand to prove the
    // guard itself (not the soft-sleep transition) blocks.
    app.upload_addr = "127.0.0.1:0".to_string();
    app.wifi_iface = "lo0".to_string();
    app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
    app.sleeping = false;
    show_home(&mut app);
    tap_action(&mut app, &Action::Wifi);
    assert!(app.upload.is_some());
    app.sleeping = true;
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "upload running: no suspend");
    assert!(
        log_text(&app).contains("real sleep blocked (upload running)"),
        "log was {}",
        log_text(&app)
    );
}

#[test]
fn a_failed_guard_read_logs_once_and_rechecks_at_the_slow_rate() {
    let mut mock = MockSuspend::guards_pass();
    mock.read_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    let t0 = Instant::now();
    app.real_sleep_tick_at(t0);
    assert_eq!(suspend_count(&shared), 0);
    let events = shared.borrow().events.len();
    // Too soon: the slow re-check has not come due, guards unread;
    // only the plug/unplug tracking read runs.
    app.real_sleep_tick_at(t0 + Duration::from_secs(30));
    assert_eq!(
        shared.borrow().events.len(),
        events + 1,
        "tracking read only"
    );
    // Due again: read again, but the same reason is not logged twice.
    app.real_sleep_tick_at(t0 + Duration::from_secs(61));
    assert!(shared.borrow().events.len() > events);
    let log = log_text(&app);
    assert_eq!(
        log.matches("real sleep blocked (external power unreadable)")
            .count(),
        1,
        "logged once:\n{log}"
    );
}

#[test]
fn real_sleep_order_is_save_frame_wait_recheck_write_then_charger_wake() {
    let fail = Rc::new(Cell::new(false));
    let (_dir, mut app, seen) = wait_watch_app(fail);
    app.config.power.real_sleep = true;
    let mut mock = MockSuspend::guards_pass();
    mock.wake_with_power = true;
    let shared = Rc::new(std::cell::RefCell::new(mock));
    // The suspend write snapshots the app's sync counter: proof the
    // flush+sync ran before the write, not just during the attempt.
    let sync_at_write = Rc::new(Cell::new(-1i64));
    app.set_real_suspend(Box::new(SharedSuspend(
        shared.clone(),
        Some((app.sync_count.clone(), sync_at_write.clone())),
    )));
    unlock_app(&mut app);
    app.start().unwrap();
    app.open_book("long.txt");
    app.on_gesture(next());
    let page = app.reader.as_ref().unwrap().page;
    app.do_sleep();
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    // The attempt must save again: take the file away first.
    let _ = fs::remove_file(&app.paths.library);
    let presents_before = app.display.present_count();
    let waits_before = seen.borrow().len();
    let keep_awake_calls = app.power.screensaver_calls.len();
    app.wifi.enabled = true;
    assert_eq!(app.sync_count.get(), 0, "no sync yet");

    app.real_sleep_tick_at(Instant::now());

    // Charger wake: fully awake on the same page, full refresh, idle reset.
    assert!(!app.sleeping, "the charger wake wakes fully");
    assert_eq!(*app.screen(), Screen::Reader);
    assert_eq!(app.reader.as_ref().unwrap().page, page, "the place is kept");
    assert_eq!(app.display.inner.last_mode(), Some(RefreshMode::Gc16Full));
    app.check_idle_at(Instant::now());
    assert!(!app.sleeping, "the idle timer was reset by the wake");
    // Keep-awake was re-asserted on the resume, before the wake.
    assert_eq!(app.power.screensaver_calls.len(), keep_awake_calls + 1);
    assert!(app.take_resumed());
    assert!(!app.take_resumed(), "the resume flag is taken once");
    // The HAL sequence: guards, the power re-check, the one write, and
    // the resume power read.
    assert_eq!(
        shared.borrow().events,
        vec![
            "external_power", // the tick's plug/unplug tracking read
            "external_power",
            "pmic_wakeup_enabled",
            "mem_available",
            "pmic_interrupt_count",
            "external_power",
            "pmic_interrupt_count",
            "suspend_mem",
            "external_power",
        ],
        "guard reads, re-check, one write, resume read"
    );
    assert_eq!(suspend_count(&shared), 1, "exactly one mem write");
    assert_eq!(app.power.suspend_count, 0, "lipc suspend stays unused");
    // Wi-Fi off and the flush+sync both landed before that write.
    assert!(!app.wifi.enabled, "Wi-Fi off before the write");
    assert_eq!(sync_at_write.get(), 1, "sync ran before the write");
    assert_eq!(app.sync_count.get(), 1, "exactly one sync in the attempt");
    // At the panel wait inside the attempt, the frame had been sent
    // (exactly one new present) and the library was already saved.
    let seen = seen.borrow();
    assert!(
        seen.len() > waits_before,
        "wait_idle ran inside the attempt"
    );
    let (presents, saved) = &seen[waits_before];
    assert_eq!(*presents, presents_before + 1, "frame before wait_idle");
    assert!(
        saved.contains("long.txt"),
        "saved before wait_idle: {saved}"
    );
    let (lib, _) = Library::load(&app.paths.library);
    assert!(lib.books["long.txt"].pos.block > 0 || lib.books["long.txt"].pos.char > 0);
}

#[test]
fn an_unexpected_wake_stays_asleep_for_60s_then_suspends_again() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    let t0 = Instant::now();
    app.real_sleep_tick_at(t0);
    assert_eq!(suspend_count(&shared), 1);
    assert!(app.sleeping, "no charger: the sleep screen stays up");
    assert!(
        app.unexpected_wake_until.is_some(),
        "a 60 s tap window runs"
    );
    assert!(log_text(&app).contains("unexpected wake (no external power)"));
    // Inside the window: no second suspend yet.
    app.real_sleep_tick_at(t0 + Duration::from_secs(30));
    assert_eq!(suspend_count(&shared), 1);
    // After it: suspend again.
    app.real_sleep_tick_at(t0 + Duration::from_secs(61));
    assert_eq!(suspend_count(&shared), 2);
    assert!(app.sleeping);
    // A tap inside the new window wakes fully.
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    assert!(!app.sleeping, "a tap in the window wakes");
    assert!(app.unexpected_wake_until.is_none());
}

#[test]
fn three_unexpected_wakes_block_real_sleep_until_the_next_input() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    let t0 = Instant::now();
    for i in 0..3 {
        app.real_sleep_tick_at(t0 + Duration::from_secs(61 * i));
        assert!(app.sleeping, "wake {i}: still asleep");
    }
    assert_eq!(suspend_count(&shared), 3);
    assert!(app.real_sleep_blocked, "3 in the hour blocks");
    assert!(
        log_text(&app).contains("3 within an hour: staying in soft sleep"),
        "log was {}",
        log_text(&app)
    );
    // Blocked: no fourth suspend, however long the wait.
    app.real_sleep_tick_at(t0 + Duration::from_secs(3600));
    assert_eq!(suspend_count(&shared), 3);
    // The next input (a tap) wakes and unblocks.
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    assert!(!app.sleeping);
    assert!(!app.real_sleep_blocked);
    // And real sleep works again after a fresh soft sleep.
    soft_sleep(&mut app);
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 4);
    assert!(app.sleeping, "back to one unexpected wake with its window");
    assert!(app.unexpected_wake_until.is_some());
    assert!(!app.real_sleep_blocked);
}

#[test]
fn a_failed_suspend_write_retries_three_times_five_minutes_apart() {
    let mut mock = MockSuspend::guards_pass();
    mock.write_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    let t0 = Instant::now();
    app.real_sleep_tick_at(t0);
    assert_eq!(suspend_count(&shared), 1, "write attempts are counted");
    assert!(app.sleeping);
    app.real_sleep_tick_at(t0 + Duration::from_secs(4 * 60));
    assert_eq!(suspend_count(&shared), 1, "too soon for the retry");
    app.real_sleep_tick_at(t0 + Duration::from_secs(5 * 60 + 1));
    assert_eq!(suspend_count(&shared), 2);
    app.real_sleep_tick_at(t0 + Duration::from_secs(10 * 60 + 2));
    assert_eq!(suspend_count(&shared), 3);
    assert!(app.real_sleep_blocked, "3 failed writes give up");
    app.real_sleep_tick_at(t0 + Duration::from_secs(3600));
    assert_eq!(suspend_count(&shared), 3, "no fourth write");
    let log = log_text(&app);
    assert!(log.contains("suspend write failed (1/3)"), "log was {log}");
    assert!(log.contains("suspend write failed (3/3)"), "log was {log}");
}

#[test]
fn a_failed_sleep_frame_or_panel_wait_never_writes_mem() {
    // The frame fails.
    let fail = Rc::new(Cell::new(false));
    let (_dir, mut app) = flaky_app(fail.clone());
    app.config.power.real_sleep = true;
    let shared = Rc::new(std::cell::RefCell::new(MockSuspend::guards_pass()));
    app.set_real_suspend(Box::new(SharedSuspend(shared.clone(), None)));
    unlock_app(&mut app);
    app.start().unwrap();
    app.do_sleep();
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    fail.set(true);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "frame failed: no write");
    assert!(app.sleeping);
    let log = fs::read_to_string(&app.paths.log).unwrap_or_default();
    assert!(log.contains("the sleep frame failed"), "log was {log}");

    // The panel wait fails.
    let (_dir, mut app, _seen) = wait_watch_app(Rc::new(Cell::new(true)));
    app.config.power.real_sleep = true;
    let shared = Rc::new(std::cell::RefCell::new(MockSuspend::guards_pass()));
    app.set_real_suspend(Box::new(SharedSuspend(shared.clone(), None)));
    unlock_app(&mut app);
    app.start().unwrap();
    app.do_sleep();
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "wait failed: no write");
    assert!(app.sleeping);
    let log = fs::read_to_string(&app.paths.log).unwrap_or_default();
    assert!(log.contains("the panel did not settle"), "log was {log}");
}

/// A display whose `wait_idle` flips the fake AC file to `1` on its
/// second call: the soft sleep's wait passes, the real attempt's wait
/// plugs the charger in, and only the re-check before the write can
/// see it.
struct FlipPowerOnSecondWait {
    inner: MockDisplay,
    ac_path: std::path::PathBuf,
    waits: Rc<Cell<u32>>,
}

impl Display for FlipPowerOnSecondWait {
    fn size(&self) -> (u32, u32) {
        self.inner.size()
    }
    fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
        self.inner.present(gray, mode)
    }
    fn wait_idle(&mut self) -> Result<(), HalError> {
        let n = self.waits.get() + 1;
        self.waits.set(n);
        if n == 2 {
            fs::write(&self.ac_path, "1\n").unwrap();
        }
        self.inner.wait_idle()
    }
}

fn fake_sysfs_app(
    display: FlipPowerOnSecondWait,
) -> (
    TempDir,
    TempDir,
    App<FlipPowerOnSecondWait, MockPower, MockWifi, MockUsb>,
    std::path::PathBuf,
) {
    let dir = tempdir().unwrap();
    let sysfs = tempdir().unwrap();
    // The display flips this very file; rebuild it around the same paths.
    let state_path = sysfs.path().join("state");
    let wakeup_path = sysfs.path().join("wakeup");
    let ac_path = sysfs.path().join("online");
    fs::write(&state_path, "freeze standby mem\n").unwrap();
    fs::write(&wakeup_path, "enabled\n").unwrap();
    fs::write(&ac_path, "0\n").unwrap();
    let interrupts_path = sysfs.path().join("interrupts");
    fs::write(&interrupts_path, " 276:         25   gpio-mxc  bd7181x\n").unwrap();
    let paths = Paths::new(dir.path());
    fs::create_dir_all(&paths.books).unwrap();
    fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
    let mut config = Config::default();
    config.ui.tip_seen = true;
    config.power.real_sleep = true;
    let mut app = App::new(
        display,
        MockPower::default(),
        MockWifi::default(),
        MockUsb::default(),
        paths,
        config,
    );
    app.set_real_suspend(Box::new(SysfsSuspend::with_paths(
        state_path,
        wakeup_path,
        ac_path.clone(),
        interrupts_path,
    )));
    unlock_app(&mut app);
    (dir, sysfs, app, ac_path)
}

#[test]
fn a_charger_appearing_before_the_write_is_caught_by_the_recheck() {
    // The display must flip the file the app reads; `fake_sysfs_app`
    // creates that file, so point the display at it right after.
    let display = FlipPowerOnSecondWait {
        inner: MockDisplay::new(600, 800),
        ac_path: std::path::PathBuf::from("/nonexistent-folio-ac"),
        waits: Rc::new(Cell::new(0)),
    };
    let (_dir, _sysfs, mut app, real_ac) = fake_sysfs_app(display);
    // Point the display at the app's ac file (the helper created it).
    app.display.ac_path = real_ac.clone();
    let state_before = fs::read_to_string(_sysfs.path().join("state")).unwrap();

    app.start().unwrap();
    app.do_sleep();
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());

    assert_eq!(
        fs::read_to_string(_sysfs.path().join("state")).unwrap(),
        state_before,
        "the re-check caught the charger: no mem write"
    );
    assert_eq!(fs::read_to_string(&real_ac).unwrap(), "1\n");
    assert!(app.sleeping, "stays in soft sleep");
    let log = fs::read_to_string(&app.paths.log).unwrap_or_default();
    assert!(log.contains("the charger appeared"), "log was {log}");
}

#[test]
fn sysfs_suspend_writes_mem_once_and_an_unexpected_resume_stays_asleep() {
    let display = FlipPowerOnSecondWait {
        inner: MockDisplay::new(600, 800),
        ac_path: std::path::PathBuf::from("/nonexistent-folio-ac"),
        waits: Rc::new(Cell::new(99)),
    };
    let (_dir, sysfs, mut app, _ac) = fake_sysfs_app(display);
    app.poll_sleep = no_sleep;
    app.charger_settle_step = Duration::from_secs(1);
    app.start().unwrap();
    app.do_sleep();
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    app.real_sleep_tick_at(Instant::now());
    let written = fs::read_to_string(sysfs.path().join("state")).unwrap();
    assert!(
        written.starts_with("mem\n"),
        "one mem write to the fake /sys/power/state: {written:?}"
    );
    assert!(
        app.sleeping,
        "no charger in the fake sysfs: unexpected wake"
    );
    assert!(app.unexpected_wake_until.is_some());
    assert!(app.take_resumed());
}

#[test]
fn keep_awake_lost_after_resume_stays_in_soft_sleep_and_blocks() {
    let mut mock = MockSuspend::guards_pass();
    mock.external_power_present = true; // a charger wake, but see below
    let (_dir, mut app, _shared) = real_sleep_app(mock);
    // Keep-awake stops confirming between the suspend and the resume.
    app.power.readback_lies = true;
    app.handle_after_resume();
    assert!(app.sleeping, "not confirmed: no full wake");
    assert!(app.real_sleep_blocked, "blocked until input or charger");
    assert!(
        log_text(&app).contains("keep awake NOT confirmed after resume"),
        "log was {}",
        log_text(&app)
    );
    assert!(app.take_resumed());
    // A tap still wakes it (deep soft sleep is the safe state).
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    assert!(!app.sleeping);
}

/// The settle-window tests count external reads: the tick's tracking
/// read, the guard read and the pre-write re-check come first, then
/// the resume poll reads at waited 0, 1, 2, ... seconds (the helper's
/// step is 1 s, the window 5 s). So power arriving 1 s into the poll
/// is external read 5, 4 s is read 8, after the window (6 s) is
/// read 10.
#[test]
fn charger_settling_inside_the_window_wakes_fully_not_unexpectedly() {
    for (name, from_read) in [("after 1 s", 5), ("after 4 s", 8), ("at 5 s", 9)] {
        let mut mock = MockSuspend::guards_pass();
        mock.power_from_read = Some(from_read);
        let (_dir, mut app, shared) = real_sleep_app(mock);
        app.open_book("long.txt");
        let page = app.reader.as_ref().unwrap().page;
        app.real_sleep_tick_at(Instant::now());
        assert_eq!(suspend_count(&shared), 1, "{name}: one write");
        assert!(!app.sleeping, "{name}: settled charger wakes fully");
        assert_eq!(*app.screen(), Screen::Reader);
        assert_eq!(
            app.reader.as_ref().unwrap().page,
            page,
            "{name}: place kept"
        );
        assert!(app.unexpected_wakes.is_empty(), "{name}: not counted");
        assert!(!log_text(&app).contains("unexpected wake"), "{name}");
    }
}

#[test]
fn power_after_the_settle_window_or_never_is_one_unexpected_wake() {
    for (name, from_read) in [("after 5 s", Some(10)), ("never", None)] {
        let mut mock = MockSuspend::guards_pass();
        mock.power_from_read = from_read;
        let (_dir, mut app, shared) = real_sleep_app(mock);
        app.real_sleep_tick_at(Instant::now());
        assert_eq!(suspend_count(&shared), 1, "{name}: one write");
        assert!(app.sleeping, "{name}: still on the sleep screen");
        assert_eq!(app.unexpected_wakes.len(), 1, "{name}: counted once");
        assert!(app.unexpected_wake_until.is_some(), "{name}: tap window");
        app.real_sleep_tick_at(Instant::now());
        assert_eq!(suspend_count(&shared), 1, "{name}: no second write yet");
    }
}

#[test]
fn a_charger_appearing_while_the_sleep_screen_is_up_wakes_fully() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    app.real_sleep_tick_at(Instant::now());
    assert!(app.sleeping);
    assert_eq!(app.unexpected_wakes.len(), 1, "the wake was unexpected");
    assert!(app.in_real_sleep_episode);
    // The charger arrives during the tap window.
    shared.borrow_mut().external_power_present = true;
    let presents = app.display.present_count();
    app.real_sleep_tick_at(Instant::now());
    assert!(!app.sleeping, "the late charger wakes fully");
    assert_eq!(app.display.present_count(), presents + 1, "one full redraw");
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
    assert!(app.unexpected_wakes.is_empty(), "not counted as unexpected");
    assert!(!app.in_real_sleep_episode);
    assert!(log_text(&app).contains("charger appeared while asleep"));
}

#[test]
fn soft_sleep_alone_does_not_wake_on_the_charger() {
    // Button/idle soft sleep never entered a real-sleep episode, so a
    // charger plugged in while soft-asleep must not wake it (sleeping
    // on the charger stays asleep until a tap).
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    assert!(!app.in_real_sleep_episode);
    shared.borrow_mut().external_power_present = true;
    app.real_sleep_tick_at(Instant::now());
    assert!(app.sleeping, "still soft-asleep");
    assert_eq!(suspend_count(&shared), 0, "and certainly no suspend");
}

// ----- The charger-wake pass-note lock -----

#[test]
fn every_invalid_pass_note_form_locks_real_sleep_with_zero_suspends() {
    let k = TEST_KERNEL;
    let forms: Vec<Option<String>> = vec![
        None,                                                    // missing
        Some(String::new()),                                     // empty
        Some(format!("v2 usb 42 {k} 2026-12-23\n")),             // wrong version
        Some(format!("v1 rtc 42 {k} 2026-12-23\n")),             // wrong cause
        Some(format!("v1 usb 4 {k} 2026-12-23\n")),              // elapsed too small
        Some(format!("v1 usb 285 {k} 2026-12-23\n")),            // elapsed too large
        Some(format!("v1 usb abc {k} 2026-12-23\n")),            // elapsed not a number
        Some(format!("v1 usb 4.2 {k} 2026-12-23\n")),            // elapsed not an integer
        Some(format!("v1 usb +42 {k} 2026-12-23\n")),            // elapsed not plain digits
        Some("v1 usb 42 other-kernel 2026-12-23\n".to_string()), // kernel mismatch
        Some(format!("v1 usb 42 {k}\n")),                        // missing date
        Some(format!("v1 usb 42 {k} 2026-12-23 extra\n")),       // extra field
        Some(format!(
            "v1 usb 42 {k} 2026-12-23\nv1 usb 42 {k} 2026-12-23\n"
        )), // two lines
    ];
    for form in forms {
        let label = format!("{form:?}");
        let (_dir, mut app, shared) =
            real_sleep_app_with_note(MockSuspend::guards_pass(), form.as_deref());
        app.real_sleep_tick_at(Instant::now());
        assert_eq!(suspend_count(&shared), 0, "{label}: locked, no write");
        assert!(app.sleeping, "{label}: soft sleep only");
        assert!(
            log_text(&app).contains("real sleep locked ("),
            "{label}: the lock is logged:\n{}",
            log_text(&app)
        );
    }
    // Unreadable: the note path is a directory.
    let (_dir, mut app, shared) = real_sleep_app_with_note(MockSuspend::guards_pass(), None);
    fs::create_dir_all(&app.paths.charger_wake_note).unwrap();
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "unreadable note: no write");
    assert!(log_text(&app).contains("pass note unreadable"));
    // The running kernel release cannot be read.
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    app.set_osrelease_path("/nonexistent-folio-osrelease");
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "no kernel release: no write");
    assert!(log_text(&app).contains("kernel release unreadable"));
}

/// Contract with the one-off `Folio sleep test` scriptlet: the exact line
/// in the shared fixture must unlock real sleep. The scriptlet's launcher
/// test checks its written note against the same fixture's format.
#[test]
fn shared_script_note_fixture_unlocks_real_sleep() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/charger-wake-ok.note");
    let note = fs::read_to_string(&path).unwrap();
    let kernel = note
        .split_whitespace()
        .nth(3)
        .expect("fixture line has a kernel release")
        .to_string();
    let (_dir, mut app, shared) = real_sleep_app_with_note(MockSuspend::guards_pass(), Some(&note));
    let osrelease = app.paths.root.join("osrelease-fixture");
    fs::write(&osrelease, format!("{kernel}\n")).unwrap();
    app.set_osrelease_path(osrelease);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(
        suspend_count(&shared),
        1,
        "fixture note unlocks and suspends once"
    );
    assert!(
        log_text(&app).contains("charger-wake pass note valid (unlocked)"),
        "the fixture note is accepted:\n{}",
        log_text(&app)
    );
    assert_eq!(
        fs::read_to_string(&app.paths.charger_wake_note).unwrap(),
        note,
        "Folio leaves the note untouched"
    );
}

#[test]
fn valid_note_edge_elapsed_values_unlock_and_suspend_once() {
    for elapsed in [5_u32, 284] {
        let note = valid_note_with_elapsed(elapsed);
        let (_dir, mut app, shared) =
            real_sleep_app_with_note(MockSuspend::guards_pass(), Some(&note));
        app.real_sleep_tick_at(Instant::now());
        assert_eq!(suspend_count(&shared), 1, "elapsed {elapsed}: one suspend");
        // Folio never creates, changes or deletes the note.
        assert_eq!(
            fs::read_to_string(&app.paths.charger_wake_note).unwrap(),
            note,
            "elapsed {elapsed}: the note is untouched"
        );
    }
}

#[test]
fn the_unlocked_state_is_logged_once_per_run() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 1);
    let log = log_text(&app);
    assert_eq!(
        log.matches("charger-wake pass note valid (unlocked)")
            .count(),
        1,
        "logged once:\n{log}"
    );
}

#[test]
fn a_note_appearing_or_disappearing_while_running_is_respected() {
    let (_dir, mut app, shared) = real_sleep_app_with_note(MockSuspend::guards_pass(), None);
    let t0 = Instant::now();
    // Locked at start and at the first due check: logged once.
    app.real_sleep_tick_at(t0);
    app.real_sleep_tick_at(t0 + Duration::from_secs(61));
    assert_eq!(suspend_count(&shared), 0);
    assert_eq!(log_text(&app).matches("real sleep locked (").count(), 1);
    assert!(
        !app.paths.charger_wake_note.exists(),
        "Folio never creates the note"
    );
    // The note appears (written by the test script, not Folio): the
    // next due check suspends.
    unlock_app(&mut app);
    app.real_sleep_tick_at(t0 + Duration::from_secs(122));
    assert_eq!(suspend_count(&shared), 1, "appeared: one suspend");
    assert!(app.sleeping, "unexpected resume, as scripted");
    // It disappears again: locked at the next check, no second suspend,
    // and Folio does not recreate it.
    app.unexpected_wake_until = None;
    fs::remove_file(&app.paths.charger_wake_note).unwrap();
    app.real_sleep_tick_at(t0 + Duration::from_secs(200));
    assert_eq!(suspend_count(&shared), 1, "disappeared: no more suspends");
    assert!(!app.paths.charger_wake_note.exists());
    assert!(log_text(&app).contains("real sleep locked (pass note missing)"));
}

#[test]
fn unplug_seen_by_the_recheck_before_the_battery_poll_restarts_the_count() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    // Hours of charge: the last input is ancient, and lipc isCharging
    // already reads 0 (a full battery drops it while still plugged in).
    app.last_input = Instant::now() - Duration::from_secs(2 * 3600);
    app.power.charging = Some(false);
    let t0 = Instant::now();

    // External power present: the flag is set (this tick is due, so the
    // guard then blocks on the charger). No unplug stamp.
    shared.borrow_mut().external_power_present = true;
    app.real_sleep_tick_at(t0);
    assert!(app.power_present_seen, "present sets the flag");
    assert!(app.unplugged_at.is_none());
    assert_eq!(suspend_count(&shared), 0);

    // The battery poll runs now: isCharging 0 must NOT stamp an unplug
    // (external power is still present) - one source of truth.
    let base = app.battery_at.unwrap();
    app.keep_awake_tick_at(base + Duration::from_secs(60));
    assert!(app.unplugged_at.is_none(), "isCharging 0 is not an unplug");

    // Unplug: the next real-sleep recheck (before any further battery
    // poll) sees it, stamps the count restart, and does not suspend on
    // that check - silently (no log line, no redraw, still asleep).
    let presents = app.display.present_count();
    let log_before = fs::read(&app.paths.log).unwrap_or_default();
    shared.borrow_mut().external_power_present = false;
    let t1 = t0 + Duration::from_secs(30);
    app.real_sleep_tick_at(t1);
    assert_eq!(app.unplugged_at, Some(t1), "the recheck saw the unplug");
    assert!(!app.power_present_seen);
    assert_eq!(suspend_count(&shared), 0, "no suspend on the unplug check");
    assert_eq!(app.display.present_count(), presents, "no redraw");
    assert_eq!(
        fs::read(&app.paths.log).unwrap_or_default(),
        log_before,
        "the transition wrote nothing"
    );
    assert!(app.sleeping, "still tap-wakeable soft sleep");

    // No renewal while simply unplugged: later ticks keep the stamp.
    app.real_sleep_tick_at(t1 + Duration::from_secs(60));
    app.real_sleep_tick_at(t1 + Duration::from_secs(600));
    assert_eq!(app.unplugged_at, Some(t1), "not renewed while unplugged");
    assert_eq!(suspend_count(&shared), 0);

    // Thirty minutes after the unplug it is due again.
    app.real_sleep_tick_at(t1 + Duration::from_secs(31 * 60));
    assert_eq!(
        suspend_count(&shared),
        1,
        "due again after the restarted count"
    );
}

#[test]
fn two_plug_unplug_cycles_each_restart_the_count_even_while_not_due() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    let t0 = Instant::now();
    // Not due at all (a recheck is pending an hour out): the flag must
    // still track plug and unplug, or the cycle would be missed.
    app.real_sleep_next_check = Some(t0 + Duration::from_secs(3600));
    shared.borrow_mut().external_power_present = true;
    app.real_sleep_tick_at(t0);
    assert!(app.power_present_seen, "flag set while not due");
    shared.borrow_mut().external_power_present = false;
    app.real_sleep_tick_at(t0 + Duration::from_secs(10));
    assert_eq!(app.unplugged_at, Some(t0 + Duration::from_secs(10)));

    // Second cycle.
    shared.borrow_mut().external_power_present = true;
    app.real_sleep_tick_at(t0 + Duration::from_secs(20));
    assert!(app.power_present_seen);
    shared.borrow_mut().external_power_present = false;
    let t2 = t0 + Duration::from_secs(30);
    app.real_sleep_tick_at(t2);
    assert_eq!(
        app.unplugged_at,
        Some(t2),
        "the second unplug restarts again"
    );
    assert_eq!(suspend_count(&shared), 0);

    // Due 30 min after the second unplug, not the first.
    app.real_sleep_next_check = None;
    app.real_sleep_tick_at(t2 + Duration::from_secs(20 * 60));
    assert_eq!(suspend_count(&shared), 0, "not due 20 min after cycle two");
    app.real_sleep_tick_at(t2 + Duration::from_secs(31 * 60));
    assert_eq!(suspend_count(&shared), 1, "due 31 min after cycle two");
}

#[test]
fn critical_battery_skips_the_exit_while_charging_only() {
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.battery = Some(8);
    app.power.charging = Some(true);
    let base = app.battery_at.unwrap();
    app.keep_awake_tick_at(base + Duration::from_secs(60));
    app.keep_awake_tick_at(base + Duration::from_secs(120));
    assert!(!app.exit_requested(), "charging at 8% must not exit");
    assert_eq!(app.battery_critical_readings, 0, "no count while powered");
    // Unplugged: the same readings count again.
    app.power.charging = Some(false);
    app.keep_awake_tick_at(base + Duration::from_secs(180));
    assert!(!app.exit_requested(), "one unplugged critical reading");
    app.keep_awake_tick_at(base + Duration::from_secs(240));
    assert!(app.exit_requested(), "two unplugged critical readings exit");

    // Unreadable power counts too (fail closed, as before).
    let (_dir, mut app) = setup();
    app.start().unwrap();
    app.power.battery = Some(8);
    app.power.charging = None;
    let base = app.battery_at.unwrap();
    app.keep_awake_tick_at(base + Duration::from_secs(60));
    app.keep_awake_tick_at(base + Duration::from_secs(120));
    assert!(app.exit_requested(), "unreadable power still exits");
}

#[test]
fn a_failed_library_save_never_suspends_and_retries_later() {
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    // Make the save fail: a directory where library.json belongs.
    let _ = fs::remove_file(&app.paths.library);
    fs::create_dir_all(&app.paths.library).unwrap();
    assert!(!app.save_library(), "the save reports its failure");
    let t0 = Instant::now();
    let presents_before = app.display.present_count();
    app.real_sleep_tick_at(t0);
    assert_eq!(suspend_count(&shared), 0, "unsaved: no suspend write");
    assert!(app.sleeping, "stays in soft sleep");
    assert!(!app.sleep_frame_real, "the real frame was never shown");
    assert_eq!(
        app.display.present_count(),
        presents_before,
        "no pointless full refresh on a failed save"
    );
    assert_eq!(
        log_text(&app).matches("save library:").count(),
        1,
        "the failure is logged once (by save_library):
{}",
        log_text(&app)
    );
    // The slow re-check has not come due: guards unread on the retry.
    let events_before = shared.borrow().events.len();
    app.real_sleep_tick_at(t0 + Duration::from_secs(30));
    assert_eq!(
        shared.borrow().events.len(),
        events_before + 1,
        "re-check later (tracking read only)"
    );
    // Still broken at the next due check: silent (logged once), no
    // refresh, still no suspend.
    app.real_sleep_tick_at(t0 + Duration::from_secs(61));
    assert_eq!(suspend_count(&shared), 0);
    assert_eq!(app.display.present_count(), presents_before);
    let log = log_text(&app);
    assert_eq!(log.matches("save library:").count(), 1, "{log}");
    // Healing the path lets the next due attempt suspend (and a later
    // failure logs again: the success cleared the once-only flag).
    fs::remove_dir(&app.paths.library).unwrap();
    app.real_sleep_tick_at(t0 + Duration::from_secs(122));
    assert_eq!(suspend_count(&shared), 1, "saves again, then suspends");
    app.unexpected_wake_until = None;
    fs::remove_file(&app.paths.library).unwrap();
    fs::create_dir(&app.paths.library).unwrap();
    app.real_sleep_tick_at(t0 + Duration::from_secs(200));
    assert_eq!(suspend_count(&shared), 1, "broken again: no second suspend");
    assert_eq!(
        log_text(&app).matches("save library:").count(),
        2,
        "failure after a success logs again"
    );
}

#[test]
fn a_pmic_interrupt_during_the_attempt_blocks_the_write() {
    let mut mock = MockSuspend::guards_pass();
    mock.irq_flip_after_first_read = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    let t0 = Instant::now();
    app.real_sleep_tick_at(t0);
    assert_eq!(suspend_count(&shared), 0, "interrupt moved: no write");
    assert!(app.sleeping);
    assert!(!app.sleep_frame_real, "the soft frame is restored");
    assert!(
        log_text(&app).contains("the PMIC interrupt count changed"),
        "log was {}",
        log_text(&app)
    );
    // Healed, the next due attempt suspends.
    shared.borrow_mut().irq_flip_after_first_read = false;
    app.real_sleep_tick_at(t0 + Duration::from_secs(61));
    assert_eq!(suspend_count(&shared), 1);
}

#[test]
fn a_failed_pmic_interrupt_read_blocks_the_write_at_either_read() {
    // Failing from the start: the attempt stops before any frame change.
    let mut mock = MockSuspend::guards_pass();
    mock.irq_read_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "start read failed: no write");
    assert!(app.sleeping);
    assert!(!app.sleep_frame_real);
    assert!(log_text(&app).contains("cannot read the PMIC interrupt count"));

    // Failing only on the pre-write re-read.
    let mut mock = MockSuspend::guards_pass();
    mock.irq_fail_after_first_read = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "re-read failed: no write");
    assert!(app.sleeping);
    assert!(!app.sleep_frame_real, "the soft frame is restored");
    assert!(log_text(&app).contains("cannot re-read the PMIC interrupt count"));
}

#[test]
fn a_failed_write_with_power_now_present_is_a_charger_wake() {
    let mut mock = MockSuspend::guards_pass();
    mock.write_fail = true;
    mock.power_on_write_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 1, "the write was attempted once");
    assert!(!app.sleeping, "wakes fully, as a charger wake");
    assert_eq!(app.display.last_mode(), Some(RefreshMode::Gc16Full));
    assert_eq!(app.real_sleep_write_failures, 0, "not counted as a failure");
    assert!(!app.real_sleep_blocked);
    assert!(app.unexpected_wakes.is_empty(), "not counted unexpected");
    assert!(
        log_text(&app).contains("treating as a charger wake"),
        "log was {}",
        log_text(&app)
    );
}

#[test]
fn each_suspend_read_failing_alone_blocks_the_write() {
    // PMIC wakeup unreadable, everything else passing.
    let mut mock = MockSuspend::guards_pass();
    mock.pmic_read_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "pmic read alone");
    assert!(app.sleeping);
    assert!(log_text(&app).contains("real sleep blocked (pmic wakeup unreadable)"));

    // `mem` unreadable, everything else passing.
    let mut mock = MockSuspend::guards_pass();
    mock.mem_read_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "mem read alone");
    assert!(app.sleeping);
    assert!(log_text(&app).contains("real sleep blocked (suspend states unreadable)"));

    // External power unreadable, everything else passing.
    let mut mock = MockSuspend::guards_pass();
    mock.external_read_fail = true;
    let (_dir, mut app, shared) = real_sleep_app(mock);
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "external read alone");
    assert!(app.sleeping);
    assert!(log_text(&app).contains("real sleep blocked (external power unreadable)"));

    // Keep-awake unreadable (only that read), everything else passing.
    let (_dir, mut app, shared) = real_sleep_app(MockSuspend::guards_pass());
    app.power.fail = true;
    app.real_sleep_tick_at(Instant::now());
    assert_eq!(suspend_count(&shared), 0, "keep-awake read alone");
    assert!(app.sleeping);
    assert!(log_text(&app).contains("real sleep blocked (keep awake unreadable)"));
}

#[test]
fn a_default_app_with_no_suspend_control_stays_in_soft_sleep_and_a_tap_wakes() {
    // No `set_real_suspend` call: the `NoSuspend` default must fail
    // every guard closed, even with real sleep on, a valid pass note
    // and 31 minutes idle, so a future binary that installs nothing
    // can never suspend (AGENTS.md).
    let (_dir, mut app) = setup();
    app.config.power.real_sleep = true;
    unlock_app(&mut app);
    app.start().unwrap();
    soft_sleep(&mut app);
    assert!(app.sleeping);
    app.last_input = Instant::now() - Duration::from_secs(31 * 60);
    let t0 = Instant::now();
    app.real_sleep_tick_at(t0);
    // Too soon for the slow re-check, then due twice more: still soft.
    app.real_sleep_tick_at(t0 + Duration::from_secs(30));
    app.real_sleep_tick_at(t0 + Duration::from_secs(61));
    app.real_sleep_tick_at(t0 + Duration::from_secs(122));
    assert!(
        app.sleeping,
        "soft sleep only: no suspend control installed"
    );
    assert!(!app.sleep_frame_real, "the soft frame stays up");
    let log = log_text(&app);
    assert!(
        !log.contains("suspending (mem)"),
        "no suspend was attempted:\n{log}"
    );
    assert_eq!(
        log.matches("real sleep blocked (external power unreadable)")
            .count(),
        1,
        "the block is logged once per reason, not per tick:\n{log}"
    );
    // A tap still wakes it: soft sleep works exactly as before.
    app.on_gesture(Gesture::Tap { x: 300, y: 400 });
    assert!(!app.sleeping, "a tap wakes soft sleep");
}

#[test]
fn no_suspend_returns_unverified_for_every_call() {
    let mut ctl = NoSuspend;
    assert!(matches!(ctl.mem_available(), Err(HalError::Unverified(_))));
    assert!(matches!(
        ctl.pmic_wakeup_enabled(),
        Err(HalError::Unverified(_))
    ));
    assert!(matches!(ctl.external_power(), Err(HalError::Unverified(_))));
    assert!(matches!(
        ctl.pmic_interrupt_count(),
        Err(HalError::Unverified(_))
    ));
    assert!(matches!(ctl.suspend_mem(), Err(HalError::Unverified(_))));
}

#[test]
fn the_kindle_binary_installs_sysfs_suspend_before_start() {
    // Forgetting this in `main.rs` would silently disable real sleep on
    // the Kindle (the shared `App` defaults to `NoSuspend`), so pin the
    // install and that it lands between building the app and starting
    // it, before anything can tick.
    let main = include_str!("../../main.rs");
    let built = main.find("App::new(").expect("main.rs builds the App");
    let install = main
        .find("set_real_suspend(Box::new(SysfsSuspend::device_default()))")
        .expect("main.rs installs the sysfs suspend control");
    let start = main.find("app.start()").expect("main.rs starts the App");
    assert!(
        built < install && install < start,
        "the Kindle binary installs SysfsSuspend after App::new and before start"
    );
}

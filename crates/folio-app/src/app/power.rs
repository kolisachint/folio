//! Power and device health: keep-awake, battery, soft sleep and wake, the idle timer, powerd
//! events, resume detection and USB drive mode.
//!
//! Folio never suspends the device (AGENTS.md). "Sleep" here is a soft sleep: the sleep frame
//! on screen, Wi-Fi off, the upload server stopped and no periodic redraws. A tap wakes it.

use super::*;

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    /// Sets `preventScreenSaver 1` (never 0, AGENTS.md) and reads it back. Logs
    /// the first result and every change of result. One unconfirmed start or
    /// periodic check is a warning (toast); two in a row request exit to the
    /// stock UI, because staying could mean an unwakeable suspend.
    pub(super) fn assert_keep_awake(&mut self, why: &str) {
        if !self.config.power.keep_awake {
            return;
        }
        let set = self.power.block_screensaver(true);
        let read = self.power.screensaver_blocked();
        let result = match (set, read) {
            (Err(e), _) => Err(e),
            (Ok(()), r) => r,
        };
        let ok = matches!(result, Ok(true));
        let changed = self.keep_awake_ok != Some(ok);
        self.keep_awake_ok = Some(ok);
        self.keep_awake_at = Some(Instant::now());
        // Two consecutive unconfirmed start/periodic checks mean keep-awake
        // may really be gone. Leaving beats risking a suspend nobody can wake
        // (AGENTS.md); the stock UI is reachable by USB. This runs while
        // soft-asleep and while the Mac has the drive too.
        if ok {
            self.keep_awake_failures = 0;
        } else if matches!(why, "start" | "periodic") {
            self.keep_awake_failures += 1;
            if self.keep_awake_failures >= 2 && !self.exit_requested {
                self.exit_requested = true;
                self.log("keep awake lost twice: exiting to the stock UI");
            }
        }
        if !changed {
            return;
        }
        if ok {
            self.log("keep awake confirmed (preventScreenSaver 1)");
            self.clear_keep_awake_toast();
        } else {
            let detail = match result {
                Err(e) => format!("{e:?}"),
                Ok(read) => format!("read {read}"),
            };
            self.log(&format!(
                "WARNING: keep awake NOT confirmed ({why}): {detail}"
            ));
            self.queue_keep_awake_toast();
        }
    }

    /// The read-back stopped confirming. Shows the toast at once on an awake
    /// Home screen; otherwise keeps it pending until Home is shown
    /// (never a redraw while soft-asleep or while the Mac has the drive).
    fn queue_keep_awake_toast(&mut self) {
        self.pending_keep_awake = true;
        if !self.shown || self.sleeping || self.usb_exported {
            return;
        }
        if matches!(self.screen, Screen::Home) {
            self.present();
        }
    }

    /// The read-back confirmed again: drop the pending toast and a Home
    /// message that is still the keep-awake toast.
    fn clear_keep_awake_toast(&mut self) {
        self.pending_keep_awake = false;
        let was_toast =
            matches!(self.screen, Screen::Home) && self.toast.as_deref() == Some(KEEP_AWAKE_TOAST);
        if was_toast {
            self.toast = None;
        }
        if was_toast && self.shown && !self.sleeping && !self.usb_exported {
            self.present();
        }
    }

    /// Shows a pending keep-awake toast the first time Home is drawn
    /// awake. While asleep or exported it stays pending.
    pub(super) fn take_pending_keep_awake_toast(&mut self) {
        if !self.pending_keep_awake || self.sleeping || self.usb_exported {
            return;
        }
        if matches!(self.screen, Screen::Home) {
            // Its instruction is in the Menu sheet, which the Kids lock hides:
            // safety first, the lock goes off so the owner can follow it.
            if self.kids {
                self.kids = false;
                self.lock_taps = 0;
                self.lock_tap_at = None;
                self.log("Kids lock off: keep-awake not confirmed (the Menu is needed)");
            }
            self.toast = Some(KEEP_AWAKE_TOAST.to_string());
            self.pending_keep_awake = false;
        }
    }

    /// True when `on_tick` (or a keep-awake check it ran) asked the run loop
    /// to exit to the stock UI. The loop checks this and returns, so the
    /// caller runs `shutdown` and the launcher restores the stock UI.
    pub fn exit_requested(&self) -> bool {
        self.exit_requested
    }

    /// Reads the battery level (on the same 60 s tick as keep-awake). Logs on
    /// a change of 5% bucket. At `BATTERY_LOW_PCT` or below it queues the
    /// Home toast; at `BATTERY_CRITICAL_PCT` or below it requests exit to
    /// the stock UI, like keep-awake lost twice. An unreadable level (for
    /// example an unverified fact) is logged once and ignored.
    fn check_battery(&mut self) {
        self.charging = self.power.charging().unwrap_or(false);
        match self.power.battery_percent() {
            Ok(pct) => {
                self.battery = Some(pct);
                self.battery_error_logged = false;
                let bucket = pct / 5;
                if self.battery_bucket != Some(bucket) {
                    self.battery_bucket = Some(bucket);
                    self.log(&format!("battery: {pct}%"));
                }
                if pct <= BATTERY_CRITICAL_PCT {
                    self.battery_critical_readings += 1;
                    if self.battery_critical_readings >= 2 && !self.exit_requested {
                        self.exit_requested = true;
                        self.log(&format!(
                            "battery critical: {pct}%: exiting to the stock UI"
                        ));
                    }
                } else if pct <= BATTERY_LOW_PCT {
                    self.battery_critical_readings = 0;
                    // Queue only on a downward bucket change: a dismissed
                    // toast stays dismissed at the same bucket.
                    let downward = self.battery_toast_bucket.is_none_or(|prev| bucket < prev);
                    if downward {
                        self.battery_toast_bucket = Some(bucket);
                        self.queue_battery_toast(pct);
                    }
                } else {
                    self.battery_critical_readings = 0;
                    self.battery_toast_bucket = None;
                    self.clear_battery_toast();
                }
            }
            Err(e) => {
                self.battery = None;
                self.battery_critical_readings = 0;
                if !self.battery_error_logged {
                    self.battery_error_logged = true;
                    self.log(&format!("battery: cannot read level ({e:?}); ignoring"));
                }
            }
        }
    }

    /// Queues the low-battery toast. Shows it at once on an awake Home;
    /// otherwise it stays pending (never a redraw while soft-asleep or while
    /// the Mac has the drive), like the keep-awake toast.
    fn queue_battery_toast(&mut self, pct: u8) {
        let msg = format!("Battery low: {pct}%. Charge soon.");
        let showing = matches!(self.screen, Screen::Home) && self.toast.as_deref() == Some(&msg);
        if showing {
            self.pending_battery_toast = None;
            return;
        }
        if self.pending_battery_toast.as_deref() == Some(msg.as_str()) {
            return;
        }
        // Never replace the keep-awake toast (safety first): stay pending
        // behind it, shown or still waiting to be shown.
        let keep_awake_up = self.pending_keep_awake
            || (matches!(self.screen, Screen::Home)
                && self.toast.as_deref() == Some(KEEP_AWAKE_TOAST));
        self.pending_battery_toast = Some(msg);
        if keep_awake_up {
            return;
        }
        if !self.shown || self.sleeping || self.usb_exported {
            return;
        }
        if matches!(self.screen, Screen::Home) {
            self.present();
        }
    }

    /// The battery recovered: drop the pending toast and a Home message
    /// that is still the low-battery toast.
    fn clear_battery_toast(&mut self) {
        self.pending_battery_toast = None;
        let was_toast = matches!(self.screen, Screen::Home)
            && self
                .toast
                .as_deref()
                .is_some_and(|m| m.starts_with("Battery low:"));
        if was_toast {
            self.toast = None;
        }
        if was_toast && self.shown && !self.sleeping && !self.usb_exported {
            self.present();
        }
    }

    /// Shows a pending low-battery toast the first time Home is drawn
    /// awake. While asleep or exported it stays pending.
    pub(super) fn take_pending_battery_toast(&mut self) {
        if self.sleeping || self.usb_exported || !matches!(self.screen, Screen::Home) {
            return;
        }
        // `present` shows a pending keep-awake toast first; the battery
        // toast must never overwrite it and stays pending behind it.
        if self.toast.as_deref() == Some(KEEP_AWAKE_TOAST) {
            return;
        }
        if let Some(msg) = self.pending_battery_toast.take() {
            self.toast = Some(msg);
        }
    }

    /// Re-asserts keep-awake every `KEEP_AWAKE_EVERY` and reads the battery
    /// on its own 60 s schedule, so the battery checks run even when
    /// `[power] keep_awake = false`. `now` is a parameter so tests can move
    /// the clock. Called from `on_tick` before its early return: it also
    /// runs while soft-asleep and while the Mac has the drive.
    pub fn keep_awake_tick_at(&mut self, now: Instant) {
        if self.config.power.keep_awake {
            let due = self
                .keep_awake_at
                .is_none_or(|at| now.saturating_duration_since(at) >= KEEP_AWAKE_EVERY);
            if due {
                self.assert_keep_awake("periodic");
                // After the assert, which stamps the real clock: `now` keeps
                // tests deterministic across several fake-time ticks.
                self.keep_awake_at = Some(now);
            }
        }
        let battery_due = self
            .battery_at
            .is_none_or(|at| now.saturating_duration_since(at) >= KEEP_AWAKE_EVERY);
        if battery_due {
            self.check_battery();
            self.battery_at = Some(now);
        }
    }

    /// False while the Mac has the drive. Every write to `/mnt/us` checks this.
    pub(super) fn writes_allowed(&self) -> bool {
        !self.usb_exported
    }

    /// Reads the battery level and charging once, without logging or toasts.
    /// Called at start so the status line has values before the first tick.
    pub(super) fn read_power_status(&mut self) {
        self.battery = self.power.battery_percent().ok();
        self.charging = self.power.charging().unwrap_or(false);
    }

    // ----- Sleep -----

    /// DESIGN §7.9 soft sleep: save, Wi-Fi off, show the sleep frame, then wait.
    ///
    /// Folio never calls `power.suspend()`. The power button is broken, so a
    /// suspended device can only be woken by a drained battery and the charger
    /// (AGENTS.md). While sleeping, the loop makes no redraws and waits on input
    /// with a bound of at most ~2 s (`poll_timeout_ms` in main.rs), so a USB
    /// plug-in is seen; a tap ends the wait at once.
    /// The next gesture wakes Folio and redraws the screen that was up.
    pub(super) fn do_sleep(&mut self) {
        // The drive belongs to the Mac while it is exported: no soft sleep then.
        if self.usb_exported {
            return;
        }
        let reading = matches!(self.screen, Screen::Reader | Screen::EndOfBook);
        if reading {
            self.save_position();
        }
        self.stop_upload();
        self.flush_perf();
        self.save_library();
        if matches!(self.screen, Screen::Upload) {
            // Wake up on Home, not on a dead Upload screen. Building Home
            // consumes the pending upload toast, so it shows once on wake.
            self.scan_books();
            self.scanned_upload_total = 0;
            let folder = self.folder.clone();
            let page = self.lib_page;
            self.set_home(folder, page, None);
        }
        // A sleep leaves no sheet, menu or pick mode behind it (v6 `sleep`).
        self.sheet = None;
        self.menu = false;
        self.pick = false;
        self.bubble = None;
        self.finger_down = false;
        self.sleeping = true;
        self.woken_touch = None;
        self.show_sleep_frame();
        // Saved above, then settle the panel: the wait can block up to 10 s.
        self.wait_display_idle();
    }

    /// Draws the soft-sleep frame and shows it with a full refresh.
    fn show_sleep_frame(&mut self) {
        let mut canvas = self.new_canvas();
        let mut scene = Scene::default();
        views::screens::draw_sleep(&mut self.fonts, &mut canvas, &mut scene);
        self.scene = scene;
        self.push(&canvas, Kind::Full);
    }

    /// Leaves soft sleep. Redraws the screen that was up, with a full refresh.
    pub(super) fn wake(&mut self) {
        self.sleeping = false;
        self.last_input = Instant::now();
        // The wake gesture does nothing else: no bubble, no press, no lock run.
        self.bubble = None;
        self.finger_down = false;
        self.lock_taps = 0;
        // Resume detection is not needed here: the redraw happens either way.
        self.clock_last = (self.clock_source)();
        // Waking onto Home is building a Home screen, so it
        // consumes the pending upload toast like `set_home` does: it
        // fills an empty message slot and is dropped behind a newer one.
        // On any other screen it stays pending for the next Home visit.
        if matches!(self.screen, Screen::Home) && self.toast.is_none() {
            self.toast = self.pending_toast.take();
        }
        self.present_full();
    }

    /// One line from powerd's event listener. Diagnostics only (AGENTS.md): every
    /// line is logged. On `goingToScreenSaver` it re-asserts keep-awake. It never
    /// sleeps or exits the app, because the power button is broken.
    pub fn on_powerd_line(&mut self, line: &str) {
        self.log(&format!("powerd event: {line}"));
        if !line.contains("goingToScreenSaver") {
            return;
        }
        self.log("WARNING: powerd went to its screensaver; re-asserting keep awake");
        self.assert_keep_awake("powerd goingToScreenSaver");
        if self.config.power.keep_awake {
            if let Err(e) = self.power.wake_up() {
                self.log(&format!("wake: {e:?}"));
            }
        }
    }

    /// Samples the clocks. True if the device was suspended since the last sample
    /// (DESIGN §7.9), which only happens if something other than Folio suspended it.
    pub(super) fn resume_check(&mut self) -> bool {
        let Some(now) = (self.clock_source)() else {
            return false;
        };
        let gap = self.clock_last.map(|prev| resume::suspend_gap(prev, now));
        self.clock_last = Some(now);
        match gap {
            Some(g) if resume::is_suspend(g, resume::SUSPEND_THRESHOLD) => {
                self.log(&format!(
                    "resumed after {} s suspended: redrawing",
                    g.as_secs()
                ));
                true
            }
            _ => false,
        }
    }

    /// Full redraw of what is on screen: the sleep frame while asleep, else the screen.
    pub(super) fn redraw(&mut self) {
        if self.sleeping {
            self.show_sleep_frame();
        } else {
            self.present_full();
        }
    }

    /// True while the sleep frame is up. The main loop then waits at most ~2 s
    /// at a time (`poll_timeout_ms` in main.rs), so a USB plug-in is seen.
    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    /// Soft-sleeps once `sleep_after_minutes` have passed since `last_input`
    /// (0 = never). `now` is a parameter so tests can move the clock.
    pub fn check_idle_at(&mut self, now: Instant) {
        let minutes = self.config.power.sleep_after_minutes;
        if self.sleeping || minutes == 0 || self.usb_exported {
            return;
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        if now.saturating_duration_since(self.last_input) >= limit {
            self.log(&format!("idle for {minutes} min: soft sleep"));
            self.do_sleep();
        }
    }

    // ----- USB drive mode (DESIGN §7.9) -----

    /// Reads the USB state and acts on a change. Returns true when the drive was
    /// just exported or just ejected. Only a clear read changes the state: an
    /// unreadable or unknown one keeps it, so a flaky read cannot eject the drive.
    pub(super) fn usb_poll(&mut self) -> bool {
        let exported = match self.usb.state() {
            Ok(UsbState::Configured) => true,
            Ok(UsbState::Connected | UsbState::Disconnected) => false,
            unclear => {
                if !self.usb_error_logged {
                    self.usb_error_logged = true;
                    self.log(&format!("USB state unknown, kept as it was: {unclear:?}"));
                }
                self.usb_exported
            }
        };
        match (self.usb_exported, exported) {
            (false, true) => {
                self.usb_connect();
                true
            }
            (true, false) => {
                self.usb_eject();
                true
            }
            _ => false,
        }
    }

    /// The Mac has the drive. Wake, drop the open book, stop the upload server
    /// and show the USB screen. Nothing is written from here until eject.
    fn usb_connect(&mut self) {
        // Last write before the drive is the Mac's: flush a deferred reading
        // position now, while writes are still allowed. After the flag is
        // set nothing is written until eject (the reader is dropped below).
        self.flush_position();
        self.usb_exported = true;
        self.woken_touch = None;
        DRIVE_EXPORTED.store(true, Ordering::SeqCst);
        self.covers.set_writes_allowed(false);
        // Logged after the flag is set, so the line is held, not written.
        self.log("USB: the Mac has the drive; writes stop until eject");
        // Held with the other lines: written to the log on eject.
        self.flush_perf();
        self.reader = None;
        self.stop_upload();
        self.sleeping = false;
        // Nothing of the screen before it is kept: no sheet, menu, pick mode,
        // bubble, press or tip (the USB screen only redraws on a tap).
        self.sheet = None;
        self.menu = false;
        self.pick = false;
        self.bubble = None;
        self.finger_down = false;
        self.tip = false;
        self.lock_taps = 0;
        self.screen = Screen::Usb;
        self.present_full();
        self.wait_display_idle();
    }

    /// The Mac released the drive. Rescan books, re-read config, return to the
    /// Home. The upload server stays off: it runs only on the Upload screen.
    fn usb_eject(&mut self) {
        self.usb_exported = false;
        DRIVE_EXPORTED.store(false, Ordering::SeqCst);
        self.covers.set_writes_allowed(true);
        if let Err(e) = self.paths.prepare() {
            self.log(&format!("prepare: {e}"));
        }
        // Writes are allowed again: the held lines go to log.txt now.
        let held = std::mem::take(&mut *self.log_held.borrow_mut());
        for line in &held {
            log_line(&self.paths.log, line);
        }
        self.log("USB: ejected; rescanning books and config");
        self.reload_config();
        self.last_input = Instant::now();
        self.scan_books();
        self.set_home(
            String::new(),
            0,
            Some("USB ejected. Library updated.".to_string()),
        );
        self.present_full();
    }
}

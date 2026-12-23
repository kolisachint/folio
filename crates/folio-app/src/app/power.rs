//! Power and device health: keep-awake, battery, soft sleep and wake, the idle timer, powerd
//! events, resume detection, the guarded real sleep and USB drive mode.
//!
//! "Sleep" here is first a soft sleep: the sleep frame on screen, Wi-Fi off,
//! the upload server stopped and no periodic redraws; a tap wakes it. Real
//! suspend happens only through the one guarded path below (AGENTS.md):
//! `[power] real_sleep` (default false until the one-off device test
//! passes), 30 minutes idle on top of soft sleep, every guard confirming
//! immediately before the single `mem` write, and a charger as the only
//! intended wake.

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
        // Only the cached charging state for the status line and the
        // critical-battery rule below. The unplug that restarts the
        // real-sleep idle count is tracked from `external_power()` in
        // the real-sleep tick, not from here: `isCharging` is a
        // separate 60 s timer (a recheck here could run first) and it
        // can drop to 0 at full charge while still plugged in.
        let charging_read = self.power.charging().ok();
        if let Some(c) = charging_read {
            self.charging = c;
        }
        match self.power.battery_percent() {
            Ok(pct) => {
                self.battery = Some(pct);
                self.battery_error_logged = false;
                let bucket = pct / 5;
                if self.battery_bucket != Some(bucket) {
                    self.battery_bucket = Some(bucket);
                    self.log(&format!("battery: {pct}%"));
                }
                // While external power is present a critical reading is
                // charging, not dying: it resets the count (and falls
                // into the low-battery toast below) instead of exiting
                // to the stock UI. Absent or unreadable power counts.
                if pct <= BATTERY_CRITICAL_PCT && charging_read != Some(true) {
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
        self.sleep_frame_real = false;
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

    /// Draws the real-sleep frame ("Plug in the charger to wake") with a
    /// full refresh. True only when the frame was sent: a failed present
    /// (the failure counter moved, or a display fault was recorded)
    /// means the panel may not show it, and the caller must not suspend.
    fn show_real_sleep_frame(&mut self) -> bool {
        let failures_before = self.present_failures;
        let mut canvas = self.new_canvas();
        let mut scene = Scene::default();
        views::screens::draw_sleep_charger(&mut self.fonts, &mut canvas, &mut scene);
        self.scene = scene;
        self.sleep_frame_real = true;
        self.push(&canvas, Kind::Full);
        self.present_failures <= failures_before && self.display_fault.is_none()
    }

    /// Leaves soft sleep. Redraws the screen that was up, with a full refresh.
    pub(super) fn wake(&mut self) {
        self.sleeping = false;
        self.last_input = Instant::now();
        // The wake gesture does nothing else: no bubble, no press, no lock run.
        self.bubble = None;
        self.finger_down = false;
        self.lock_taps = 0;
        // A full wake is the next input the guarded path waits for: any
        // real-sleep block (unexpected wakes, failed writes, keep-awake
        // lost after a resume) ends here.
        self.in_real_sleep_episode = false;
        self.real_sleep_blocked = false;
        self.real_sleep_write_failures = 0;
        self.real_sleep_next_check = None;
        self.real_sleep_block_reason = None;
        self.unexpected_wakes.clear();
        self.unexpected_wake_until = None;
        self.sleep_frame_real = false;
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
        if self.sleeping && self.sleep_frame_real {
            self.show_real_sleep_frame();
        } else if self.sleeping {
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
        if now.saturating_duration_since(self.last_input) < limit {
            return;
        }
        // A slow upload still receiving bytes is not idle, however old
        // the last touch is: hold soft sleep off while bytes arrived
        // within the Wi-Fi idle limit. Only bytes count (page loads
        // cannot keep the Kindle awake), `last_input` is not reset,
        // and a stalled upload ages past the limit and ends through
        // the Wi-Fi idle-off first. The Sleep button bypasses this.
        let bytes_recent = self.upload.is_some()
            && self
                .upload_bytes_at
                .is_some_and(|at| now.saturating_duration_since(at) < self.wifi_idle_after);
        if bytes_recent {
            return;
        }
        self.log(&format!("idle for {minutes} min: soft sleep"));
        self.do_sleep();
    }

    // ----- Real sleep (the one guarded suspend path, AGENTS.md) -----

    /// Flushes the log file and the filesystem, so nothing the suspend
    /// sequence saved is only in a page cache when the device freezes.
    fn sync_storage(&self) {
        self.sync_count.set(self.sync_count.get() + 1);
        if let Ok(f) = OpenOptions::new().append(true).open(&self.paths.log) {
            let _ = f.sync_all();
        }
        // SAFETY: sync(2) takes no arguments and cannot fail the caller.
        unsafe {
            libc::sync();
        }
    }

    /// Validates the charger-wake pass note against the running kernel.
    /// `Ok(())` means unlocked. The note is one line,
    /// `v1 usb <elapsed seconds> <kernel release> <date>`, written by
    /// the one-off device test when a wall charger really woke the
    /// device. Folio only reads it: it never creates, changes or
    /// deletes it. A missing, unreadable, malformed or mismatched note
    /// is locked, with the reason named.
    fn charger_wake_note(&self) -> Result<(), &'static str> {
        let text = fs::read_to_string(&self.paths.charger_wake_note).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "pass note missing"
            } else {
                "pass note unreadable"
            }
        })?;
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        let line = lines.next().ok_or("pass note malformed")?;
        if lines.next().is_some() {
            return Err("pass note malformed");
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() != 5 || tokens[0] != "v1" || tokens[1] != "usb" {
            return Err("pass note malformed");
        }
        if !tokens[2].bytes().all(|b| b.is_ascii_digit()) {
            return Err("pass note malformed");
        }
        let elapsed: u64 = tokens[2].parse().map_err(|_| "pass note malformed")?;
        if !(5..=284).contains(&elapsed) {
            return Err("pass note elapsed out of range");
        }
        let running =
            fs::read_to_string(&self.osrelease_path).map_err(|_| "kernel release unreadable")?;
        if tokens[3] != running.trim() {
            return Err("pass note kernel mismatch");
        }
        Ok(())
    }

    /// Logs the lock state once per distinct state/reason this run and
    /// returns whether real sleep is unlocked. Called at start and at
    /// every due attempt, so a note appearing or disappearing while
    /// Folio runs is respected (and the change logged once).
    pub(super) fn log_note_state(&mut self) -> bool {
        if !self.config.power.real_sleep {
            if self.note_logged.as_deref() != Some("config-off") {
                self.note_logged = Some("config-off".to_string());
                self.log("real sleep: off in config (soft sleep only)");
            }
            return false;
        }
        match self.charger_wake_note() {
            Ok(()) => {
                if self.note_logged.as_deref() != Some("unlocked") {
                    self.note_logged = Some("unlocked".to_string());
                    self.log("real sleep: charger-wake pass note valid (unlocked)");
                }
                true
            }
            Err(reason) => {
                let key = format!("locked:{reason}");
                if self.note_logged.as_deref() != Some(key.as_str()) {
                    self.note_logged = Some(key);
                    self.log(&format!("real sleep locked ({reason}): soft sleep only"));
                }
                false
            }
        }
    }

    /// Why real sleep must not suspend right now, as (reason, detail), or
    /// `None` when every guard confirms. Any failed read is a block: the
    /// caller stays in soft sleep and checks again later. The keep-awake
    /// guard is a fresh read, not the cached periodic one, and external
    /// power is read here and once more immediately before the write.
    fn real_sleep_guard_block(&mut self) -> Option<(&'static str, String)> {
        if self.upload.is_some() {
            return Some(("upload running", "the upload server is running".into()));
        }
        if self.touch_down || self.finger_down {
            return Some(("finger down", "a finger is down".into()));
        }
        match self.suspend_ctl.external_power() {
            Err(e) => {
                return Some((
                    "external power unreadable",
                    format!("cannot read external power: {e:?}"),
                ))
            }
            Ok(true) => return Some(("external power present", "on the charger".into())),
            Ok(false) => {}
        }
        match self.suspend_ctl.pmic_wakeup_enabled() {
            Err(e) => {
                return Some((
                    "pmic wakeup unreadable",
                    format!("cannot read the PMIC wakeup gate: {e:?}"),
                ))
            }
            Ok(false) => {
                return Some((
                    "pmic wakeup not enabled",
                    "the PMIC wakeup gate does not read enabled".into(),
                ))
            }
            Ok(true) => {}
        }
        match self.power.screensaver_blocked() {
            Err(e) => {
                return Some((
                    "keep awake unreadable",
                    format!("cannot read preventScreenSaver: {e:?}"),
                ))
            }
            Ok(false) => {
                return Some((
                    "keep awake not confirmed",
                    "preventScreenSaver does not read 1".into(),
                ))
            }
            Ok(true) => {}
        }
        match self.suspend_ctl.mem_available() {
            Err(e) => {
                return Some((
                    "suspend states unreadable",
                    format!("cannot read /sys/power/state: {e:?}"),
                ))
            }
            Ok(false) => return Some(("mem not listed", "mem is not in /sys/power/state".into())),
            Ok(true) => {}
        }
        None
    }

    /// Back to the soft sleep frame after an aborted real-sleep attempt:
    /// the panel must not keep saying "plug in the charger" for a device
    /// that is staying awake and tap-wakeable.
    fn restore_soft_sleep_frame(&mut self) {
        self.sleep_frame_real = false;
        self.show_sleep_frame();
    }

    /// The guarded attempt, in the exact order of DESIGN §7.9: save the
    /// position and library, show the real-sleep frame, wait for the
    /// panel, Wi-Fi off, flush and sync, check external power once more,
    /// then one `mem` write. A failed frame or panel wait does not
    /// suspend. The write blocks until the device resumes; the resume
    /// is handled before this returns.
    fn attempt_real_sleep(&mut self, now: Instant) {
        self.log(&format!(
            "real sleep: {} min idle, all guards pass: suspending (mem)",
            REAL_SLEEP_AFTER.as_secs() / 60
        ));
        // The PMIC interrupt total at the start of the attempt: a
        // charger plugged in during the attempt raises it before
        // `online` flips (~1 s lag), so it is read again right before
        // the write and any change (or failed read) aborts.
        let irq_start = match self.suspend_ctl.pmic_interrupt_count() {
            Ok(n) => n,
            Err(e) => {
                self.log(&format!(
                    "real sleep: cannot read the PMIC interrupt count ({e:?}); staying in soft sleep"
                ));
                self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
                return;
            }
        };
        if matches!(self.screen, Screen::Reader | Screen::EndOfBook) {
            self.save_position();
        }
        self.flush_position();
        self.flush_perf();
        // Never suspend on an unsaved library: the place and library
        // must be on disk before the device freezes. The real-sleep
        // frame is not up yet, so there is nothing to restore (and no
        // full refresh to pay for every slow re-check on a full disk);
        // the failure is logged once until a save succeeds.
        // `save_library` logs the failure itself, once until a save
        // succeeds, so a full disk stays silent on the slow re-checks.
        if !self.save_library() {
            self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
            return;
        }
        if !self.show_real_sleep_frame() {
            self.log("real sleep: the sleep frame failed; staying in soft sleep");
            self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
            self.restore_soft_sleep_frame();
            return;
        }
        if !self.wait_display_idle() {
            self.log("real sleep: the panel did not settle; staying in soft sleep");
            self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
            self.restore_soft_sleep_frame();
            return;
        }
        // Wi-Fi off, as soft sleep does (the server is already stopped).
        self.stop_upload();
        self.sync_storage();
        // One last external-power check, immediately before the write.
        match self.suspend_ctl.external_power() {
            Ok(false) => {}
            Ok(true) => {
                self.log("real sleep: the charger appeared; staying in soft sleep");
                self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
                self.restore_soft_sleep_frame();
                return;
            }
            Err(e) => {
                self.log(&format!(
                    "real sleep: cannot re-check external power ({e:?}); staying in soft sleep"
                ));
                self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
                self.restore_soft_sleep_frame();
                return;
            }
        }
        // Right before the write: the interrupt total must not have
        // moved since the start of the attempt.
        match self.suspend_ctl.pmic_interrupt_count() {
            Ok(n) if n == irq_start => {}
            Ok(n) => {
                self.log(&format!(
                    "real sleep: the PMIC interrupt count changed ({irq_start} -> {n}); a charger may be arriving; staying in soft sleep"
                ));
                self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
                self.restore_soft_sleep_frame();
                return;
            }
            Err(e) => {
                self.log(&format!(
                    "real sleep: cannot re-read the PMIC interrupt count ({e:?}); staying in soft sleep"
                ));
                self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
                self.restore_soft_sleep_frame();
                return;
            }
        }
        match self.suspend_ctl.suspend_mem() {
            Err(e) if matches!(self.suspend_ctl.external_power(), Ok(true)) => {
                // The write raced a charger plug-in: this is a charger
                // wake, not a write failure. Handle the resume exactly
                // as after a successful suspend.
                self.log(&format!(
                    "real sleep: suspend write failed ({e:?}) but external power is present: treating as a charger wake"
                ));
                self.handle_after_resume();
            }
            Err(e) => {
                self.real_sleep_write_failures += 1;
                let failures = self.real_sleep_write_failures;
                self.log(&format!(
                    "real sleep: suspend write failed ({failures}/{REAL_SLEEP_MAX_WRITE_FAILURES}): {e:?}; staying in soft sleep"
                ));
                if failures >= REAL_SLEEP_MAX_WRITE_FAILURES {
                    self.real_sleep_blocked = true;
                    self.log(
                        "real sleep: 3 failed writes; staying in soft sleep until the next input or charger",
                    );
                } else {
                    self.real_sleep_next_check = Some(now + REAL_SLEEP_WRITE_RETRY_EVERY);
                }
                self.restore_soft_sleep_frame();
            }
            // The device has resumed (this call froze while suspended).
            Ok(()) => self.handle_after_resume(),
        }
    }

    /// Handles a resume from a real suspend. Keep-awake is re-asserted
    /// and confirmed first (the 60 s schedule froze with the monotonic
    /// clock, so it would not come due on its own), the battery is read
    /// fresh for the same reason, and only then does external power
    /// decide: present wakes fully (the idle timer resets in `wake`);
    /// absent is an unexpected wake.
    pub(super) fn handle_after_resume(&mut self) {
        self.resumed_flag = true;
        self.in_real_sleep_episode = true;
        self.clock_last = (self.clock_source)();
        self.finger_down = false;
        self.bubble = None;
        self.woken_touch = None;
        self.lock_taps = 0;
        self.lock_tap_at = None;
        self.real_sleep_write_failures = 0;
        self.real_sleep_block_reason = None;
        self.real_sleep_next_check = None;
        self.assert_keep_awake("after-resume");
        if !self.config.power.keep_awake {
            self.keep_awake_at = Some(Instant::now());
        }
        let confirmed = matches!(self.power.screensaver_blocked(), Ok(true));
        self.check_battery();
        self.battery_at = Some(Instant::now());
        if !confirmed {
            self.log(
                "real sleep: keep awake NOT confirmed after resume; staying in soft sleep (a tap wakes)",
            );
            self.real_sleep_blocked = true;
            self.restore_soft_sleep_frame();
            return;
        }
        // The PMIC interrupt can precede `online` by about a second, so
        // poll for up to the settle window before calling this wake
        // unexpected (and spending one of the three allowed).
        match self.poll_external_power() {
            Ok(true) => {
                self.log("real sleep: charger wake; waking fully");
                self.wake();
            }
            Ok(false) => self.unexpected_wake("no external power"),
            Err(e) => self.unexpected_wake(&format!("external power unreadable ({e:?})")),
        }
    }

    /// Reads external power until it is present or the settle window
    /// runs out. `waited` counts the injected sleeps, not wall time, so
    /// a test sleeper that does not wait still walks the same reads.
    /// Returns the last read: `Err` only when the window ends on a
    /// failed read.
    fn poll_external_power(&mut self) -> Result<bool, HalError> {
        let mut waited = Duration::ZERO;
        loop {
            match self.suspend_ctl.external_power() {
                Ok(true) => return Ok(true),
                Ok(false) => {
                    if waited >= self.charger_settle_window {
                        return Ok(false);
                    }
                }
                Err(e) => {
                    if waited >= self.charger_settle_window {
                        return Err(e);
                    }
                }
            }
            let step = self
                .charger_settle_step
                .min(self.charger_settle_window - waited);
            let step = if step.is_zero() {
                self.charger_settle_window - waited
            } else {
                step
            };
            (self.poll_sleep)(step);
            waited += step;
        }
    }

    /// A resume with no charger. The sleep frame stays up and a tap
    /// within `UNEXPECTED_WAKE_TAP_WINDOW` wakes fully (the ordinary
    /// sleeping wake); after the window the tick suspends again. The
    /// `UNEXPECTED_WAKE_LIMIT`-th such wake inside the span blocks real
    /// sleep until the next input or charger.
    fn unexpected_wake(&mut self, why: &str) {
        let now_wall = SystemTime::now();
        self.unexpected_wakes.retain(|w| {
            now_wall
                .duration_since(*w)
                .map(|d| d < UNEXPECTED_WAKE_WINDOW_SPAN)
                .unwrap_or(true)
        });
        self.unexpected_wakes.push(now_wall);
        let count = self.unexpected_wakes.len();
        if count >= UNEXPECTED_WAKE_LIMIT {
            self.real_sleep_blocked = true;
            self.unexpected_wake_until = None;
            self.log(&format!(
                "real sleep: unexpected wake ({why}); {count} within an hour: staying in soft sleep until the next input or charger"
            ));
            self.restore_soft_sleep_frame();
        } else {
            self.unexpected_wake_until = Some(Instant::now() + UNEXPECTED_WAKE_TAP_WINDOW);
            self.log(&format!(
                "real sleep: unexpected wake ({why}); a tap within 60 s wakes, then real sleep again"
            ));
        }
    }

    /// The real-sleep idle check, called from `on_tick` while soft-asleep.
    /// `now` is a parameter so tests can move the clock. With
    /// `[power] real_sleep` off this never suspends, and neither does it
    /// with no suspend control installed (the `NoSuspend` default): the
    /// per-tick tracking read then fails silently and the guard blocks
    /// at the slow re-check rate, logged once per reason, so soft sleep
    /// (and a tap waking it) is all that remains.
    pub(super) fn real_sleep_tick_at(&mut self, now: Instant) {
        if !self.config.power.real_sleep || !self.sleeping || self.usb_exported {
            return;
        }
        // One external-power read per tick, before every other gate, is
        // the single source for unplug tracking: present sets the flag
        // (even while this tick is not due or another guard blocks, so
        // a plug+unplug between due checks cannot be missed, with no
        // new fast poll), and the next absent read with the flag set
        // is the unplug: clear the flag, restart the 30 min count, and
        // do not suspend on this check. An unreadable read changes
        // nothing. This runs before the battery poll's own timer, so
        // the two 60 s timers cannot race an unplug past the count.
        let external = self.suspend_ctl.external_power();
        match external {
            Ok(true) => {
                self.power_present_seen = true;
                // The charger arriving while a real-sleep episode's
                // sleep screen is up (after an unexpected wake, or
                // while blocked) wakes fully and is not counted as
                // unexpected. Soft sleep alone never sets the episode,
                // so button sleep on the charger stays.
                if self.in_real_sleep_episode {
                    self.log("real sleep: charger appeared while asleep; waking fully");
                    self.wake();
                    return;
                }
            }
            Ok(false) => {
                if self.power_present_seen {
                    self.power_present_seen = false;
                    self.unplugged_at = Some(now);
                    return;
                }
            }
            Err(_) => {}
        }
        if self.real_sleep_blocked {
            // Until the next input (`wake` clears it) or a charger.
            match external {
                Ok(true) => {
                    self.real_sleep_blocked = false;
                    self.log("real sleep: charger present; unblocked (no suspend while charging)");
                }
                _ => return,
            }
        }
        if let Some(until) = self.unexpected_wake_until {
            if now < until {
                return;
            }
            self.unexpected_wake_until = None;
        }
        if self.real_sleep_next_check.is_some_and(|at| now < at) {
            return;
        }
        // The 30 min count restarts at an unplug (see `unplugged_at`),
        // so a device charged for hours does not really sleep a minute
        // after the cable comes out.
        let idle_since = self
            .unplugged_at
            .filter(|at| *at > self.last_input)
            .unwrap_or(self.last_input);
        if now.saturating_duration_since(idle_since) < REAL_SLEEP_AFTER {
            return;
        }
        // The pass-note lock is read at every due attempt, not only at
        // start: a note appearing or disappearing while running takes
        // effect at the next slow re-check.
        if !self.log_note_state() {
            self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
            return;
        }
        match self.real_sleep_guard_block() {
            Some((reason, detail)) => {
                if self.real_sleep_block_reason != Some(reason) {
                    self.real_sleep_block_reason = Some(reason);
                    self.log(&format!(
                        "real sleep blocked ({reason}): {detail}; staying in soft sleep"
                    ));
                }
                self.real_sleep_next_check = Some(now + REAL_SLEEP_RECHECK_EVERY);
            }
            None => {
                self.real_sleep_block_reason = None;
                self.attempt_real_sleep(now);
            }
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

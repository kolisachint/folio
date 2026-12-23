//! The "Get books" screen: starting and leaving the Wi-Fi upload session, and
//! polling the upload server for books received while it is open. Opened
//! from Home only; Done goes back to Home where it was.

use super::*;

/// What the Upload screen shows (`WifiView` in the scene is drawn from it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UploadState {
    /// Wi-Fi is turning on: waiting for an address.
    TurningOn,
    /// No address came in time.
    NoWifi,
    /// Wi-Fi or the server failed; the message is shown.
    Error(String),
    /// The server runs at `url`. `received` holds the last names (oldest first),
    /// `total` the uploads in this session.
    Ready {
        url: String,
        received: Vec<String>,
        total: usize,
    },
    /// Wi-Fi turned itself off after 3 minutes without activity, to save
    /// battery. The server is stopped; Try again turns Wi-Fi back on.
    /// `total` keeps the session count so Done can tell what was
    /// already scanned.
    IdleOff { total: usize },
}

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    // ----- Upload (DESIGN §7.7, §7.9) -----

    /// Shows the Upload screen and turns Wi-Fi on. The address is found by `try_ready`.
    pub(super) fn enter_upload(&mut self) {
        // Uploads are refused while the Mac has the drive (DESIGN §7.9).
        if self.usb_exported || self.kids {
            return;
        }
        self.sheet = None;
        self.screen = Screen::Upload;
        self.upload_state = UploadState::TurningOn;
        self.upload_activity = None;
        self.present_full();
        match self.wifi.set_enabled(true) {
            Ok(()) => self.log("wifi: on requested"),
            Err(e) => {
                let msg = e.to_string();
                self.fail_upload(
                    UploadState::Error(msg.clone()),
                    &format!("wifi: error: {msg}"),
                );
                return;
            }
        }
        self.upload_since = Some(Instant::now());
        self.try_ready();
    }

    /// A failed step (Wi-Fi would not start, or the server would not):
    /// log it once with its reason, turn Wi-Fi off at once, then show
    /// the failure. The state is terminal for this attempt, so a later
    /// tick neither restarts anything nor asks for Wi-Fi off again;
    /// Try again (`enter_upload`) is the way back.
    fn fail_upload(&mut self, state: UploadState, log_line: &str) {
        self.log(log_line);
        self.stop_upload();
        self.set_upload_state(state);
    }

    /// Starts the server once Wi-Fi has an address. Gives up with NoWifi after `wifi_timeout`.
    pub(super) fn try_ready(&mut self) {
        if self.upload.is_some() {
            return;
        }
        let timed_out = self
            .upload_since
            .is_some_and(|t| t.elapsed() >= self.wifi_timeout);
        if let Some(ip) = self.wifi.ipv4(&self.wifi_iface) {
            match UploadServer::start(
                self.paths.books.clone(),
                self.paths.tmp.clone(),
                &self.upload_addr,
                storage::free_bytes,
            ) {
                Ok(server) => {
                    let url = format!("http://{ip}:{}", server.local_port());
                    self.upload = Some(server);
                    self.upload_activity = Some(Instant::now());
                    self.log(&format!("wifi: server ready at {url}"));
                    self.set_upload_state(UploadState::Ready {
                        url,
                        received: Vec::new(),
                        total: 0,
                    });
                }
                Err(e) => {
                    let msg = format!("Upload server: {e}");
                    self.fail_upload(
                        UploadState::Error(msg.clone()),
                        &format!("wifi: error: {msg}"),
                    );
                }
            }
        } else if timed_out {
            self.fail_upload(UploadState::NoWifi, "wifi: no address in time");
        }
    }

    fn set_upload_state(&mut self, state: UploadState) {
        self.upload_state = state;
        self.present();
    }

    /// Stops the upload server and turns Wi-Fi off. The server stops
    /// first, then every event still queued is handled (logged,
    /// toasted, counted) before the receiver is dropped, so an upload
    /// finishing as the stop lands is never lost. Returns true when a
    /// `Received` was drained by this stop. Handling only logs (held
    /// in memory while the Mac has the drive) and counts: it never
    /// writes or scans, so USB connect can call this safely and the
    /// rescan happens on eject, as before.
    pub(super) fn stop_upload(&mut self) -> bool {
        let mut received = false;
        if let Some(server) = self.upload.take() {
            let events = server.stop_and_take_events();
            received = self.handle_upload_events(events.into_iter());
        }
        if let Err(e) = self.wifi.set_enabled(false) {
            self.log(&format!("wifi off: {e:?}"));
        }
        received
    }

    /// Takes the upload server's events: each is logged, counted in the state
    /// and queued as the "Uploaded" toast for the next Home. Returns true when
    /// any arrived. The caller rescans and redraws.
    pub(super) fn take_upload_events(&mut self) -> bool {
        let Some(server) = &self.upload else {
            return false;
        };
        let events: Vec<UploadEvent> = server.events().try_iter().collect();
        self.handle_upload_events(events.into_iter())
    }

    /// Handles a batch of server events (see `take_upload_events` for
    /// the shared body): `Active` (a page load) renews only the Wi-Fi
    /// idle limit, `Bytes` (upload bytes) renews that and the
    /// soft-sleep byte guard, `Received` also logs, counts, toasts
    /// and renews `last_input`. True when a book arrived.
    fn handle_upload_events(&mut self, events: impl Iterator<Item = UploadEvent>) -> bool {
        let mut names = Vec::new();
        for event in events {
            match event {
                UploadEvent::Received(name) => names.push(name),
                UploadEvent::Active => self.upload_activity = Some(Instant::now()),
                UploadEvent::Bytes => {
                    let now = Instant::now();
                    self.upload_activity = Some(now);
                    self.upload_bytes_at = Some(now);
                }
            }
        }
        if names.is_empty() {
            return false;
        }
        // An upload is activity: it keeps the idle soft sleep away and
        // renews the Wi-Fi idle limit.
        self.last_input = Instant::now();
        let now = Instant::now();
        self.upload_activity = Some(now);
        self.upload_bytes_at = Some(now);
        for name in &names {
            self.log(&format!("uploaded: {name}"));
            if let UploadState::Ready {
                received, total, ..
            } = &mut self.upload_state
            {
                *total += 1;
                received.push(name.clone());
                let excess = received.len().saturating_sub(5);
                received.drain(..excess);
            }
        }
        self.pending_toast = Some(if names.len() == 1 {
            format!("Uploaded {}", names[0])
        } else {
            format!("Uploaded {} books", names.len())
        });
        true
    }

    /// The Wi-Fi idle limit: with the server ready, `wifi_idle_after`
    /// (3 min) without activity stops the server and turns Wi-Fi off,
    /// staying on Get books with a Try again. Called from `on_tick`
    /// after `drain_uploads`, so an upload finishing at the limit has
    /// already renewed the activity and is never cut here; a slow
    /// upload renews it per chunk, a stalled one goes quiet and is
    /// stopped after the same bound. Does not touch `last_input`: the
    /// 10-minute soft sleep still counts from the last input or
    /// finished upload.
    pub(super) fn upload_idle_tick_at(&mut self, now: Instant) {
        if !matches!(self.upload_state, UploadState::Ready { .. }) || self.upload.is_none() {
            return;
        }
        let Some(at) = self.upload_activity else {
            return;
        };
        if now.saturating_duration_since(at) < self.wifi_idle_after {
            return;
        }
        // One last drain before stopping: activity (a finishing or
        // progressing upload) landing since the tick's drain renews
        // the limit and must not be cut by this stop.
        self.take_upload_events();
        let renewed = self
            .upload_activity
            .is_some_and(|at| now.saturating_duration_since(at) < self.wifi_idle_after);
        if renewed {
            return;
        }
        self.log(&format!(
            "wifi: idle off after {} s without activity",
            self.wifi_idle_after.as_secs()
        ));
        let drained = self.stop_upload();
        if drained {
            // A book finished as the server stopped: scan it in now
            // (Done then shows it without rescanning).
            self.scan_books();
        }
        let total = self.upload_total();
        self.upload_activity = None;
        self.set_upload_state(UploadState::IdleOff { total });
    }

    /// Done on the Upload screen: Wi-Fi off, server stopped, and back to
    /// Home at the folder and page it was on.
    pub(super) fn leave_upload(&mut self) {
        // An upload that arrived since the last tick is taken here too
        // (and one finishing as the server stops is drained by
        // `stop_upload`): logged and toasted like the others, and the
        // library is rescanned once if any arrived (or if one was
        // counted but not scanned yet, including after an idle-off).
        let received = self.take_upload_events();
        let drained = self.stop_upload();
        if received || drained || self.upload_total() != self.scanned_upload_total {
            self.scan_books();
        }
        self.scanned_upload_total = 0;
        let folder = self.folder.clone();
        let page = self.lib_page;
        self.set_home(folder, page, None);
        self.present_full();
    }
}

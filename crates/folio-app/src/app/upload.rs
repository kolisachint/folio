//! The Upload screen: starting and leaving the Wi-Fi upload session, and polling the
//! upload server for books received while it is open.

use super::*;

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    // ----- Upload (DESIGN §7.7, §7.9) -----

    /// Shows the Upload screen and turns Wi-Fi on. The address is found by `try_ready`.
    pub(super) fn enter_upload(&mut self) {
        // Uploads are refused while the Mac has the drive (DESIGN §7.9).
        if self.usb_exported {
            return;
        }
        // A retry on the Upload screen keeps the origin of the first entry.
        if !matches!(self.screen, Screen::Upload) {
            self.upload_from = match &self.screen {
                Screen::Library { folder, page, .. } => UploadFrom::Library {
                    folder: folder.clone(),
                    page: *page,
                },
                Screen::Reader { .. } => UploadFrom::Reader,
                _ => UploadFrom::Library {
                    folder: String::new(),
                    page: 0,
                },
            };
        }
        self.screen = Screen::Upload;
        self.upload_view = UploadView::TurningOn;
        self.present();
        if let Err(e) = self.wifi.set_enabled(true) {
            self.set_upload_view(UploadView::Error(e.to_string()));
            return;
        }
        self.upload_since = Some(Instant::now());
        self.try_ready();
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
                    self.set_upload_view(UploadView::Ready {
                        url,
                        received: Vec::new(),
                        total: 0,
                    });
                }
                Err(e) => self.set_upload_view(UploadView::Error(format!("Upload server: {e}"))),
            }
        } else if timed_out {
            self.set_upload_view(UploadView::NoWifi);
        }
    }

    fn set_upload_view(&mut self, view: UploadView) {
        self.upload_view = view;
        self.present();
    }

    /// Stops the upload server and turns Wi-Fi off.
    pub(super) fn stop_upload(&mut self) {
        if let Some(server) = self.upload.take() {
            server.stop();
        }
        if let Err(e) = self.wifi.set_enabled(false) {
            self.log(&format!("wifi off: {e:?}"));
        }
    }

    /// Uploads received so far in this Upload session.
    pub(super) fn upload_total(&self) -> usize {
        match &self.upload_view {
            UploadView::Ready { total, .. } => *total,
            _ => 0,
        }
    }

    /// Done on the Upload screen: Wi-Fi off, server stopped, and back to
    /// where Upload was opened from (the same library folder and page, or the
    /// book page with the menu hidden).
    pub(super) fn leave_upload(&mut self) {
        // The tick after an upload already rescanned. Only scan again when
        // an upload arrived since then, including one not drained yet.
        let pending_events = self
            .upload
            .as_ref()
            .is_some_and(|s| s.events().try_recv().is_ok());
        let received = pending_events || self.upload_total() != self.scanned_upload_total;
        self.stop_upload();
        if received {
            self.scan_books();
        }
        self.scanned_upload_total = 0;
        match self.upload_from.clone() {
            UploadFrom::Library { folder, page } => self.go_library(folder, page, None, None),
            UploadFrom::Reader => {
                self.screen = Screen::Reader { bar: false };
                self.present();
            }
        }
    }
}

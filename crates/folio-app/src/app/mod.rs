//! Screen state machine: Library, Reader, EndOfBook, Upload, sleep and exit.
//!
//! `App` owns the state and drives the run loop's entry points: `new`, `start`, `on_gesture`,
//! `on_tick` and `shutdown`. It draws the current screen and presents it. The screens and
//! features live in the submodules: `library`, `reader`, `upload`, and `power` (keep-awake,
//! battery, soft sleep and USB drive mode). The tests are in `tests`.

mod library;
mod power;
mod reader;
mod upload;

#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use folio_doc::Chapter;
use folio_hal::usb::UsbState;
use folio_hal::{Display, Gesture, HalError, Power, RefreshMode, Rotation, Usb, Wifi};
use folio_layout::layout::{
    draw_footer, first_line_top_below, page_index_for, page_starts, paginate_from, render, Pos,
    Settings,
};
use folio_layout::{Canvas, Fonts};

use crate::book::{self, Book, Format};
use crate::config::{Config, Orientation};
use crate::keyboard;
use crate::library::{Item, Library, Position};
use crate::pagecount::{self, Counts};
use crate::pdf_view;
use crate::resume::{self, ClockSample};
use crate::storage::{self, Paths};
use crate::ui::{self, LibraryRow, LibraryView, UploadView};
use crate::upload::{UploadEvent, UploadServer};
use crate::zones::{self, Geom, Hit, Key};

use self::library::CachedMetadata;
use self::reader::{count_key, nearest_step};
#[cfg(test)]
use self::reader::{reader_info, ReaderInfo};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    Library {
        /// Folder shown, relative to `books/`. `""` is Home.
        folder: String,
        page: usize,
        /// The selected item's path, if any. Only one item is selected.
        selected: Option<String>,
        /// A transient message, shown in place of the page label.
        message: Option<String>,
        modal: Option<Modal>,
    },
    Reader {
        bar: bool,
    },
    Upload,
    EndOfBook,
    /// USB drive mode: the Mac has `/mnt/us`. Taps only redraw this screen.
    Usb,
}

/// A dialog drawn over the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Modal {
    /// Confirm delete of the item at `rel`.
    Delete { rel: String },
    /// Pick a destination for the item at `rel`. `page` is the picker page.
    Move { rel: String, page: usize },
    /// Type a name for a new folder.
    NewFolder {
        name: String,
        /// The 123 page is shown.
        numeric: bool,
        /// The prefilled name is still there: the first key replaces it.
        fresh: bool,
        error: Option<String>,
    },
}

/// Where the Upload screen was opened from. Done goes back there.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UploadFrom {
    /// The library, in `folder` on `page`.
    Library { folder: String, page: usize },
    /// The reader, on the open book's page. The menu is hidden on return.
    Reader,
}

/// Default name in the New folder field.
const DEFAULT_FOLDER_NAME: &str = "New folder";
/// Font sizes the reader's Aa buttons step through, in pixels (spec).
pub const FONT_STEPS: [f32; 8] = [18.0, 20.0, 23.0, 26.0, 30.0, 34.0, 40.0, 48.0];
/// Default font step: 26 px.
const DEFAULT_FONT_STEP: usize = 3;
/// Reader view for a PDF page: the content area between the margins, full
/// width, from `PDF_VIEW_TOP` down to the footer band (600 x 770 in
/// portrait, 800 x 570 in landscape). The page is trimmed to its content,
/// so the view keeps almost no chrome of its own.
const PDF_VIEW_TOP: u32 = 4;
const PDF_VIEW_BOTTOM: u32 = folio_layout::FOOTER_PX;
/// Landscape PDF scroll: a forward tap moves the page up by the view height
/// less this overlap, so the line at the fold shows on both screens.
const PDF_SCROLL_OVERLAP: i32 = 48;
/// A pan far below any page: `pdf_view::offset` clamps it to the page's
/// bottom edge. Used to open the previous page at its bottom.
const PDF_PAN_BOTTOM: i32 = -1_000_000;

struct ReaderState {
    /// Library-relative path of the open book.
    rel: String,
    book: Book,
    chapter_idx: usize,
    chapter: Chapter,
    starts: Vec<Pos>,
    page: usize,
    /// PDF only: index into `pdf_view::ZOOMS`. 0 is Fit (100%).
    zoom: usize,
    /// PDF only: where the page's top-left corner sits in the view. `None` is centred.
    pan: Option<(i32, i32)>,
    /// EPUB only: pages per chapter, counted one chapter per tick. See `pagecount`.
    counts: Option<Counts>,
}

/// Consecutive failed presents the event loop tolerates before `folio run` gives up.
/// One failure is logged and the next frame retries. This many in a row means the
/// panel is gone, so the process exits and the launcher restores the stock UI.
const MAX_PRESENT_FAILURES: u32 = 3;

/// Log lines kept in memory while the Mac has the drive. The oldest go first.
const LOG_HELD_LINES: usize = 200;

/// How often keep-awake is re-asserted while Folio runs. powerd can be told
/// again while soft-asleep or while the Mac has the drive: lipc writes nothing
/// to `/mnt/us`.
const KEEP_AWAKE_EVERY: Duration = Duration::from_secs(60);

/// The Library message shown at start when the powerd read-back is not `true`.
const KEEP_AWAKE_TOAST: &str = "Keep-awake not confirmed. Tap Exit.";

/// At or below this percent the Library warns about the battery.
const BATTERY_LOW_PCT: u8 = 15;
/// At or below this percent Folio leaves for the stock UI, like keep-awake lost.
const BATTERY_CRITICAL_PCT: u8 = 8;

/// True while the Mac has `/mnt/us` exported. Read by the panic hook, which
/// must not write to the drive then (DESIGN §7.9, USB drive mode).
static DRIVE_EXPORTED: AtomicBool = AtomicBool::new(false);

/// True while the Mac has `/mnt/us` exported (DESIGN §7.9, USB drive mode).
pub fn drive_exported() -> bool {
    DRIVE_EXPORTED.load(Ordering::SeqCst)
}

pub struct App<D: Display, P: Power, W: Wifi, U: Usb> {
    pub display: D,
    pub power: P,
    pub wifi: W,
    /// USB gadget state (DESIGN §7.9, USB drive mode).
    pub usb: U,
    pub paths: Paths,
    config: Config,
    lib: Library,
    fonts: Fonts,
    settings: Settings,
    screen: Screen,
    reader: Option<ReaderState>,
    /// Soft sleep (DESIGN §7.9): the sleep frame is up and the loop only waits for input.
    sleeping: bool,
    /// When touch or upload activity last happened. Drives the idle soft sleep.
    last_input: Instant,
    /// Where the clocks are read from. Tests replace it to simulate a suspend.
    clock_source: fn() -> Option<ClockSample>,
    /// The last clock reading, for resume detection (DESIGN §7.9).
    clock_last: Option<ClockSample>,
    /// Items in the folder on screen, in listing order.
    listing: Vec<Item>,
    metadata_cache: BTreeMap<String, CachedMetadata>,
    upload: Option<UploadServer>,
    upload_view: UploadView,
    upload_since: Option<Instant>,
    /// Uploads received in the current Upload session at the last scan.
    scanned_upload_total: usize,
    /// Where the Upload screen was opened from, for Done.
    upload_from: UploadFrom,
    /// "Uploaded X" from a received upload, shown on the next Library screen.
    pending_toast: Option<String>,
    /// Address the upload server binds to.
    pub upload_addr: String,
    /// Wi-Fi interface whose IPv4 address is shown on the Upload screen.
    pub wifi_iface: String,
    /// How long to wait for an address before the Upload screen shows NoWifi.
    pub wifi_timeout: Duration,
    /// Index into `FONT_STEPS` for the reader's text size.
    font_step: usize,
    /// Portrait or landscape (`[display] orientation`). The app draws in the
    /// logical size of this orientation; `push` turns the frame for the
    /// panel and `on_gesture` turns touches back.
    orientation: Orientation,
    /// Presents that failed in a row, reset by a successful present.
    present_failures: u32,
    /// Every present attempt, so a toast clear can tell whether the tap that
    /// cleared it already redrew the screen.
    presents: u64,
    /// `scan_books` calls, counted in tests to prove one scan per tick.
    #[cfg(test)]
    scan_count: usize,
    /// True once any frame has been shown.
    shown: bool,
    /// Set when a display failure must stop the app. Taken by `check_display`.
    display_fault: Option<HalError>,
    /// True while the Mac has the drive. No writes to `/mnt/us` until eject.
    usb_exported: bool,
    /// True once an unreadable USB state has been logged, so it is logged once.
    usb_error_logged: bool,
    /// Log lines held back while the drive is exported. Written on eject.
    log_held: RefCell<Vec<String>>,
    /// Last keep-awake read-back result: `None` until the first check.
    keep_awake_ok: Option<bool>,
    /// When keep-awake was last asserted, for the 60 s re-assert.
    keep_awake_at: Option<Instant>,
    /// When the battery was last read, for its own 60 s schedule. Separate
    /// from `keep_awake_at` so battery checks run even with
    /// `[power] keep_awake = false`.
    battery_at: Option<Instant>,
    /// The read-back turned to not-confirmed but the toast could not be shown
    /// yet (another screen, soft sleep, or the Mac has the drive).
    pending_keep_awake: bool,
    /// Consecutive start/periodic keep-awake checks whose read-back did not
    /// confirm. Reset by any confirmed check. At 2, Folio leaves (AGENTS.md):
    /// staying could mean a suspend with no way to wake the device.
    keep_awake_failures: u32,
    /// Set when Folio must exit to the stock UI (keep-awake lost twice, or a
    /// critically low battery). The run loop checks it after `on_tick` and
    /// returns, so `shutdown` runs and the launcher restores the stock UI.
    exit_requested: bool,
    /// "Battery low" toast waiting for the Library, under the same pending
    /// rules as the keep-awake toast.
    pending_battery_toast: Option<String>,
    /// Last logged battery bucket (percent / 5), so the log gains a line only
    /// when the level crosses a 5% bucket.
    battery_bucket: Option<u8>,
    /// Bucket (percent / 5) of the last low-battery toast queued, so a
    /// dismissed toast is not re-queued every tick (a full GC16 flash a
    /// minute). Only a downward bucket change queues it again. Reset when
    /// the charge rises above `BATTERY_LOW_PCT`.
    battery_toast_bucket: Option<u8>,
    /// Consecutive battery readings at or below `BATTERY_CRITICAL_PCT`.
    /// Reset by any reading above it (or an unreadable one). At 2, Folio
    /// leaves for the stock UI, like keep-awake lost twice: one spurious
    /// reading must not exit.
    battery_critical_readings: u32,
    /// True once an unreadable battery level has been logged, so it is logged once.
    battery_error_logged: bool,
    /// True once the "Returning to Kindle…" frame has been shown, so the
    /// second `shutdown` (Exit button, then the caller) does not redraw it.
    exit_frame_drawn: bool,
    /// Version line to log at the start of `start`, after the first USB poll
    /// (so it is held, not written, while the Mac has the drive).
    start_note: Option<String>,
}

fn log_line(path: &Path, msg: &str) {
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
}

/// Panel rotation for an orientation: landscape is the device turned clockwise.
fn rotation_of(o: Orientation) -> Rotation {
    match o {
        Orientation::Portrait => Rotation::None,
        Orientation::Landscape => Rotation::Clockwise,
    }
}

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    pub fn new(display: D, power: P, wifi: W, usb: U, paths: Paths, config: Config) -> Self {
        let font_step = nearest_step(config.reader.size);
        let orientation = config.display.orientation;
        let (panel_w, panel_h) = display.size();
        let (width, height) = rotation_of(orientation).logical_size(panel_w, panel_h);
        let settings = Settings {
            size_px: FONT_STEPS[font_step],
            margin_px: config.reader.margins,
            width,
            height,
            ..Default::default()
        };
        App {
            display,
            power,
            wifi,
            usb,
            paths,
            config,
            lib: Library::default(),
            fonts: Fonts::new(),
            settings,
            screen: Screen::Library {
                folder: String::new(),
                page: 0,
                selected: None,
                message: None,
                modal: None,
            },
            reader: None,
            sleeping: false,
            last_input: Instant::now(),
            clock_source: resume::sample,
            clock_last: None,
            listing: Vec::new(),
            metadata_cache: BTreeMap::new(),
            upload: None,
            upload_view: UploadView::TurningOn,
            upload_since: None,
            scanned_upload_total: 0,
            upload_from: UploadFrom::Library {
                folder: String::new(),
                page: 0,
            },
            pending_toast: None,
            upload_addr: "0.0.0.0:8080".to_string(),
            wifi_iface: "wlan0".to_string(),
            wifi_timeout: Duration::from_secs(30),
            font_step,
            orientation,
            present_failures: 0,
            presents: 0,
            #[cfg(test)]
            scan_count: 0,
            shown: false,
            display_fault: None,
            usb_exported: false,
            usb_error_logged: false,
            log_held: RefCell::new(Vec::new()),
            keep_awake_ok: None,
            keep_awake_at: None,
            battery_at: None,
            pending_keep_awake: false,
            keep_awake_failures: 0,
            exit_requested: false,
            pending_battery_toast: None,
            battery_bucket: None,
            battery_toast_bucket: None,
            battery_critical_readings: 0,
            battery_error_logged: false,
            exit_frame_drawn: false,
            start_note: None,
        }
    }

    /// Sets the version line `start` logs once the USB state is known.
    /// The caller (`folio run`) must not log it earlier: while the Mac has
    /// the drive, `log` holds the line in memory instead of writing it.
    pub fn set_version_line(&mut self, line: String) {
        self.start_note = Some(line);
    }

    pub fn start(&mut self) -> Result<(), HalError> {
        // Ask about USB first. While the Mac has the drive, nothing may be
        // written, and `prepare` creates folders and may rotate the log.
        self.usb_poll();
        if let Some(line) = self.start_note.take() {
            self.log(&line);
        }
        if self.usb_exported {
            self.log("start: the Mac has the drive; skipping folder setup");
        } else if let Err(e) = self.paths.prepare() {
            self.log(&format!("prepare: {e}"));
        }
        self.migrate_margins_file();
        let (lib, msg) = Library::load(&self.paths.library);
        self.lib = lib;
        if let Some(m) = msg {
            self.log(&m);
        }
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
        // AGENTS.md: the device must stay wakeable by touch. This value is
        // never reset to 0 at runtime, not even on exit.
        self.assert_keep_awake("start");
        // The battery schedule starts with the keep-awake one (when enabled).
        if self.battery_at.is_none() {
            self.battery_at = self.keep_awake_at;
        }
        if let Err(e) = self.wifi.set_enabled(false) {
            self.log(&format!("wifi off: {e:?}"));
        }
        self.clock_last = (self.clock_source)();
        self.refresh_listing("");
        // A read-back that is not `true` must be visible without SSH: the owner
        // sees it on the Library, not only in log.txt.
        if self.config.power.keep_awake && self.keep_awake_ok != Some(true) {
            if let Screen::Library { message, .. } = &mut self.screen {
                *message = Some(KEEP_AWAKE_TOAST.to_string());
            }
        }
        // The USB screen is already up if the Mac had the drive at start.
        if !self.usb_exported {
            match self.config.debug.open.clone() {
                Some(rel) => self.open_book(&rel),
                None => self.present(),
            }
        }
        self.check_display()
    }

    /// Handles one gesture. While asleep, any gesture (tap or power press) wakes.
    /// The power button is broken on this device, so a press while awake soft-sleeps
    /// (AGENTS.md). It never exits.
    pub fn on_gesture(&mut self, g: Gesture) -> Outcome {
        if self.sleeping {
            self.wake();
            return Outcome::Continue;
        }
        self.last_input = Instant::now();
        let (x, y, long) = match g {
            Gesture::Power => {
                self.do_sleep();
                return Outcome::Continue;
            }
            Gesture::Tap { x, y } => (x, y, false),
            Gesture::LongPress { x, y } => (x, y, true),
            Gesture::Swipe { .. }
            | Gesture::LongHold { .. }
            | Gesture::Release
            | Gesture::PinchMove { .. }
            | Gesture::PinchEnd { .. } => return Outcome::Continue,
        };
        // The one place touches are turned to match the picture (landscape).
        let (x, y) = self.touch_to_logical(x, y);
        let g = self.geom();
        match self.screen.clone() {
            Screen::Library {
                folder,
                page,
                selected,
                modal,
                ..
            } => match modal {
                Some(m) => self.on_modal(x, y, m),
                None => self.on_library(x, y, long, &folder, page, selected),
            },
            Screen::Reader { bar } => self.on_reader(x, y, bar),
            Screen::Upload => {
                let retry = matches!(self.upload_view, UploadView::NoWifi | UploadView::Error(_));
                match zones::upload_hit(g, x, y, retry) {
                    Hit::BarButton(0) => self.leave_upload(),
                    Hit::UploadRetry => self.enter_upload(),
                    Hit::Sleep => self.do_sleep(),
                    _ => {}
                }
                Outcome::Continue
            }
            Screen::EndOfBook => self.on_end_of_book(x, y),
            // The drive belongs to the Mac: taps only redraw this screen.
            Screen::Usb => {
                self.present();
                Outcome::Continue
            }
        }
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    // ----- Drawing -----

    /// Panel rotation for the current orientation.
    fn rotation(&self) -> Rotation {
        rotation_of(self.orientation)
    }

    /// The current orientation.
    pub fn orientation(&self) -> Orientation {
        self.orientation
    }

    /// Logical screen size: 600 x 800 in portrait, 800 x 600 in landscape.
    pub fn screen_size(&self) -> (u32, u32) {
        let (pw, ph) = self.display.size();
        self.rotation().logical_size(pw, ph)
    }

    /// Screen geometry for hit tests and layout.
    fn geom(&self) -> Geom {
        let (w, h) = self.screen_size();
        Geom::new(w, h)
    }

    /// A blank canvas of the logical screen size.
    fn new_canvas(&self) -> Canvas {
        let (w, h) = self.screen_size();
        Canvas::new(w, h)
    }

    /// Maps a touch on the panel to the logical screen.
    fn touch_to_logical(&self, x: i32, y: i32) -> (i32, i32) {
        let (pw, ph) = self.display.size();
        self.rotation().touch_to_logical(x, y, pw, ph)
    }

    /// The last frame in logical layout, from a panel frame (for screenshots).
    pub fn logical_frame(&self, panel: &[u8]) -> Option<Vec<u8>> {
        let (pw, ph) = self.display.size();
        self.rotation().from_panel(panel, pw, ph)
    }

    /// Shows a logical canvas: turned for the panel in landscape, always a
    /// full GC16 refresh.
    fn push(&mut self, canvas: &Canvas) {
        self.presents += 1;
        let (pw, ph) = self.display.size();
        let rotation = self.rotation();
        let rotated = match rotation {
            Rotation::None => None,
            _ => rotation.to_panel(&canvas.pixels, pw, ph),
        };
        let frame = rotated.as_deref().unwrap_or(&canvas.pixels);
        match self.display.present(frame, RefreshMode::Gc16Full) {
            Ok(()) => {
                self.present_failures = 0;
                self.shown = true;
            }
            Err(e) => {
                self.present_failures += 1;
                self.log(&format!("present ({}): {e:?}", self.present_failures));
                // A first screen that never appears is fatal. Later failures are
                // fatal only once they repeat MAX_PRESENT_FAILURES times in a row.
                if !self.shown || self.present_failures >= MAX_PRESENT_FAILURES {
                    self.display_fault = Some(e);
                }
            }
        }
    }

    /// Returns the display error that must stop `folio run`, if one was recorded.
    pub fn check_display(&mut self) -> Result<(), HalError> {
        match self.display_fault.take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn present(&mut self) {
        self.take_pending_keep_awake_toast();
        self.take_pending_battery_toast();
        let mut canvas = self.new_canvas();
        let screen = self.screen.clone();
        self.draw_screen(&screen, &mut canvas);
        // Reader text has an invisible sleep corner; the moon is in the menu bar.
        if !matches!(screen, Screen::Reader { bar: false }) {
            ui::draw_sleep_mark(&mut self.fonts, &mut canvas);
        }
        self.push(&canvas);
    }

    fn draw_screen(&mut self, screen: &Screen, c: &mut Canvas) {
        match screen {
            Screen::Library {
                folder,
                page,
                selected,
                message,
                modal,
            } => self.draw_library_screen(
                c,
                folder,
                *page,
                selected.as_deref(),
                message.as_deref(),
                modal.as_ref(),
            ),
            Screen::Reader { bar } => self.draw_reader(c, *bar),
            Screen::EndOfBook => {
                let title = self.reader_title();
                ui::draw_end_of_book(&mut self.fonts, c, &title);
            }
            Screen::Upload => ui::draw_upload(&mut self.fonts, c, &self.upload_view),
            Screen::Usb => ui::draw_message(&mut self.fonts, c, ui::USB_CONNECTED_TEXT),
        }
    }

    // ----- Library state helpers -----

    /// Appends a line to `log.txt`. While the Mac has the drive, the line is
    /// held in memory instead and written on eject (DESIGN §7.9).
    fn log(&self, msg: &str) {
        if self.usb_exported {
            let mut held = self.log_held.borrow_mut();
            if held.len() >= LOG_HELD_LINES {
                held.remove(0);
            }
            held.push(msg.to_string());
            return;
        }
        log_line(&self.paths.log, msg);
    }

    /// Writes a line to the app log (`log.txt`). For the run loop's own events.
    pub fn note(&self, msg: &str) {
        self.log(msg);
    }

    /// Called about every 500 ms by the main loop while awake and about every
    /// 2 s while soft-asleep. While asleep only keep-awake, USB polling and the
    /// resume check run: there are no redraws then.
    pub fn on_tick(&mut self) {
        // Before any early return: keep-awake is re-asserted while soft-asleep
        // and while the Mac has the drive too. lipc writes nothing to /mnt/us.
        self.keep_awake_tick_at(Instant::now());
        if self.exit_requested {
            return;
        }
        // First, so a plug-in wakes a soft sleep before anything else runs.
        self.usb_poll();
        if self.resume_check() {
            self.redraw();
        }
        if self.usb_exported || self.sleeping {
            return;
        }
        self.check_idle_at(Instant::now());
        if self.sleeping {
            return;
        }
        // Page counting only runs while awake: a sleeping device does no work.
        self.count_next_chapter();
        if matches!(self.screen, Screen::Upload)
            && self.upload.is_none()
            && matches!(self.upload_view, UploadView::TurningOn)
        {
            self.try_ready();
        }
        let mut names = Vec::new();
        if let Some(server) = &self.upload {
            for event in server.events().try_iter() {
                match event {
                    UploadEvent::Received(name) => names.push(name),
                }
            }
        }
        if names.is_empty() {
            return;
        }
        // An upload is activity: it keeps the idle soft sleep away.
        self.last_input = Instant::now();
        for name in &names {
            self.log(&format!("uploaded: {name}"));
            if let UploadView::Ready {
                received, total, ..
            } = &mut self.upload_view
            {
                *total += 1;
                received.push(name.clone());
                let excess = received.len().saturating_sub(5);
                received.drain(..excess);
            }
        }
        // One rescan for the whole drained batch (not one per file), so the
        // library stays current while the Upload screen is up and returning
        // to it shows the new books. One toast covers the batch too.
        self.scan_books();
        self.pending_toast = Some(if names.len() == 1 {
            format!("Uploaded {}", names[0])
        } else {
            format!("Uploaded {} books", names.len())
        });
        self.present();
    }

    /// Re-reads `config.toml` and applies it. A broken file gives defaults, as at start.
    fn reload_config(&mut self) {
        let (config, warning) = Config::load(&self.paths.config);
        if let Some(w) = warning {
            self.log(&format!("config: {w}"));
        }
        self.config = config;
        self.font_step = nearest_step(self.config.reader.size);
        self.settings.size_px = FONT_STEPS[self.font_step];
        self.settings.margin_px = self.config.reader.margins;
        // The Mac may have changed `[display] orientation`. No book is open
        // here (USB drops it), and the caller redraws the Library.
        if self.config.display.orientation != self.orientation {
            self.orientation = self.config.display.orientation;
            self.apply_screen_size();
        }
        self.migrate_margins_file();
        // Keep-awake is only ever set to 1 (AGENTS.md), so re-assert it.
        self.assert_keep_awake("config reload");
    }

    /// An older Folio wrote `margins = 40` (its default) to config.toml.
    /// `Config::parse` already reads that as 12; this writes 12 and the
    /// `margins_v2` marker back, so the file says what is used and a later
    /// 40 typed by the owner is kept. Never while the Mac has the drive.
    fn migrate_margins_file(&mut self) {
        if !self.writes_allowed() {
            return;
        }
        let Ok(text) = fs::read_to_string(&self.paths.config) else {
            return;
        };
        if !Config::needs_margin_write(&text) {
            return;
        }
        match Config::save_migrated_margins(&self.paths.config) {
            Ok(()) => self.log("config: margins 40 (old default) changed to 12"),
            Err(e) => self.log(&format!("config: margins not migrated: {e}")),
        }
    }

    /// Shows the "Returning to Kindle…" frame, unless the Mac has the drive.
    /// Runs once: `folio run` calls `shutdown` again after the Exit button's
    /// own shutdown, and the frame must not refresh twice.
    fn show_exit_frame(&mut self) {
        if self.usb_exported || self.exit_frame_drawn {
            return;
        }
        self.exit_frame_drawn = true;
        let mut canvas = self.new_canvas();
        ui::draw_exit(&mut self.fonts, &mut canvas);
        self.push(&canvas);
    }

    /// Saves the reading position and the library, stops the upload server,
    /// turns Wi-Fi off, and only then shows the exit frame. `folio run`
    /// calls this on every exit: the Exit button, a stop signal, keep-awake
    /// or battery exit, a display or input error, and a panic (§7.9). The
    /// saves are skipped while the Mac has the drive (`writes_allowed`).
    pub fn shutdown(&mut self) {
        if matches!(self.screen, Screen::Reader { .. } | Screen::EndOfBook) {
            self.save_position();
        }
        self.save_library();
        self.stop_upload();
        // Last, and guarded: a render panic here must not skip the saves
        // above or escape shutdown.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.show_exit_frame();
        }));
    }

    /// The Library's rotate button: switch portrait and landscape, save it
    /// to config.toml, and redraw the Library (full GC16) on the page that
    /// holds the same first row.
    fn toggle_orientation(&mut self, folder: &str, page: usize, selected: Option<String>) {
        let first = page * self.geom().lib_rows();
        self.orientation = self.orientation.flipped();
        self.config.display.orientation = self.orientation;
        if self.writes_allowed() {
            if let Err(e) = Config::save_orientation(&self.paths.config, self.orientation) {
                self.log(&format!("save orientation: {e}"));
            }
        }
        self.log(&format!("orientation: {}", self.orientation.as_str()));
        self.apply_screen_size();
        let page = first / self.geom().lib_rows();
        self.go_library(folder.to_string(), page, selected, None);
    }

    /// Lays the reader out again at the current orientation's size. The
    /// open book keeps its place by text offset; a PDF goes back to the top
    /// of its page at Fit-width.
    fn apply_screen_size(&mut self) {
        let (w, h) = self.screen_size();
        self.settings.width = w;
        self.settings.height = h;
        let Some(mut r) = self.reader.take() else {
            return;
        };
        let old = r.starts[r.page.min(r.starts.len() - 1)];
        let mut starts = page_starts(
            &mut self.fonts,
            &self.settings,
            &r.chapter,
            &mut r.book.images(),
        );
        if starts.is_empty() {
            starts.push((0, 0));
        }
        r.page = page_index_for(&starts, old).min(starts.len() - 1);
        r.starts = starts;
        r.pan = None;
        if r.counts.is_some() {
            let key = count_key(&self.settings, &r.book);
            let cached = self
                .lib
                .books
                .get(&r.rel)
                .and_then(|e| e.pages.as_ref())
                .and_then(|c| Counts::from_cache(c, key));
            r.counts = Some(cached.unwrap_or_else(|| {
                let mut counts = Counts::new(key);
                counts.set(r.chapter_idx, r.starts.len() as u32);
                counts
            }));
        }
        self.reader = Some(r);
    }
}

/// Format end-to-end tests (EPUB, PDF, TXT, Markdown), in their own file.
#[cfg(test)]
#[path = "../format_tests.rs"]
mod format_tests;

/// Landscape mode tests (rotate button, turned frame and touches, PDF scroll).
#[cfg(test)]
#[path = "../landscape_tests.rs"]
mod landscape_tests;

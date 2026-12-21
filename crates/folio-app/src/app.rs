//! Screen state machine: Library, Reader, EndOfBook, Upload, sleep and exit.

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
use crate::library::{self, Item, Library, Position};
use crate::pagecount::{self, Counts};
use crate::pdf_view;
use crate::resume::{self, ClockSample};
use crate::storage::{self, Paths};
use crate::ui::{self, LibraryRow, LibraryView, UploadView};
use crate::upload::{UploadEvent, UploadServer};
use crate::zones::{self, Geom, Hit, Key};

/// Cached library metadata, keyed by path relative to `books/`.
#[derive(Debug, Clone)]
struct CachedMetadata {
    meta: book::BookMetadata,
    modified: Option<SystemTime>,
    size: u64,
}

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

/// The font step nearest to a configured size in pixels.
fn nearest_step(px: f32) -> usize {
    (0..FONT_STEPS.len())
        .min_by(|&a, &b| {
            (FONT_STEPS[a] - px)
                .abs()
                .total_cmp(&(FONT_STEPS[b] - px).abs())
        })
        .unwrap_or(DEFAULT_FONT_STEP)
}

/// Strings and state the reader menu and footer need.
struct ReaderInfo {
    /// The book title, for the menu's title strip.
    title: String,
    /// The footer's left label: the current chapter's title, or the book title.
    footer_left: String,
    /// "Size 4/8" or "Zoom 150%".
    status: String,
    pdf: bool,
    zoom: usize,
    /// "Page 12 of 240 · 5%", for the menu's bottom panel.
    panel: String,
    /// "12 / 240", or "Ch 3/12 · 2/18" until the EPUB counts are known, for the footer.
    footer_right: String,
    fraction: f32,
    prev_on: bool,
    next_on: bool,
    /// Aa- or Zoom- is available.
    minus_on: bool,
    /// Aa+ or Zoom+ is available.
    plus_on: bool,
}

fn reader_info(r: &ReaderState, font_step: usize) -> ReaderInfo {
    let pdf = r.book.format == Format::Pdf;
    let txt = matches!(r.book.format, Format::Md | Format::Txt);
    let pages = r.starts.len().max(1);
    let page = r.page.min(pages - 1);
    let chapters = r.book.spine_len();
    // The book's page number, once every chapter of an EPUB is counted.
    let known = r
        .counts
        .as_ref()
        .and_then(|c| c.position(r.chapter_idx, page));
    let (fraction, place, footer_right) = if txt {
        let len = r.book.file_size().max(1);
        let byte = r.chapter.byte_of(r.starts[page].0 as usize).unwrap_or(0) as u64;
        let frac = (byte as f32 / len as f32).clamp(0.0, 1.0);
        (
            frac,
            format!("Page {} of {pages}", page + 1),
            format!("{} / {pages}", page + 1),
        )
    } else if pdf {
        let n = r.book.spine_len().max(1);
        let frac = (r.chapter_idx + 1) as f32 / n as f32;
        (
            frac,
            format!("Page {} of {n}", r.chapter_idx + 1),
            format!("{} / {n}", r.chapter_idx + 1),
        )
    } else {
        let n = chapters.max(1);
        (
            pagecount::fraction(known, r.chapter_idx, n, page, pages),
            pagecount::panel_text(known, r.chapter_idx, n, page, pages),
            pagecount::footer_text(known, r.chapter_idx, n, page, pages),
        )
    };
    let pct = (fraction * 100.0).round() as u32;
    let (prev_on, next_on) = if txt {
        (false, false)
    } else {
        (r.chapter_idx > 0, r.chapter_idx + 1 < chapters)
    };
    let status = if pdf {
        format!("Zoom {}%", pdf_view::ZOOMS[r.zoom])
    } else {
        format!("Size {}/{}", font_step + 1, FONT_STEPS.len())
    };
    // The footer names where you are: the chapter's TOC label, else its first
    // heading (EPUB); the last heading before the page (Markdown); the book
    // title when there is nothing better (TXT, PDF, or a chapter with no title).
    let footer_left = match r.book.format {
        Format::Pdf | Format::Txt => r.book.title.clone(),
        Format::Epub => r
            .book
            .chapter_title(r.chapter_idx)
            .or_else(|| r.chapter.first_heading())
            .unwrap_or_else(|| r.book.title.clone()),
        Format::Md => r
            .chapter
            .heading_at_or_before(r.starts[page].0 as usize)
            .unwrap_or_else(|| r.book.title.clone()),
    };
    ReaderInfo {
        title: r.book.title.clone(),
        footer_left,
        status,
        pdf,
        zoom: r.zoom,
        panel: format!("{place} · {pct}%"),
        footer_right,
        fraction,
        prev_on,
        next_on,
        minus_on: if pdf { r.zoom > 0 } else { font_step > 0 },
        plus_on: if pdf {
            r.zoom + 1 < pdf_view::ZOOMS.len()
        } else {
            font_step + 1 < FONT_STEPS.len()
        },
    }
}

/// "Home", or the folder path with " › " between levels ("Fiction › Classics").
fn folder_title(folder: &str) -> String {
    if folder.is_empty() {
        "Home".to_string()
    } else {
        format!("Home › {}", folder.replace('/', " › "))
    }
}

/// Size for the meta line: "320 KB", "1.8 MB".
fn human_size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes / 1024).max(1))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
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

/// PDF page geometry in the view. Portrait fits the whole page; landscape
/// fits the page's width to the view (it scrolls down, see `page_next`).
fn pdf_fit(landscape: bool, src_w: u32, src_h: u32, vw: u32, vh: u32, zoom: u32) -> pdf_view::Fit {
    if !landscape {
        return pdf_view::fit(src_w, src_h, vw, vh, zoom);
    }
    let (sw, sh) = (src_w.max(1) as f32, src_h.max(1) as f32);
    let scale = vw as f32 / sw * zoom as f32 / 100.0;
    pdf_view::Fit {
        scale,
        w: sw * scale,
        h: sh * scale,
    }
}

/// View height to render a PDF page for. Landscape fits the width only, so
/// the page is rendered for an unbounded height: 1:1 at the 800 px width.
fn pdf_render_h(landscape: bool, vh: u32) -> u32 {
    if landscape {
        u32::from(u16::MAX)
    } else {
        vh
    }
}

/// The pan to draw with. A landscape page with no pan starts at its top,
/// not centred.
fn pdf_pan(landscape: bool, pan: Option<(i32, i32)>) -> Option<(i32, i32)> {
    if landscape {
        Some(pan.unwrap_or((0, 0)))
    } else {
        pan
    }
}

/// The page-count cache key for `book` laid out with `settings`.
fn count_key(settings: &Settings, book: &Book) -> pagecount::Key {
    pagecount::Key::new(
        settings.size_px,
        settings.margin_px,
        book.spine_len(),
        book.file_size(),
    )
    .with_landscape(settings.width > settings.height)
}

/// Lay out chapter `idx` into `r`. Returns false if the chapter cannot be read.
fn load_chapter(fonts: &mut Fonts, settings: &Settings, r: &mut ReaderState, idx: usize) -> bool {
    let Ok(ch) = r.book.chapter(idx) else {
        return false;
    };
    let mut starts = page_starts(fonts, settings, &ch, &mut r.book.images());
    if starts.is_empty() {
        starts.push((0, 0));
    }
    r.starts = starts;
    r.chapter = ch;
    r.chapter_idx = idx;
    true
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

    /// Sets `preventScreenSaver 1` (never 0, AGENTS.md) and reads it back. Logs
    /// the first result and every change of result. One unconfirmed start or
    /// periodic check is a warning (toast); two in a row request exit to the
    /// stock UI, because staying could mean an unwakeable suspend.
    fn assert_keep_awake(&mut self, why: &str) {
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
    /// Library screen; otherwise keeps it pending until the Library is shown
    /// (never a redraw while soft-asleep or while the Mac has the drive).
    fn queue_keep_awake_toast(&mut self) {
        self.pending_keep_awake = true;
        if !self.shown || self.sleeping || self.usb_exported {
            return;
        }
        if matches!(self.screen, Screen::Library { .. }) {
            self.present();
        }
    }

    /// The read-back confirmed again: drop the pending toast and a Library
    /// message that is still the keep-awake toast.
    fn clear_keep_awake_toast(&mut self) {
        self.pending_keep_awake = false;
        let was_toast = if let Screen::Library { message, .. } = &mut self.screen {
            if message.as_deref() == Some(KEEP_AWAKE_TOAST) {
                *message = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        if was_toast && self.shown && !self.sleeping && !self.usb_exported {
            self.present();
        }
    }

    /// Shows a pending keep-awake toast the first time the Library is drawn
    /// awake. While asleep or exported it stays pending.
    fn take_pending_keep_awake_toast(&mut self) {
        if !self.pending_keep_awake || self.sleeping || self.usb_exported {
            return;
        }
        if let Screen::Library { message, .. } = &mut self.screen {
            *message = Some(KEEP_AWAKE_TOAST.to_string());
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
    /// Library toast; at `BATTERY_CRITICAL_PCT` or below it requests exit to
    /// the stock UI, like keep-awake lost twice. An unreadable level (for
    /// example an unverified fact) is logged once and ignored.
    fn check_battery(&mut self) {
        match self.power.battery_percent() {
            Ok(pct) => {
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
                self.battery_critical_readings = 0;
                if !self.battery_error_logged {
                    self.battery_error_logged = true;
                    self.log(&format!("battery: cannot read level ({e:?}); ignoring"));
                }
            }
        }
    }

    /// Queues the low-battery toast. Shows it at once on an awake Library;
    /// otherwise it stays pending (never a redraw while soft-asleep or while
    /// the Mac has the drive), like the keep-awake toast.
    fn queue_battery_toast(&mut self, pct: u8) {
        let msg = format!("Battery low: {pct}%. Charge soon.");
        let showing = matches!(&self.screen, Screen::Library { message: Some(m), .. } if m == &msg);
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
            || matches!(&self.screen, Screen::Library { message: Some(m), .. } if m == KEEP_AWAKE_TOAST);
        self.pending_battery_toast = Some(msg);
        if keep_awake_up {
            return;
        }
        if !self.shown || self.sleeping || self.usb_exported {
            return;
        }
        if matches!(self.screen, Screen::Library { .. }) {
            self.present();
        }
    }

    /// The battery recovered: drop the pending toast and a Library message
    /// that is still the low-battery toast.
    fn clear_battery_toast(&mut self) {
        self.pending_battery_toast = None;
        let was_toast = if let Screen::Library { message, .. } = &mut self.screen {
            if message
                .as_deref()
                .is_some_and(|m| m.starts_with("Battery low:"))
            {
                *message = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        if was_toast && self.shown && !self.sleeping && !self.usb_exported {
            self.present();
        }
    }

    /// Shows a pending low-battery toast the first time the Library is drawn
    /// awake. While asleep or exported it stays pending.
    fn take_pending_battery_toast(&mut self) {
        if self.sleeping || self.usb_exported {
            return;
        }
        if let Screen::Library { message, .. } = &mut self.screen {
            // `present` shows a pending keep-awake toast first; the battery
            // toast must never overwrite it and stays pending behind it.
            if message.as_deref() == Some(KEEP_AWAKE_TOAST) {
                return;
            }
            if let Some(msg) = self.pending_battery_toast.take() {
                *message = Some(msg);
            }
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

    fn page_count(&self) -> usize {
        self.listing.len().div_ceil(self.geom().lib_rows()).max(1)
    }

    /// Draws the library, then the modal (if any) over it.
    fn draw_library_screen(
        &mut self,
        c: &mut Canvas,
        folder: &str,
        page: usize,
        selected: Option<&str>,
        message: Option<&str>,
        modal: Option<&Modal>,
    ) {
        let pages = self.page_count();
        let page = page.min(pages - 1);
        let rows_per_page = self.geom().lib_rows();
        let start = page * rows_per_page;
        let rows: Vec<LibraryRow> = self
            .listing
            .iter()
            .skip(start)
            .take(rows_per_page)
            .map(|item| self.library_row(item, selected))
            .collect();
        let title = folder_title(folder);
        let actions = [
            !folder.is_empty(),
            true,
            selected.is_some(),
            selected.is_some(),
        ];
        let view = LibraryView {
            title: &title,
            rows: &rows,
            actions,
            page,
            pages,
            toast: message,
            empty: self.listing.is_empty(),
        };
        ui::draw_library(&mut self.fonts, c, &view);

        match modal {
            None => {}
            Some(Modal::Delete { rel }) => {
                let body = self.delete_question(rel);
                ui::draw_delete_confirm(&mut self.fonts, c, &body);
            }
            Some(Modal::Move { rel, page }) => {
                let dests = self.move_targets(folder, rel);
                let per_page = self.geom().move_rows();
                let mpages = dests.len().div_ceil(per_page).max(1);
                let mpage = (*page).min(mpages - 1);
                let labels: Vec<String> = dests
                    .iter()
                    .skip(mpage * per_page)
                    .take(per_page)
                    .map(|d| folder_title(d))
                    .collect();
                ui::draw_move_picker(&mut self.fonts, c, &labels, mpage, mpages);
            }
            Some(Modal::NewFolder {
                name,
                numeric,
                error,
                ..
            }) => {
                ui::draw_new_folder(&mut self.fonts, c, name, *numeric, error.as_deref());
            }
        }
    }

    /// One row for the library list.
    fn library_row(&self, item: &Item, selected: Option<&str>) -> LibraryRow {
        let is_selected = selected == Some(item.rel());
        match item {
            Item::Folder { name, rel } => {
                let n = library::direct_count(&self.paths.books, rel);
                LibraryRow {
                    name: name.clone(),
                    meta: format!("Folder · {n} {}", if n == 1 { "item" } else { "items" }),
                    is_folder: true,
                    selected: is_selected,
                }
            }
            Item::Book { rel, .. } => {
                let meta = self.book_metadata(rel);
                LibraryRow {
                    name: meta.title.clone(),
                    meta: self.book_meta_line(rel, &meta),
                    is_folder: false,
                    selected: is_selected,
                }
            }
        }
    }

    /// "EPUB · 1.8 MB · 42%" for a book. "Not started" replaces the percentage
    /// until the book is first opened.
    fn book_meta_line(&self, rel: &str, meta: &book::BookMetadata) -> String {
        let path = self.paths.books.join(rel);
        let lower = rel.to_ascii_lowercase();
        let kind = if fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            "MD"
        } else if lower.ends_with(".epub") {
            "EPUB"
        } else if lower.ends_with(".pdf") {
            "PDF"
        } else if lower.ends_with(".md") {
            "MD"
        } else {
            "TXT"
        };
        let size = match fs::metadata(&path) {
            Ok(m) if m.is_file() => Some(human_size(m.len())),
            _ => None,
        };
        let progress = match self.lib.books.get(rel).filter(|e| e.opened.is_some()) {
            None => "Not started".to_string(),
            Some(e) => {
                let pct = if kind == "EPUB" || kind == "PDF" {
                    let n = meta.chapters.max(1) as u64;
                    (e.pos.spine as u64 * 100 / n).min(100)
                } else {
                    let len = fs::metadata(&path).map_or(0, |m| m.len());
                    e.pos
                        .byte
                        .saturating_mul(100)
                        .checked_div(len)
                        .unwrap_or(0)
                        .min(100)
                };
                format!("{pct}%")
            }
        };
        match size {
            Some(size) => format!("{kind} · {size} · {progress}"),
            None => format!("{kind} · {progress}"),
        }
    }

    /// Question for the delete dialog.
    fn delete_question(&self, rel: &str) -> String {
        let path = self.paths.books.join(rel);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        if fs::metadata(&path).is_ok_and(|m| m.is_dir()) && library::is_plain_folder(&path) {
            let n = library::count_books(&self.paths.books, rel);
            format!(
                "Delete folder “{name}” and its {n} {}?",
                if n == 1 { "book" } else { "books" }
            )
        } else {
            let title = self.book_metadata(rel).title;
            format!("Delete “{title}”?")
        }
    }

    /// Folders a selected item can move to, Home first. Excludes the folder
    /// the item is in, and for a folder, itself and everything inside it.
    fn move_targets(&self, folder: &str, rel: &str) -> Vec<String> {
        let mut out = vec![String::new()];
        let is_folder = library::is_plain_folder(&self.paths.books.join(rel));
        let height = if is_folder {
            library::subtree_height(&self.paths.books, rel)
        } else {
            0
        };
        for dir in library::all_folders(&self.paths.books) {
            if dir == folder || dir == rel || dir.starts_with(&format!("{rel}/")) {
                continue;
            }
            if is_folder && library::depth_of(&dir) + 1 + height > library::MAX_DEPTH {
                continue;
            }
            out.push(dir);
        }
        out.retain(|d| d != folder);
        out
    }

    /// The reader: the page, then the menu or the footer over it.
    fn draw_reader(&mut self, c: &mut Canvas, menu: bool) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        let info = reader_info(r, self.font_step);
        // The first page line that the menu's title strip does not cut.
        let mut text_top = 0;
        if r.book.format == Format::Pdf {
            self.draw_pdf_page(c);
        } else if let Some(r) = self.reader.as_mut() {
            let start = r.starts[r.page];
            let page = paginate_from(
                &mut self.fonts,
                &self.settings,
                &r.chapter,
                start,
                &mut r.book.images(),
            );
            render(&mut self.fonts, &page, c);
            // No line starts below the strip: the rest of the band is empty.
            text_top = first_line_top_below(&page, ui::MENU_BAR_BOTTOM).unwrap_or(c.height);
        }
        if menu {
            let m = ui::ReaderMenu {
                title: &info.title,
                status: &info.status,
                pdf: info.pdf,
                pad: info.pdf && info.zoom > 0,
                progress: &info.panel,
                fraction: info.fraction,
                prev_on: info.prev_on,
                next_on: info.next_on,
                minus_on: info.minus_on,
                plus_on: info.plus_on,
                text_top,
            };
            ui::draw_reader_menu(&mut self.fonts, c, &m);
        } else {
            draw_footer(
                &mut self.fonts,
                c,
                &self.settings,
                &info.footer_left,
                &info.footer_right,
                info.fraction,
            );
        }
    }

    /// The PDF page at the current zoom and pan, in the content area.
    fn draw_pdf_page(&mut self, c: &mut Canvas) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.geom().landscape();
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let (idx, zoom, pan) = (r.chapter_idx, pdf_view::ZOOMS[r.zoom], r.pan);
        // Rendered for this view and zoom, so `draw` copies it 1:1.
        let Some(img) = r
            .book
            .pdf_view_image(idx, vw, pdf_render_h(landscape, vh), zoom)
        else {
            return;
        };
        let f = pdf_fit(landscape, img.w, img.h, vw, vh, zoom);
        let off = pdf_view::offset(f, vw, vh, pdf_pan(landscape, pan));
        pdf_view::draw(img, f, off, vw, vh, PDF_VIEW_TOP, c);
    }

    /// The PDF content area: the full width, between the top and bottom margins.
    fn pdf_view_size(&self) -> (u32, u32) {
        let (w, h) = self.screen_size();
        (w, h.saturating_sub(PDF_VIEW_TOP + PDF_VIEW_BOTTOM))
    }

    /// Landscape PDF at Fit: the page's top offset in the view, the lowest
    /// it may go (its bottom edge on the view's bottom), and the scroll step.
    /// `None` in portrait, when zoomed, or without a page image.
    fn pdf_scroll_state(&mut self) -> Option<(i32, i32, i32)> {
        if !self.geom().landscape() {
            return None;
        }
        let (vw, vh) = self.pdf_view_size();
        let r = self.reader.as_mut()?;
        if r.book.format != Format::Pdf || r.zoom != 0 {
            return None;
        }
        let zoom = pdf_view::ZOOMS[0];
        let img = r
            .book
            .pdf_view_image(r.chapter_idx, vw, pdf_render_h(true, vh), zoom)?;
        let f = pdf_fit(true, img.w, img.h, vw, vh, zoom);
        let (_, y) = pdf_view::offset(f, vw, vh, pdf_pan(true, r.pan));
        let lo = (vh as f32 - f.h).floor().min(0.0) as i32;
        let step = (vh as i32 - PDF_SCROLL_OVERLAP).max(1);
        Some((y, lo, step))
    }

    fn reader_title(&self) -> String {
        self.reader
            .as_ref()
            .map(|r| self.book_metadata(&r.rel).title)
            .unwrap_or_default()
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

    /// False while the Mac has the drive. Every write to `/mnt/us` checks this.
    fn writes_allowed(&self) -> bool {
        !self.usb_exported
    }

    fn save_library(&self) {
        if !self.writes_allowed() {
            return;
        }
        if let Err(e) = self.lib.save(&self.paths.library) {
            self.log(&format!("save library: {e}"));
        }
    }

    /// Reload the folder listing. Returns false if the folder is not there.
    fn refresh_listing(&mut self, folder: &str) -> bool {
        match library::list_folder(&self.paths.books, folder) {
            Ok(items) => {
                self.listing = items;
                true
            }
            Err(_) => {
                self.listing.clear();
                false
            }
        }
    }

    /// Cache key for `path`: its mtime and size, or for a folder book
    /// (a directory) the newest mtime and total size of its direct files.
    /// A directory's own mtime/size do not change when a file inside it
    /// is edited, so the folder entries must be summed instead.
    fn cache_key(path: &Path) -> (Option<SystemTime>, u64) {
        let Ok(meta) = fs::metadata(path) else {
            return (None, 0);
        };
        if !meta.is_dir() {
            return (meta.modified().ok(), meta.len());
        }
        let mut newest: Option<SystemTime> = None;
        let mut total: u64 = 0;
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else { continue };
                if !ft.is_file() {
                    continue;
                }
                let Ok(m) = entry.metadata() else {
                    continue;
                };
                total += m.len();
                if let Ok(modified) = m.modified() {
                    newest = Some(newest.map_or(modified, |n| n.max(modified)));
                }
            }
        }
        (newest, total)
    }

    /// Metadata for `rel`, or `None` when the book cannot be opened, so a
    /// failed read is never cached and is retried on the next refresh.
    /// (Same fields as `book::metadata`, from the one open.)
    fn try_metadata(books_dir: &Path, rel: &str) -> Option<book::BookMetadata> {
        let b = book::Book::open(books_dir, rel).ok()?;
        Some(book::BookMetadata {
            pages: (b.format == Format::Pdf).then(|| b.spine_len()),
            chapters: b.spine_len(),
            title: b.title,
            author: b.author,
        })
    }

    /// Rebuild the in-memory metadata cache from the current library.
    /// Called after any scan/upload/delete that changes the set of books.
    fn refresh_metadata(&mut self) {
        let books_dir = &self.paths.books;
        let rels: Vec<String> = self.lib.books.keys().cloned().collect();
        let books = &self.lib.books;
        self.metadata_cache.retain(|rel, _| books.contains_key(rel));
        for rel in rels {
            let path = books_dir.join(&rel);
            let (modified, size) = Self::cache_key(&path);
            let unchanged = self
                .metadata_cache
                .get(&rel)
                .is_some_and(|c| c.modified == modified && c.size == size);
            if unchanged {
                continue;
            }
            // A failed open is not cached: drop any stale entry and retry
            // on the next refresh.
            match Self::try_metadata(books_dir, &rel) {
                Some(meta) => {
                    self.metadata_cache.insert(
                        rel,
                        CachedMetadata {
                            meta,
                            modified,
                            size,
                        },
                    );
                }
                None => {
                    self.metadata_cache.remove(&rel);
                }
            }
        }
    }

    /// Title/author/page-count for `rel`, preferring the cache and falling back
    /// to a fresh read when the file has changed since the cache was built.
    fn book_metadata(&self, rel: &str) -> book::BookMetadata {
        let path = self.paths.books.join(rel);
        if let Some(cached) = self.metadata_cache.get(rel) {
            let (modified, size) = Self::cache_key(&path);
            if modified == cached.modified && size == cached.size {
                return cached.meta.clone();
            }
        }
        book::metadata(&self.paths.books, rel)
    }

    /// The folder on screen, or Home when another screen is shown.
    fn library_folder(&self) -> String {
        match &self.screen {
            Screen::Library { folder, .. } => folder.clone(),
            _ => String::new(),
        }
    }

    /// Clears the Library toast (and any pending upload toast, so a tap
    /// cannot resurrect one). Returns true when a toast was visible. The
    /// caller decides on a redraw: see `present_if_toast_cleared`.
    fn clear_library_toast(&mut self) -> bool {
        self.pending_toast = None;
        if let Screen::Library { message, .. } = &mut self.screen {
            message.take().is_some()
        } else {
            false
        }
    }

    /// After a tap cleared a visible toast, redraws once only when nothing
    /// in that tap redrew already. A tap that produced a new toast replaced
    /// the cleared one through its own present, so it never lands here with
    /// the old toast still counted as visible.
    fn present_if_toast_cleared(&mut self, was_visible: bool, presents_before: u64) {
        if was_visible && self.presents == presents_before {
            self.present();
        }
    }

    /// Show the library at `folder`, page `page`. Falls back to Home if the
    /// folder has gone, and drops a selection that is no longer listed.
    fn go_library(
        &mut self,
        folder: String,
        page: usize,
        selected: Option<String>,
        message: Option<String>,
    ) {
        // Building a Library screen always consumes the pending upload
        // toast: an explicit message is newer and wins (the pending one is
        // dropped), otherwise the pending toast is the one shown. It must
        // never resurface on a later, unrelated visit.
        let pending = self.pending_toast.take();
        let message = message.or(pending);
        let (folder, message) = if self.refresh_listing(&folder) {
            (folder, message)
        } else {
            self.refresh_listing("");
            // A failed listing does not discard the toast: it is shown at
            // Home instead of the folder notice.
            (
                String::new(),
                message.or_else(|| Some("That folder is gone.".to_string())),
            )
        };
        let selected = selected.filter(|rel| self.listing.iter().any(|i| i.rel() == rel));
        let page = page.min(self.page_count() - 1);
        self.screen = Screen::Library {
            folder,
            page,
            selected,
            message,
            modal: None,
        };
        self.present();
    }

    /// Replace the open modal on the library screen. Does nothing elsewhere.
    fn set_modal(&mut self, modal: Option<Modal>) {
        if let Screen::Library { modal: m, .. } = &mut self.screen {
            *m = modal;
        }
        self.present();
    }

    /// Stores the library after a change and rebuilds the metadata cache.
    fn after_change(&mut self) {
        self.save_library();
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
    }

    /// Delete the item at `rel` and its reading positions. Shows the result.
    fn delete_item(&mut self, rel: &str, folder: &str, page: usize) {
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        let message = match storage::delete_book(&self.paths, &mut self.lib, rel) {
            Ok(()) => format!("Deleted “{name}”"),
            Err(e) => format!("Delete failed: {e}"),
        };
        self.after_change();
        self.go_library(folder.to_string(), page, None, Some(message));
    }

    /// Move the item at `rel` into `dest` and show where it went.
    fn move_item(&mut self, rel: &str, dest: &str, folder: &str) {
        let message = match storage::move_item(&self.paths, &mut self.lib, rel, dest) {
            Ok(_new_rel) => {
                self.after_change();
                let label = if dest.is_empty() {
                    "Home".to_string()
                } else {
                    dest.rsplit('/').next().unwrap_or(dest).to_string()
                };
                format!("Moved to {label}")
            }
            Err(e) => format!("Move failed: {e}"),
        };
        self.go_library(folder.to_string(), 0, None, Some(message));
    }

    // ----- Opening and leaving books -----

    fn open_book(&mut self, rel: &str) {
        let mut canvas = self.new_canvas();
        ui::draw_message(&mut self.fonts, &mut canvas, "Opening…");
        self.push(&canvas);
        match self.load_book(rel) {
            Ok(r) => {
                self.reader = Some(r);
                self.screen = Screen::Reader { bar: false };
                self.save_position();
                self.present();
            }
            Err(msg) => {
                let folder = self.library_folder();
                self.go_library(folder, 0, None, Some(msg));
            }
        }
    }

    fn load_book(&mut self, rel: &str) -> Result<ReaderState, String> {
        let mut book = Book::open(&self.paths.books, rel).map_err(|e| e.to_string())?;
        self.lib.record_open(rel);
        let Some(pos) = self.lib.books.get(rel).map(|e| e.pos) else {
            return Err("Book not in library".to_string());
        };
        let spine_len = book.spine_len().max(1);
        let idx = (pos.spine as usize).min(spine_len - 1);
        let chapter = book.chapter(idx).map_err(|e| e.to_string())?;
        let mut starts = page_starts(
            &mut self.fonts,
            &self.settings,
            &chapter,
            &mut book.images(),
        );
        if starts.is_empty() {
            starts.push((0, 0));
        }
        let page = page_index_for(&starts, (pos.block, pos.char));
        let counts = (book.format == Format::Epub).then(|| {
            let key = count_key(&self.settings, &book);
            self.lib
                .books
                .get(rel)
                .and_then(|e| e.pages.as_ref())
                .and_then(|cached| Counts::from_cache(cached, key))
                .unwrap_or_else(|| {
                    let mut c = Counts::new(key);
                    c.set(idx, starts.len() as u32);
                    c
                })
        });
        Ok(ReaderState {
            rel: rel.to_string(),
            book,
            chapter_idx: idx,
            chapter,
            starts,
            page,
            zoom: 0,
            pan: None,
            counts,
        })
    }

    /// Back to the library, in the folder the book is in, with the book selected.
    fn return_to_library(&mut self) {
        let Some(rel) = self.reader.as_ref().map(|r| r.rel.clone()) else {
            self.go_library(String::new(), 0, None, None);
            return;
        };
        let folder = rel
            .rsplit_once('/')
            .map_or(String::new(), |(f, _)| f.to_string());
        self.refresh_listing(&folder);
        let index = self
            .listing
            .iter()
            .position(|i| i.rel() == rel)
            .unwrap_or(0);
        let rows_per_page = self.geom().lib_rows();
        self.go_library(folder, index / rows_per_page, Some(rel), None);
    }

    fn save_position(&mut self) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        if !self.writes_allowed() {
            return;
        }
        let (block, ch) = r.starts[r.page];
        let pos = Position {
            spine: r.chapter_idx as u32,
            block,
            char: ch,
            byte: r.chapter.byte_of(block as usize).unwrap_or(0) as u64,
        };
        self.lib.set_position(&r.rel, pos);
        if let Err(e) = self.lib.save(&self.paths.library) {
            log_line(&self.paths.log, &format!("save library: {e}"));
        }
    }

    // ----- Page turns -----

    fn page_next(&mut self) {
        // Landscape PDF at Fit: scroll down one screen before the next page.
        if let Some((y, lo, step)) = self.pdf_scroll_state() {
            if y > lo {
                if let Some(r) = self.reader.as_mut() {
                    r.pan = Some((0, (y - step).max(lo)));
                }
                self.present();
                return;
            }
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        // Turning a page while zoomed keeps the zoom but goes back to the
        // top-left of the new page (v2 `turn`); Fit has no pan to reset.
        let zoomed_pdf = r.book.format == Format::Pdf && r.zoom > 0;
        if r.page + 1 < r.starts.len() {
            r.page += 1;
            r.pan = zoomed_pdf.then_some((0, 0));
        } else if r.chapter_idx + 1 < r.book.spine_len() {
            let next = r.chapter_idx + 1;
            if !load_chapter(&mut self.fonts, &self.settings, r, next) {
                return;
            }
            r.page = 0;
            r.pan = zoomed_pdf.then_some((0, 0));
        } else {
            self.screen = Screen::EndOfBook;
        }
        self.save_position();
        self.present();
    }

    fn page_prev(&mut self) {
        // Landscape PDF at Fit: scroll up one screen, then the previous page
        // opens at its bottom.
        let scroll = self.pdf_scroll_state();
        if let Some((y, _, step)) = scroll {
            if y < 0 {
                if let Some(r) = self.reader.as_mut() {
                    r.pan = Some((0, (y + step).min(0)));
                }
                self.present();
                return;
            }
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let zoomed_pdf = r.book.format == Format::Pdf && r.zoom > 0;
        if r.page > 0 {
            r.page -= 1;
            r.pan = zoomed_pdf.then_some((0, 0));
        } else if r.chapter_idx > 0 {
            let prev = r.chapter_idx - 1;
            if !load_chapter(&mut self.fonts, &self.settings, r, prev) {
                return;
            }
            r.page = r.starts.len() - 1;
            r.pan = if scroll.is_some() {
                Some((0, PDF_PAN_BOTTOM))
            } else {
                zoomed_pdf.then_some((0, 0))
            };
        } else {
            return;
        }
        self.save_position();
        self.present();
    }

    fn set_bar(&mut self, on: bool) {
        self.screen = Screen::Reader { bar: on };
        self.present();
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
    fn do_sleep(&mut self) {
        // The drive belongs to the Mac while it is exported: no soft sleep then.
        if self.usb_exported {
            return;
        }
        let reading = matches!(self.screen, Screen::Reader { .. } | Screen::EndOfBook);
        if reading {
            self.save_position();
        }
        self.stop_upload();
        self.save_library();
        if matches!(self.screen, Screen::Upload) {
            // Wake up where Upload was opened from, not on a dead Upload
            // screen. Building that Library consumes the pending upload
            // toast, so it shows once on wake and never again; returning to
            // the reader leaves the toast pending for the next Library visit.
            self.scan_books();
            self.scanned_upload_total = 0;
            match self.upload_from.clone() {
                UploadFrom::Library { folder, page } => {
                    let message = self.pending_toast.take();
                    let (folder, message) = if self.refresh_listing(&folder) {
                        (folder, message)
                    } else {
                        self.refresh_listing("");
                        (
                            String::new(),
                            message.or_else(|| Some("That folder is gone.".to_string())),
                        )
                    };
                    let page = page.min(self.page_count() - 1);
                    self.screen = Screen::Library {
                        folder,
                        page,
                        selected: None,
                        message,
                        modal: None,
                    };
                }
                UploadFrom::Reader => {
                    self.screen = Screen::Reader { bar: false };
                }
            }
        }
        self.sleeping = true;
        self.show_sleep_frame();
    }

    fn show_sleep_frame(&mut self) {
        let mut canvas = self.new_canvas();
        ui::draw_sleep(&mut self.fonts, &mut canvas);
        self.push(&canvas);
    }

    /// Leaves soft sleep. Redraws the screen that was up, with a full refresh.
    fn wake(&mut self) {
        self.sleeping = false;
        self.last_input = Instant::now();
        // Resume detection is not needed here: the redraw happens either way.
        self.clock_last = (self.clock_source)();
        // Waking onto the Library is building a Library screen, so it
        // consumes the pending upload toast like `go_library` does: it
        // fills an empty message slot and is dropped behind a newer one.
        // On any other screen it stays pending for the next Library visit.
        if let Screen::Library { message, .. } = &mut self.screen {
            let pending = self.pending_toast.take();
            if message.is_none() {
                *message = pending;
            }
        }
        self.present();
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
    fn resume_check(&mut self) -> bool {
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
    fn redraw(&mut self) {
        if self.sleeping {
            self.show_sleep_frame();
        } else {
            self.present();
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

    // ----- Upload (DESIGN §7.7, §7.9) -----

    /// Shows the Upload screen and turns Wi-Fi on. The address is found by `try_ready`.
    fn enter_upload(&mut self) {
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
    fn try_ready(&mut self) {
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

    /// Lays out one more EPUB chapter to count its pages (spec: Reader footer).
    /// One chapter per tick keeps input responsive. When the whole book is
    /// counted, the counts are cached in `library.json`.
    fn count_next_chapter(&mut self) {
        if !matches!(self.screen, Screen::Reader { .. } | Screen::EndOfBook) {
            return;
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let Some(counts) = r.counts.as_mut() else {
            return;
        };
        let Some(idx) = counts.next_unknown() else {
            return;
        };
        let (pages, failed) = match r.book.chapter(idx) {
            Ok(ch) => (
                page_starts(&mut self.fonts, &self.settings, &ch, &mut r.book.images()).len()
                    as u32,
                false,
            ),
            Err(_) => (1, true),
        };
        counts.set(idx, pages);
        let done = counts.to_cached();
        let rel = r.rel.clone();
        if failed {
            self.log(&format!(
                "page count: chapter {idx} of {rel} cannot be read"
            ));
        }
        if let Some(cached) = done {
            self.lib.books.entry(rel).or_default().pages = Some(cached);
            self.save_library();
        }
    }

    // ----- USB drive mode (DESIGN §7.9) -----

    /// Reads the USB state and acts on a change. Returns true when the drive was
    /// just exported or just ejected. Only a clear read changes the state: an
    /// unreadable or unknown one keeps it, so a flaky read cannot eject the drive.
    fn usb_poll(&mut self) -> bool {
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
        self.usb_exported = true;
        DRIVE_EXPORTED.store(true, Ordering::SeqCst);
        // Logged after the flag is set, so the line is held, not written.
        self.log("USB: the Mac has the drive; writes stop until eject");
        self.reader = None;
        self.stop_upload();
        self.sleeping = false;
        self.screen = Screen::Usb;
        self.present();
    }

    /// The Mac released the drive. Rescan books, re-read config, return to the
    /// Library. The upload server stays off: it runs only on the Upload screen.
    fn usb_eject(&mut self) {
        self.usb_exported = false;
        DRIVE_EXPORTED.store(false, Ordering::SeqCst);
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
        self.go_library(
            String::new(),
            0,
            None,
            Some("USB ejected. Library updated.".to_string()),
        );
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

    /// Stops the upload server and turns Wi-Fi off.
    fn stop_upload(&mut self) {
        if let Some(server) = self.upload.take() {
            server.stop();
        }
        if let Err(e) = self.wifi.set_enabled(false) {
            self.log(&format!("wifi off: {e:?}"));
        }
    }

    /// Adds any new files to the library, refreshes cached metadata and saves it.
    fn scan_books(&mut self) {
        #[cfg(test)]
        {
            self.scan_count += 1;
        }
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
        self.scanned_upload_total = self.upload_total();
        self.save_library();
    }

    /// Uploads received so far in this Upload session.
    fn upload_total(&self) -> usize {
        match &self.upload_view {
            UploadView::Ready { total, .. } => *total,
            _ => 0,
        }
    }

    /// Done on the Upload screen: Wi-Fi off, server stopped, and back to
    /// where Upload was opened from (the same library folder and page, or the
    /// book page with the menu hidden).
    fn leave_upload(&mut self) {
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

    // ----- Gesture dispatch per screen -----

    fn on_library(
        &mut self,
        x: i32,
        y: i32,
        long: bool,
        folder: &str,
        page: usize,
        selected: Option<String>,
    ) -> Outcome {
        // Any tap on the Library clears its toast (owner decision: toasts
        // stay until the next tap, no timers). A tap that produces a new
        // toast replaces it through that path's own present.
        let toast_visible = self.clear_library_toast();
        let presents_before = self.presents;
        let total = self.listing.len();
        let page = page.min(self.page_count() - 1);
        let g = self.geom();
        let rows_per_page = g.lib_rows();
        let start = page * rows_per_page;
        let on_page = total.saturating_sub(start).min(rows_per_page);
        let has_prev = page > 0;
        let has_next = start + on_page < total;
        let hit = zones::library_hit(g, x, y, on_page, has_prev, has_next);
        let rel_at = |i: usize| self.listing.get(start + i).map(|it| it.rel().to_string());
        match hit {
            Hit::Sleep => self.do_sleep(),
            Hit::Rotate => self.toggle_orientation(folder, page, selected),
            Hit::BarButton(0) => self.enter_upload(),
            Hit::BarButton(1) => {
                self.shutdown();
                return Outcome::Exit;
            }
            Hit::LibAction(0) => {
                if let Some((parent, _)) = folder.rsplit_once('/') {
                    self.go_library(parent.to_string(), 0, None, None);
                } else if !folder.is_empty() {
                    self.go_library(String::new(), 0, None, None);
                }
            }
            Hit::LibAction(1) => {
                if library::depth_of(folder) + 1 > library::MAX_DEPTH {
                    // No modal: the deepest folder says why.
                    self.go_library(
                        folder.to_string(),
                        page,
                        selected,
                        Some("Folders nest 3 levels deep at most".to_string()),
                    );
                } else {
                    self.set_modal(Some(Modal::NewFolder {
                        name: DEFAULT_FOLDER_NAME.to_string(),
                        numeric: false,
                        fresh: true,
                        error: None,
                    }));
                }
            }
            Hit::LibAction(2) => {
                if let Some(rel) = selected {
                    self.set_modal(Some(Modal::Move { rel, page: 0 }));
                }
            }
            Hit::LibAction(3) => {
                if let Some(rel) = selected {
                    self.set_modal(Some(Modal::Delete { rel }));
                }
            }
            Hit::LibSelect(i) => {
                if let Some(rel) = rel_at(i) {
                    self.toggle_selection(folder, page, selected, rel);
                }
            }
            Hit::LibRowBody(i) => {
                if let Some(rel) = rel_at(i) {
                    if long {
                        self.toggle_selection(folder, page, selected, rel);
                    } else if self.listing.get(start + i).is_some_and(|it| it.is_folder()) {
                        self.go_library(rel, 0, None, None);
                    } else {
                        self.open_book(&rel);
                    }
                }
            }
            Hit::LibraryPrevPage => self.go_library(folder.to_string(), page - 1, selected, None),
            Hit::LibraryNextPage => self.go_library(folder.to_string(), page + 1, selected, None),
            _ => {}
        }
        self.present_if_toast_cleared(toast_visible, presents_before);
        Outcome::Continue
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

    /// Select `rel`, or clear the selection if it was already selected.
    fn toggle_selection(
        &mut self,
        folder: &str,
        page: usize,
        selected: Option<String>,
        rel: String,
    ) {
        let next = if selected.as_deref() == Some(rel.as_str()) {
            None
        } else {
            Some(rel)
        };
        self.go_library(folder.to_string(), page, next, None);
    }

    /// Taps on a modal. A tap outside the dialog cancels it.
    fn on_modal(&mut self, x: i32, y: i32, modal: Modal) -> Outcome {
        // A tap on the Library's modal is a Library tap: it clears the toast
        // too, so the toast cannot reappear when the modal is cancelled.
        // (Opening the modal already cleared it; this covers a toast that
        // appeared while the modal was up.)
        let toast_visible = self.clear_library_toast();
        let presents_before = self.presents;
        let g = self.geom();
        let folder = self.library_folder();
        let page = match &self.screen {
            Screen::Library { page, .. } => *page,
            _ => 0,
        };
        match modal {
            Modal::Delete { rel } => {
                // The dialog grows with its message, so the hit boxes need its line count.
                let body = self.delete_question(&rel);
                let lines = ui::delete_message_lines(&mut self.fonts, &body);
                match zones::dialog_hit(g, x, y, lines) {
                    Hit::DialogOk => self.delete_item(&rel, &folder, page),
                    Hit::DialogCancel => self.set_modal(None),
                    Hit::Sleep => self.do_sleep(),
                    _ => {}
                }
            }
            Modal::Move { rel, page: mpage } => {
                let dests = self.move_targets(&folder, &rel);
                let per_page = g.move_rows();
                let mpages = dests.len().div_ceil(per_page).max(1);
                let mpage = mpage.min(mpages - 1);
                let start = mpage * per_page;
                let on_page = dests.len().saturating_sub(start).min(per_page);
                let has_prev = mpage > 0;
                let has_next = mpage + 1 < mpages;
                match zones::move_hit(g, x, y, on_page, has_prev, has_next) {
                    Hit::MoveRow(i) => {
                        if let Some(dest) = dests.get(start + i) {
                            self.move_item(&rel, dest, &folder);
                        }
                    }
                    Hit::MovePrev => self.set_move_page(rel, mpage - 1),
                    Hit::MoveNext => self.set_move_page(rel, mpage + 1),
                    Hit::DialogCancel => self.set_modal(None),
                    Hit::Sleep => self.do_sleep(),
                    _ => {}
                }
            }
            Modal::NewFolder {
                mut name,
                mut numeric,
                mut fresh,
                error: _,
            } => match zones::newfolder_hit(g, x, y, numeric) {
                Hit::Key(Key::Toggle) => {
                    numeric = !numeric;
                    self.set_modal(Some(Modal::NewFolder {
                        name,
                        numeric,
                        fresh,
                        error: None,
                    }));
                }
                Hit::Key(Key::Cancel) => self.set_modal(None),
                Hit::Key(Key::Create) => {
                    match storage::create_folder(&self.paths, &folder, &name) {
                        Ok(rel) => {
                            let leaf = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                            self.go_library(folder, page, None, Some(format!("Created “{leaf}”")));
                        }
                        Err(e) => self.set_modal(Some(Modal::NewFolder {
                            name,
                            numeric,
                            fresh,
                            error: Some(e.to_string()),
                        })),
                    }
                }
                Hit::Key(key) => {
                    let key_error = keyboard::press(&mut name, &mut fresh, key).err();
                    self.set_modal(Some(Modal::NewFolder {
                        name,
                        numeric,
                        fresh,
                        error: key_error.map(|e| e.to_string()),
                    }));
                }
                Hit::Sleep => self.do_sleep(),
                _ => {}
            },
        }
        self.present_if_toast_cleared(toast_visible, presents_before);
        Outcome::Continue
    }

    /// Move-picker page change: the selected item and modal stay the same.
    fn set_move_page(&mut self, rel: String, page: usize) {
        if let Screen::Library { modal, .. } = &mut self.screen {
            *modal = Some(Modal::Move { rel, page });
        }
        self.present();
    }

    fn on_reader(&mut self, x: i32, y: i32, menu: bool) -> Outcome {
        let zoomed = self.pdf_zoomed();
        match zones::reader_hit(self.geom(), x, y, menu, zoomed) {
            Hit::Sleep => self.do_sleep(),
            Hit::ReaderNext => self.page_next(),
            Hit::ReaderPrev => self.page_prev(),
            Hit::ReaderCentre => self.set_bar(true),
            Hit::BarButton(0) if menu => self.return_to_library(),
            Hit::BarButton(1) if menu => self.enter_upload(),
            Hit::BarButton(2) if menu => self.reader_smaller(),
            Hit::BarButton(3) if menu => self.reader_larger(),
            Hit::BarButton(4) if menu => self.chapter_step(-1),
            Hit::BarButton(5) if menu => self.chapter_step(1),
            Hit::PdfPan(dx, dy) if menu => self.pdf_pan(dx, dy),
            Hit::PdfFit if menu => self.pdf_fit(),
            Hit::OutsideBar if menu => self.set_bar(false),
            _ => {}
        }
        Outcome::Continue
    }

    /// True while a PDF is open at more than 100% zoom.
    fn pdf_zoomed(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|r| r.book.format == Format::Pdf && r.zoom > 0)
    }

    /// Aa-: the next smaller font step. Reflows and keeps the position.
    fn reader_smaller(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom_by(-1);
        } else {
            self.set_font_step(self.font_step.saturating_sub(1));
        }
    }

    /// Aa+: the next larger font step. Reflows and keeps the position.
    fn reader_larger(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom_by(1);
        } else {
            self.set_font_step((self.font_step + 1).min(FONT_STEPS.len() - 1));
        }
    }

    fn is_pdf(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|r| r.book.format == Format::Pdf)
    }

    /// Change the font size, re-lay out the chapter so the same text stays
    /// on screen, and save the size to config.toml.
    fn set_font_step(&mut self, step: usize) {
        if step == self.font_step {
            return;
        }
        self.font_step = step;
        self.settings.size_px = FONT_STEPS[step];
        if let Some(r) = self.reader.as_mut() {
            let old = r.starts[r.page];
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
            // Page counts are for the old size: count again, lazily, and drop the cache.
            if r.counts.is_some() {
                let key = count_key(&self.settings, &r.book);
                let mut counts = Counts::new(key);
                counts.set(r.chapter_idx, r.starts.len() as u32);
                r.counts = Some(counts);
                if let Some(entry) = self.lib.books.get_mut(&r.rel) {
                    entry.pages = None;
                }
            }
        }
        self.config.reader.size = FONT_STEPS[step];
        if self.writes_allowed() {
            if let Err(e) = Config::save_reader_size(&self.paths.config, FONT_STEPS[step]) {
                self.log(&format!("save font size: {e}"));
            }
        }
        self.save_position();
        self.present();
    }

    /// Zoom- or Zoom+ on a PDF. The pan scales with the zoom, clamped to
    /// the page edges at the new zoom (v2 `zoomStep`), so Zoom+ no longer
    /// jumps back to the top-left once panned. From Fit (centred) the first
    /// zoom starts at the top-left, and back at Fit the pan is `None` again.
    fn pdf_zoom_by(&mut self, delta: i32) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.geom().landscape();
        if let Some(r) = self.reader.as_mut() {
            let old = r.zoom;
            let next = (old as i32 + delta).clamp(0, pdf_view::ZOOMS.len() as i32 - 1) as usize;
            if next != old {
                r.zoom = next;
                if next == 0 {
                    r.pan = None;
                } else {
                    let pan = r.pan;
                    let page = r.book.pdf_view_image(
                        r.chapter_idx,
                        vw,
                        pdf_render_h(landscape, vh),
                        pdf_view::ZOOMS[next],
                    );
                    r.pan = Some(match page {
                        Some(img) => {
                            let f = pdf_fit(landscape, img.w, img.h, vw, vh, pdf_view::ZOOMS[next]);
                            pdf_view::zoomed_pan(
                                f,
                                vw,
                                vh,
                                pan,
                                pdf_view::ZOOMS[old],
                                pdf_view::ZOOMS[next],
                            )
                        }
                        None => (0, 0),
                    });
                }
            }
        }
        self.present();
    }

    /// The centre pad cell: back to Fit (100%).
    fn pdf_fit(&mut self) {
        if let Some(r) = self.reader.as_mut() {
            r.zoom = 0;
            r.pan = None;
        }
        self.present();
    }

    /// One pad cell: move the view by a third of its size in that direction.
    fn pdf_pan(&mut self, dx: i32, dy: i32) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.geom().landscape();
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let zoom = pdf_view::ZOOMS[r.zoom];
        let Some(img) = r
            .book
            .pdf_view_image(r.chapter_idx, vw, pdf_render_h(landscape, vh), zoom)
        else {
            return;
        };
        let f = pdf_fit(landscape, img.w, img.h, vw, vh, zoom);
        r.pan = Some(pdf_view::panned(f, vw, vh, r.pan, dx, dy));
        self.present();
    }

    /// Previous or next chapter (EPUB) or page (PDF). Text files have one chapter.
    fn chapter_step(&mut self, delta: i32) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let n = r.book.spine_len() as i64;
        let next = r.chapter_idx as i64 + delta as i64;
        if !(0..n).contains(&next) || r.book.format == Format::Md || r.book.format == Format::Txt {
            return;
        }
        if !load_chapter(&mut self.fonts, &self.settings, r, next as usize) {
            return;
        }
        r.page = 0;
        // A PDF chapter step is a page turn: same pan reset as `page_next`.
        r.pan = (r.book.format == Format::Pdf && r.zoom > 0).then_some((0, 0));
        self.save_position();
        self.present();
    }

    fn on_end_of_book(&mut self, x: i32, y: i32) -> Outcome {
        let g = self.geom();
        match zones::end_hit(g, x, y) {
            Hit::BarButton(0) => self.return_to_library(),
            Hit::Sleep => self.do_sleep(),
            _ => match zones::reader_hit(g, x, y, false, false) {
                Hit::Sleep => self.do_sleep(),
                Hit::ReaderNext => self.return_to_library(),
                Hit::ReaderPrev => {
                    if let Some(r) = self.reader.as_mut() {
                        r.page = r.starts.len().saturating_sub(1);
                    }
                    self.screen = Screen::Reader { bar: false };
                    self.save_position();
                    self.present();
                }
                _ => {}
            },
        }
        Outcome::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::Key;
    use crate::zones::{LIB_ACTION_W, LIB_LIST_TOP, LIB_ROW_H};
    use folio_hal::mock::{MockDisplay, MockInput, MockPower, MockUsb, MockWifi};
    use folio_hal::Input;
    use std::cell::Cell;
    use std::fs;
    use std::rc::Rc;
    use tempfile::{tempdir, TempDir};

    type TestApp = App<MockDisplay, MockPower, MockWifi, MockUsb>;

    /// A display that wraps `MockDisplay`. While `fail` is set, every present errors.
    struct FlakyDisplay {
        inner: MockDisplay,
        fail: Rc<Cell<bool>>,
    }

    impl Display for FlakyDisplay {
        fn size(&self) -> (u32, u32) {
            self.inner.size()
        }

        fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
            if self.fail.get() {
                return Err(HalError::Format("panel offline".into()));
            }
            self.inner.present(gray, mode)
        }
    }

    /// A display that wraps `MockDisplay`. While `panic` is set, every present panics.
    struct PanicDisplay {
        inner: MockDisplay,
        panic: Rc<Cell<bool>>,
    }

    impl Display for PanicDisplay {
        fn size(&self) -> (u32, u32) {
            self.inner.size()
        }

        fn present(&mut self, gray: &[u8], mode: RefreshMode) -> Result<(), HalError> {
            if self.panic.get() {
                panic!("panel exploded");
            }
            self.inner.present(gray, mode)
        }
    }

    fn panic_app(
        panic: Rc<Cell<bool>>,
    ) -> (TempDir, App<PanicDisplay, MockPower, MockWifi, MockUsb>) {
        let dir = tempdir().unwrap();
        let paths = Paths::new(dir.path());
        fs::create_dir_all(&paths.books).unwrap();
        fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
        let display = PanicDisplay {
            inner: MockDisplay::new(600, 800),
            panic,
        };
        let app = App::new(
            display,
            MockPower::default(),
            MockWifi::default(),
            MockUsb::default(),
            paths,
            Config::default(),
        );
        (dir, app)
    }

    fn flaky_app(
        fail: Rc<Cell<bool>>,
    ) -> (TempDir, App<FlakyDisplay, MockPower, MockWifi, MockUsb>) {
        let dir = tempdir().unwrap();
        let paths = Paths::new(dir.path());
        fs::create_dir_all(&paths.books).unwrap();
        let display = FlakyDisplay {
            inner: MockDisplay::new(600, 800),
            fail,
        };
        let app = App::new(
            display,
            MockPower::default(),
            MockWifi::default(),
            MockUsb::default(),
            paths,
            Config::default(),
        );
        (dir, app)
    }

    /// Writes a small EPUB with `chapters` chapters, each longer than the last.
    fn write_epub(path: &std::path::Path, chapters: usize) {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        let mut put = |name: &str, data: String| {
            w.start_file(name, o).unwrap();
            w.write_all(data.as_bytes()).unwrap();
        };
        put("mimetype", "application/epub+zip".to_string());
        put(
            "META-INF/container.xml",
            r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#
                .to_string(),
        );
        let items: String = (0..chapters)
            .map(|i| {
                format!(r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#)
            })
            .collect();
        let refs: String = (0..chapters)
            .map(|i| format!(r#"<itemref idref="c{i}"/>"#))
            .collect();
        put(
            "OEBPS/content.opf",
            format!(
                r#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">n1</dc:identifier><dc:title>Novel</dc:title><dc:language>en</dc:language></metadata><manifest>{items}</manifest><spine>{refs}</spine></package>"#
            ),
        );
        for i in 0..chapters {
            let body = "lorem ipsum dolor sit amet ".repeat(120 * (i + 1));
            put(
                &format!("OEBPS/c{i}.xhtml"),
                format!(
                    r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>c</title></head><body><p>{body}</p></body></html>"#
                ),
            );
        }
        let bytes = w.finish().unwrap().into_inner();
        fs::write(path, bytes).unwrap();
    }

    fn words(n: usize) -> String {
        (0..n)
            .map(|i| {
                if i % 12 == 11 {
                    format!("word{i}\n")
                } else {
                    format!("word{i} ")
                }
            })
            .collect()
    }

    fn setup() -> (TempDir, TestApp) {
        let dir = tempdir().unwrap();
        let paths = Paths::new(dir.path());
        fs::create_dir_all(&paths.books).unwrap();
        fs::write(paths.books.join("long.txt"), words(3000)).unwrap();
        fs::write(paths.books.join("short.txt"), words(20)).unwrap();
        let app = App::new(
            MockDisplay::new(600, 800),
            MockPower::default(),
            MockWifi::default(),
            MockUsb::default(),
            paths,
            Config::default(),
        );
        (dir, app)
    }

    fn row_index(app: &TestApp, rel: &str) -> i32 {
        app.listing.iter().position(|i| i.rel() == rel).unwrap() as i32
    }

    /// Centre of a row's body (x 300), a little below its top edge.
    fn row_y(app: &TestApp, rel: &str) -> i32 {
        LIB_LIST_TOP + row_index(app, rel) * LIB_ROW_H + 10
    }

    fn tap_row(app: &TestApp, rel: &str) -> Gesture {
        Gesture::Tap {
            x: 300,
            y: row_y(app, rel),
        }
    }

    fn long_press_row(app: &TestApp, rel: &str) -> Gesture {
        Gesture::LongPress {
            x: 300,
            y: row_y(app, rel),
        }
    }

    fn select_box(app: &TestApp, rel: &str) -> Gesture {
        Gesture::Tap {
            x: 50,
            y: row_y(app, rel),
        }
    }

    fn next() -> Gesture {
        Gesture::Tap { x: 550, y: 400 }
    }

    fn prev() -> Gesture {
        Gesture::Tap { x: 50, y: 400 }
    }

    /// Tap on the library action row: 0 Back, 1 + Folder, 2 Move, 3 Delete.
    fn action(i: i32) -> Gesture {
        Gesture::Tap {
            x: i * LIB_ACTION_W + 75,
            y: 140,
        }
    }

    fn library_message(app: &TestApp) -> Option<String> {
        match app.screen() {
            Screen::Library { message, .. } => message.clone(),
            _ => None,
        }
    }

    fn library_modal(app: &TestApp) -> Option<Modal> {
        match app.screen() {
            Screen::Library { modal, .. } => modal.clone(),
            _ => None,
        }
    }

    fn library_folder(app: &TestApp) -> String {
        match app.screen() {
            Screen::Library { folder, .. } => folder.clone(),
            _ => panic!("not in the library"),
        }
    }

    fn library_selected(app: &TestApp) -> Option<String> {
        match app.screen() {
            Screen::Library { selected, .. } => selected.clone(),
            _ => None,
        }
    }

    #[test]
    fn first_present_failure_makes_start_fail() {
        let (_dir, mut app) = flaky_app(Rc::new(Cell::new(true)));
        assert!(app.start().is_err());
    }

    #[test]
    fn repeated_present_failures_in_loop_make_check_fail() {
        let fail = Rc::new(Cell::new(false));
        let (_dir, mut app) = flaky_app(fail.clone());
        app.start().unwrap();

        fail.set(true);
        app.go_library(String::new(), 0, None, None);
        app.go_library(String::new(), 0, None, None);
        assert!(app.check_display().is_ok(), "two failures are tolerated");
        app.go_library(String::new(), 0, None, None);
        assert!(
            app.check_display().is_err(),
            "third failure in a row is fatal"
        );
    }

    #[test]
    fn success_resets_present_failure_count() {
        let fail = Rc::new(Cell::new(false));
        let (_dir, mut app) = flaky_app(fail.clone());
        app.start().unwrap();

        fail.set(true);
        app.go_library(String::new(), 0, None, None);
        app.go_library(String::new(), 0, None, None);
        fail.set(false);
        app.go_library(String::new(), 0, None, None);
        fail.set(true);
        app.go_library(String::new(), 0, None, None);
        app.go_library(String::new(), 0, None, None);
        assert!(
            app.check_display().is_ok(),
            "count restarted after a success"
        );
    }

    #[test]
    fn start_version_line_is_held_while_exported_and_written_on_eject() {
        let (_dir, mut app) = setup();
        app.usb.state = UsbState::Configured;
        app.set_version_line("folio 0.0-test".to_string());
        app.start().unwrap();
        assert!(app.usb_exported);
        assert!(
            !log_text(&app).contains("folio 0.0-test"),
            "nothing is written while the Mac has the drive"
        );
        unplug(&mut app);
        assert!(
            log_text(&app).contains("folio 0.0-test"),
            "the held version line is written on eject; log was {}",
            log_text(&app)
        );
    }

    #[test]
    fn start_shows_library() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        assert!(matches!(app.screen(), Screen::Library { .. }));
        assert!(app.display.present_count() >= 1);
    }

    #[test]
    fn reading_saves_progress_and_turns_pages() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let g = tap_row(&app, "long.txt");
        app.on_gesture(g);
        assert!(matches!(app.screen(), Screen::Reader { bar: false }));

        for _ in 0..3 {
            app.on_gesture(next());
        }
        let (lib, _) = Library::load(&app.paths.library);
        let entry = lib.books["long.txt"].clone();
        assert!(entry.pos.block > 0 || entry.pos.char > 0);

        let before = app.reader.as_ref().unwrap().page;
        app.on_gesture(prev());
        assert_eq!(app.reader.as_ref().unwrap().page, before - 1);
    }

    #[test]
    fn epub_page_counts_fill_in_then_are_cached() {
        let (_dir, mut app) = setup();
        write_epub(&app.paths.books.join("novel.epub"), 3);
        app.start().unwrap();
        app.open_book("novel.epub");
        let r = app.reader.as_ref().unwrap();
        assert!(!r.counts.as_ref().unwrap().is_complete());
        // Until every chapter is counted, the footer shows the chapter and the page in it.
        let info = reader_info(r, app.font_step);
        assert!(
            info.footer_right.starts_with("Ch 1/3 · 1/"),
            "{}",
            info.footer_right
        );
        for _ in 0..3 {
            app.on_tick();
        }
        let r = app.reader.as_ref().unwrap();
        assert!(r.counts.as_ref().unwrap().is_complete());
        let cached = app.lib.books["novel.epub"].pages.clone().unwrap();
        assert_eq!(cached.pages.len(), 3);
        assert!(
            cached.pages[0] < cached.pages[2],
            "later chapters are longer"
        );
        let total: u32 = cached.pages.iter().sum();
        let info = reader_info(r, app.font_step);
        assert_eq!(info.footer_right, format!("1 / {total}"));
        assert!(
            info.panel.starts_with(&format!("Page 1 of {total} · ")),
            "{}",
            info.panel
        );
        // Reopening at the same size uses the cached counts at once.
        app.reader = None;
        app.open_book("novel.epub");
        assert!(app
            .reader
            .as_ref()
            .unwrap()
            .counts
            .as_ref()
            .unwrap()
            .is_complete());
    }

    #[test]
    fn footer_left_falls_back_to_the_book_title() {
        // This EPUB has no TOC and no headings in its chapters.
        let (_dir, mut app) = setup();
        write_epub(&app.paths.books.join("novel.epub"), 2);
        app.start().unwrap();
        app.open_book("novel.epub");
        let r = app.reader.as_ref().unwrap();
        assert_eq!(reader_info(r, app.font_step).footer_left, "Novel");
    }

    #[test]
    fn epub_font_size_change_counts_again() {
        let (_dir, mut app) = setup();
        write_epub(&app.paths.books.join("novel.epub"), 2);
        app.start().unwrap();
        app.open_book("novel.epub");
        for _ in 0..3 {
            app.on_tick();
        }
        let before = app.reader.as_ref().unwrap().counts.as_ref().unwrap().key();
        let step = app.font_step;
        app.set_font_step(if step > 0 { step - 1 } else { step + 1 });
        let r = app.reader.as_ref().unwrap();
        assert!(
            !r.counts.as_ref().unwrap().is_complete(),
            "counts are made again, lazily"
        );
        assert_ne!(r.counts.as_ref().unwrap().key(), before);
        assert!(
            app.lib.books["novel.epub"].pages.is_none(),
            "the old cache is dropped"
        );
        for _ in 0..3 {
            app.on_tick();
        }
        assert!(app
            .reader
            .as_ref()
            .unwrap()
            .counts
            .as_ref()
            .unwrap()
            .is_complete());
        assert!(app.lib.books["novel.epub"].pages.is_some());
    }

    #[test]
    fn end_of_book_then_library() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let g = tap_row(&app, "short.txt");
        app.on_gesture(g);
        for _ in 0..200 {
            if *app.screen() == Screen::EndOfBook {
                break;
            }
            app.on_gesture(next());
        }
        assert_eq!(*app.screen(), Screen::EndOfBook);
        app.on_gesture(next());
        assert!(matches!(app.screen(), Screen::Library { .. }));
    }

    #[test]
    fn bar_shows_and_library_button_returns() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let g = tap_row(&app, "short.txt");
        app.on_gesture(g);
        app.on_gesture(Gesture::Tap { x: 300, y: 400 });
        assert_eq!(*app.screen(), Screen::Reader { bar: true });
        app.on_gesture(Gesture::Tap { x: 150, y: 40 });
        assert!(matches!(app.screen(), Screen::Library { .. }));
    }

    #[test]
    fn long_press_selects_then_delete_confirm_removes() {
        let (_dir, mut app) = setup();
        app.start().unwrap();

        let g = long_press_row(&app, "long.txt");
        app.on_gesture(g);
        assert_eq!(library_selected(&app).as_deref(), Some("long.txt"));
        // Delete is enabled now; tap it, then confirm.
        app.on_gesture(action(3));
        assert_eq!(
            library_modal(&app),
            Some(Modal::Delete {
                rel: "long.txt".into()
            })
        );
        app.on_gesture(Gesture::Tap { x: 450, y: 470 });
        assert!(!app.paths.books.join("long.txt").exists());
        assert_eq!(
            library_message(&app).as_deref(),
            Some("Deleted \u{201c}long.txt\u{201d}")
        );
    }

    #[test]
    fn delete_cancel_keeps_the_book() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(select_box(&app, "short.txt"));
        app.on_gesture(action(3));
        app.on_gesture(Gesture::Tap { x: 150, y: 470 });
        assert_eq!(library_modal(&app), None);
        assert!(app.paths.books.join("short.txt").exists());
    }

    #[test]
    fn blank_tap_on_the_library_clears_the_toast_with_one_redraw() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.go_library(
            String::new(),
            0,
            None,
            Some("Uploaded short.txt".to_string()),
        );
        let presents = app.display.present_count();

        // The middle of the nav row hits nothing, but it is still a tap.
        app.on_gesture(Gesture::Tap { x: 300, y: 750 });
        assert_eq!(library_message(&app), None);
        assert_eq!(
            app.display.present_count(),
            presents + 1,
            "a toast-only clear redraws once to erase the toast"
        );

        // With no toast showing, the same blank tap redraws nothing.
        app.on_gesture(Gesture::Tap { x: 300, y: 750 });
        assert_eq!(app.display.present_count(), presents + 1);
    }

    #[test]
    fn disabled_action_tap_clears_the_toast() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.go_library(
            String::new(),
            0,
            None,
            Some("Uploaded short.txt".to_string()),
        );
        let presents = app.display.present_count();

        // Move and Delete are disabled with nothing selected; the tap still
        // clears the toast.
        app.on_gesture(action(2));
        assert_eq!(library_message(&app), None);
        assert_eq!(library_modal(&app), None);
        assert_eq!(app.display.present_count(), presents + 1);
    }

    #[test]
    fn opening_a_modal_clears_the_toast_and_cancel_does_not_resurrect_it() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(select_box(&app, "short.txt"));
        app.go_library(
            String::new(),
            0,
            Some("short.txt".to_string()),
            Some("Uploaded short.txt".to_string()),
        );
        let presents = app.display.present_count();

        app.on_gesture(action(3)); // Delete: opens the confirm modal.
        assert!(library_modal(&app).is_some());
        assert_eq!(library_message(&app), None);
        assert_eq!(
            app.display.present_count(),
            presents + 1,
            "the modal's own redraw is the only one"
        );

        app.on_gesture(Gesture::Tap { x: 150, y: 470 }); // Cancel
        assert_eq!(library_modal(&app), None);
        assert_eq!(library_message(&app), None, "the toast stays cleared");
        assert_eq!(app.display.present_count(), presents + 2);
    }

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
    fn disabled_actions_do_nothing_without_selection() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(2));
        app.on_gesture(action(3));
        assert_eq!(library_modal(&app), None);
        app.on_gesture(action(0));
        assert_eq!(library_folder(&app), "");
    }

    /// Tap on a keyboard key, found from the layout (so the test follows the zones).
    fn key_tap(key: Key, numeric: bool) -> Gesture {
        for (r, row) in zones::keyboard(Geom::PORTRAIT, numeric).iter().enumerate() {
            if let Some(spec) = row.iter().find(|k| k.key == key) {
                return Gesture::Tap {
                    x: spec.x + spec.w / 2,
                    y: zones::KB_TOP + r as i32 * zones::KB_ROW_H + 40,
                };
            }
        }
        panic!("no key {key:?}");
    }

    /// Types `text` on the letter page. Letters go in as the layout's lowercase
    /// keys, and the app sets the case (capital only for the first letter).
    fn type_text(app: &mut TestApp, text: &str) {
        for ch in text.chars() {
            let key = if ch == ' ' {
                Key::Space
            } else {
                Key::Char(ch.to_ascii_lowercase())
            };
            app.on_gesture(key_tap(key, false));
        }
    }

    fn folder_modal_name(app: &TestApp) -> String {
        match library_modal(app) {
            Some(Modal::NewFolder { name, .. }) => name,
            other => panic!("expected New folder, got {other:?}"),
        }
    }

    #[test]
    fn new_folder_typed_on_keyboard_is_created() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(1));
        assert_eq!(folder_modal_name(&app), "New folder");
        for _ in 0.."New folder".len() {
            app.on_gesture(key_tap(Key::Back, false));
        }
        type_text(&mut app, "fiction");
        assert_eq!(folder_modal_name(&app), "Fiction");
        app.on_gesture(key_tap(Key::Create, false));
        assert_eq!(library_modal(&app), None);
        assert!(app.paths.books.join("Fiction").is_dir());
        assert_eq!(library_message(&app).as_deref(), Some("Created “Fiction”"));
        assert!(app
            .listing
            .iter()
            .any(|i| i.rel() == "Fiction" && i.is_folder()));
    }

    #[test]
    fn new_folder_duplicate_gets_a_number_and_bad_name_is_refused() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        fs::create_dir(app.paths.books.join("Notes")).unwrap();
        app.go_library(String::new(), 0, None, None);
        app.on_gesture(action(1));
        for _ in 0.."New folder".len() {
            app.on_gesture(key_tap(Key::Back, false));
        }
        app.on_gesture(key_tap(Key::Create, false));
        assert!(matches!(
            library_modal(&app),
            Some(Modal::NewFolder { error: Some(_), .. })
        ));
        type_text(&mut app, "notes");
        assert_eq!(folder_modal_name(&app), "Notes");
        app.on_gesture(key_tap(Key::Create, false));
        assert!(app.paths.books.join("Notes 2").is_dir());
        assert!(app.paths.books.join("Notes").is_dir());
    }

    #[test]
    fn new_folder_first_key_replaces_the_prefilled_name() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(1));
        assert_eq!(folder_modal_name(&app), "New folder");
        type_text(&mut app, "a");
        assert_eq!(folder_modal_name(&app), "A", "first letter is a capital");
        type_text(&mut app, "bc");
        assert_eq!(folder_modal_name(&app), "Abc");

        // Backspace also replaces the prefilled name.
        app.on_gesture(key_tap(Key::Cancel, false));
        app.on_gesture(action(1));
        app.on_gesture(key_tap(Key::Back, false));
        assert_eq!(folder_modal_name(&app), "");
    }

    #[test]
    fn new_folder_toggle_clears_the_error() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(1));
        type_text(&mut app, &"x".repeat(41));
        assert!(matches!(
            library_modal(&app),
            Some(Modal::NewFolder {
                error: Some(_),
                numeric: false,
                ..
            })
        ));
        app.on_gesture(key_tap(Key::Toggle, false));
        assert!(matches!(
            library_modal(&app),
            Some(Modal::NewFolder {
                numeric: true,
                error: None,
                ..
            })
        ));
        app.on_gesture(key_tap(Key::Toggle, true));
        assert!(matches!(
            library_modal(&app),
            Some(Modal::NewFolder {
                numeric: false,
                error: None,
                ..
            })
        ));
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
    fn new_folder_name_is_limited_to_40_characters() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(1));
        type_text(&mut app, &"x".repeat(45));
        assert_eq!(folder_modal_name(&app).chars().count(), 40);
        assert!(matches!(
            library_modal(&app),
            Some(Modal::NewFolder {
                error: Some(ref e),
                ..
            }) if e == "Up to 40 characters"
        ));
    }

    #[test]
    fn keyboard_only_types_safe_characters() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(1));
        app.on_gesture(key_tap(Key::Toggle, false));
        assert!(matches!(
            library_modal(&app),
            Some(Modal::NewFolder { numeric: true, .. })
        ));
        // Neither page has a slash, backslash, colon, quote or question mark.
        for numeric in [false, true] {
            for row in zones::keyboard(Geom::PORTRAIT, numeric) {
                for spec in row {
                    assert!(!matches!(spec.key, Key::Char('/' | '\\' | ':' | '"' | '?')));
                }
            }
        }
        // The symbol page types its punctuation as-is, replacing the prefill.
        let typed = "-_.,!()@'&#+=;[]";
        for ch in typed.chars() {
            app.on_gesture(key_tap(Key::Char(ch), true));
        }
        assert_eq!(folder_modal_name(&app), typed);
        assert_eq!(keyboard::validate(typed), Ok(typed.to_string()));
    }

    #[test]
    fn new_folder_trims_trailing_dots_and_accepts_40_characters() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(action(1));
        type_text(&mut app, "notes");
        app.on_gesture(key_tap(Key::Toggle, false)); // the 123 page has the dot
        for _ in 0..3 {
            app.on_gesture(key_tap(Key::Char('.'), true));
        }
        app.on_gesture(key_tap(Key::Create, true));
        assert!(app.paths.books.join("Notes").is_dir());
        assert_eq!(
            library_message(&app).as_deref(),
            Some("Created \u{201c}Notes\u{201d}")
        );

        let long: String = "A".to_string() + &"a".repeat(39);
        app.on_gesture(action(1));
        type_text(&mut app, &"a".repeat(41));
        assert_eq!(folder_modal_name(&app).chars().count(), 40);
        app.on_gesture(key_tap(Key::Create, false));
        assert!(app.paths.books.join(&long).is_dir(), "{long}");
    }

    #[test]
    fn new_folder_at_max_depth_shows_a_toast_instead_of_the_modal() {
        let (_dir, mut app) = setup();
        fs::create_dir_all(app.paths.books.join("A/B/C")).unwrap();
        app.start().unwrap();
        app.go_library("A/B".to_string(), 0, None, None);
        app.on_gesture(action(1));
        assert!(matches!(library_modal(&app), Some(Modal::NewFolder { .. })));
        app.on_gesture(key_tap(Key::Cancel, false));

        app.go_library("A/B/C".to_string(), 0, None, None);
        app.on_gesture(action(1));
        assert_eq!(library_modal(&app), None, "no modal at depth 3");
        assert_eq!(
            library_message(&app).as_deref(),
            Some("Folders nest 3 levels deep at most")
        );
        assert_eq!(library_folder(&app), "A/B/C", "still in the folder");
    }

    #[test]
    fn folder_opens_and_back_returns_to_parent() {
        let (_dir, mut app) = setup();
        fs::create_dir_all(app.paths.books.join("Fiction/Classics")).unwrap();
        fs::write(app.paths.books.join("Fiction/Classics/Dune.txt"), words(5)).unwrap();
        app.start().unwrap();
        app.on_gesture(tap_row(&app, "Fiction"));
        assert_eq!(library_folder(&app), "Fiction");
        app.on_gesture(tap_row(&app, "Fiction/Classics"));
        assert_eq!(library_folder(&app), "Fiction/Classics");
        app.on_gesture(action(0));
        assert_eq!(library_folder(&app), "Fiction");
        app.on_gesture(action(0));
        assert_eq!(library_folder(&app), "");
    }

    #[test]
    fn move_book_into_folder_keeps_its_position() {
        let (_dir, mut app) = setup();
        fs::create_dir(app.paths.books.join("Books")).unwrap();
        app.start().unwrap();
        app.lib.set_position(
            "short.txt",
            Position {
                spine: 0,
                block: 3,
                char: 7,
                byte: 40,
            },
        );
        app.on_gesture(select_box(&app, "short.txt"));
        app.on_gesture(action(2));
        assert_eq!(
            library_modal(&app),
            Some(Modal::Move {
                rel: "short.txt".into(),
                page: 0
            })
        );
        // Home is not offered (it is the current folder), so "Books" is row 0.
        app.on_gesture(Gesture::Tap {
            x: 300,
            y: zones::move_geom(Geom::PORTRAIT, 1, false).rows_top + 40,
        });
        assert!(app.paths.books.join("Books/short.txt").is_file());
        assert_eq!(app.lib.books["Books/short.txt"].pos.block, 3);
        assert!(!app.lib.books.contains_key("short.txt"));
        assert_eq!(library_message(&app).as_deref(), Some("Moved to Books"));
    }

    #[test]
    fn moving_into_a_folder_with_the_same_name_numbers_the_item() {
        let (_dir, mut app) = setup();
        fs::create_dir(app.paths.books.join("F")).unwrap();
        fs::write(app.paths.books.join("F/Moby.epub"), words(3)).unwrap();
        fs::write(app.paths.books.join("Moby.epub"), words(4)).unwrap();
        app.start().unwrap();
        app.on_gesture(select_box(&app, "Moby.epub"));
        app.on_gesture(action(2));
        // F is the only destination (Home is the current folder).
        app.on_gesture(Gesture::Tap {
            x: 300,
            y: zones::move_geom(Geom::PORTRAIT, 1, false).rows_top + 40,
        });
        assert!(app.paths.books.join("F/Moby 2.epub").is_file());
        assert!(app.paths.books.join("F/Moby.epub").is_file());
    }

    #[test]
    fn move_toast_names_the_destination_folder_or_home() {
        let (_dir, mut app) = setup();
        fs::create_dir(app.paths.books.join("Fiction")).unwrap();
        app.start().unwrap();
        app.move_item("short.txt", "Fiction", "");
        assert_eq!(library_message(&app).as_deref(), Some("Moved to Fiction"));
        app.move_item("Fiction/short.txt", "", "Fiction");
        assert_eq!(library_message(&app).as_deref(), Some("Moved to Home"));
    }

    #[test]
    fn move_picker_never_offers_a_folder_into_itself() {
        let (_dir, mut app) = setup();
        fs::create_dir_all(app.paths.books.join("A/B")).unwrap();
        fs::create_dir(app.paths.books.join("C")).unwrap();
        app.start().unwrap();
        app.on_gesture(select_box(&app, "A"));
        app.on_gesture(action(2));
        let dests = app.move_targets("", "A");
        assert_eq!(dests, vec!["C".to_string()]);
        // Tapping the first picker row moves C, never A into itself.
        app.on_gesture(Gesture::Tap {
            x: 300,
            y: zones::move_geom(Geom::PORTRAIT, 1, false).rows_top + 40,
        });
        assert!(app.paths.books.join("C/A").is_dir());
    }

    #[test]
    fn long_press_body_toggles_selection() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(long_press_row(&app, "short.txt"));
        assert_eq!(library_selected(&app).as_deref(), Some("short.txt"));
        app.on_gesture(long_press_row(&app, "short.txt"));
        assert_eq!(library_selected(&app), None);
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

    #[test]
    fn shutdown_stops_upload_turns_wifi_off_and_saves_library() {
        let (_dir, mut app) = setup();
        app.upload_addr = "127.0.0.1:0".to_string();
        app.wifi_iface = "lo0".to_string();
        app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
        app.start().unwrap();
        app.on_gesture(Gesture::Tap { x: 450, y: 40 });
        assert!(app.wifi.enabled);
        let _ = fs::remove_file(&app.paths.library);

        app.shutdown();
        assert!(!app.wifi.enabled);
        assert!(app.upload.is_none());
        assert!(app.paths.library.exists());
    }

    #[test]
    fn shutdown_saves_and_stops_upload_even_if_the_exit_frame_panics() {
        let explode = Rc::new(Cell::new(false));
        let (_dir, mut app) = panic_app(explode.clone());
        app.upload_addr = "127.0.0.1:0".to_string();
        app.wifi_iface = "lo0".to_string();
        app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
        app.start().unwrap();
        app.open_book("long.txt");
        app.on_gesture(Gesture::Tap { x: 300, y: 400 }); // menu
        app.on_gesture(Gesture::Tap { x: 350, y: 40 }); // Wi-Fi Upload
        assert!(app.upload.is_some());
        assert!(app.wifi.enabled);
        let _ = fs::remove_file(&app.paths.library);

        // The exit-frame render panics: shutdown must still save first,
        // stop the upload, turn Wi-Fi off, and catch the panic.
        explode.set(true);
        app.shutdown();
        assert!(
            app.paths.library.exists(),
            "library saved even though the exit frame panicked"
        );
        assert!(app.upload.is_none(), "upload stopped");
        assert!(!app.wifi.enabled, "Wi-Fi off");
        assert!(app.exit_frame_drawn);
    }

    #[test]
    fn shutdown_saves_the_reading_position() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.open_book("long.txt");
        assert!(matches!(app.screen(), Screen::Reader { .. }));
        let _ = fs::remove_file(&app.paths.library);

        app.shutdown();
        assert!(app.paths.library.exists());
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

    fn log_text(app: &TestApp) -> String {
        fs::read_to_string(&app.paths.log).unwrap_or_default()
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
    fn exit_button_quits() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let outcome = app.on_gesture(Gesture::Tap { x: 550, y: 40 });
        assert_eq!(outcome, Outcome::Exit);
    }

    #[test]
    fn exit_button_and_shutdown_show_the_exit_frame_once() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let presents = app.display.present_count();
        // The Exit button's shutdown shows "Returning to Kindle…".
        assert_eq!(
            app.on_gesture(Gesture::Tap { x: 550, y: 40 }),
            Outcome::Exit
        );
        assert_eq!(app.display.present_count(), presents + 1);
        // The caller's second shutdown (main.rs) must not refresh it again.
        app.shutdown();
        assert_eq!(app.display.present_count(), presents + 1);
        assert_eq!(app.power.suspend_count, 0);
    }

    #[test]
    fn shutdown_draws_no_exit_frame_while_the_mac_has_the_drive() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        plug_in(&mut app);
        assert!(app.usb_exported);
        let presents = app.display.present_count();
        app.shutdown();
        assert_eq!(
            app.display.present_count(),
            presents,
            "the drive belongs to the Mac: no frame, and no writes"
        );
        assert_eq!(app.power.suspend_count, 0);
    }

    /// Sends one `.txt` file to the upload server as a multipart POST.
    fn post_txt(port: u16, name: &str, content: &str) {
        const B: &str = "folioTestBoundary";
        let body = format!(
            "--{B}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n{content}\r\n--{B}--\r\n"
        );
        let head = format!(
            "POST /upload HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\
             Content-Type: multipart/form-data; boundary={B}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        s.write_all(body.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = std::io::Read::read_to_end(&mut s, &mut out);
    }

    fn upload_received(app: &TestApp) -> Vec<String> {
        match &app.upload_view {
            UploadView::Ready { received, .. } => received.clone(),
            _ => Vec::new(),
        }
    }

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
    fn refresh_metadata_opens_only_new_or_changed_books_and_drops_removed() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        assert_eq!(app.metadata_cache.len(), app.lib.books.len());

        book::reset_open_count();
        app.refresh_metadata();
        assert_eq!(book::open_count(), 0, "unchanged books are not reopened");

        fs::write(app.paths.books.join("short.txt"), words(25)).unwrap();
        book::reset_open_count();
        app.refresh_metadata();
        assert_eq!(book::open_count(), 1, "only the changed book reopens");
        assert_eq!(app.metadata_cache.len(), app.lib.books.len());

        fs::remove_file(app.paths.books.join("long.txt")).unwrap();
        book::reset_open_count();
        app.scan_books();
        assert_eq!(
            book::open_count(),
            0,
            "the removed book is dropped, not read"
        );
        assert!(!app.metadata_cache.contains_key("long.txt"));
        assert!(!app.lib.books.contains_key("long.txt"));
        assert_eq!(app.metadata_cache.len(), app.lib.books.len());
    }

    #[test]
    fn folder_book_cache_key_uses_its_direct_files() {
        let (_dir, mut app) = setup();
        let folder = app.paths.books.join("mybook");
        fs::create_dir_all(&folder).unwrap();
        let md = folder.join("book.md");
        fs::write(&md, "# My Book\n\nsome words here\n").unwrap();
        fs::write(folder.join("note.txt"), "extra").unwrap();
        app.start().unwrap();
        assert!(app.lib.books.contains_key("mybook"), "folder book scanned");

        // The key is the direct files' total size, not the directory's.
        let cached = app.metadata_cache.get("mybook").expect("cached");
        let total: u64 = fs::read_dir(&folder)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len())
            .sum();
        assert_eq!(cached.size, total);
        assert!(cached.modified.is_some());

        // Editing a direct file in place leaves the directory untouched,
        // but the key changes and the book reopens exactly once.
        fs::write(&md, "# My Book\n\nmany more words than before\n").unwrap();
        book::reset_open_count();
        app.refresh_metadata();
        assert_eq!(book::open_count(), 1, "only the folder book reopens");
        let cached = app.metadata_cache.get("mybook").expect("cached");
        assert_eq!(
            cached.size,
            fs::metadata(&md).unwrap().len() + fs::metadata(folder.join("note.txt")).unwrap().len()
        );
    }

    #[test]
    fn failed_book_metadata_is_not_cached_and_is_retried() {
        let (_dir, mut app) = setup();
        fs::write(app.paths.books.join("bad.epub"), b"not a zip").unwrap();
        app.start().unwrap();
        assert!(app.lib.books.contains_key("bad.epub"));
        assert!(
            !app.metadata_cache.contains_key("bad.epub"),
            "a failed metadata read must not be cached"
        );

        // Still bad: the next refresh retries the open (counted), still uncached.
        book::reset_open_count();
        app.refresh_metadata();
        assert_eq!(book::open_count(), 1, "the failed book is retried");
        assert!(!app.metadata_cache.contains_key("bad.epub"));

        // Fixed: now it caches.
        write_epub(&app.paths.books.join("bad.epub"), 2);
        app.refresh_metadata();
        let cached = app
            .metadata_cache
            .get("bad.epub")
            .expect("cached once valid");
        assert_eq!(cached.meta.title, "Novel");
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

    /// Opens the Upload screen on the loopback server and returns its port.
    fn open_upload(app: &mut TestApp) -> u16 {
        app.upload_addr = "127.0.0.1:0".to_string();
        app.wifi_iface = "lo0".to_string();
        app.wifi.address = Some(std::net::Ipv4Addr::LOCALHOST);
        app.on_gesture(Gesture::Tap { x: 450, y: 40 });
        let url = match &app.upload_view {
            UploadView::Ready { url, .. } => url.clone(),
            _ => panic!("expected Ready"),
        };
        url.rsplit(':').next().unwrap().parse().unwrap()
    }

    /// Ticks until an upload received on the server leaves its pending toast.
    fn tick_until_upload_toast(app: &mut TestApp) {
        for _ in 0..100 {
            app.on_tick();
            if app.pending_toast.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(app.pending_toast.is_some(), "the upload left a toast");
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
    fn a_failed_listing_keeps_the_pending_toast_at_home() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.pending_toast = Some("Uploaded kept.txt".to_string());
        app.go_library("no-such-folder".to_string(), 0, None, None);
        assert_eq!(library_folder(&app), "");
        assert_eq!(
            library_message(&app).as_deref(),
            Some("Uploaded kept.txt"),
            "the toast is not discarded when the folder is gone"
        );
        assert_eq!(app.pending_toast, None);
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

    // ----- USB drive mode (DESIGN §7.9) -----

    /// The Mac mounts the drive: the gadget reports CONFIGURED.
    fn plug_in(app: &mut TestApp) {
        app.usb.state = UsbState::Configured;
        app.on_tick();
    }

    /// The Mac ejects the drive: the gadget leaves CONFIGURED.
    fn unplug(app: &mut TestApp) {
        app.usb.state = UsbState::Disconnected;
        app.on_tick();
    }

    fn file_bytes(path: &Path) -> Option<Vec<u8>> {
        fs::read(path).ok()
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
}

/// Format end-to-end tests (EPUB, PDF, TXT, Markdown), in their own file.
#[cfg(test)]
#[path = "format_tests.rs"]
mod format_tests;

/// Landscape mode tests (rotate button, turned frame and touches, PDF scroll).
#[cfg(test)]
#[path = "landscape_tests.rs"]
mod landscape_tests;

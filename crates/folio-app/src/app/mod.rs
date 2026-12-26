//! Screen state machine: Home (the library), the reader, Upload, the end of a
//! book, USB drive mode, soft sleep and exit.
//!
//! `App` owns the state and drives the run loop's entry points: `new`, `start`,
//! `on_gesture`, `on_tick` and `shutdown`. Every frame is drawn with the v6
//! views in `crate::views`, and the touch areas it records (`scene`) are the
//! only thing a touch is looked up in, so the picture and the touches agree.
//! The features live in the submodules: `library` (Home), `reader`, `upload`,
//! `power` (keep-awake, battery, soft sleep and USB drive mode) and `refresh`
//! (which panel refresh a frame gets). The tests are in `tests`.

mod library;
mod power;
mod reader;
mod refresh;
mod upload;

#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use folio_hal::suspend::{NoSuspend, RealSuspend};
use folio_hal::usb::UsbState;
use folio_hal::{Display, Gesture, HalError, Power, Rotation, Usb, Wifi};
use folio_layout::layout::{Pos, Settings};
use folio_layout::{Canvas, Fonts};

use crate::book::{self, Book};
use crate::clock;
use crate::config::{Config, FontFamily, Orientation, Spacing};
use crate::covers::CoverStore;
use crate::keyboard::{self, Key};
use crate::library::{Item, Library};
use crate::resume::{self, ClockSample};
use crate::scene::{Action, Hot, Scene, SheetView, Status, WifiView, TILES_PER_PAGE};
use crate::storage::{self, Paths};
use crate::upload::{UploadEvent, UploadServer};
use crate::views;

use self::library::CachedMetadata;
use self::reader::nearest_step;
use self::refresh::{Kind, Refresh};
use self::upload::UploadState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    Exit,
}

/// The screen under the sheets and the reading menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// The library. The folder and page are on `App`.
    Home,
    /// A book's page, with the reading menu when `App::menu` is set.
    Reader,
    /// "Get books": Wi-Fi upload, opened from Home only.
    Upload,
    /// "The End" after the last page of a book.
    EndOfBook,
    /// USB drive mode: the Mac has `/mnt/us`. Taps only redraw this screen.
    Usb,
}

/// A sheet over Home or the reader (`S.sheet` in the prototype).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sheet {
    /// The Home menu: New folder, Move or delete, Kids lock, Sleep, Exit.
    Menu,
    /// What to do with the item at `rel` (picked by a long press or in pick mode).
    Item { rel: String },
    /// Where to move the item at `rel`. `page` is the destination page.
    Move { rel: String, page: usize },
    /// Confirm the delete of the item at `rel`.
    Delete { rel: String },
    /// Confirm the Kids lock.
    Kids,
    /// The chapter list of a book. `page` is the list page.
    Toc { page: usize },
    /// Text size and line spacing for the reader.
    Letters,
    /// Name a new folder. `numeric` is the 123 page; `upper` the next letter's case.
    NewFolder {
        name: String,
        numeric: bool,
        upper: bool,
        error: Option<String>,
    },
}

/// Font sizes the reader's Aa buttons step through, in pixels (v6 `SIZES`).
pub const FONT_STEPS: [f32; 8] = [20.0, 23.0, 26.0, 30.0, 34.0, 40.0, 48.0, 56.0];
/// Default font step: 26 px.
const DEFAULT_FONT_STEP: usize = 2;

/// Consecutive failed presents the event loop tolerates before `folio run` gives up.
/// One failure is logged and the next frame retries. This many in a row means the
/// panel is gone, so the process exits and the launcher restores the stock UI.
const MAX_PRESENT_FAILURES: u32 = 3;

/// Log lines kept in memory while the Mac has the drive. The oldest go first.
const LOG_HELD_LINES: usize = 200;

/// How long a deferred reading-position save may wait before a tick flushes
/// it to `library.json`. Page turns apply the position in memory at once and
/// present the page; the flash write (serialise the whole library, fsync,
/// rename) happens here instead of on the turn path.
const POSITION_FLUSH_AFTER: Duration = Duration::from_secs(3);

/// How often keep-awake is re-asserted while Folio runs. powerd can be told
/// again while soft-asleep or while the Mac has the drive: lipc writes nothing
/// to `/mnt/us`.
const KEEP_AWAKE_EVERY: Duration = Duration::from_secs(60);

/// Idle time after which soft sleep becomes a real suspend, when
/// `[power] real_sleep` is on. The soft-sleep idle (`sleep_after_minutes`,
/// default 10) comes first and stays exactly as it was; a tap during
/// soft sleep wakes the device, so this longer bound needs the same
/// no-input run. `Instant` (CLOCK_MONOTONIC) does not advance while
/// suspended, so after a resume this bound is already met again unless
/// the resume handling resets `last_input` (the charger wake does).
const REAL_SLEEP_AFTER: Duration = Duration::from_secs(30 * 60);
/// How soon a guard that blocked real sleep is checked again. Slow on
/// purpose: while soft-asleep the loop wakes every ~2 s for USB anyway,
/// and a blocked guard (a charger plugged in, a failed read) is not a
/// reason to spin.
const REAL_SLEEP_RECHECK_EVERY: Duration = Duration::from_secs(60);
/// Pause between failed suspend writes (spec: at most 3, 5 minutes apart).
const REAL_SLEEP_WRITE_RETRY_EVERY: Duration = Duration::from_secs(5 * 60);
/// Failed suspend writes tolerated before staying in soft sleep until
/// the next input or a charger.
const REAL_SLEEP_MAX_WRITE_FAILURES: u32 = 3;
/// How long the resume path polls external power before it calls a
/// wake unexpected. The PMIC interrupt rises before
/// `bd7181x_ac/online` flips (measured about a second apart), so a real
/// charger wake can still read "no power" on the first read.
const CHARGER_SETTLE_WINDOW: Duration = Duration::from_secs(5);
/// Pause between external-power polls inside `CHARGER_SETTLE_WINDOW`.
const CHARGER_SETTLE_STEP: Duration = Duration::from_millis(250);

/// After an unexpected wake (a resume with no charger), a tap within
/// this window wakes the device fully; after it, Folio suspends again.
const UNEXPECTED_WAKE_TAP_WINDOW: Duration = Duration::from_secs(60);
/// Unexpected wakes (resumes with no charger) tolerated inside
/// `UNEXPECTED_WAKE_WINDOW_SPAN` before staying in soft sleep until the
/// next input or charger.
const UNEXPECTED_WAKE_LIMIT: usize = 3;
/// The span in which `UNEXPECTED_WAKE_LIMIT` unexpected wakes block
/// further real sleep. Wall-clock based: monotonic time stops in suspend.
const UNEXPECTED_WAKE_WINDOW_SPAN: Duration = Duration::from_secs(3600);

/// The Home toast shown at start when the powerd read-back is not `true`.
const KEEP_AWAKE_TOAST: &str = "Keep-awake not confirmed. Menu, then Exit to Kindle.";

/// At or below this percent Home warns about the battery.
const BATTERY_LOW_PCT: u8 = 15;
/// At or below this percent Folio leaves for the stock UI, like keep-awake lost.
const BATTERY_CRITICAL_PCT: u8 = 8;

/// The toast for the Kids lock hold (v6 `kidsB`).
const TOAST_HOLD: &str = "Hold 3 seconds";

/// Taps on the Kids lock button in a row that unlock it: the second way out,
/// for a device where the 3 s hold is not proven (RUNBOOK §7.4).
const LOCK_TAPS: u32 = 10;
/// From this tap on the toast says how many taps are left.
const LOCK_TAP_COUNT_FROM: u32 = 5;
/// The longest wait between two touches of the run. Long: each toast redraw
/// can block for about a second, so a slow tap must still count.
const LOCK_TAP_GAP: Duration = Duration::from_secs(3);
/// How long the rest of a touch that woke the device is ignored (see `woken_touch`).
const WOKEN_TOUCH_TIME: Duration = Duration::from_secs(5);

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
    reader: Option<reader::ReaderState>,
    /// Folder shown on Home, relative to `books/`. `""` is the root.
    folder: String,
    /// Library page shown on Home.
    lib_page: usize,
    /// "Move or delete" mode: a tap on a tile opens its sheet.
    pick: bool,
    /// Kids lock: hides Wi-Fi, Menu and the long-press sheets. Not saved.
    kids: bool,
    /// Taps on the Kids lock button in the current run (see `LOCK_TAPS`).
    /// Any other touch ends the run.
    lock_taps: u32,
    /// When the last tap of the lock run landed.
    lock_tap_at: Option<Instant>,
    /// The sheet over Home or the reader, if any.
    sheet: Option<Sheet>,
    /// The reading menu is open over the page.
    menu: bool,
    /// Shown in place of the Home title until the next touch.
    toast: Option<String>,
    /// The name bubble while a finger holds an icon.
    bubble: Option<String>,
    /// The first-run tip over the first book opened.
    tip: bool,
    /// The touch areas of the frame on screen.
    scene: Scene,
    /// Battery level and charging, read by the 60 s poll (`None` hides it).
    battery: Option<u8>,
    charging: bool,
    /// The minute on the last frame, so the clock redraws once a minute.
    last_minute: Option<u64>,
    /// True while a finger is held (from a long press until its release).
    finger_down: bool,
    /// Soft sleep (DESIGN §7.9): the sleep frame is up and the loop only waits for input.
    sleeping: bool,
    /// When a touch woke the device with a gesture that goes on (a pinch, a long
    /// press). The rest of that touch is ignored until its end, for at most
    /// `WOKEN_TOUCH_TIME`. Cleared by a tap, a long press, sleep and USB.
    woken_touch: Option<Instant>,
    /// When touch or upload activity last happened. Drives the idle soft sleep.
    last_input: Instant,
    /// External power was present at the last real-sleep tick read:
    /// the next absent read with this set is an unplug (see
    /// `unplugged_at`). Tracked from `external_power()` in the
    /// real-sleep path itself, one read per tick, never a fast poll.
    power_present_seen: bool,
    /// When external power last went from present to absent (seen by
    /// the real-sleep tick, including while soft-asleep). Real sleep
    /// counts its 30 min from here when it is later than `last_input`:
    /// after a long charge `last_input` is hours old, and without this
    /// real sleep would start within a minute of unplugging and the
    /// tap-wakeable soft screen would stop working. Silent: setting it
    /// writes nothing to flash and wakes nothing.
    unplugged_at: Option<Instant>,
    /// Where the clocks are read from. Tests replace it to simulate a suspend.
    clock_source: fn() -> Option<ClockSample>,
    /// The last clock reading, for resume detection (DESIGN §7.9).
    clock_last: Option<ClockSample>,
    /// Items in the folder on screen, in listing order.
    listing: Vec<Item>,
    /// Title, author and page counts per book, read when a tile needs them.
    metadata_cache: BTreeMap<String, CachedMetadata>,
    /// Cover pictures for the tiles (read on a worker thread).
    covers: CoverStore,
    /// Which panel refresh each frame gets.
    refresh: Refresh,
    upload: Option<UploadServer>,
    upload_state: UploadState,
    upload_since: Option<Instant>,
    /// Uploads received in the current Upload session at the last scan.
    scanned_upload_total: usize,
    /// "Uploaded X" from a received upload, shown on the next Home screen.
    pending_toast: Option<String>,
    /// Address the upload server binds to.
    pub upload_addr: String,
    /// Wi-Fi interface whose IPv4 address is shown on the Upload screen.
    pub wifi_iface: String,
    /// How long to wait for an address before the Upload screen shows NoWifi.
    pub wifi_timeout: Duration,
    /// How long the ready Get books server may sit without activity
    /// (touch, page load, upload bytes, finished upload) before Wi-Fi
    /// turns itself off to save battery. Injectable for tests.
    pub wifi_idle_after: Duration,
    /// When the phone last did something on the Upload screen (or the
    /// server became ready). `None` outside a Ready session.
    pub(super) upload_activity: Option<Instant>,
    /// When upload bytes last arrived (`Bytes`/`Received` events):
    /// while recent, the 10-minute soft sleep stays off even though
    /// `last_input` is old. Page loads never stamp this.
    pub(super) upload_bytes_at: Option<Instant>,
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
    /// "Battery low" toast waiting for Home, under the same pending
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
    /// second `shutdown` (Exit to Kindle, then the caller) does not redraw it.
    exit_frame_drawn: bool,
    /// Version line to log at the start of `start`, after the first USB poll
    /// (so it is held, not written, while the Mac has the drive).
    start_note: Option<String>,
    /// A failed library save has been logged and no save has succeeded
    /// since: further failures stay silent until one succeeds (a full
    /// disk must not log-and-flash every minute).
    save_error_logged: bool,
    /// The reading position has been applied to the in-memory library but
    /// not written to `library.json` yet (see `defer_position`).
    pos_dirty: bool,
    /// When the position last changed while dirty. The deferred save is
    /// flushed on a tick once it is [`POSITION_FLUSH_AFTER`] old.
    pos_dirty_at: Option<Instant>,
    /// Stage timings (ms) of the present an action just did: canvas draw,
    /// `Display::present` (waiting for the previous frame, then pack and
    /// send), raster fetch/render, library save, and the time from gesture
    /// handled to the frame sent. Set by `present_kind`, `push` and the
    /// reader draws, read by `perf_done`.
    perf_draw_ms: u64,
    perf_wait_prev_ms: u64,
    perf_render_ms: u64,
    perf_save_ms: u64,
    perf_gesture_ms: u64,
    /// When `on_gesture` started handling the current gesture, so `push`
    /// can record the time to the frame being sent. None outside a gesture.
    gesture_at: Option<Instant>,
    /// Slow-action samples kept in memory, summarised to the log on book
    /// close, soft sleep and exit. Never written per page turn.
    perf: PerfStats,
    /// True when the run loop's last input wait timed out with no gesture.
    /// Set by `folio run` before each `on_tick`; the PDF prefetch only
    /// starts on such an idle tick, never right after a gesture.
    last_wait_idle: bool,
    /// A finger is down right now (from `Input::touching`, set by the run
    /// loop before each tick). While true, no background work runs at
    /// all: a drag reports nothing until it lifts, so its waits look
    /// like timeouts and must not be treated as idle.
    touch_down: bool,
    /// The guarded real-suspend control (`/sys/power/state` via
    /// `folio_hal::suspend`). Defaults to `NoSuspend`, which fails every
    /// call closed: a binary can suspend only if it explicitly installs
    /// a real control with `set_real_suspend` (the Kindle binary
    /// installs the sysfs one). Tests inject a mock or a fake sysfs.
    suspend_ctl: Box<dyn RealSuspend>,
    /// True while the frame on screen is the real-sleep frame ("Plug in
    /// the charger to wake") rather than the soft one ("Tap to wake").
    sleep_frame_real: bool,
    /// When the next real-sleep guard check may run. `None` means now.
    real_sleep_next_check: Option<Instant>,
    /// The last guard that blocked real sleep, so it is logged once per
    /// reason instead of every check.
    real_sleep_block_reason: Option<&'static str>,
    /// Suspend writes that returned an error in a row. Reset by any
    /// successful write or wake.
    real_sleep_write_failures: u32,
    /// Real sleep is off until the next input or a charger: set after
    /// `UNEXPECTED_WAKE_LIMIT` unexpected wakes inside the span, after
    /// `REAL_SLEEP_MAX_WRITE_FAILURES` failed writes, or when keep-awake
    /// could not be confirmed after a resume.
    real_sleep_blocked: bool,
    /// Wall-clock times of unexpected wakes (resumes with no charger),
    /// pruned to `UNEXPECTED_WAKE_WINDOW_SPAN`. Cleared by a full wake.
    unexpected_wakes: Vec<SystemTime>,
    /// A tap wakes fully until this instant (an unexpected wake);
    /// afterwards real sleep is attempted again.
    unexpected_wake_until: Option<Instant>,
    /// True from a real suspend's resume until the next full wake: the
    /// sleep screen is up because of real sleep, so a charger appearing
    /// now wakes fully instead of counting as another unexpected wake.
    /// Soft sleep by button or idle timer never sets it, so sleeping on
    /// the charger by button still stays asleep.
    in_real_sleep_episode: bool,
    /// The kernel release the charger-wake pass note is checked
    /// against (`/proc/sys/kernel/osrelease`). Injectable for tests.
    osrelease_path: std::path::PathBuf,
    /// The last lock state logged (see `log_note_state`): a key like
    /// `unlocked` or `locked:<reason>`, so each state is logged once.
    note_logged: Option<String>,
    /// How many times `sync_storage` ran. The real-sleep order test
    /// reads it from inside the suspend write to prove the sync (and
    /// the Wi-Fi off with it) landed before the write.
    sync_count: Rc<Cell<u32>>,
    /// How long `handle_after_resume` polls external power
    /// (`CHARGER_SETTLE_WINDOW`) and the pause between polls. Tests
    /// shrink the step and replace the sleeper.
    charger_settle_window: Duration,
    charger_settle_step: Duration,
    /// How the settle poll waits between reads. Injectable for tests.
    poll_sleep: fn(Duration),
    /// Set when a real suspend has resumed and not yet been handed to
    /// the input layer (see `take_resumed`).
    resumed_flag: bool,
    /// Time slice for page counting per tick. Tests set it to zero to
    /// force a slice to end mid-chapter deterministically.
    count_budget: Duration,
    /// How long after the last input the next page is laid out ahead.
    /// `reader::READY_REST`; none in the unit tests, which do not wait.
    ready_rest: Duration,
}

/// One measured action: total wall time and its stages, in milliseconds.
#[derive(Debug, Clone, Copy, Default)]
struct PerfSample {
    total: u64,
    render: u64,
    draw: u64,
    /// Time in `Display::present` for this frame: wait for the PREVIOUS
    /// update, then pack and send. Not this frame's panel refresh time.
    wait_prev: u64,
    save: u64,
    /// Time from the gesture being handled to this frame being sent.
    gesture: u64,
}

/// Samples per action kind, bounded. Summarised (count, median, worst, per
/// stage) to the log when a book closes, on soft sleep and on exit, so the
/// owner's log shows where time goes without writing to flash per turn.
#[derive(Debug, Default)]
struct PerfStats {
    by_kind: BTreeMap<String, Vec<PerfSample>>,
}

/// Most samples kept per kind; the oldest drops past it.
const PERF_MAX_PER_KIND: usize = 512;

fn perf_median(values: &[u64]) -> u64 {
    let mut sorted: Vec<u64> = values.to_vec();
    sorted.sort_unstable();
    sorted.get(sorted.len() / 2).copied().unwrap_or(0)
}

impl PerfStats {
    fn record(&mut self, kind: &str, sample: PerfSample) {
        let samples = self.by_kind.entry(kind.to_string()).or_default();
        if samples.len() >= PERF_MAX_PER_KIND {
            samples.remove(0);
        }
        samples.push(sample);
    }

    fn is_empty(&self) -> bool {
        self.by_kind.is_empty()
    }

    fn clear(&mut self) {
        self.by_kind.clear();
    }

    /// One summary line per kind, alphabetical. Each number is the median
    /// of that stage over the samples; `worst` is the slowest sample's total.
    ///
    /// Stages, in the order the frame is made:
    /// - `render`: PDF raster fetch/render (0 for text and plain draws).
    /// - `draw`: canvas draw of the screen.
    /// - `wait_prev`: time in `Display::present` for this frame. The driver
    ///   waits for the PREVIOUS update before it packs and sends this one,
    ///   so this includes that wait plus pack and send. It is NOT this
    ///   frame's refresh time: the panel refreshes this frame after the
    ///   log line, while the next action is handled.
    /// - `save`: `library.json` write (0 on a page turn: the save is deferred).
    /// - `gesture`: time from the gesture being handled to this frame being
    ///   sent (0 when no gesture drove the frame).
    ///
    /// `total` runs from `perf_begin` to `perf_done`, ending when the frame
    /// is sent, not when the panel finishes it. The summary is written only
    /// on book close, soft sleep, USB connect and exit, never per turn.
    fn summary_lines(&self) -> Vec<String> {
        self.by_kind
            .iter()
            .map(|(kind, samples)| {
                let pick = |f: fn(&PerfSample) -> u64| {
                    perf_median(&samples.iter().map(f).collect::<Vec<_>>())
                };
                let worst = samples.iter().map(|s| s.total).max().unwrap_or(0);
                format!(
                    "perf: {kind} n={} median={}ms worst={worst}ms render={}ms draw={}ms wait_prev={}ms save={}ms gesture={}ms",
                    samples.len(),
                    pick(|s| s.total),
                    pick(|s| s.render),
                    pick(|s| s.draw),
                    pick(|s| s.wait_prev),
                    pick(|s| s.save),
                    pick(|s| s.gesture),
                )
            })
            .collect()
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

/// A flick: mostly sideways and long enough to be meant (v6 `flick`).
pub(super) fn is_flick(dx: i32, dy: i32) -> bool {
    dx.abs() > 50 && (dx.abs() as f32) > 1.3 * dy.abs() as f32
}

/// The font family the reader's settings use for `[reader] font`.
fn family_of(f: FontFamily) -> folio_layout::fonts::Family {
    match f {
        FontFamily::Book => folio_layout::fonts::Family::Book,
        FontFamily::Clear => folio_layout::fonts::Family::Clear,
        FontFamily::Kids => folio_layout::fonts::Family::Kids,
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
            family: family_of(config.reader.font),
            roomy: config.reader.spacing == Spacing::Wide,
            ..Default::default()
        };
        let covers = CoverStore::new(paths.covers.clone(), paths.books.clone(), book::cover_image);
        let contrast = config.reader.contrast;
        let refresh = Refresh::new(config.display.full_every);
        let tip = !config.ui.tip_seen;
        let mut app = App {
            display,
            power,
            wifi,
            usb,
            paths,
            config,
            lib: Library::default(),
            fonts: Fonts::new(),
            settings,
            screen: Screen::Home,
            reader: None,
            folder: String::new(),
            lib_page: 0,
            pick: false,
            kids: false,
            lock_taps: 0,
            lock_tap_at: None,
            sheet: None,
            menu: false,
            toast: None,
            bubble: None,
            tip,
            scene: Scene::default(),
            battery: None,
            charging: false,
            last_minute: None,
            finger_down: false,
            sleeping: false,
            woken_touch: None,
            last_input: Instant::now(),
            power_present_seen: false,
            unplugged_at: None,
            clock_source: resume::sample,
            clock_last: None,
            listing: Vec::new(),
            metadata_cache: BTreeMap::new(),
            covers,
            refresh,
            upload: None,
            upload_state: UploadState::TurningOn,
            upload_since: None,
            scanned_upload_total: 0,
            pending_toast: None,
            upload_addr: "0.0.0.0:8080".to_string(),
            wifi_iface: "wlan0".to_string(),
            wifi_timeout: Duration::from_secs(30),
            wifi_idle_after: Duration::from_secs(3 * 60),
            upload_activity: None,
            upload_bytes_at: None,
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
            save_error_logged: false,
            pos_dirty: false,
            pos_dirty_at: None,
            perf_draw_ms: 0,
            perf_wait_prev_ms: 0,
            perf_render_ms: 0,
            perf_save_ms: 0,
            perf_gesture_ms: 0,
            gesture_at: None,
            perf: PerfStats::default(),
            // Nothing has been touched yet: idle until the run loop says not.
            last_wait_idle: true,
            touch_down: false,
            suspend_ctl: Box::new(NoSuspend),
            sleep_frame_real: false,
            real_sleep_next_check: None,
            real_sleep_block_reason: None,
            real_sleep_write_failures: 0,
            real_sleep_blocked: false,
            unexpected_wakes: Vec::new(),
            unexpected_wake_until: None,
            in_real_sleep_episode: false,
            osrelease_path: std::path::PathBuf::from("/proc/sys/kernel/osrelease"),
            note_logged: None,
            charger_settle_window: CHARGER_SETTLE_WINDOW,
            charger_settle_step: CHARGER_SETTLE_STEP,
            poll_sleep: std::thread::sleep,
            sync_count: Rc::new(Cell::new(0)),
            resumed_flag: false,
            count_budget: reader::COUNT_BUDGET,
            ready_rest: if cfg!(test) {
                Duration::ZERO
            } else {
                reader::READY_REST
            },
        };
        app.fonts.set_contrast(contrast);
        app
    }

    /// Sets the version line `start` logs once the USB state is known.
    /// The caller (`folio run`) must not log it earlier: while the Mac has
    /// the drive, `log` holds the line in memory instead of writing it.
    pub fn set_version_line(&mut self, line: String) {
        self.start_note = Some(line);
    }

    /// Installs the real-suspend control, replacing the `NoSuspend`
    /// default. Only a binary that calls this can ever suspend: the
    /// Kindle binary installs the sysfs control right after `App::new`;
    /// tests inject a mock or a fake sysfs.
    pub fn set_real_suspend(&mut self, ctl: Box<dyn RealSuspend>) {
        self.suspend_ctl = ctl;
    }

    /// Points the pass-note kernel check at another osrelease file
    /// (tests). The device default is `/proc/sys/kernel/osrelease`.
    pub fn set_osrelease_path(&mut self, path: impl Into<std::path::PathBuf>) {
        self.osrelease_path = path.into();
    }

    /// True once since the last call when a real suspend has resumed.
    /// The run loop then drops stale touch contacts in the input layer
    /// (`EvdevInput::reset_after_resume`).
    pub fn take_resumed(&mut self) -> bool {
        std::mem::take(&mut self.resumed_flag)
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
        // Once per run: whether real sleep is locked by the pass note
        // (and why) or unlocked. Re-checked at every due attempt.
        self.log_note_state();
        // The battery schedule starts with the keep-awake one (when enabled).
        if self.battery_at.is_none() {
            self.battery_at = self.keep_awake_at;
        }
        self.read_power_status();
        if let Err(e) = self.wifi.set_enabled(false) {
            self.log(&format!("wifi off: {e:?}"));
        }
        self.clock_last = (self.clock_source)();
        self.refresh_listing("");
        // A read-back that is not `true` must be visible without SSH: the owner
        // sees it on Home, not only in log.txt.
        if self.config.power.keep_awake && self.keep_awake_ok != Some(true) {
            self.toast = Some(KEEP_AWAKE_TOAST.to_string());
        }
        // The USB screen is already up if the Mac had the drive at start.
        if !self.usb_exported {
            match self.config.debug.open.clone() {
                Some(rel) => self.open_book(&rel),
                None => self.present_full(),
            }
        }
        self.check_display()
    }

    /// Handles one gesture. While asleep, any touch gesture wakes; a Release
    /// and the power button do not (AGENTS.md: the power button never wakes).
    pub fn on_gesture(&mut self, g: Gesture) -> Outcome {
        // The power button is broken on this device: it is logged and nothing else.
        if let Gesture::Power = g {
            self.log("power button pressed: logged only (AGENTS.md)");
            return Outcome::Continue;
        }
        // Any touch but a release, a tap or a long press ends a run of Kids lock
        // taps. A tap ends it too, unless it is on the lock (`on_tap`), and so
        // does a long press (`on_long_press`), which on the lock is one touch.
        if !matches!(
            g,
            Gesture::Release | Gesture::Tap { .. } | Gesture::LongPress { .. }
        ) {
            self.lock_taps = 0;
        }
        if self.sleeping {
            if let Gesture::Release = g {
                self.drop_finger();
            } else {
                // The sleep frame is no padlock: a touch that wakes the device ends the run.
                self.lock_taps = 0;
                self.wake();
                // A gesture that goes on (a pinch, a long press) carries on in the
                // same touch: the rest of it is ignored, not acted on.
                self.woken_touch =
                    matches!(g, Gesture::PinchMove { .. } | Gesture::LongPress { .. })
                        .then(Instant::now);
            }
            return Outcome::Continue;
        }
        if let Some(since) = self.woken_touch {
            // A tap or a long press is always a new touch, and so is any touch
            // older than WOKEN_TOUCH_TIME: the rest of the waking touch is not
            // waited for, so a lost end cannot block the device.
            if matches!(g, Gesture::Tap { .. } | Gesture::LongPress { .. })
                || since.elapsed() > WOKEN_TOUCH_TIME
            {
                self.woken_touch = None;
            } else {
                self.last_input = Instant::now();
                if let Gesture::Release = g {
                    self.drop_finger();
                }
                if matches!(
                    g,
                    Gesture::Swipe { .. } | Gesture::Release | Gesture::PinchEnd { .. }
                ) {
                    self.woken_touch = None;
                }
                return Outcome::Continue;
            }
        }
        let now = Instant::now();
        self.last_input = now;
        // A touch on the Get books screen renews its Wi-Fi idle limit.
        if matches!(self.screen, Screen::Upload) {
            self.upload_activity = Some(now);
        }
        self.gesture_at = Some(now);
        // Any touch but a release ends a toast (it shows until the next touch).
        let touch = !matches!(
            g,
            Gesture::Release | Gesture::PinchMove { .. } | Gesture::PinchEnd { .. }
        );
        let toast_visible = touch && self.toast.take().is_some();
        // A press that starts or ends takes its name bubble with it, so a
        // bubble cannot outlive its finger (a cancelled press, a second finger).
        let bubble_cleared = match g {
            Gesture::Tap { .. }
            | Gesture::LongPress { .. }
            | Gesture::Swipe { .. }
            | Gesture::PinchEnd { .. }
            | Gesture::Release => self.drop_finger(),
            _ => false,
        };
        let presents_before = self.presents;
        let outcome = match g {
            Gesture::Tap { x, y } => {
                let (x, y) = self.touch_to_logical(x, y);
                self.on_tap(x, y)
            }
            Gesture::LongPress { x, y } => {
                let (x, y) = self.touch_to_logical(x, y);
                self.on_long_press(x, y);
                Outcome::Continue
            }
            Gesture::LongHold { x, y } => {
                let (x, y) = self.touch_to_logical(x, y);
                self.on_long_hold(x, y);
                Outcome::Continue
            }
            // The bubble and the finger were dropped above.
            Gesture::Release => Outcome::Continue,
            Gesture::Swipe { x, y, dx, dy } => {
                let (x, y) = self.touch_to_logical(x, y);
                let (dx, dy) = self.delta_to_logical(dx, dy);
                self.on_swipe(x, y, dx, dy);
                Outcome::Continue
            }
            // A pinch the hal reset forgets ends at ratio 1000: nothing changed,
            // so only the bubble (dropped above) goes.
            Gesture::PinchEnd { ratio: 1000, .. } => Outcome::Continue,
            Gesture::PinchMove { ratio, cx, cy } | Gesture::PinchEnd { ratio, cx, cy } => {
                let end = matches!(g, Gesture::PinchEnd { .. });
                let (cx, cy) = self.touch_to_logical(cx, cy);
                if self.reader_free() {
                    self.on_read_pinch(ratio as f32 / 1000.0, cx, cy, end);
                }
                Outcome::Continue
            }
            Gesture::Power => Outcome::Continue,
        };
        if (toast_visible || bubble_cleared) && self.presents == presents_before {
            self.present();
        }
        self.gesture_at = None;
        outcome
    }

    /// Ends the press in progress: the finger is up and any name bubble goes.
    /// True when a bubble was showing, so the caller redraws.
    fn drop_finger(&mut self) -> bool {
        self.finger_down = false;
        self.bubble.take().is_some()
    }

    /// A tap: the hot area under it, else the bare page of the reader. On the
    /// USB screen a tap redraws it: the way back if the first draw failed.
    fn on_tap(&mut self, x: i32, y: i32) -> Outcome {
        let Some(hot) = self.scene.at(x, y).cloned() else {
            self.lock_taps = 0;
            match self.screen {
                Screen::Reader => self.on_read_touch(x, y),
                Screen::Usb => self.present_full(),
                _ => {}
            }
            return Outcome::Continue;
        };
        if !hot.enabled {
            self.lock_taps = 0;
            return Outcome::Continue;
        }
        if hot.action != Action::Lock {
            self.lock_taps = 0;
        }
        self.on_action(hot.action, hot.rect, x, y)
    }

    /// One tap on the Kids lock button. The first taps say "Hold 3 seconds";
    /// from `LOCK_TAP_COUNT_FROM` on the toast counts the taps left. The
    /// `LOCK_TAPS`th touch in a run unlocks. Each touch must come within
    /// `LOCK_TAP_GAP` of the one before.
    fn lock_tap(&mut self, now: Instant) {
        let in_time = self
            .lock_tap_at
            .is_some_and(|at| now.saturating_duration_since(at) <= LOCK_TAP_GAP);
        self.lock_taps = if in_time { self.lock_taps + 1 } else { 1 };
        self.lock_tap_at = Some(now);
        if self.lock_taps >= LOCK_TAPS {
            self.unlock_kids();
            return;
        }
        let left = LOCK_TAPS - self.lock_taps;
        self.toast = Some(if self.lock_taps >= LOCK_TAP_COUNT_FROM {
            if left == 1 {
                "1 more tap".to_string()
            } else {
                format!("{left} more taps")
            }
        } else {
            TOAST_HOLD.to_string()
        });
        self.present();
    }

    /// Leaves the Kids lock: the toast says so and the run of taps ends.
    fn unlock_kids(&mut self) {
        self.kids = false;
        self.lock_taps = 0;
        self.lock_tap_at = None;
        self.toast = Some("✓ Unlocked".to_string());
        self.present();
    }

    /// A long press: a tile opens its sheet (in Kids mode it opens the item
    /// as a tap does, since children press slowly), a labelled icon shows its
    /// name in a bubble until the finger lifts.
    fn on_long_press(&mut self, x: i32, y: i32) {
        self.finger_down = true;
        let Some(hot) = self.scene.at(x, y).cloned() else {
            self.lock_taps = 0;
            return;
        };
        // On the padlock a long press is one touch of the unlock run, like a
        // tap (the toast counts it). The 3 s hold then unlocks (`on_long_hold`).
        if hot.action == Action::Lock && hot.enabled {
            self.lock_tap(Instant::now());
            return;
        }
        // Anywhere else it ends the run.
        self.lock_taps = 0;
        if let Action::Tile(i) = hot.action {
            if !matches!(self.screen, Screen::Home) {
                return;
            }
            if self.kids {
                self.tile_tap(i);
                return;
            }
            if let Some(item) = self.listing.get(i) {
                self.sheet = Some(Sheet::Item {
                    rel: item.rel().to_string(),
                });
                self.present();
            }
            return;
        }
        if !hot.enabled {
            return;
        }
        if let Some(label) = hot.label {
            self.bubble = Some(label);
            self.present();
        }
    }

    /// A long hold on the Kids lock unlocks (v6 `lockOff`).
    fn on_long_hold(&mut self, x: i32, y: i32) {
        let is_lock = self
            .scene
            .at(x, y)
            .is_some_and(|h| h.action == Action::Lock && h.enabled);
        if is_lock && self.kids {
            self.unlock_kids();
        }
    }

    /// A swipe: turns the reader's page, or Home's page.
    fn on_swipe(&mut self, x: i32, y: i32, dx: i32, dy: i32) {
        match self.screen {
            Screen::Reader => self.on_read_swipe(x, y, dx, dy),
            Screen::Home if self.sheet.is_none() && is_flick(dx, dy) => {
                let pages = self.page_count();
                let page = if dx < 0 {
                    (self.lib_page + 1).min(pages - 1)
                } else {
                    self.lib_page.saturating_sub(1)
                };
                if page != self.lib_page {
                    self.lib_page = page;
                    self.present();
                }
            }
            _ => {}
        }
    }

    /// True when a bare reader page takes touches: no sheet, no tip.
    fn reader_free(&self) -> bool {
        matches!(self.screen, Screen::Reader) && self.sheet.is_none() && !self.tip
    }

    /// Tells `on_tick` whether the input wait before it timed out with
    /// no gesture (`true`) or a gesture arrived (`false`). The run loop
    /// sets this on every iteration; tests set it to simulate idle ticks.
    pub fn set_wait_idle(&mut self, idle: bool) {
        self.last_wait_idle = idle;
    }

    /// Tells `on_tick` whether any finger is down (`Input::touching`).
    /// The run loop sets this before each tick alongside `set_wait_idle`;
    /// a wait that timed out during a drag is not idle.
    pub fn set_touching(&mut self, touching: bool) {
        self.touch_down = touching;
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// The touch areas of the frame on screen.
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// The hot area of `action` on the frame on screen, if it is enabled.
    pub fn find_hot(&self, action: &Action) -> Option<Hot> {
        self.scene.find(action).cloned()
    }

    /// The tap that touches the centre of the enabled hot area of `action`,
    /// as the panel reports it (so it works in both orientations). `None`
    /// when the frame on screen has no such area. Tests and the screenshot
    /// driver feed it to `on_gesture`.
    pub fn tap_action(&self, action: &Action) -> Option<Gesture> {
        // A area can sit under one drawn over it (a sheet's scrim under its
        // keys), so take the first whose centre the touch really reaches.
        let centre = |h: &Hot| {
            (
                h.rect.x + h.rect.w as i32 / 2,
                h.rect.y + h.rect.h as i32 / 2,
            )
        };
        let reached = self
            .scene
            .hots
            .iter()
            .filter(|h| h.enabled && h.action == *action)
            .find(|h| {
                let (x, y) = centre(h);
                self.scene.at(x, y).is_some_and(|t| t.action == *action)
            });
        let (x, y) = centre(reached.or(self.find_hot(action).as_ref())?);
        Some(self.tap_at(x, y))
    }

    /// The tap that touches logical point (x, y): the inverse of `touch_to_logical`.
    pub fn tap_at(&self, x: i32, y: i32) -> Gesture {
        let (pw, ph) = self.display.size();
        let _ = pw;
        let (px, py) = match self.rotation() {
            Rotation::None => (x, y),
            Rotation::Clockwise => (y, ph as i32 - 1 - x),
        };
        Gesture::Tap { x: px, y: py }
    }

    /// True while a cover is being made, so the loop polls faster for it.
    pub fn covers_busy(&self) -> bool {
        self.covers.busy()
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

    /// True in landscape.
    pub(super) fn landscape(&self) -> bool {
        self.orientation == Orientation::Landscape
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

    /// Maps a movement on the panel to the logical screen.
    fn delta_to_logical(&self, dx: i32, dy: i32) -> (i32, i32) {
        self.rotation().delta_to_logical(dx, dy)
    }

    /// The last frame in logical layout, from a panel frame (for screenshots).
    pub fn logical_frame(&self, panel: &[u8]) -> Option<Vec<u8>> {
        let (pw, ph) = self.display.size();
        self.rotation().from_panel(panel, pw, ph)
    }

    /// Shows a logical canvas: turned for the panel in landscape. The refresh
    /// is chosen by `kind` (see `refresh`).
    fn push(&mut self, canvas: &Canvas, kind: Kind) {
        self.presents += 1;
        let (pw, ph) = self.display.size();
        let rotation = self.rotation();
        let rotated = match rotation {
            Rotation::None => None,
            _ => rotation.to_panel(&canvas.pixels, pw, ph),
        };
        let frame = rotated.as_deref().unwrap_or(&canvas.pixels);
        let mode = self.refresh.next(kind);
        let result = self.display.present(frame, mode);
        if let Some(at) = self.gesture_at {
            self.perf_gesture_ms = at.elapsed().as_millis() as u64;
        }
        // What the driver wants logged about this present (a partial refresh
        // sent as full, or switched off for the session). Each note comes once.
        if let Some(note) = self.display.take_note() {
            self.log(&format!("display: {note}"));
        }
        match result {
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

    /// Waits for the last presented frame to finish on the panel. Called
    /// after the sleep frame, the exit frame and the USB screen frame.
    /// `Display::present` only sends a frame and waits for the previous one
    /// on the next write, so these callers settle the panel explicitly.
    ///
    /// An error is logged and never panics or counts as a present failure:
    /// no frame was lost, and the panel may still have finished the update.
    /// Callers save the position and library BEFORE this call, because the
    /// wait can block for up to 10 s (two 5 s kernel waits).
    /// True when the panel settled. The real-sleep path needs the
    /// answer (a failed wait means no suspend); the other callers ignore
    /// it, as an error there loses no frame.
    fn wait_display_idle(&mut self) -> bool {
        let result = self.display.wait_idle();
        if let Some(note) = self.display.take_note() {
            self.log(&format!("display: {note}"));
        }
        match result {
            Ok(()) => true,
            Err(e) => {
                self.log(&format!("display wait: {e:?}"));
                false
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

    /// Redraws the current screen with a partial refresh (menus, sheets, toasts, paging).
    fn present(&mut self) {
        self.present_kind(Kind::Partial);
    }

    /// Redraws after a screen change, sleep, wake or rotation: a full refresh.
    fn present_full(&mut self) {
        self.present_kind(Kind::Full);
    }

    /// Redraws after a page turn: partial, with a full one every `full_every` turns.
    fn present_turn(&mut self) {
        self.present_kind(Kind::Turn);
    }

    fn present_kind(&mut self, kind: Kind) {
        self.take_pending_keep_awake_toast();
        self.take_pending_battery_toast();
        let mut canvas = self.new_canvas();
        let mut scene = Scene::default();
        let at = Instant::now();
        self.draw_screen(&mut canvas, &mut scene);
        self.perf_draw_ms = at.elapsed().as_millis() as u64;
        self.scene = scene;
        self.last_minute = clock::minute();
        let at = Instant::now();
        self.push(&canvas, kind);
        // Time in `present`: waiting for the previous update, then packing
        // and sending this frame (not this frame's refresh time).
        self.perf_wait_prev_ms = at.elapsed().as_millis() as u64;
    }

    /// Starts a measured action: clears the stage counters a previous
    /// action left behind and returns the start instant for `perf_done`.
    pub(super) fn perf_begin(&mut self) -> Instant {
        self.perf_render_ms = 0;
        self.perf_save_ms = 0;
        self.perf_gesture_ms = 0;
        Instant::now()
    }

    /// Records the action that `perf_begin` started, with the stage
    /// timings its present (and any save) left behind. In memory only.
    pub(super) fn perf_done(&mut self, kind: &str, at: Instant) {
        self.perf.record(
            kind,
            PerfSample {
                total: at.elapsed().as_millis() as u64,
                render: self.perf_render_ms,
                draw: self.perf_draw_ms,
                wait_prev: self.perf_wait_prev_ms,
                save: self.perf_save_ms,
                gesture: self.perf_gesture_ms,
            },
        );
    }

    /// Writes the perf summary lines to the log and clears the samples.
    /// Called on book close, soft sleep and exit. While the Mac has the
    /// drive the lines are held for eject, like every log line.
    pub(super) fn flush_perf(&mut self) {
        if self.perf.is_empty() {
            return;
        }
        for line in self.perf.summary_lines() {
            self.log(&line);
        }
        self.perf.clear();
    }

    /// The status line's values: clock, battery (cached), Wi-Fi when the server is up.
    fn status(&self) -> Status {
        Status {
            clock: clock::now_label(),
            battery: self.battery,
            charging: self.charging,
            wifi: self.upload.is_some(),
        }
    }

    /// Draws the current screen (and the sheet or the reader's layers over it).
    fn draw_screen(&mut self, c: &mut Canvas, s: &mut Scene) {
        match self.screen.clone() {
            Screen::Home => self.draw_home(c, s),
            Screen::Reader => self.draw_reader(c, s),
            Screen::Upload => {
                let status = self.status();
                let names = self.upload_names();
                let view = match &self.upload_state {
                    UploadState::TurningOn => WifiView::TurningOn,
                    UploadState::NoWifi => WifiView::NoWifi,
                    UploadState::Error(msg) => WifiView::Failed(msg),
                    UploadState::IdleOff { .. } => WifiView::IdleOff,
                    UploadState::Ready { url, total, .. } => WifiView::Ready {
                        url,
                        count: *total,
                        names: &names,
                    },
                };
                views::screens::draw_wifi(&mut self.fonts, c, s, &status, &view);
            }
            Screen::EndOfBook => {
                let title = self.reader_title();
                let status = self.status();
                views::screens::draw_end(&mut self.fonts, c, s, &status, &title);
            }
            Screen::Usb => views::screens::draw_message(
                &mut self.fonts,
                c,
                "USB connected",
                "Eject on the Mac to continue.",
            ),
        }
        if let Some(text) = self.bubble.clone() {
            crate::kit::widgets::bubble(&mut self.fonts, c, &text, 30.0);
        }
    }

    /// The sheet over Home or the reader, drawn at the top of the layers.
    fn draw_sheet(&mut self, c: &mut Canvas, s: &mut Scene) {
        let Some(sheet) = self.sheet.clone() else {
            return;
        };
        let title = match &sheet {
            Sheet::Item { rel } | Sheet::Delete { rel } => self.item_title(rel),
            _ => String::new(),
        };
        let inside = match &sheet {
            Sheet::Delete { rel } => self.books_inside(rel),
            _ => 0,
        };
        let targets = match &sheet {
            Sheet::Move { rel, .. } => self.move_targets(&self.folder.clone(), rel),
            _ => Vec::new(),
        };
        let chapters: Vec<String> = match &sheet {
            Sheet::Toc { .. } => self.toc_titles(),
            _ => Vec::new(),
        };
        let current = self.toc_state_current();
        let (font, roomy) = (
            self.letters_font(),
            self.config.reader.spacing == Spacing::Wide,
        );
        let name_str;
        let view = match &sheet {
            Sheet::Menu => SheetView::Menu,
            Sheet::Item { .. } => SheetView::Item { title: &title },
            Sheet::Move { page, .. } => SheetView::Move {
                targets: &targets,
                page: *page,
            },
            Sheet::Delete { .. } => SheetView::Delete {
                title: &title,
                inside,
            },
            Sheet::Kids => SheetView::Kids,
            Sheet::Toc { page } => SheetView::Toc {
                chapters: &chapters,
                current,
                page: *page,
            },
            Sheet::Letters => SheetView::Letters { font, roomy },
            Sheet::NewFolder {
                name,
                numeric,
                upper,
                error,
            } => {
                name_str = name.clone();
                SheetView::NewFolder {
                    name: &name_str,
                    numeric: *numeric,
                    upper: *upper,
                    error: error.as_deref(),
                }
            }
        };
        views::sheets::draw(&mut self.fonts, c, s, &view);
    }

    /// The font index the Letters sheet shows: 0 book, 1 clear, 2 kids.
    fn letters_font(&self) -> usize {
        self.config.reader.font.index() as usize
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
        // Real sleep is attempted from soft sleep, on the idle clock. It
        // suspends inside this call (the process freezes) and handles
        // the resume before returning, so `resume_check` below must not
        // also redraw: the resume handling stamps `clock_last` itself.
        if self.sleeping && !self.usb_exported {
            self.real_sleep_tick_at(Instant::now());
            if self.exit_requested {
                return;
            }
        }
        if self.resume_check() {
            self.redraw();
        }
        if self.usb_exported || self.sleeping {
            return;
        }
        // A deferred reading position is written between turns, a few
        // seconds after the last one, never on the turn path itself.
        self.flush_position_if_due();
        if matches!(self.screen, Screen::Upload)
            && self.upload.is_none()
            && matches!(self.upload_state, UploadState::TurningOn)
        {
            self.try_ready();
        }
        self.drain_uploads();
        // After the drain: an upload finishing at the idle limit has
        // just renewed the activity and must not be cut here. Both run
        // before the soft-sleep check so a finished upload renews its
        // clock and a stalled one ends here first.
        self.upload_idle_tick_at(Instant::now());
        self.check_idle_at(Instant::now());
        if self.sleeping {
            return;
        }
        // Idle work, in bounded slices, a tap away: prefetch the next PDF
        // page, count pages, then lay out the next text page. It only runs
        // while awake: a sleeping device does no work. It starts only on a
        // tick whose input wait timed out with no gesture: on the tick
        // right after a gesture the reader may be about to turn again,
        // and a render must not sit between two quick turns.
        if self.last_wait_idle && !self.touch_down {
            self.prefetch_pdf_next();
            self.count_next_chapter();
            self.ready_next_page();
        }
        // Covers that arrived since the last poll redraw the tiles once.
        if self.covers.poll() && matches!(self.screen, Screen::Home) && self.sheet.is_none() {
            self.present();
        }
        if self.covers.take_retired_notice() {
            self.log("covers: hung decoders replaced 3 times; no more covers this session");
        }
        self.clock_tick();
    }

    /// Redraws once a minute while a screen with the clock is up: Home,
    /// Upload, the end of a book, or the reader with its menu open. Never
    /// while asleep, while the Mac has the drive, or with a finger down.
    fn clock_tick(&mut self) {
        if self.sleeping || self.usb_exported || self.finger_down {
            return;
        }
        let shows_clock = match self.screen {
            Screen::Home | Screen::Upload | Screen::EndOfBook => true,
            Screen::Reader => self.menu,
            Screen::Usb => false,
        };
        if !shows_clock {
            return;
        }
        let now = clock::minute();
        if now.is_some() && now != self.last_minute {
            self.present();
        }
    }

    /// Takes the upload server's events (`take_upload_events`), then one
    /// rescan for the whole batch, so the library stays current while the
    /// Upload screen is up. One toast covers the batch too.
    fn drain_uploads(&mut self) {
        if !self.take_upload_events() {
            return;
        }
        self.scan_books();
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
        self.settings.family = family_of(self.config.reader.font);
        self.settings.roomy = self.config.reader.spacing == Spacing::Wide;
        self.fonts.set_contrast(self.config.reader.contrast);
        // The Mac may have changed `[display] orientation`. No book is open
        // here (USB drops it), and the caller redraws Home.
        if self.config.display.orientation != self.orientation {
            self.orientation = self.config.display.orientation;
            self.apply_screen_size();
        }
        self.refresh.set_full_every(self.config.display.full_every);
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
    /// Runs once: `folio run` calls `shutdown` again after Exit to Kindle's
    /// own shutdown, and the frame must not refresh twice.
    fn show_exit_frame(&mut self) {
        if self.usb_exported || self.exit_frame_drawn {
            return;
        }
        self.exit_frame_drawn = true;
        let mut canvas = self.new_canvas();
        views::screens::draw_message(&mut self.fonts, &mut canvas, "Returning to Kindle…", "");
        self.push(&canvas, Kind::Full);
    }

    /// Saves the reading position and the library, stops the upload server,
    /// turns Wi-Fi off, and only then shows the exit frame. `folio run`
    /// calls this on every exit: Exit to Kindle, a stop signal, keep-awake
    /// or battery exit, a display or input error, and a panic (§7.9). The
    /// saves are skipped while the Mac has the drive (`writes_allowed`).
    pub fn shutdown(&mut self) {
        if matches!(self.screen, Screen::Reader | Screen::EndOfBook) {
            self.save_position();
        }
        self.flush_position();
        self.flush_perf();
        self.save_library();
        // A book finishing as the server stops is drained here: scan
        // it in (the scan saves) unless the Mac has the drive.
        if self.stop_upload() && self.writes_allowed() {
            self.scan_books();
        }
        // Last, and guarded: a render panic here must not skip the saves
        // above or escape shutdown.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.show_exit_frame();
        }));
        // After the exit frame and after the saves above: the wait can block
        // for up to 10 s, and the drive must not be left with the place unsaved.
        self.wait_display_idle();
    }

    /// The Turn button: switch portrait and landscape, save it to
    /// config.toml, and redraw the same screen at the new size.
    fn toggle_orientation(&mut self) {
        self.orientation = self.orientation.flipped();
        self.config.display.orientation = self.orientation;
        if self.writes_allowed() {
            if let Err(e) = Config::save_orientation(&self.paths.config, self.orientation) {
                self.log(&format!("save orientation: {e}"));
            }
        }
        self.log(&format!("orientation: {}", self.orientation.as_str()));
        self.apply_screen_size();
        self.present_full();
    }

    /// Lays the reader out again at the current orientation's size. The text
    /// keeps its reading place and the page counts start again (see
    /// `layout_changed`); a PDF keeps its page and its zoom.
    fn apply_screen_size(&mut self) {
        let (w, h) = self.screen_size();
        self.settings.width = w;
        self.settings.height = h;
        self.layout_changed();
    }

    // ----- Actions -----

    /// Runs the action of a touched hot area. `rect` is that area, `x`, `y`
    /// the touch in logical pixels. Returns `Exit` for Exit to Kindle (in the Menu sheet).
    pub fn on_action(&mut self, a: Action, rect: folio_hal::Rect, x: i32, y: i32) -> Outcome {
        match a {
            Action::Nothing => {}
            // Home (library.rs)
            Action::Tile(i) => self.tile_tap(i),
            Action::KeepReading => self.open_keep_reading(),
            Action::Up => self.up_folder(),
            Action::LibPrev => self.lib_page_by(-1),
            Action::LibNext => self.lib_page_by(1),
            Action::PickOn => self.pick_on(),
            Action::PickOff => self.pick_off(),
            Action::Menu => self.open_sheet(Sheet::Menu),
            Action::KidsOn => self.open_sheet(Sheet::Kids),
            Action::KidsOk => self.kids_on(),
            Action::NewFolder => self.open_new_folder(),
            Action::MakeFolder => self.make_folder(),
            Action::Key(k) => self.press_key(k),
            Action::ItemOpen => self.item_open(),
            Action::ItemMove => self.item_move(),
            Action::ItemDelete => self.item_delete(),
            Action::DeleteOk => self.delete_confirmed(),
            Action::MoveTo(i) => self.move_to(i),
            Action::SheetPrev => self.sheet_page_by(-1),
            Action::SheetNext => self.sheet_page_by(1),
            Action::Close => self.close_sheet(),
            Action::Turn => self.toggle_orientation(),
            Action::Lock => self.lock_tap(Instant::now()),
            Action::Wifi => self.enter_upload(),
            // Everywhere (power.rs)
            Action::Sleep => self.do_sleep(),
            Action::Wake => self.wake(),
            Action::Exit => {
                self.shutdown();
                return Outcome::Exit;
            }
            // Upload (upload.rs)
            Action::Done => self.leave_upload(),
            Action::Retry => self.enter_upload(),
            // The end of a book and the reader (reader.rs)
            Action::ReadAgain => self.read_again(),
            Action::Books => {
                self.menu = false;
                self.sheet = None;
                self.go_home_root();
            }
            Action::Font(i) => self.set_font(i),
            Action::Roomy(wide) => self.set_roomy(wide),
            Action::Goto(i) => self.goto_chapter(i),
            Action::ChapterPrev
            | Action::ChapterNext
            | Action::ReadPrev
            | Action::ReadNext
            | Action::Slide
            | Action::Smaller
            | Action::Bigger
            | Action::JumpBack
            | Action::Fit
            | Action::Letters
            | Action::Toc
            | Action::Map
            | Action::TipOff => self.on_read_action(a, rect, x, y),
        }
        Outcome::Continue
    }

    /// Opens the sheet `sheet` over the current screen.
    fn open_sheet(&mut self, sheet: Sheet) {
        self.sheet = Some(sheet);
        self.present();
    }

    /// Closes the sheet (Close, or a tap beside it).
    fn close_sheet(&mut self) {
        if self.sheet.take().is_some() {
            self.present();
        }
    }

    // ----- Library state helpers -----

    /// Stores the library after a change and rebuilds the metadata cache.
    fn after_change(&mut self) {
        self.save_library();
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
    }

    /// Adds any new files to the library, refreshes cached metadata and saves it.
    pub(super) fn scan_books(&mut self) {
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

    /// The reader's title, for the end of a book.
    pub(super) fn reader_title(&mut self) -> String {
        let rel = match self.reader.as_ref() {
            Some(r) => r.rel.clone(),
            None => return String::new(),
        };
        self.book_metadata(&rel).title
    }

    /// Writes the whole library and saves it. Skipped while the drive is out.
    /// A successful write also persists any deferred reading position.
    /// True when the library reached disk (or was already not written
    /// because the drive is the Mac's, reported as false so a caller
    /// that needs the save definitely happened, like the real-sleep
    /// attempt, does not proceed on a maybe).
    pub(super) fn save_library(&mut self) -> bool {
        if !self.writes_allowed() {
            return false;
        }
        let at = Instant::now();
        match self.lib.save(&self.paths.library) {
            Ok(()) => {
                self.perf_save_ms = at.elapsed().as_millis() as u64;
                self.pos_dirty = false;
                self.pos_dirty_at = None;
                self.save_error_logged = false;
                true
            }
            Err(e) => {
                if !self.save_error_logged {
                    self.save_error_logged = true;
                    self.log(&format!("save library: {e}"));
                }
                false
            }
        }
    }

    /// Reload the folder listing. Returns false if the folder is not there.
    pub(super) fn refresh_listing(&mut self, folder: &str) -> bool {
        match crate::library::list_folder(&self.paths.books, folder) {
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

    /// Set the text size from its step and save it (reader Aa buttons).
    pub(super) fn set_font_step(&mut self, step: usize) {
        self.font_step = step;
        self.settings.size_px = FONT_STEPS[step];
        self.config.reader.size = FONT_STEPS[step];
        if self.writes_allowed() {
            if let Err(e) = Config::save_reader_size(&self.paths.config, FONT_STEPS[step]) {
                self.log(&format!("save font size: {e}"));
            }
        }
    }

    // ----- Helpers used by the views -----

    /// Pages of the current folder's listing (at least one).
    pub(super) fn page_count(&self) -> usize {
        self.listing.len().div_ceil(TILES_PER_PAGE).max(1)
    }

    /// The names of the newest uploads (at most two), newest first.
    fn upload_names(&self) -> Vec<String> {
        match &self.upload_state {
            UploadState::Ready { received, .. } => received.iter().rev().take(2).cloned().collect(),
            _ => Vec::new(),
        }
    }

    /// The number of uploads received in the current Upload session.
    pub(super) fn upload_total(&self) -> usize {
        match &self.upload_state {
            UploadState::Ready { total, .. } | UploadState::IdleOff { total } => *total,
            _ => 0,
        }
    }

    /// Draws Home. The layers over it (the sheet) are drawn after.
    fn draw_home(&mut self, c: &mut Canvas, s: &mut Scene) {
        self.draw_library(c, s);
        self.draw_sheet(c, s);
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

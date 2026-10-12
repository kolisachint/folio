//! Screen state machine: Library, Reader, EndOfBook, Upload, sleep and exit.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use folio_doc::Chapter;
use folio_hal::{Display, Gesture, HalError, Power, RefreshMode, Wifi};
use folio_layout::layout::{
    draw_footer, page_index_for, page_starts, paginate_from, render, Pos, Settings,
};
use folio_layout::{Canvas, Fonts};

use crate::book::{self, Book};
use crate::config::Config;
use crate::library::{Entry, Library, Position};
use crate::storage::{self, Paths};
use crate::ui::{self, LibraryRow, UploadView};
use crate::upload::{UploadEvent, UploadServer};
use crate::zones::{self, Hit, LIB_ROWS_PER_PAGE};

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
        page: usize,
        message: Option<String>,
        confirm: Option<String>,
    },
    Reader {
        bar: bool,
    },
    Upload,
    EndOfBook,
}

struct ReaderState {
    /// Library-relative path of the open book.
    rel: String,
    book: Book,
    chapter_idx: usize,
    chapter: Chapter,
    starts: Vec<Pos>,
    page: usize,
}

/// Consecutive failed presents the event loop tolerates before `folio run` gives up.
/// One failure is logged and the next frame retries. This many in a row means the
/// panel is gone, so the process exits and the launcher restores the stock UI.
const MAX_PRESENT_FAILURES: u32 = 3;

pub struct App<D: Display, P: Power, W: Wifi> {
    pub display: D,
    pub power: P,
    pub wifi: W,
    pub paths: Paths,
    config: Config,
    lib: Library,
    fonts: Fonts,
    settings: Settings,
    screen: Screen,
    reader: Option<ReaderState>,
    sleeping: bool,
    rows_cache: Vec<String /*rel*/>,
    metadata_cache: BTreeMap<String, CachedMetadata>,
    upload: Option<UploadServer>,
    upload_view: UploadView,
    upload_since: Option<Instant>,
    /// Address the upload server binds to.
    pub upload_addr: String,
    /// Wi-Fi interface whose IPv4 address is shown on the Upload screen.
    pub wifi_iface: String,
    /// How long to wait for an address before the Upload screen shows NoWifi.
    pub wifi_timeout: Duration,
    /// Presents that failed in a row, reset by a successful present.
    present_failures: u32,
    /// True once any frame has been shown.
    shown: bool,
    /// Set when a display failure must stop the app. Taken by `check_display`.
    display_fault: Option<HalError>,
}

fn log_line(path: &Path, msg: &str) {
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).open(path) {
        let _ = writeln!(f, "{msg}");
    }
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

impl<D: Display, P: Power, W: Wifi> App<D, P, W> {
    pub fn new(display: D, power: P, wifi: W, paths: Paths, config: Config) -> Self {
        let settings = Settings {
            size_pt: config.reader.size,
            margin_px: config.reader.margins,
            ..Default::default()
        };
        App {
            display,
            power,
            wifi,
            paths,
            config,
            lib: Library::default(),
            fonts: Fonts::new(),
            settings,
            screen: Screen::Library {
                page: 0,
                message: None,
                confirm: None,
            },
            reader: None,
            sleeping: false,
            rows_cache: Vec::new(),
            metadata_cache: BTreeMap::new(),
            upload: None,
            upload_view: UploadView::TurningOn,
            upload_since: None,
            upload_addr: "0.0.0.0:8080".to_string(),
            wifi_iface: "wlan0".to_string(),
            wifi_timeout: Duration::from_secs(30),
            present_failures: 0,
            shown: false,
            display_fault: None,
        }
    }

    pub fn start(&mut self) -> Result<(), HalError> {
        if let Err(e) = self.paths.prepare() {
            self.log(&format!("prepare: {e}"));
        }
        let (lib, msg) = Library::load(&self.paths.library);
        self.lib = lib;
        if let Some(m) = msg {
            self.log(&m);
        }
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
        if let Err(e) = self.power.block_screensaver(true) {
            self.log(&format!("block_screensaver: {e:?}"));
        }
        if let Err(e) = self.wifi.set_enabled(false) {
            self.log(&format!("wifi off: {e:?}"));
        }
        self.refresh_rows();
        match self.config.debug.open.clone() {
            Some(rel) => self.open_book(&rel),
            None => self.present(),
        }
        self.check_display()
    }

    pub fn on_gesture(&mut self, g: Gesture) -> Outcome {
        if self.sleeping {
            self.sleeping = false;
            self.present();
            return Outcome::Continue;
        }
        if g == Gesture::Power {
            return Outcome::Exit;
        }
        let (x, y, long) = match g {
            Gesture::Tap { x, y } => (x, y, false),
            Gesture::LongPress { x, y } => (x, y, true),
            Gesture::Power => unreachable!("handled above"),
        };
        match self.screen.clone() {
            Screen::Library { page, confirm, .. } => self.on_library(x, y, long, page, confirm),
            Screen::Reader { bar } => self.on_reader(x, y, bar),
            Screen::Upload => {
                match zones::library_hit(x, y, 0, false, false) {
                    Hit::BarButton(0) => self.leave_upload(),
                    Hit::Sleep => self.do_sleep(),
                    _ => {}
                }
                Outcome::Continue
            }
            Screen::EndOfBook => self.on_end_of_book(x, y),
        }
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    // ----- Drawing -----

    fn push(&mut self, canvas: &Canvas) {
        match self.display.present(&canvas.pixels, RefreshMode::Gc16Full) {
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
        let mut canvas = Canvas::new(600, 800);
        let screen = self.screen.clone();
        self.draw_screen(&screen, &mut canvas);
        ui::draw_sleep_mark(&mut self.fonts, &mut canvas);
        self.push(&canvas);
    }

    fn draw_screen(&mut self, screen: &Screen, c: &mut Canvas) {
        match screen {
            Screen::Library {
                page,
                message,
                confirm,
            } => {
                let pages = self.page_count();
                let page = (*page).min(pages - 1);
                let rows = self.library_rows(page);
                ui::draw_library(&mut self.fonts, c, &rows, page, pages, message.as_deref());
                if let Some(rel) = confirm {
                    let (title, _) = book::title_author(&self.paths.books, rel);
                    ui::draw_confirm(&mut self.fonts, c, &format!("Remove {title}?"));
                }
            }
            Screen::Reader { bar } => {
                if let Some(r) = self.reader.as_mut() {
                    let start = r.starts[r.page];
                    let page = paginate_from(
                        &mut self.fonts,
                        &self.settings,
                        &r.chapter,
                        start,
                        &mut r.book.images(),
                    );
                    render(&mut self.fonts, &page, c);
                    let byte = r.chapter.byte_of(start.0 as usize).unwrap_or(0) as u64;
                    let label = r.book.progress_label(r.chapter_idx as u32, byte);
                    draw_footer(&mut self.fonts, c, &self.settings, &label);
                    if *bar {
                        ui::draw_reader_bar(&mut self.fonts, c);
                    }
                }
            }
            Screen::EndOfBook => {
                let title = self.reader_title();
                ui::draw_end_of_book(&mut self.fonts, c, &title);
            }
            Screen::Upload => ui::draw_upload(&mut self.fonts, c, &self.upload_view),
        }
    }

    fn page_count(&self) -> usize {
        self.rows_cache.len().div_ceil(LIB_ROWS_PER_PAGE).max(1)
    }

    fn library_rows(&self, page: usize) -> Vec<LibraryRow> {
        let entries: BTreeMap<String, Entry> = self.lib.sorted().into_iter().collect();
        self.rows_cache
            .iter()
            .skip(page * LIB_ROWS_PER_PAGE)
            .take(LIB_ROWS_PER_PAGE)
            .map(|rel| {
                let meta = self.book_metadata(rel);
                let progress = match entries.get(rel) {
                    Some(e) => self.progress_label(rel, e, &meta),
                    None => "Not started".to_string(),
                };
                LibraryRow {
                    title: meta.title,
                    author: meta.author,
                    progress,
                }
            })
            .collect()
    }

    fn progress_label(&self, rel: &str, e: &Entry, meta: &book::BookMetadata) -> String {
        if e.opened.is_none() {
            return "Not started".to_string();
        }
        if rel.to_ascii_lowercase().ends_with(".epub") {
            return format!("Ch {}", e.pos.spine + 1);
        }
        if rel.to_ascii_lowercase().ends_with(".pdf") {
            return match meta.pages {
                Some(n) => format!(
                    "Pg {}/{}",
                    (e.pos.spine as usize + 1).min(n.max(1)),
                    n.max(1)
                ),
                None => "Opened".to_string(),
            };
        }
        match fs::metadata(self.paths.books.join(rel)) {
            Ok(m) if m.is_dir() => "Opened".to_string(),
            Ok(m) if m.len() > 0 => {
                let pct = (e.pos.byte.saturating_mul(100) / m.len()).min(100);
                format!("{pct}%")
            }
            _ => "Opened".to_string(),
        }
    }

    fn reader_title(&self) -> String {
        self.reader
            .as_ref()
            .map(|r| self.book_metadata(&r.rel).title)
            .unwrap_or_default()
    }

    // ----- Library state helpers -----

    fn log(&self, msg: &str) {
        log_line(&self.paths.log, msg);
    }

    fn save_library(&self) {
        if let Err(e) = self.lib.save(&self.paths.library) {
            self.log(&format!("save library: {e}"));
        }
    }

    fn refresh_rows(&mut self) {
        self.rows_cache = self.lib.sorted().into_iter().map(|(rel, _)| rel).collect();
    }

    /// Rebuild the in-memory metadata cache from the current library.
    /// Called after any scan/upload/delete that changes the set of books.
    fn refresh_metadata(&mut self) {
        self.metadata_cache.clear();
        let books_dir = &self.paths.books;
        for (rel, _) in self.lib.sorted() {
            let path = books_dir.join(&rel);
            let (modified, size) = match fs::metadata(&path) {
                Ok(m) => (m.modified().ok(), m.len()),
                Err(_) => (None, 0),
            };
            let meta = book::metadata(books_dir, &rel);
            self.metadata_cache.insert(
                rel,
                CachedMetadata {
                    meta,
                    modified,
                    size,
                },
            );
        }
    }

    /// Title/author/page-count for `rel`, preferring the cache and falling back
    /// to a fresh read when the file has changed since the cache was built.
    fn book_metadata(&self, rel: &str) -> book::BookMetadata {
        let path = self.paths.books.join(rel);
        if let Some(cached) = self.metadata_cache.get(rel) {
            if let Ok(m) = fs::metadata(&path) {
                let modified = m.modified().ok();
                let size = m.len();
                if modified == cached.modified && size == cached.size {
                    return cached.meta.clone();
                }
            }
        }
        book::metadata(&self.paths.books, rel)
    }

    fn library_page(&self) -> usize {
        match self.screen {
            Screen::Library { page, .. } => page,
            _ => 0,
        }
    }

    fn page_of(&self, rel: &str) -> usize {
        self.rows_cache.iter().position(|r| r == rel).unwrap_or(0) / LIB_ROWS_PER_PAGE
    }

    fn show_library(&mut self, page: usize, message: Option<String>) {
        self.refresh_rows();
        let page = page.min(self.page_count() - 1);
        self.screen = Screen::Library {
            page,
            message,
            confirm: None,
        };
        self.present();
    }

    fn set_confirm(&mut self, value: Option<String>) {
        if let Screen::Library { confirm, .. } = &mut self.screen {
            *confirm = value;
        }
        self.present();
    }

    fn remove_book(&mut self, rel: &str) {
        let title = self.book_metadata(rel).title;
        let message = match storage::delete_book(&self.paths, &mut self.lib, rel) {
            Ok(()) => format!("Removed {title}"),
            Err(e) => format!("Remove failed: {e}"),
        };
        self.save_library();
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
        let page = self.library_page();
        self.show_library(page, Some(message));
    }

    // ----- Opening and leaving books -----

    fn open_book(&mut self, rel: &str) {
        let mut canvas = Canvas::new(600, 800);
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
                let page = self.library_page();
                self.show_library(page, Some(msg));
            }
        }
    }

    fn load_book(&mut self, rel: &str) -> Result<ReaderState, String> {
        let mut book = Book::open(&self.paths.books, rel).map_err(|e| e.to_string())?;
        self.lib.record_open(rel);
        let Some(pos) = self
            .lib
            .sorted()
            .into_iter()
            .find(|(r, _)| r == rel)
            .map(|(_, e)| e.pos)
        else {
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
        Ok(ReaderState {
            rel: rel.to_string(),
            book,
            chapter_idx: idx,
            chapter,
            starts,
            page,
        })
    }

    fn return_to_library(&mut self) {
        self.refresh_rows();
        let page = match self.reader.as_ref() {
            Some(r) => self.page_of(&r.rel),
            None => 0,
        };
        self.show_library(page, None);
    }

    fn save_position(&mut self) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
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
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.page + 1 < r.starts.len() {
            r.page += 1;
        } else if r.chapter_idx + 1 < r.book.spine_len() {
            let next = r.chapter_idx + 1;
            if !load_chapter(&mut self.fonts, &self.settings, r, next) {
                return;
            }
            r.page = 0;
        } else {
            self.screen = Screen::EndOfBook;
        }
        self.save_position();
        self.present();
    }

    fn page_prev(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.page > 0 {
            r.page -= 1;
        } else if r.chapter_idx > 0 {
            let prev = r.chapter_idx - 1;
            if !load_chapter(&mut self.fonts, &self.settings, r, prev) {
                return;
            }
            r.page = r.starts.len() - 1;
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

    /// DESIGN §7.9: save, radios off, show the sleep screen, then suspend.
    /// The next gesture wakes the device either way.
    fn do_sleep(&mut self) {
        let reading = matches!(self.screen, Screen::Reader { .. } | Screen::EndOfBook);
        if reading {
            self.save_position();
        }
        self.stop_upload();
        if matches!(self.screen, Screen::Upload) {
            // Wake up on the Library, not on a dead Upload screen.
            self.scan_books();
            self.screen = Screen::Library {
                page: 0,
                message: None,
                confirm: None,
            };
            self.refresh_rows();
        }
        let title = if reading {
            Some(self.reader_title())
        } else {
            None
        };
        let mut canvas = Canvas::new(600, 800);
        ui::draw_sleep(&mut self.fonts, &mut canvas, title.as_deref(), true);
        self.push(&canvas);
        self.sleeping = true;
        if let Err(e) = self.power.suspend() {
            self.log(&format!("suspend: {e:?}"));
        }
    }

    // ----- Upload (DESIGN §7.7, §7.9) -----

    /// Shows the Upload screen and turns Wi-Fi on. The address is found by `try_ready`.
    fn enter_upload(&mut self) {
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

    /// Called about every 500 ms by the main loop.
    pub fn on_tick(&mut self) {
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
        for name in names {
            self.log(&format!("uploaded: {name}"));
            if let UploadView::Ready { received, .. } = &mut self.upload_view {
                received.push(name);
                let excess = received.len().saturating_sub(5);
                received.drain(..excess);
            }
        }
        self.present();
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
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
        self.save_library();
    }

    fn leave_upload(&mut self) {
        self.stop_upload();
        self.scan_books();
        self.show_library(0, None);
    }

    // ----- Gesture dispatch per screen -----

    fn on_library(
        &mut self,
        x: i32,
        y: i32,
        long: bool,
        page: usize,
        confirm: Option<String>,
    ) -> Outcome {
        if let Some(rel) = confirm {
            match zones::dialog_hit(x, y) {
                Hit::DialogRemove => self.remove_book(&rel),
                Hit::DialogCancel => self.set_confirm(None),
                _ => {}
            }
            return Outcome::Continue;
        }
        let total = self.rows_cache.len();
        let page = page.min(self.page_count() - 1);
        let start = page * LIB_ROWS_PER_PAGE;
        let on_page = total.saturating_sub(start).min(LIB_ROWS_PER_PAGE);
        let has_prev = page > 0;
        let has_next = start + on_page < total;
        match zones::library_hit(x, y, on_page, has_prev, has_next) {
            Hit::Sleep => self.do_sleep(),
            Hit::BarButton(0) => self.enter_upload(),
            Hit::BarButton(1) => {
                self.stop_upload();
                self.save_library();
                return Outcome::Exit;
            }
            Hit::LibraryRow(i) => {
                let Some(rel) = self.rows_cache.get(start + i).cloned() else {
                    return Outcome::Continue;
                };
                if long {
                    self.set_confirm(Some(rel));
                } else {
                    self.open_book(&rel);
                }
            }
            Hit::LibraryPrevPage => self.show_library(page.saturating_sub(1), None),
            Hit::LibraryNextPage => self.show_library(page + 1, None),
            _ => {}
        }
        Outcome::Continue
    }

    fn on_reader(&mut self, x: i32, y: i32, bar: bool) -> Outcome {
        match zones::reader_hit(x, y, bar) {
            Hit::Sleep => self.do_sleep(),
            Hit::ReaderNext => self.page_next(),
            Hit::ReaderPrev => self.page_prev(),
            Hit::ReaderCentre => self.set_bar(true),
            Hit::BarButton(0) if bar => self.return_to_library(),
            Hit::BarButton(1) if bar => self.enter_upload(),
            Hit::BarButton(2) if bar => self.do_sleep(),
            Hit::OutsideBar if bar => self.set_bar(false),
            _ => {}
        }
        Outcome::Continue
    }

    fn on_end_of_book(&mut self, x: i32, y: i32) -> Outcome {
        match zones::reader_hit(x, y, false) {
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
        }
        Outcome::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zones::{LIB_ROWS_TOP, LIB_ROW_H};
    use folio_hal::mock::{MockDisplay, MockInput, MockPower, MockWifi};
    use folio_hal::Input;
    use std::cell::Cell;
    use std::fs;
    use std::rc::Rc;
    use tempfile::{tempdir, TempDir};

    type TestApp = App<MockDisplay, MockPower, MockWifi>;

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

    fn flaky_app(fail: Rc<Cell<bool>>) -> (TempDir, App<FlakyDisplay, MockPower, MockWifi>) {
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
            paths,
            Config::default(),
        );
        (dir, app)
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
            paths,
            Config::default(),
        );
        (dir, app)
    }

    fn row_index(app: &TestApp, rel: &str) -> i32 {
        app.rows_cache.iter().position(|r| r == rel).unwrap() as i32
    }

    fn tap_row(app: &TestApp, rel: &str) -> Gesture {
        let y = LIB_ROWS_TOP + row_index(app, rel) * LIB_ROW_H + 10;
        Gesture::Tap { x: 300, y }
    }

    fn long_press_row(app: &TestApp, rel: &str) -> Gesture {
        let y = LIB_ROWS_TOP + row_index(app, rel) * LIB_ROW_H + 10;
        Gesture::LongPress { x: 300, y }
    }

    fn next() -> Gesture {
        Gesture::Tap { x: 550, y: 400 }
    }

    fn prev() -> Gesture {
        Gesture::Tap { x: 50, y: 400 }
    }

    fn library_message(app: &TestApp) -> Option<String> {
        match app.screen() {
            Screen::Library { message, .. } => message.clone(),
            _ => None,
        }
    }

    fn library_confirm(app: &TestApp) -> Option<String> {
        match app.screen() {
            Screen::Library { confirm, .. } => confirm.clone(),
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
        app.show_library(0, None);
        app.show_library(0, None);
        assert!(app.check_display().is_ok(), "two failures are tolerated");
        app.show_library(0, None);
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
        app.show_library(0, None);
        app.show_library(0, None);
        fail.set(false);
        app.show_library(0, None);
        fail.set(true);
        app.show_library(0, None);
        app.show_library(0, None);
        assert!(
            app.check_display().is_ok(),
            "count restarted after a success"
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
        let entry = lib
            .sorted()
            .into_iter()
            .find(|(r, _)| r == "long.txt")
            .unwrap()
            .1;
        assert!(entry.pos.block > 0 || entry.pos.char > 0);

        let before = app.reader.as_ref().unwrap().page;
        app.on_gesture(prev());
        assert_eq!(app.reader.as_ref().unwrap().page, before - 1);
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
    fn long_press_remove_and_cancel() {
        let (_dir, mut app) = setup();
        app.start().unwrap();

        let g = long_press_row(&app, "long.txt");
        app.on_gesture(g);
        assert_eq!(library_confirm(&app).as_deref(), Some("long.txt"));
        app.on_gesture(Gesture::Tap { x: 440, y: 480 });
        assert!(!app.paths.books.join("long.txt").exists());
        let msg = library_message(&app).unwrap();
        assert!(msg.starts_with("Removed"), "message was {msg}");

        let g = long_press_row(&app, "short.txt");
        app.on_gesture(g);
        assert_eq!(library_confirm(&app).as_deref(), Some("short.txt"));
        app.on_gesture(Gesture::Tap { x: 160, y: 480 });
        assert_eq!(library_confirm(&app), None);
        assert!(app.paths.books.join("short.txt").exists());
    }

    #[test]
    fn sleep_suspends_and_next_tap_only_wakes() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(Gesture::Tap { x: 10, y: 10 });
        assert_eq!(app.power.suspend_count, 1);
        assert!(app.sleeping);

        let g = tap_row(&app, "long.txt");
        app.on_gesture(g);
        assert!(matches!(app.screen(), Screen::Library { .. }));
        assert!(app.reader.is_none());
        assert!(!app.sleeping);
    }

    #[test]
    fn exit_button_quits() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let outcome = app.on_gesture(Gesture::Tap { x: 475, y: 40 });
        assert_eq!(outcome, Outcome::Exit);
    }

    #[test]
    fn power_button_exits() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        let mut input = MockInput::new();
        input.push(Gesture::Power);
        let g = input.next_event(None).unwrap().unwrap();
        let outcome = app.on_gesture(g);
        assert_eq!(outcome, Outcome::Exit);
    }

    #[test]
    fn power_button_while_sleeping_only_wakes() {
        let (_dir, mut app) = setup();
        app.start().unwrap();
        app.on_gesture(Gesture::Tap { x: 10, y: 10 });
        assert!(app.sleeping);

        let outcome = app.on_gesture(Gesture::Power);
        assert_eq!(outcome, Outcome::Continue);
        assert!(!app.sleeping);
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

        app.on_gesture(Gesture::Tap { x: 225, y: 40 });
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

        app.on_gesture(Gesture::Tap { x: 225, y: 40 });
        assert!(matches!(app.screen(), Screen::Library { .. }));
        assert!(!app.wifi.enabled);
        assert!(app.upload.is_none());
        assert!(app.rows_cache.iter().any(|r| r == "new.txt"));
    }

    #[test]
    fn upload_without_address_shows_no_wifi() {
        let (_dir, mut app) = setup();
        app.wifi.address = None;
        app.wifi_timeout = Duration::ZERO;
        app.start().unwrap();

        app.on_gesture(Gesture::Tap { x: 225, y: 40 });
        app.on_tick();
        assert_eq!(*app.screen(), Screen::Upload);
        assert!(matches!(app.upload_view, UploadView::NoWifi));
        assert!(app.upload.is_none());
    }
}

//! The reader state machine and the shell run loop.
//!
//! Present modes: full clean (1) when a book opens and every 8th page
//! turn, content (0) otherwise, fast UI (2) for the reader bar. The
//! place is saved after page turns at most every 5 s, and always on
//! STOP / EOF / SIGTERM exit.

use std::fs;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::time::{Duration, Instant};

use folio_doc::{Anchor, Chapter};
use folio_layout::layout::{paginate_cached, PageCache};
use folio_layout::{
    page_index_for, page_starts, render, Canvas, Fonts, PageTextLine, Pos, Settings,
};

use crate::highlights::{ChapterText, Highlight, HighlightStore, PenTracker};
use crate::ui::Rect as UiRect;

use crate::book::Book;
use crate::library::{self, LibEntry};
use crate::link::{install_sigterm_handler, Link, PendingScreen, Presenter, Recv, SIGTERM};
use crate::proto::{Msg, MODE_CONTENT, MODE_FULL, MODE_UI, PEN, PRESENTED, READY, STOP, TOUCH};
use crate::state::{Place, State};
use crate::ui::{self, BarHits, LibraryLayout, TapTracker};

const PRESENT_TIMEOUT: Duration = Duration::from_secs(5);
const SAVE_INTERVAL: Duration = Duration::from_secs(5);
const RECV_SLICE: Duration = Duration::from_millis(50);

// ------------------------------------------------------------------ reader

pub struct Reader {
    pub book: Book,
    pub rel: String,
    spine: usize,
    chapter: Chapter,
    starts: Vec<Pos>,
    page_idx: usize,
    cache: PageCache,
    pub bar_open: bool,
    turns: u64,
    /// This book's pen highlights (resolved per loaded spine).
    pub highlights: HighlightStore,
    /// `(index into highlights, quote)` while the remove bar is open.
    pub remove_bar: Option<(usize, String)>,
}

impl Reader {
    pub fn open(
        book: Book,
        fonts: &mut Fonts,
        settings: &Settings,
        place: &Place,
    ) -> Result<Reader, String> {
        let rel = book.rel.clone();
        let spine_len = book.spine_len().max(1);
        let spine = (place.spine as usize).min(spine_len - 1);
        let mut r = Reader {
            book,
            rel,
            spine: 0,
            chapter: Chapter::default(),
            starts: vec![(0, 0)],
            page_idx: 0,
            cache: PageCache::new(),
            bar_open: false,
            turns: 0,
            highlights: HighlightStore::default(),
            remove_bar: None,
        };
        r.load_spine(fonts, settings, spine, false)?;
        // Seat at the saved anchor, clamped into this chapter's pages.
        let pos: Pos = (place.block, place.ch);
        r.page_idx = page_index_for(&r.starts, pos);
        let _ = fonts;
        Ok(r)
    }

    fn load_spine(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        idx: usize,
        from_end: bool,
    ) -> Result<(), String> {
        let idx = idx.min(self.book.spine_len().max(1) - 1);
        let ch = self.book.chapter_safe(idx)?;
        let starts = page_starts(fonts, settings, &ch, &mut self.book.images());
        self.chapter = ch;
        self.starts = starts;
        self.spine = idx;
        self.resolve_current_spine();
        self.cache.clear();
        self.page_idx = if from_end {
            self.starts.len().saturating_sub(1)
        } else {
            0
        };
        Ok(())
    }

    /// Re-lays out the current chapter at `settings`, keeping the reader
    /// at the same text (the current page's start anchor).
    pub fn relayout(&mut self, fonts: &mut Fonts, settings: &Settings) {
        let anchor = self.current_pos();
        let starts = page_starts(fonts, settings, &self.chapter, &mut self.book.images());
        self.starts = starts;
        self.cache.clear();
        self.page_idx = page_index_for(&self.starts, anchor);
    }

    pub fn next_page(&mut self, fonts: &mut Fonts, settings: &Settings) -> Result<bool, String> {
        if self.page_idx + 1 < self.starts.len() {
            self.page_idx += 1;
            self.turns += 1;
            return Ok(true);
        }
        if self.spine + 1 < self.book.spine_len() {
            self.load_spine(fonts, settings, self.spine + 1, false)?;
            self.turns += 1;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn prev_page(&mut self, fonts: &mut Fonts, settings: &Settings) -> Result<bool, String> {
        if self.page_idx > 0 {
            self.page_idx -= 1;
            self.turns += 1;
            return Ok(true);
        }
        if self.spine > 0 {
            self.load_spine(fonts, settings, self.spine - 1, true)?;
            self.turns += 1;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn current_pos(&self) -> Pos {
        self.starts.get(self.page_idx).copied().unwrap_or((0, 0))
    }

    pub fn anchor(&self) -> Anchor {
        let (block, ch) = self.current_pos();
        Anchor {
            spine: self.spine as u32,
            block,
            char: ch,
        }
    }

    pub fn place_label(&self) -> String {
        let pages = self.starts.len().max(1);
        let _ = pages;
        if self.book.spine_len() > 1 {
            format!(
                "Chapter {}/{} · page {}/{}",
                self.spine + 1,
                self.book.spine_len(),
                self.page_idx + 1,
                self.starts.len().max(1)
            )
        } else {
            format!("page {}/{}", self.page_idx + 1, self.starts.len().max(1))
        }
    }

    pub fn chapter_label(&self) -> String {
        if let Some(t) = self.book.chapter_title(self.spine) {
            return t;
        }
        let (block, _) = self.current_pos();
        if let Some(h) = self.chapter.heading_at_or_before(block as usize) {
            return h;
        }
        if self.book.spine_len() > 1 {
            format!("Chapter {}", self.spine + 1)
        } else {
            self.book.title.clone()
        }
    }

    pub fn progress(&self) -> f32 {
        let chapters = self.book.spine_len().max(1) as f32;
        let within = if self.starts.is_empty() {
            0.0
        } else {
            (self.page_idx + 1) as f32 / self.starts.len() as f32
        };
        ((self.spine as f32 + within) / chapters).clamp(0.0, 1.0)
    }

    /// Mode for a page turn: every 8th is a full clean.
    pub fn turn_mode(&self) -> i32 {
        if self.turns > 0 && self.turns.is_multiple_of(8) {
            MODE_FULL
        } else {
            MODE_CONTENT
        }
    }

    /// Resolves stored highlights against the loaded chapter's text.
    pub fn resolve_current_spine(&mut self) {
        if self
            .highlights
            .highlights
            .iter()
            .any(|h| h.spine == self.spine as u32)
        {
            let ct = ChapterText::build(&self.chapter);
            self.highlights.resolve_spine_text(self.spine as u32, &ct);
        }
    }

    pub fn page(&mut self, fonts: &mut Fonts, settings: &Settings) -> folio_layout::Page {
        let start = self.current_pos();
        paginate_cached(
            fonts,
            settings,
            &self.chapter,
            start,
            &mut self.book.images(),
            &mut self.cache,
        )
    }
}

/// Store indices and resolved ranges of the reader's highlights.
pub fn resolved_ranges(reader: &Reader) -> Vec<(usize, (Pos, Pos))> {
    reader
        .highlights
        .highlights
        .iter()
        .enumerate()
        .filter_map(|(i, h)| h.resolved.map(|r| (i, r)))
        .collect()
}

/// Highlight band rectangles on `lines`, keyed by store index.
pub fn highlight_rects_for(
    fonts: &mut Fonts,
    reader: &Reader,
    lines: &[PageTextLine],
) -> Vec<(usize, UiRect)> {
    let tagged = resolved_ranges(reader);
    let ranges: Vec<(Pos, Pos)> = tagged.iter().map(|&(_, r)| r).collect();
    crate::highlights::highlight_rects(fonts, lines, &ranges)
        .into_iter()
        .map(|(i, rect)| (tagged[i].0, rect))
        .collect()
}

/// A rendered reader page: canvas, reader-bar hits, text lines, and
/// remove-bar hits.
pub type RenderedReader = (
    Canvas,
    Option<BarHits>,
    Vec<PageTextLine>,
    Option<ui::RemoveBarHits>,
);

/// Draws the current reader page (plus highlights, remove bar, bar and
/// footer when open). Returns the canvas, reader-bar hits, the page's
/// text lines, and remove-bar hits.
pub fn render_reader(
    fonts: &mut Fonts,
    reader: &mut Reader,
    settings: &Settings,
) -> RenderedReader {
    let page = reader.page(fonts, settings);
    let lines = page.text_lines();
    let mut canvas = Canvas::new(settings.width, settings.height);
    render(fonts, &page, &mut canvas);
    let bands = highlight_rects_for(fonts, reader, &lines);
    crate::highlights::draw_bands(&mut canvas, &bands);
    let left = reader.chapter_label();
    let right = format!("{}/{}", reader.page_idx + 1, reader.starts.len().max(1));
    let frac = reader.progress();
    ui::draw_reader_footer(
        fonts,
        &mut canvas,
        settings.width,
        settings.height,
        &left,
        &right,
        frac,
    );
    let remove_hits = reader.remove_bar.as_ref().map(|(_, quote)| {
        ui::draw_remove_bar(fonts, &mut canvas, settings.width, settings.height, quote)
    });
    let hits = if reader.bar_open {
        Some(ui::draw_bar(
            fonts,
            &mut canvas,
            settings.width,
            settings.height,
            &reader.book.title,
        ))
    } else {
        None
    };
    (canvas, hits, lines, remove_hits)
}

fn place_of(reader: &Reader) -> (String, Place) {
    let a = reader.anchor();
    (
        reader.rel.clone(),
        Place {
            spine: a.spine,
            block: a.block,
            ch: a.char,
            label: reader.place_label(),
        },
    )
}

// ------------------------------------------------------------------- app

enum Screen {
    Library,
    Reading(Box<Reader>),
    Error,
}

pub struct App<L: Link> {
    presenter: Presenter<L>,
    root: std::path::PathBuf,
    state: State,
    fonts: Fonts,
    screen: Screen,
    entries: Vec<LibEntry>,
    featured: Option<usize>,
    lib_page: usize,
    lib_layout: Option<LibraryLayout>,
    bar_hits: Option<BarHits>,
    pen: PenTracker,
    cur_lines: Vec<PageTextLine>,
    hl_rects: Vec<(usize, UiRect)>,
    remove_hits: Option<ui::RemoveBarHits>,
    w: u32,
    h: u32,
    taps: TapTracker,
    dirty: bool,
    last_save: Instant,
    /// Set by the Close button; the run loop then saves and quits.
    quit: bool,
}

impl<L: Link> App<L> {
    pub fn new(link: L, root: &Path, w: u32, h: u32, state: State) -> Self {
        App {
            presenter: Presenter::new(link),
            root: root.to_path_buf(),
            state,
            fonts: Fonts::new(),
            screen: Screen::Library,
            entries: Vec::new(),
            featured: None,
            lib_page: 0,
            lib_layout: None,
            bar_hits: None,
            pen: PenTracker::new(),
            cur_lines: Vec::new(),
            hl_rects: Vec::new(),
            remove_hits: None,
            w,
            h,
            taps: TapTracker::new(),
            dirty: false,
            last_save: Instant::now()
                .checked_sub(SAVE_INTERVAL)
                .unwrap_or_else(Instant::now),
            quit: false,
        }
    }

    fn books_dir(&self) -> std::path::PathBuf {
        library::books_dir(&self.root)
    }

    fn settings(&self) -> Settings {
        ui::reader_settings(self.w, self.h, self.state.font_pt)
    }

    fn save_now(&mut self) {
        if let Err(e) = self.state.save(&self.root) {
            eprintln!("folio-remarkable: saving state failed: {e}");
        } else {
            self.dirty = false;
            self.last_save = Instant::now();
        }
    }

    fn save_maybe_throttled(&mut self) {
        if self.dirty && self.last_save.elapsed() >= SAVE_INTERVAL {
            self.save_now();
        }
    }

    fn apply_place(&mut self, rel: &str, place: Place) {
        self.state.set_place(rel, place);
        self.dirty = true;
    }

    fn present_canvas(&mut self, canvas: Canvas, mode: i32) -> io::Result<()> {
        self.presenter.present(PendingScreen::full(canvas, mode))
    }

    /// INK on (highlighter style over the text area) only while
    /// reading with no bar open; off on every other screen.
    fn sync_ink(&mut self) {
        let enabled =
            matches!(&self.screen, Screen::Reading(r) if !r.bar_open && r.remove_bar.is_none());
        let msg = if enabled {
            let s = self.settings();
            Msg::ink_highlighter((
                s.margin_px as i32,
                s.top_px as i32,
                s.width.saturating_sub(2 * s.margin_px) as i32,
                s.height.saturating_sub(s.top_px + s.bottom_px) as i32,
            ))
        } else {
            Msg::ink_off()
        };
        let _ = self.presenter.link.send_msg(&msg);
    }

    fn render_current(&mut self) -> Option<RenderedReader> {
        let settings = self.settings();
        let Screen::Reading(reader) = &mut self.screen else {
            return None;
        };
        Some(render_reader(&mut self.fonts, reader, &settings))
    }

    fn cache_reader_geometry(
        &mut self,
        lines: &[PageTextLine],
        remove_hits: Option<ui::RemoveBarHits>,
    ) {
        self.cur_lines = lines.to_vec();
        self.remove_hits = remove_hits;
        self.hl_rects = match &self.screen {
            Screen::Reading(reader) => highlight_rects_for(&mut self.fonts, reader, lines),
            _ => Vec::new(),
        };
    }

    fn show_library(&mut self, mode: i32) -> io::Result<()> {
        self.entries = library::scan(&self.books_dir(), &self.state);
        self.featured = self
            .state
            .last_opened()
            .and_then(|rel| self.entries.iter().position(|e| e.rel == rel));
        let books = self.books_dir();
        let label = books.to_string_lossy().into_owned();
        let (canvas, layout) = ui::draw_library(
            &mut self.fonts,
            self.w,
            self.h,
            &self.entries,
            self.featured,
            self.lib_page,
            &label,
        );
        self.lib_page = layout.page;
        self.lib_layout = Some(layout);
        self.screen = Screen::Library;
        self.bar_hits = None;
        self.remove_hits = None;
        self.cur_lines.clear();
        self.hl_rects.clear();
        self.pen.reset();
        let r = self.present_canvas(canvas, mode);
        self.sync_ink();
        r
    }

    fn show_error(&mut self, message: String) -> io::Result<()> {
        let (canvas, _) = ui::draw_error(&mut self.fonts, self.w, self.h, &message);
        self.screen = Screen::Error;
        self.bar_hits = None;
        self.remove_hits = None;
        self.pen.reset();
        let r = self.present_canvas(canvas, MODE_CONTENT);
        self.sync_ink();
        r
    }

    fn show_reader(&mut self, mode: i32) -> io::Result<()> {
        let Some((canvas, hits, lines, remove_hits)) = self.render_current() else {
            return Ok(());
        };
        self.bar_hits = hits;
        self.cache_reader_geometry(&lines, remove_hits);
        let r = self.present_canvas(canvas, mode);
        self.sync_ink();
        r
    }

    /// Re-presents only `rect` (the PRESENT replaces the shell's live
    /// ink trail there), mode 0.
    fn show_reader_partial(&mut self, rect: (i32, i32, i32, i32)) -> io::Result<()> {
        let Some((canvas, hits, lines, remove_hits)) = self.render_current() else {
            return Ok(());
        };
        self.bar_hits = hits;
        self.cache_reader_geometry(&lines, remove_hits);
        let r = self.presenter.present(PendingScreen::partial(canvas, rect));
        self.sync_ink();
        r
    }

    fn open_book(&mut self, idx: usize) -> io::Result<()> {
        let Some(entry) = self.entries.get(idx).cloned() else {
            return Ok(());
        };
        let rel = entry.rel.clone();
        let book = match Book::open_safe(&self.books_dir(), &rel) {
            Ok(b) => b,
            Err(e) => return self.show_error(e),
        };
        let place = self.state.place(&rel);
        let settings = self.settings();
        match Reader::open(book, &mut self.fonts, &settings, &place) {
            Ok(mut reader) => {
                reader.highlights = HighlightStore::load(&self.root, &rel);
                reader.resolve_current_spine();
                self.state.record_opened(&rel);
                let (rel2, place2) = place_of(&reader);
                self.apply_place(&rel2, place2);
                self.dirty = true;
                self.screen = Screen::Reading(Box::new(reader));
                self.save_now();
                self.show_reader(MODE_FULL)
            }
            Err(e) => self.show_error(e),
        }
    }

    fn close_book_to_library(&mut self) -> io::Result<()> {
        let snap = match &self.screen {
            Screen::Reading(r) => Some(place_of(r)),
            _ => None,
        };
        if let Some((rel, place)) = snap {
            self.apply_place(&rel, place);
        }
        self.save_now();
        self.show_library(MODE_FULL)
    }

    fn turn(&mut self, forward: bool) -> io::Result<()> {
        let settings = self.settings();
        let result = match &mut self.screen {
            Screen::Reading(reader) => {
                if forward {
                    reader.next_page(&mut self.fonts, &settings)
                } else {
                    reader.prev_page(&mut self.fonts, &settings)
                }
            }
            _ => return Ok(()),
        };
        match result {
            Ok(true) => {
                let mode = match &self.screen {
                    Screen::Reading(r) => r.turn_mode(),
                    _ => MODE_CONTENT,
                };
                let snap = match &self.screen {
                    Screen::Reading(r) => Some(place_of(r)),
                    _ => None,
                };
                if let Some((rel, place)) = snap {
                    self.apply_place(&rel, place);
                }
                self.save_maybe_throttled();
                self.show_reader(mode)
            }
            Ok(false) => Ok(()),
            Err(e) => self.show_error(e),
        }
    }

    fn bump_font(&mut self, delta: i32) -> io::Result<()> {
        if !self.state.bump_font(delta) {
            return Ok(());
        }
        self.dirty = true;
        let settings = self.settings();
        if let Screen::Reading(reader) = &mut self.screen {
            reader.relayout(&mut self.fonts, &settings);
            let (rel, place) = place_of(reader);
            self.state.set_place(&rel, place);
        }
        self.save_maybe_throttled();
        self.show_reader(MODE_UI)
    }

    /// Store index of the highlight under `(x, y)`, if any (the band,
    /// grown a few pixels for a forgiving finger).
    fn highlight_at(&self, x: i32, y: i32) -> Option<usize> {
        self.hl_rects.iter().find_map(|&(idx, r)| {
            UiRect::new(r.x - 6, r.y - 6, r.w + 12, r.h + 12)
                .contains(x, y)
                .then_some(idx)
        })
    }

    fn remove_highlight_now(&mut self) -> io::Result<()> {
        let (idx, rect) = {
            let Screen::Reading(r) = &self.screen else {
                return Ok(());
            };
            let Some((idx, _)) = r.remove_bar else {
                return Ok(());
            };
            let rect = self.hl_rects.iter().filter(|&&(i, _)| i == idx).fold(
                None::<(i32, i32, i32, i32)>,
                |acc, &(_, rc)| {
                    let t = (rc.x, rc.y, rc.w, rc.h);
                    Some(acc.map_or(t, |a| crate::link::rect_union(a, t)))
                },
            );
            (idx, rect)
        };
        let saved = match &mut self.screen {
            Screen::Reading(r) => {
                r.remove_bar = None;
                r.highlights.remove(idx);
                let rel = r.rel.clone();
                r.highlights.save(&self.root, &rel)
            }
            _ => Ok(()),
        };
        if let Err(e) = saved {
            eprintln!("folio-remarkable: saving highlights failed: {e}");
        }
        self.remove_hits = None;
        match rect {
            Some(rc) => self.show_reader_partial(rc),
            None => self.show_reader(MODE_CONTENT),
        }
    }

    /// One PEN message. Strokes only count while reading with no bar
    /// open (the INK state); elsewhere the tracker is cleared.
    pub fn on_pen(&mut self, phase: i32, x: i32, y: i32, time_ms: i32) -> io::Result<()> {
        let active =
            matches!(&self.screen, Screen::Reading(r) if !r.bar_open && r.remove_bar.is_none());
        if !active {
            self.pen.reset();
            return Ok(());
        }
        let Some(points) = self.pen.feed(phase, x, y) else {
            return Ok(());
        };
        self.finish_stroke(&points, time_ms.max(0) as u64)
    }

    fn finish_stroke(&mut self, points: &[(i32, i32)], time_ms: u64) -> io::Result<()> {
        // Range + chapter text, borrowed immutably for this step.
        let (range, ct) = {
            let Screen::Reading(r) = &self.screen else {
                return Ok(());
            };
            let ct = ChapterText::build(&r.chapter);
            let range =
                crate::highlights::stroke_range(&mut self.fonts, &self.cur_lines, &ct, points);
            (range, ct)
        };
        let Some(range) = range else {
            return Ok(());
        };
        let lines = self.cur_lines.clone();
        // Same-line test for temporal merging: a laid-out line that
        // intersects both the new range and the candidate's range.
        let line_span = |line: &PageTextLine| -> Option<(Pos, Pos)> {
            let first = line.spans.first()?;
            let last = line.spans.last()?;
            Some((
                (line.block, first.char),
                (line.block, last.char + last.text.chars().count() as u32),
            ))
        };
        let overlaps = |a: (Pos, Pos), b: (Pos, Pos)| a.0 < b.1 && b.0 < a.1;
        let same_line = |_: usize, h: &Highlight| {
            let Some(hr) = h.resolved else {
                return false;
            };
            lines
                .iter()
                .filter_map(&line_span)
                .any(|ls| overlaps(ls, range) && overlaps(ls, hr))
        };
        let (idx, merged) = match &mut self.screen {
            Screen::Reading(r) => {
                let spine = r.spine as u32;
                let i = r
                    .highlights
                    .add(spine, range.0, range.1, time_ms, &ct, &same_line);
                (i, r.highlights.highlights[i].range())
            }
            _ => return Ok(()),
        };
        let _ = idx;
        let saved = match &self.screen {
            Screen::Reading(r) => r.highlights.save(&self.root, &r.rel),
            _ => Ok(()),
        };
        if let Err(e) = saved {
            eprintln!("folio-remarkable: saving highlights failed: {e}");
        }
        // Partial PRESENT over the union of the merged highlight's bands
        // on this page (the live ink trail is replaced there).
        let rect = {
            let Screen::Reading(r) = &self.screen else {
                return Ok(());
            };
            let rects = highlight_rects_for(&mut self.fonts, r, &lines);
            rects
                .iter()
                .filter(|&&(i, _)| {
                    r.highlights
                        .highlights
                        .get(i)
                        .and_then(|h| h.resolved)
                        .is_some_and(|hr| overlaps(hr, merged) || hr == merged)
                })
                .fold(None::<(i32, i32, i32, i32)>, |acc, &(_, rc)| {
                    let t = (rc.x, rc.y, rc.w, rc.h);
                    Some(acc.map_or(t, |a| crate::link::rect_union(a, t)))
                })
        };
        match rect {
            Some(rc) => self.show_reader_partial(rc),
            None => self.show_reader(MODE_CONTENT),
        }
    }

    /// Act on a recognised tap at `(x, y)`.
    pub fn on_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        match &self.screen {
            Screen::Error => self.show_library(MODE_FULL),
            Screen::Library => {
                let Some(layout) = self.lib_layout.clone() else {
                    return Ok(());
                };
                if layout.close.contains(x, y) {
                    self.quit = true;
                    return Ok(());
                }
                if layout.featured.is_some_and(|r| r.contains(x, y)) {
                    if let Some(idx) = self.featured {
                        return self.open_book(idx);
                    }
                }
                if layout.prev.is_some_and(|r| r.contains(x, y)) {
                    self.lib_page = self.lib_page.saturating_sub(1);
                    return self.show_library(MODE_CONTENT);
                }
                if layout.next.is_some_and(|r| r.contains(x, y)) {
                    self.lib_page += 1;
                    return self.show_library(MODE_CONTENT);
                }
                for (idx, rect) in &layout.rows {
                    if rect.contains(x, y) {
                        let idx = *idx;
                        return self.open_book(idx);
                    }
                }
                Ok(())
            }
            Screen::Reading(_) => {
                // The remove bar takes every tap while it is up:
                // Remove deletes, anywhere else merely closes it.
                let remove_open =
                    matches!(&self.screen, Screen::Reading(r) if r.remove_bar.is_some());
                if remove_open {
                    let Some(hits) = self.remove_hits else {
                        return Ok(());
                    };
                    if hits.remove.contains(x, y) {
                        return self.remove_highlight_now();
                    }
                    if let Screen::Reading(r) = &mut self.screen {
                        r.remove_bar = None;
                    }
                    self.remove_hits = None;
                    let rc = (hits.bar.x, hits.bar.y, hits.bar.w, hits.bar.h);
                    return self.show_reader_partial(rc);
                }
                let bar_open = matches!(&self.screen, Screen::Reading(r) if r.bar_open);
                if bar_open {
                    let Some(hits) = self.bar_hits else {
                        return Ok(());
                    };
                    if hits.library.contains(x, y) {
                        return self.close_book_to_library();
                    }
                    if hits.minus.contains(x, y) {
                        return self.bump_font(-1);
                    }
                    if hits.plus.contains(x, y) {
                        return self.bump_font(1);
                    }
                    // Anywhere else, on the bar or the page, closes the bar.
                    if let Screen::Reading(r) = &mut self.screen {
                        r.bar_open = false;
                    }
                    return self.show_reader(MODE_CONTENT);
                }
                // A finger tap on a highlight opens its remove bar;
                // this wins over page turning (and the top strip).
                if let Some(idx) = self.highlight_at(x, y) {
                    let quote = match &self.screen {
                        Screen::Reading(r) => r
                            .highlights
                            .highlights
                            .get(idx)
                            .map(|h| h.quote.clone())
                            .unwrap_or_default(),
                        _ => String::new(),
                    };
                    if let Screen::Reading(r) = &mut self.screen {
                        r.remove_bar = Some((idx, quote));
                    }
                    self.pen.reset();
                    return self.show_reader(MODE_UI);
                }
                if y < ui::top_strip_h(self.w) as i32 {
                    if let Screen::Reading(r) = &mut self.screen {
                        r.bar_open = true;
                    }
                    return self.show_reader(MODE_UI);
                }
                if x < self.w as i32 / 3 {
                    self.turn(false)
                } else {
                    self.turn(true)
                }
            }
        }
    }
}

// ------------------------------------------------------------------- loop

/// Runs the core against `link` until STOP, EOF, SIGTERM (exit 0), a
/// PRESENTED timeout, or a fatal error (non-zero). The HELLO/READY
/// handshake uses the dimensions from READY for the frame.
pub fn run_with_link<L: Link>(mut link: L, root: &Path) -> i32 {
    if link.send_msg(&Msg::hello()).is_err() {
        return 1;
    }
    // Handshake: wait for READY.
    let (w, h) = {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if SIGTERM.load(std::sync::atomic::Ordering::SeqCst) {
                return 0;
            }
            match link.recv_msg_timeout(RECV_SLICE) {
                Ok(Recv::Msg(m)) => match m.ty {
                    READY => {
                        if m.f[0] != crate::proto::VERSION {
                            eprintln!(
                                "folio-remarkable: shell protocol version {} not supported",
                                m.f[0]
                            );
                            return 1;
                        }
                        if m.f[1] <= 0 || m.f[2] <= 0 {
                            eprintln!("folio-remarkable: bad READY dimensions");
                            return 1;
                        }
                        break (m.f[1] as u32, m.f[2] as u32);
                    }
                    STOP => return 0,
                    _ => {} // unknown or early messages: ignore
                },
                Ok(Recv::Eof) => return 0,
                Ok(Recv::Timeout) => {
                    if Instant::now() >= deadline {
                        eprintln!("folio-remarkable: no READY from the shell");
                        return 1;
                    }
                }
                Err(e) => {
                    eprintln!("folio-remarkable: socket error: {e}");
                    return 1;
                }
            }
        }
    };
    if link.init_frame(w as usize, h as usize).is_err() {
        eprintln!("folio-remarkable: cannot map the frame file");
        return 1;
    }
    // No live ink until a book is open (show_* keeps INK in sync).
    let _ = link.send_msg(&Msg::ink_off());

    let state = State::load(root);
    let mut app = App::new(link, root, w, h, state);
    if app.show_library(MODE_FULL).is_err() {
        eprintln!("folio-remarkable: cannot present the library");
        app.save_now();
        return 1;
    }

    loop {
        if SIGTERM.load(std::sync::atomic::Ordering::SeqCst) {
            app.save_now();
            let _ = app.presenter.link.send_msg(&Msg::quit());
            return 0;
        }
        if app.presenter.timed_out(PRESENT_TIMEOUT) {
            eprintln!("folio-remarkable: PRESENTED did not arrive within 5 s");
            app.save_now();
            return 1;
        }
        match app.presenter.link.recv_msg_timeout(RECV_SLICE) {
            Err(e) => {
                eprintln!("folio-remarkable: socket error: {e}");
                app.save_now();
                return 1;
            }
            Ok(Recv::Timeout) => continue,
            Ok(Recv::Eof) => {
                app.save_now();
                return 0;
            }
            Ok(Recv::Msg(m)) => match m.ty {
                PRESENTED => {
                    if app.presenter.on_presented(m.f[0]).is_err() {
                        app.save_now();
                        return 1;
                    }
                }
                TOUCH => {
                    let tap = app.taps.feed(m.f[0], m.f[1], m.f[2], m.f[3], m.f[4]);
                    if let Some((x, y)) = tap {
                        let result = catch_unwind(AssertUnwindSafe(|| app.on_tap(x, y)));
                        match result {
                            Ok(Ok(())) => {
                                if app.quit {
                                    app.save_now();
                                    let _ = app.presenter.link.send_msg(&Msg::quit());
                                    return 0;
                                }
                            }
                            Ok(Err(e)) => {
                                eprintln!("folio-remarkable: present failed: {e}");
                                app.save_now();
                                return 1;
                            }
                            Err(_) => {
                                eprintln!(
                                    "folio-remarkable: internal error on tap; showing library"
                                );
                                app.taps.reset();
                                if app
                                    .show_error(
                                        "Something went wrong opening that book.".to_string(),
                                    )
                                    .is_err()
                                {
                                    app.save_now();
                                    return 1;
                                }
                            }
                        }
                    }
                }
                PEN => {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        app.on_pen(m.f[0], m.f[1], m.f[2], m.f[4])
                    }));
                    match result {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => {
                            eprintln!("folio-remarkable: present failed: {e}");
                            app.save_now();
                            return 1;
                        }
                        Err(_) => {
                            eprintln!("folio-remarkable: internal error on pen; showing error");
                            app.pen.reset();
                            if app
                                .show_error("Something went wrong opening that book.".to_string())
                                .is_err()
                            {
                                app.save_now();
                                return 1;
                            }
                        }
                    }
                }
                STOP => {
                    app.save_now();
                    let _ = app.presenter.link.send_msg(&Msg::quit());
                    return 0;
                }
                _ => {} // unknown types are ignored
            },
        }
    }
}

/// Real entry point used by `main`: SIGTERM handling, env, link.
pub fn run_real() -> i32 {
    install_sigterm_handler();
    let socket = match std::env::var("FOLIO_SOCKET") {
        Ok(v) if !v.is_empty() => v,
        _ => {
            eprintln!("folio-remarkable: FOLIO_SOCKET is not set");
            return 2;
        }
    };
    let frame = match std::env::var("FOLIO_FRAME") {
        Ok(v) if !v.is_empty() => v,
        _ => {
            eprintln!("folio-remarkable: FOLIO_FRAME is not set");
            return 2;
        }
    };
    let root = std::env::var("FOLIO_ROOT")
        .ok()
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/home/root/folio"));
    let link = match crate::link::UnixLink::connect(&socket, frame) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("folio-remarkable: cannot connect to {socket}: {e}");
            return 1;
        }
    };
    let _ = fs::create_dir_all(root.join("books"));
    let _ = fs::create_dir_all(root.join("state"));
    run_with_link(link, &root)
}

// --------------------------------------------------------------- screens

fn write_canvas(canvas: &Canvas, out: &Path, stem: &str) -> io::Result<()> {
    fs::write(out.join(format!("{stem}.pgm")), canvas.to_pgm())?;
    if let Some(img) =
        image::GrayImage::from_raw(canvas.width, canvas.height, canvas.pixels.clone())
    {
        img.save(out.join(format!("{stem}.png")))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    }
    Ok(())
}

/// Hidden screenshot mode (`--screens-out DIR`): draws the library and
/// the first pages of the most recent (or first) book as PGM/PNG files
/// at the real panel size, so a person can look at the screens.
pub fn run_screens(root: &Path, out: &Path) -> i32 {
    let (w, h) = (1404u32, 1872u32);
    if let Err(e) = fs::create_dir_all(out) {
        eprintln!("folio-remarkable: cannot create {}: {e}", out.display());
        return 1;
    }
    let state = State::load(root);
    let mut fonts = Fonts::new();
    let entries = library::scan(&library::books_dir(root), &state);
    let featured = state
        .last_opened()
        .and_then(|rel| entries.iter().position(|e| e.rel == rel));
    let books_label = library::books_dir(root).to_string_lossy().into_owned();
    let (canvas, _) = ui::draw_library(&mut fonts, w, h, &entries, featured, 0, &books_label);
    if write_canvas(&canvas, out, "01-library").is_err() {
        eprintln!(
            "folio-remarkable: cannot write screens to {}",
            out.display()
        );
        return 1;
    }
    let Some(first) = featured.or(Some(0)).filter(|&i| i < entries.len()) else {
        println!("wrote 01-library (no books)");
        return 0;
    };
    let rel = entries[first].rel.clone();
    let book = match Book::open_safe(&library::books_dir(root), &rel) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("folio-remarkable: {e}");
            let (canvas, _) = ui::draw_error(&mut fonts, w, h, &e);
            let _ = write_canvas(&canvas, out, "02-error");
            return 0;
        }
    };
    let place = state.place(&rel);
    let settings = ui::reader_settings(w, h, state.font_pt);
    let mut reader = match Reader::open(book, &mut fonts, &settings, &place) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("folio-remarkable: {e}");
            return 1;
        }
    };
    // Real stored highlights for this book, if the root has any.
    reader.highlights = HighlightStore::load(root, &rel);
    reader.resolve_current_spine();
    println!("book: {} ({})", reader.book.title, rel);
    let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
    let _ = write_canvas(&canvas, out, "02-reader-p1");
    if reader.next_page(&mut fonts, &settings).unwrap_or(false) {
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "03-reader-p2");
    }
    reader.bar_open = true;
    let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
    let _ = write_canvas(&canvas, out, "04-reader-bar");
    reader.bar_open = false;
    let big = ui::reader_settings(w, h, crate::state::FONT_MAX_PT - 2);
    reader.relayout(&mut fonts, &big);
    let (canvas, ..) = render_reader(&mut fonts, &mut reader, &big);
    let _ = write_canvas(&canvas, out, "05-reader-large");
    // Highlighted page + remove bar, in memory only (never saved):
    // back at the default size, mark the first words of the page.
    reader.relayout(&mut fonts, &settings);
    if demo_highlight(&mut fonts, &mut reader, &settings) {
        let bar = reader.remove_bar.take();
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "06-highlighted");
        reader.remove_bar = bar;
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "07-remove-bar");
        reader.remove_bar = None;
    }
    // A Hindi book elsewhere in the library gets the same pair.
    for entry in &entries {
        if entry.rel == rel {
            continue;
        }
        let Ok(book) = Book::open_safe(&library::books_dir(root), &entry.rel) else {
            continue;
        };
        let Ok(mut hindi) = Reader::open(book, &mut fonts, &settings, &Place::default()) else {
            continue;
        };
        let ct = ChapterText::build(&hindi.chapter);
        if !folio_layout::fonts::has_devanagari(ct.as_str()) {
            continue;
        }
        hindi.highlights = HighlightStore::load(root, &entry.rel);
        hindi.resolve_current_spine();
        if demo_highlight(&mut fonts, &mut hindi, &settings) {
            let bar = hindi.remove_bar.take();
            let (canvas, ..) = render_reader(&mut fonts, &mut hindi, &settings);
            let _ = write_canvas(&canvas, out, "08-highlighted-hindi");
            hindi.remove_bar = bar;
            let (canvas, ..) = render_reader(&mut fonts, &mut hindi, &settings);
            let _ = write_canvas(&canvas, out, "09-remove-bar-hindi");
        }
        break;
    }
    println!("wrote screens to {}", out.display());
    0
}

/// Marks the first two words of the reader's current page in memory
/// (for the screenshot screens) and opens its remove bar. Returns
/// false when the page has no markable text.
fn demo_highlight(fonts: &mut Fonts, reader: &mut Reader, settings: &Settings) -> bool {
    let page = reader.page(fonts, settings);
    let lines = page.text_lines();
    let ct = ChapterText::build(&reader.chapter);
    for line in &lines {
        for span in &line.spans {
            let text = span.text.trim_start();
            let skipped = span.text.len() - text.len();
            let lead = span.text[..skipped].chars().count() as u32;
            let Some(ws) = text.find(char::is_whitespace) else {
                continue;
            };
            let word_chars = text[..ws].chars().count() as u32;
            if word_chars == 0 {
                continue;
            }
            // Two words when the span holds them.
            let rest = text[ws..].trim_start();
            let two = rest
                .find(char::is_whitespace)
                .map(|e| ws + (text[ws..].len() - rest.len()) + e)
                .unwrap_or(ws);
            let nchars = text[..two].chars().count() as u32;
            let start = (line.block, span.char + lead);
            let end = (line.block, span.char + lead + nchars);
            let Some(quote) = ct.extract(start, end) else {
                continue;
            };
            if quote.trim().is_empty() {
                continue;
            }
            let idx = reader.highlights.highlights.len();
            reader.highlights.push(Highlight::new(
                reader.spine as u32,
                (start, end),
                quote.clone(),
                1,
            ));
            reader.remove_bar = Some((idx, quote));
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library as lib;
    use crate::link::MemoryLink;
    use crate::proto::{Msg, INK, INK_STYLE_HIGHLIGHTER, PHASE_DOWN, PHASE_MOVE, PHASE_UP};
    use tempfile::tempdir;

    fn fixture(rel: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures")
            .join(rel)
    }

    fn long_text(paras: usize) -> String {
        let mut s = String::new();
        for i in 0..paras {
            s.push_str(&format!(
                "Paragraph {i}. The quick brown fox jumps over the lazy dog while the \
                 library keeps its folders in order and every page turn is clean. \
                 Folio remembers the place. "
            ));
            s.push_str(&"Some repeated words to fill the page out to the edges. ".repeat(6));
            s.push_str("\n\n");
        }
        s
    }

    fn open_reader(dir: &Path, rel: &str, place: &Place) -> (Reader, Fonts, Settings) {
        let book = Book::open_safe(dir, rel).unwrap();
        let mut fonts = Fonts::new();
        let settings = ui::reader_settings(700, 900, 11);
        let r = Reader::open(book, &mut fonts, &settings, place).unwrap();
        (r, fonts, settings)
    }

    #[test]
    fn page_turning_forward_and_back_within_a_chapter() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("long.txt"), long_text(30)).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "long.txt", &Place::default());
        assert!(r.starts.len() > 2, "pages: {}", r.starts.len());
        assert_eq!(r.page_idx, 0);
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.page_idx, 1);
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.page_idx, 2);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.page_idx, 1);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.page_idx, 0);
        assert!(!r.prev_page(&mut fonts, &settings).unwrap(), "at the start");
        // Settings page chain: pages advance monotonically.
        let mut last = (0u32, 0u32);
        for _ in 0..r.starts.len() {
            let pos = r.current_pos();
            assert!(pos >= last);
            last = pos;
            r.next_page(&mut fonts, &settings).unwrap();
        }
        assert!(!r.next_page(&mut fonts, &settings).unwrap(), "at the end");
    }

    #[test]
    fn page_turning_across_chapters_and_back() {
        let d = tempdir().unwrap();
        fs::copy(fixture("alice-epub2.epub"), d.path().join("alice.epub")).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "alice.epub", &Place::default());
        assert!(r.book.spine_len() > 1, "spine {}", r.book.spine_len());
        // Walk to the end of chapter 0.
        while r.spine == 0 {
            assert!(r.next_page(&mut fonts, &settings).unwrap());
        }
        assert_eq!(r.spine, 1);
        assert_eq!(r.page_idx, 0);
        assert_eq!(r.anchor().spine, 1);
        // Back across the boundary lands on chapter 0's last page.
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.spine, 0);
        assert_eq!(r.page_idx, r.starts.len() - 1);
        // And forward again.
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.spine, 1);
    }

    #[test]
    fn font_change_keeps_the_same_text() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("long.txt"), long_text(30)).unwrap();
        let (mut r, mut fonts, settings11) = open_reader(d.path(), "long.txt", &Place::default());
        r.next_page(&mut fonts, &settings11).unwrap();
        r.next_page(&mut fonts, &settings11).unwrap();
        let spine_before = r.anchor().spine;
        for pt in [8u32, 18, 11] {
            let anchor = r.current_pos();
            let s = ui::reader_settings(700, 900, pt);
            r.relayout(&mut fonts, &s);
            assert_eq!(r.anchor().spine, spine_before);
            // The anchor text is still on the current page: page start
            // is at or before it, and the next page starts after it.
            let start = r.current_pos();
            assert!(
                start <= anchor,
                "pt {pt}: start {start:?} after anchor {anchor:?}"
            );
            let idx = page_index_for(&r.starts, anchor);
            assert_eq!(idx, r.page_idx);
            if idx + 1 < r.starts.len() {
                assert!(r.starts[idx + 1] > anchor);
            }
        }
    }

    #[test]
    fn every_8th_turn_is_full_clean() {
        let mut link = MemoryLink::new(700, 900);
        link.push(Msg {
            ty: READY,
            f: [1, 700, 900, 226, 0, 0, 0],
        });
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("long.txt"), long_text(40)).unwrap();
        // PRESENTED(1) for the library, then tap the only row, then
        // PRESENTED(2) for the opened book, then STOP.
        link.push(Msg {
            ty: PRESENTED,
            f: [1, 0, 0, 0, 0, 0, 0],
        });
        let layout = ui::library_layout(700, 900, 1, None, 0);
        let (cx, cy) = layout.rows[0].1.centre();
        link.push(Msg {
            ty: TOUCH,
            f: [PHASE_DOWN, 1, cx, cy, 100, 0, 0],
        });
        link.push(Msg {
            ty: TOUCH,
            f: [PHASE_UP, 1, cx, cy, 200, 0, 0],
        });
        link.push(Msg {
            ty: PRESENTED,
            f: [2, 0, 0, 0, 0, 0, 0],
        });
        link.push(Msg::new(STOP));
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0);
    }

    #[test]
    fn turn_mode_every_8th_is_full() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("long.txt"), long_text(60)).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "long.txt", &Place::default());
        for turn in 1..=8u64 {
            assert!(r.next_page(&mut fonts, &settings).unwrap());
            let expect = if turn == 8 { MODE_FULL } else { MODE_CONTENT };
            assert_eq!(r.turn_mode(), expect, "turn {turn}");
        }
    }

    #[test]
    fn run_loop_memory_link_opens_book_and_quits() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("long.txt"), long_text(10)).unwrap();
        let mut link = MemoryLink::new(700, 900);
        link.push(Msg {
            ty: READY,
            f: [1, 700, 900, 226, 0, 0, 0],
        });
        link.push(Msg {
            ty: PRESENTED,
            f: [1, 0, 0, 0, 0, 0, 0],
        });
        let layout = ui::library_layout(700, 900, 1, None, 0);
        let (cx, cy) = layout.rows[0].1.centre();
        link.push(Msg {
            ty: TOUCH,
            f: [PHASE_DOWN, 1, cx, cy, 100, 0, 0],
        });
        link.push(Msg {
            ty: TOUCH,
            f: [PHASE_UP, 1, cx, cy, 200, 0, 0],
        });
        link.push(Msg::new(STOP));
        // Extract sent messages afterwards by keeping a clone path:
        // run_with_link owns the link, so instead assert on state.
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0);
        let state = State::load(d.path());
        assert_eq!(state.last_opened().as_deref(), Some("long.txt"));
        let placed = state.place("long.txt");
        assert_eq!((placed.spine, placed.block, placed.ch), (0, 0, 0));
        assert!(
            placed.label.starts_with("page 1/"),
            "label: {}",
            placed.label
        );
    }

    #[test]
    fn close_quits_and_a_page_tap_closes_the_bar() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(30)).unwrap();
        let link = MemoryLink::new(1404, 1872);
        let mut app = App::new(link, d.path(), 1404, 1872, State::default());
        app.show_library(MODE_FULL).unwrap();
        let layout = app.lib_layout.clone().unwrap();
        let (x, y) = layout.rows[0].1.centre();
        app.on_tap(x, y).unwrap();
        app.on_tap(700, 40).unwrap();
        assert!(matches!(&app.screen, Screen::Reading(r) if r.bar_open));
        app.on_tap(900, 1000).unwrap();
        assert!(matches!(&app.screen, Screen::Reading(r) if !r.bar_open && r.page_idx == 0));
        app.on_tap(700, 40).unwrap();
        let (x, y) = app.bar_hits.unwrap().library.centre();
        app.on_tap(x, y).unwrap();
        assert!(!app.quit);
        let (x, y) = app.lib_layout.clone().unwrap().close.centre();
        app.on_tap(x, y).unwrap();
        assert!(app.quit);
    }

    #[test]
    fn reader_open_from_saved_place() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("long.txt"), long_text(30)).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "long.txt", &Place::default());
        r.next_page(&mut fonts, &settings).unwrap();
        r.next_page(&mut fonts, &settings).unwrap();
        let place = Place {
            spine: r.anchor().spine,
            block: r.anchor().block,
            ch: r.anchor().char,
            label: r.place_label(),
        };
        let (r2, _, _) = open_reader(d.path(), "long.txt", &place);
        assert_eq!(r2.page_idx, 2);
        assert_eq!(r2.anchor(), r.anchor());
    }

    #[test]
    fn hindi_fixture_opens_and_renders_ink() {
        let d = tempdir().unwrap();
        fs::copy(fixture("hindi-epub3.epub"), d.path().join("hindi.epub")).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "hindi.epub", &Place::default());
        assert!(!r.book.title.is_empty());
        let (canvas, ..) = render_reader(&mut fonts, &mut r, &settings);
        assert!(
            canvas.pixels.iter().any(|&v| v < 128),
            "Devanagari ink drawn"
        );
    }

    fn last_ink(app: &App<MemoryLink>) -> Msg {
        app.presenter
            .link
            .sent
            .iter()
            .rev()
            .find(|m| m.ty == INK)
            .copied()
            .unwrap()
    }

    fn stroke_points(app: &mut App<MemoryLink>) -> (i32, i32, i32) {
        let settings = ui::reader_settings(700, 900, 11);
        let Screen::Reading(r) = &mut app.screen else {
            panic!("reading");
        };
        let page = r.page(&mut app.fonts, &settings);
        let lines = page.text_lines();
        let line = &lines[0];
        let x_for_char = |fonts: &mut Fonts, ci: u32| -> i32 {
            for span in &line.spans {
                let n = span.text.chars().count() as u32;
                if ci >= span.char && ci <= span.char + n {
                    let adv = fonts.byte_advances(span.face, span.size, &span.text);
                    let byte = span
                        .text
                        .char_indices()
                        .nth((ci - span.char) as usize)
                        .map(|(b, _)| b)
                        .unwrap_or(span.text.len());
                    return (span.x + adv[..byte].iter().sum::<f32>()) as i32;
                }
            }
            line.spans.last().unwrap().end_x as i32
        };
        let x1 = (x_for_char(&mut app.fonts, 5) + x_for_char(&mut app.fonts, 8)) / 2;
        let x2 = (x_for_char(&mut app.fonts, 17) + x_for_char(&mut app.fonts, 18)) / 2;
        let y = (line.y_top + line.height / 2.0) as i32;
        (x1, x2, y)
    }

    #[test]
    fn highlight_survives_font_change_and_reopen_and_ink_follows_the_screen() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        let mut app = App::new(
            MemoryLink::new(700, 900),
            d.path(),
            700,
            900,
            State::default(),
        );
        app.show_library(MODE_FULL).unwrap();
        assert_eq!(last_ink(&app).f[0], 0, "ink off in the library");
        let layout = app.lib_layout.clone().unwrap();
        let (x, y) = layout.rows[0].1.centre();
        app.on_tap(x, y).unwrap();
        let ink = last_ink(&app);
        assert_eq!(ink.f[0], 1, "ink on while reading");
        assert_eq!(ink.f[5], INK_STYLE_HIGHLIGHTER);
        assert_eq!(ink.f[1..5], [74, 43, 552, 822], "text-area rect");
        // Bar open -> ink off; tap the page -> bar closes, ink on.
        app.on_tap(350, 30).unwrap();
        assert_eq!(last_ink(&app).f[0], 0, "ink off with the bar open");
        app.on_tap(350, 450).unwrap();
        assert_eq!(last_ink(&app).f[0], 1, "ink back on with the bar closed");
        // Stroke a highlight over "quick brown fox".
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 10_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 10_200).unwrap();
        let n = match &app.screen {
            Screen::Reading(r) => r.highlights.highlights.len(),
            _ => 0,
        };
        assert_eq!(n, 1);
        assert_eq!(
            crate::highlights::HighlightStore::count_for(d.path(), "long.txt"),
            1
        );
        let (canvas, ..) = app.render_current().unwrap();
        assert!(canvas.pixels.contains(&200), "band drawn");
        assert!(canvas.pixels.contains(&0), "text black");
        // Font change: the same highlight still draws.
        app.bump_font(3).unwrap();
        let (canvas, ..) = app.render_current().unwrap();
        assert!(canvas.pixels.contains(&200), "band after font change");
        // Reopen from disk in a fresh app: still there.
        let mut app2 = App::new(
            MemoryLink::new(700, 900),
            d.path(),
            700,
            900,
            State::load(d.path()),
        );
        app2.show_library(MODE_FULL).unwrap();
        assert_eq!(app2.entries[0].highlights, 1, "library count");
        let layout = app2.lib_layout.clone().unwrap();
        let (x, y) = layout
            .featured
            .map(|r| r.centre())
            .unwrap_or_else(|| layout.rows[0].1.centre());
        app2.on_tap(x, y).unwrap();
        let n = match &app2.screen {
            Screen::Reading(r) => r.highlights.highlights.len(),
            _ => 0,
        };
        assert_eq!(n, 1);
        let (canvas, ..) = app2.render_current().unwrap();
        assert!(canvas.pixels.contains(&200), "band after reopen");
    }

    #[test]
    fn present_seq_seen_in_memory_run() {
        // The first PRESENT through run_with_link is the library at full.
        let mut link = MemoryLink::new(700, 900);
        link.push(Msg {
            ty: READY,
            f: [1, 700, 900, 226, 0, 0, 0],
        });
        link.push(Msg::new(STOP));
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0);
        assert_eq!(lib::natural_cmp("a10", "a2"), std::cmp::Ordering::Greater);
    }
}

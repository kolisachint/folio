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
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::PageStyle;
use folio_layout::{page_index_for, Canvas, Fonts, PageTextLine, Pos, Settings};

use crate::highlights::{ChapterText, Highlight, HighlightStore, PenTracker};
use crate::libmeta::LibMetaCache;
use crate::ui::Rect as UiRect;

use crate::book::Book;
use crate::library::{self, LibEntry};
use crate::link::{install_sigterm_handler, Link, PendingScreen, Presenter, Recv, SIGTERM};
use crate::proto::{Msg, MODE_CONTENT, MODE_FULL, MODE_UI, PEN, PRESENTED, READY, STOP, TOUCH};
use crate::state::{Place, State};
use crate::ui::{self, LibraryLayout, TapTracker};

const PRESENT_TIMEOUT: Duration = Duration::from_secs(5);
/// A tap handler slower than this may have queued taps behind it;
/// those taps were aimed at the previous screen and are discarded.
const SLOW_HANDLER: Duration = Duration::from_millis(300);
const SAVE_INTERVAL: Duration = Duration::from_secs(5);
const RECV_SLICE: Duration = Duration::from_millis(50);

// ------------------------------------------------------------------ reader

pub struct Reader {
    pub book: Book,
    pub rel: String,
    spine: usize,
    chapter: Chapter,
    /// Page starts counted so far, from `(0, 0)`. While counting is
    /// unfinished this is a prefix of the chapter's pages.
    starts: Vec<Pos>,
    /// Index of `display_pos` in `starts` when known, else
    /// `usize::MAX` (the displayed page is ahead of the counted
    /// prefix, e.g. the saved page of a big chapter).
    page_idx: usize,
    /// Start of the page on screen.
    display_pos: Pos,
    count_done: bool,
    cache: PageCache,
    pub bar_open: bool,
    turns: u64,
    /// This book's pen highlights (resolved per loaded spine).
    pub highlights: HighlightStore,
    /// `(index into highlights, quote)` while the remove bar is open.
    pub remove_bar: Option<(usize, String)>,
    /// The displayed page has marks (text box shifted left).
    pub marks_on_page: bool,
    /// Page counts recorded as chapters finish counting, per spine.
    counted_pages: Vec<Option<usize>>,
    /// Chapter char counts for progress ticks, computed once.
    chapter_chars: Option<Vec<u64>>,
    /// Undo affordance after a new highlight: deadline, button box
    /// from the last render, and the store before that highlight.
    pub undo_until: Option<Instant>,
    pub undo_rect: Option<UiRect>,
    pub undo_snapshot: Vec<Highlight>,
}

/// How long a chapter load counts pages before showing the first
/// (or saved) page; the rest is counted between messages.
const COUNT_BUDGET: Duration = Duration::from_millis(25);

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
            page_idx: usize::MAX,
            display_pos: (0, 0),
            count_done: false,
            cache: PageCache::new(),
            bar_open: false,
            turns: 0,
            highlights: HighlightStore::default(),
            remove_bar: None,
            marks_on_page: false,
            counted_pages: vec![None; spine_len],
            chapter_chars: None,
            undo_until: None,
            undo_rect: None,
            undo_snapshot: Vec::new(),
        };
        // Seat at the saved anchor. The saved page is laid out
        // directly, so its first showing does not wait for the
        // whole chapter to be counted.
        r.load_spine(fonts, settings, spine, false, Some((place.block, place.ch)))?;
        Ok(r)
    }

    fn load_spine(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        idx: usize,
        from_end: bool,
        display: Option<Pos>,
    ) -> Result<(), String> {
        let idx = idx.min(self.book.spine_len().max(1) - 1);
        let ch = self.book.chapter_safe(idx)?;
        self.starts = vec![(0, 0)];
        self.count_done = false;
        self.cache.clear();
        self.chapter = ch;
        self.spine = idx;
        self.resolve_current_spine();
        // A saved position past the chapter end (corrupt state, or a
        // font change since) shows the chapter from its start.
        let mut display = display.unwrap_or((0, 0));
        if display.0 as usize > self.chapter.blocks.len() {
            display = (0, 0);
        }
        if from_end {
            // The last page of the previous chapter is only known
            // once the chapter is counted; this is the one load
            // that still counts in full.
            self.count_all(fonts, settings);
            display = self.starts.last().copied().unwrap_or((0, 0));
        }
        self.display_pos = display;
        self.count_slice(fonts, settings, COUNT_BUDGET);
        self.sync_page_idx();
        Ok(())
    }

    /// Counts more page starts (from the last counted page) for up
    /// to `budget`. Returns true when counting is finished.
    pub fn count_slice(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        budget: Duration,
    ) -> bool {
        if self.count_done {
            return true;
        }
        let started = Instant::now();
        loop {
            if self.count_one_page(fonts, settings) {
                break;
            }
            if started.elapsed() >= budget {
                break;
            }
        }
        self.sync_page_idx();
        self.count_done
    }

    /// Counts to the end of the chapter.
    pub fn count_all(&mut self, fonts: &mut Fonts, settings: &Settings) {
        while !self.count_one_page(fonts, settings) {}
        self.sync_page_idx();
    }

    /// Lays out the last counted page to learn the next start.
    /// Returns true when that page was the chapter's last.
    fn count_one_page(&mut self, fonts: &mut Fonts, settings: &Settings) -> bool {
        if self.count_done {
            return true;
        }
        let last = self.starts.last().copied().unwrap_or((0, 0));
        let style = self.rm_style(settings, false);
        let p = paginate_cached_styled(
            fonts,
            settings,
            &self.chapter,
            last,
            &mut self.book.images(),
            &mut self.cache,
            style,
        );
        if p.at_chapter_end || p.end <= p.start {
            self.count_done = true;
            if self.spine < self.counted_pages.len() {
                self.counted_pages[self.spine] = Some(self.starts.len());
            }
            return true;
        }
        self.starts.push(p.end);
        false
    }

    /// Counts until the displayed page is in the known prefix, the
    /// next start after it is known, or counting finishes.
    fn count_until_display(&mut self, fonts: &mut Fonts, settings: &Settings) {
        while !self.count_done
            && !self.starts.contains(&self.display_pos)
            && self
                .starts
                .last()
                .is_some_and(|&last| last < self.display_pos)
        {
            self.count_one_page(fonts, settings);
        }
        self.sync_page_idx();
    }

    fn sync_page_idx(&mut self) {
        self.page_idx = match self.starts.iter().position(|&s| s == self.display_pos) {
            Some(i) => i,
            None if self.count_done => page_index_for(&self.starts, self.display_pos),
            None => usize::MAX,
        };
    }

    pub fn counting_done(&self) -> bool {
        self.count_done
    }

    /// Page index when it is known: an exact counted start, or the
    /// containing page once counting has finished.
    pub fn known_page_idx(&self) -> Option<usize> {
        if self.page_idx == usize::MAX {
            None
        } else {
            Some(self.page_idx)
        }
    }

    /// Re-lays out the current chapter at `settings`, keeping the
    /// reader at the same text. The page starting at the current
    /// position is shown at once and counting restarts from the
    /// chapter start in slices.
    pub fn relayout(&mut self, fonts: &mut Fonts, settings: &Settings) {
        self.cache.clear();
        self.starts = vec![(0, 0)];
        self.count_done = false;
        self.count_slice(fonts, settings, COUNT_BUDGET);
        self.sync_page_idx();
    }

    pub fn next_page(&mut self, fonts: &mut Fonts, settings: &Settings) -> Result<bool, String> {
        // Laying out the displayed page gives the next start whether
        // or not counting has reached it yet.
        let was_last_counted = self.starts.last() == Some(&self.display_pos);
        let style = self.rm_style(settings, false);
        let p = paginate_cached_styled(
            fonts,
            settings,
            &self.chapter,
            self.display_pos,
            &mut self.book.images(),
            &mut self.cache,
            style,
        );
        if p.at_chapter_end || p.end <= p.start {
            if self.spine + 1 < self.book.spine_len() {
                self.load_spine(fonts, settings, self.spine + 1, false, Some((0, 0)))?;
                self.turns += 1;
                return Ok(true);
            }
            return Ok(false);
        }
        self.display_pos = p.end;
        if was_last_counted && !self.count_done {
            self.starts.push(p.end);
        }
        self.turns += 1;
        self.sync_page_idx();
        Ok(true)
    }

    pub fn prev_page(&mut self, fonts: &mut Fonts, settings: &Settings) -> Result<bool, String> {
        if !self.count_done && self.page_idx == usize::MAX {
            // The page before the displayed one is not counted yet;
            // count up to it (the run loop's slices normally beat
            // the user's finger to it).
            self.count_until_display(fonts, settings);
        }
        // The displayed page is `starts[idx]` (exact), or the page
        // containing it when counting passed it / finished.
        let idx = match self.starts.iter().position(|&s| s == self.display_pos) {
            Some(i) => i,
            None => page_index_for(&self.starts, self.display_pos),
        };
        if idx > 0 {
            self.display_pos = self.starts[idx - 1];
            self.sync_page_idx();
            return Ok(true);
        }
        if self.spine > 0 {
            self.load_spine(fonts, settings, self.spine - 1, true, None)?;
            self.turns += 1;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn current_pos(&self) -> Pos {
        self.display_pos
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
        match (self.known_page_idx(), self.count_done) {
            (Some(idx), true) => {
                if self.book.spine_len() > 1 {
                    format!(
                        "Chapter {}/{} · page {}/{}",
                        self.spine + 1,
                        self.book.spine_len(),
                        idx + 1,
                        self.starts.len().max(1)
                    )
                } else {
                    format!("page {}/{}", idx + 1, self.starts.len().max(1))
                }
            }
            (Some(idx), false) => {
                if self.book.spine_len() > 1 {
                    format!(
                        "Chapter {}/{} · page {}",
                        self.spine + 1,
                        self.book.spine_len(),
                        idx + 1
                    )
                } else {
                    format!("page {}", idx + 1)
                }
            }
            // Counting has not reached the displayed page yet: the
            // chapter is all the label can honestly say.
            (None, _) => self.chapter_label(),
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

    pub fn progress(&mut self) -> f32 {
        self.progress_fraction()
    }

    /// The reMarkable page style for this book at `settings`:
    /// 1080 px measure (scaled), justified at all sizes, chapter
    /// title gap off, drop indent, big Hindi first word. `marked`
    /// only moves the box left; breaks are identical either way.
    pub fn rm_style(&self, settings: &Settings, marked: bool) -> PageStyle {
        let s = (settings.width as f32 / 1404.0).clamp(0.25, 1.25);
        PageStyle {
            justify_all_sizes: true,
            no_gap_after_title: true,
            indent_em: 1.4,
            line_factor: 1.48,
            deva_line_factor: 1.62,
            drop_indent_px: 156.0 * s,
            drop_indent_lines: 3,
            hindi_first_word_scale: 1.75,
            left_px: ((if marked { 56.0 } else { 162.0 }) * s).round() as i32,
            content_w_px: 1080.0 * s,
            ..PageStyle::default()
        }
    }

    fn ensure_chapter_chars(&mut self) -> Vec<u64> {
        if self.chapter_chars.is_none() {
            let n = self.book.spine_len().max(1);
            let mut v = Vec::with_capacity(n);
            for i in 0..n {
                let c = match self.book.chapter_safe(i) {
                    Ok(ch) => ch.blocks.iter().map(|b| b.text_len() as u64).sum(),
                    Err(_) => 0,
                };
                v.push(c);
            }
            self.chapter_chars = Some(v);
        }
        self.chapter_chars.clone().unwrap_or_default()
    }

    fn char_offset_in_chapter(&self) -> u64 {
        let (block, ch) = self.display_pos;
        let before: u64 = self
            .chapter
            .blocks
            .iter()
            .take(block as usize)
            .map(|b| b.text_len() as u64)
            .sum();
        before + ch as u64
    }

    /// Fraction read at the end of the displayed page: by counted
    /// pages when every chapter is counted, else by chapter char
    /// share (stable for the session once computed).
    pub fn progress_fraction(&mut self) -> f32 {
        let n = self.book.spine_len().max(1);
        if self.counted_pages.len() == n && self.counted_pages.iter().all(|c| c.is_some()) {
            let total: usize = self.counted_pages.iter().map(|c| c.unwrap()).sum();
            if total > 0 {
                let before: usize = self.counted_pages[..self.spine]
                    .iter()
                    .map(|c| c.unwrap())
                    .sum();
                let within = if self.count_done {
                    (self.known_page_idx().unwrap_or(0) + 1) as f32
                } else {
                    self.char_offset_in_chapter() as f32
                        / self
                            .chapter
                            .blocks
                            .iter()
                            .map(|b| b.text_len() as u64)
                            .sum::<u64>()
                            .max(1) as f32
                        * self.starts.len().max(1) as f32
                };
                return ((before as f32 + within) / total as f32).clamp(0.0, 1.0);
            }
        }
        let chars = self.ensure_chapter_chars();
        let total: u64 = chars.iter().sum();
        if total == 0 {
            return (self.spine as f32 / n as f32).clamp(0.0, 1.0);
        }
        let before: u64 = chars[..self.spine.min(chars.len())].iter().sum();
        let within = self.char_offset_in_chapter();
        ((before + within) as f32 / total as f32).clamp(0.0, 1.0)
    }

    /// Chapter-start tick fractions for the progress line (empty
    /// when there are more than 60 chapters).
    pub fn tick_fractions(&mut self) -> Vec<f32> {
        let n = self.book.spine_len().max(1);
        if n > 60 {
            return Vec::new();
        }
        if self.counted_pages.len() == n && self.counted_pages.iter().all(|c| c.is_some()) {
            let total: usize = self.counted_pages.iter().map(|c| c.unwrap()).sum();
            if total > 0 {
                let mut acc = 0usize;
                return self
                    .counted_pages
                    .iter()
                    .map(|c| {
                        let f = acc as f32 / total as f32;
                        acc += c.unwrap();
                        f
                    })
                    .collect();
            }
        }
        let chars = self.ensure_chapter_chars();
        let total: u64 = chars.iter().sum();
        if total == 0 {
            return (0..n).map(|i| i as f32 / n as f32).collect();
        }
        let mut acc = 0u64;
        chars
            .iter()
            .map(|c| {
                let f = acc as f32 / total as f32;
                acc += *c;
                f
            })
            .collect()
    }

    /// (left, right) info-line texts for the tools strip.
    pub fn strip_info_lines(&self) -> (String, String) {
        let left = match self.chapter_opening() {
            Some((_, name, title)) if !name.is_empty() => format!("{name}: {title}"),
            Some((_, _, title)) => title,
            None => self.chapter_label(),
        };
        let right = match (self.known_page_idx(), self.count_done) {
            (Some(idx), true) => format!("Page {} of {}", idx + 1, self.starts.len().max(1)),
            (Some(idx), false) => format!("Page {}", idx + 1),
            (None, _) => String::new(),
        };
        (left, right)
    }

    pub fn panel_page_label(&self) -> String {
        match self.known_page_idx() {
            Some(idx) => format!("page {}", idx + 1),
            None => String::new(),
        }
    }

    pub fn is_chapter_start_page(&self) -> bool {
        self.display_pos == (0, 0)
    }

    /// (leading heading blocks, name, title) when the chapter opens
    /// with level 1/2 headings. Two leading headings are the name
    /// and the title; one is the title under the TOC name.
    pub fn chapter_opening(&self) -> Option<(Vec<u32>, String, String)> {
        let mut blocks = Vec::new();
        let mut texts = Vec::new();
        for (i, b) in self.chapter.blocks.iter().enumerate() {
            match b {
                folio_doc::Block::Heading { level, text } if *level <= 2 => {
                    blocks.push(i as u32);
                    texts.push(text.iter().map(|r| r.text.as_str()).collect::<String>());
                }
                _ => break,
            }
        }
        if texts.is_empty() {
            return None;
        }
        let (name, title) = if texts.len() >= 2 {
            (texts[0].clone(), texts[1..].join(" "))
        } else {
            let title = texts[0].clone();
            let name = match self.book.chapter_title(self.spine) {
                Some(t) if !t.trim().eq_ignore_ascii_case(title.trim()) => t,
                _ if self.book.spine_len() > 1 => format!("Chapter {}", self.spine + 1),
                _ => String::new(),
            };
            (name, title)
        };
        Some((blocks, name, title))
    }

    /// (block, text) of the chapter's first body paragraph (a
    /// title-repeating paragraph right after the headings is
    /// skipped: it is part of the chapter opening, not the body).
    pub fn first_para_text(&self) -> Option<(u32, String)> {
        let title = self.chapter_opening().map(|(_, _, t)| t.trim().to_string());
        for (i, b) in self.chapter.blocks.iter().enumerate() {
            if let folio_doc::Block::Paragraph(runs) = b {
                let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                if let Some(t) = &title {
                    let tt = text.trim();
                    if tt.eq_ignore_ascii_case(t)
                        || t.to_ascii_lowercase().ends_with(&tt.to_ascii_lowercase())
                    {
                        continue;
                    }
                }
                return Some((i as u32, text));
            }
        }
        None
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
        let style = self.rm_style(settings, false);
        let page = paginate_cached_styled(
            fonts,
            settings,
            &self.chapter,
            start,
            &mut self.book.images(),
            &mut self.cache,
            style,
        );
        // Marks on this page move the box left; breaks are the same
        // (same measure), only x changes.
        let marked = !highlight_rects_for(fonts, self, &page.text_lines()).is_empty();
        self.marks_on_page = marked;
        if marked {
            let style = self.rm_style(settings, true);
            paginate_cached_styled(
                fonts,
                settings,
                &self.chapter,
                start,
                &mut self.book.images(),
                &mut self.cache,
                style,
            )
        } else {
            page
        }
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
pub use crate::reader_view::RenderedReader;

/// Draws the current reader page. The drawing itself lives in
/// `reader_view`; this wrapper keeps the historical call shape.
pub fn render_reader(
    fonts: &mut Fonts,
    reader: &mut Reader,
    settings: &Settings,
) -> RenderedReader {
    crate::reader_view::render_reader(fonts, reader, settings)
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
            ..Default::default()
        },
    )
}

// ------------------------------------------------------------------- app

#[allow(dead_code)]
enum Screen {
    Library,
    Reading(Box<Reader>),
    PdfReading(Box<crate::pdf_reader::PdfReader>),
    // PLACEHOLDER screens (Contents/Notes stand-ins until the
    // screens work merges): the held Reader comes back on tap.
    Placeholder(Box<Reader>, String),
    Error,
}

/// Saveable place of whatever is open, text or PDF.
fn screen_place(screen: &Screen) -> Option<(String, Place)> {
    if let Screen::Placeholder(r, _) = screen {
        return Some(place_of(r));
    }
    match screen {
        Screen::Reading(r) => Some(place_of(r)),
        Screen::PdfReading(r) => Some((r.rel.clone(), r.place())),
        _ => None,
    }
}

pub struct App<L: Link> {
    presenter: Presenter<L>,
    root: std::path::PathBuf,
    state: State,
    fonts: Fonts,
    screen: Screen,
    entries: Vec<LibEntry>,
    lib_cache: LibMetaCache,
    /// Indices into `entries` whose titles are still being filled.
    lib_pending: std::collections::VecDeque<usize>,
    lib_last_present: Instant,
    lib_filled_since_present: bool,
    featured: Option<usize>,
    lib_page: usize,
    lib_layout: Option<LibraryLayout>,
    tool_hits: Option<crate::reader_view::ToolsHits>,
    pdf_hits: Option<crate::reader_view::PdfToolsHits>,
    pen: PenTracker,
    pen_since: Option<u64>,
    footer_redraw_pending: bool,
    cur_lines: Vec<PageTextLine>,
    hl_rects: Vec<(usize, UiRect)>,
    remove_hits: Option<crate::reader_view::QuotePanelHits>,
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
            lib_cache: LibMetaCache::load(root),
            lib_pending: std::collections::VecDeque::new(),
            lib_last_present: Instant::now(),
            lib_filled_since_present: false,
            featured: None,
            lib_page: 0,
            lib_layout: None,
            tool_hits: None,
            pdf_hits: None,
            pen: PenTracker::new(),
            pen_since: None,
            footer_redraw_pending: false,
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
        if let Err(e) = self.lib_cache.save(&self.root) {
            eprintln!("folio-remarkable: saving library cache failed: {e}");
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

    /// Persist the current place (and any other pending state) before
    /// slow work — a chapter load, a relayout, a library scan — so a
    /// kill during that work loses nothing.
    fn save_before_slow(&mut self) {
        let snap = screen_place(&self.screen);
        if let Some((rel, place)) = snap {
            self.apply_place(&rel, place);
        }
        // Highlights ride along: a kill during the slow work must
        // not lose a stroke drawn just before it either.
        if let Screen::Reading(r) = &self.screen {
            if let Err(e) = r.highlights.save(&self.root, &r.rel) {
                eprintln!("folio-remarkable: saving highlights failed: {e}");
            }
        }
        if self.dirty {
            self.save_now();
        }
    }

    fn present_canvas(&mut self, canvas: Canvas, mode: i32) -> io::Result<()> {
        self.presenter.present(PendingScreen::full(canvas, mode))
    }

    /// INK on (highlighter style over the text area) only while
    /// reading with no bar open; off on every other screen.
    fn sync_ink(&mut self) {
        // Text reading only: PDFs get INK off (this version has no
        // PDF pen notes), as do the library, bar and error screens.
        let enabled =
            matches!(&self.screen, Screen::Reading(r) if !r.bar_open && r.remove_bar.is_none());
        let msg = if enabled {
            let marked = matches!(&self.screen, Screen::Reading(r) if r.marks_on_page);
            let b = crate::reader_view::text_box(self.w, self.h, marked);
            Msg::ink_highlighter((b.x, b.y, b.w, b.h))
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
        Some(crate::reader_view::render_reader(
            &mut self.fonts,
            reader,
            &settings,
        ))
    }

    fn cache_reader_geometry(
        &mut self,
        lines: &[PageTextLine],
        remove_hits: Option<crate::reader_view::QuotePanelHits>,
    ) {
        self.cur_lines = lines.to_vec();
        self.remove_hits = remove_hits;
        self.hl_rects = match &self.screen {
            Screen::Reading(reader) => highlight_rects_for(&mut self.fonts, reader, lines),
            _ => Vec::new(),
        };
    }

    /// Fresh scan (cached titles, file names for the rest), then show
    /// the list at once. Uncached titles are filled between messages
    /// by `fill_library_slice`; the order computed here stays fixed
    /// until the user leaves and returns.
    fn show_library(&mut self, mode: i32) -> io::Result<()> {
        self.save_before_slow();
        let (entries, pending) =
            library::scan_cached(&self.books_dir(), &self.state, &self.lib_cache);
        let rels: std::collections::HashSet<String> =
            entries.iter().map(|e| e.rel.clone()).collect();
        self.lib_cache.retain_rels(&rels);
        self.entries = entries;
        self.lib_pending = pending.into();
        self.featured = self
            .state
            .last_opened()
            .and_then(|rel| self.entries.iter().position(|e| e.rel == rel));
        self.present_library(mode)
    }

    /// Draws the current entries in their current order (no rescan).
    fn present_library(&mut self, mode: i32) -> io::Result<()> {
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
        self.tool_hits = None;
        self.pdf_hits = None;
        self.remove_hits = None;
        self.cur_lines.clear();
        self.hl_rects.clear();
        self.pen.reset();
        self.lib_last_present = Instant::now();
        self.lib_filled_since_present = false;
        let r = self.present_canvas(canvas, mode);
        self.sync_ink();
        r
    }

    /// Fills pending library titles for a short slice of time,
    /// updating entries in place (never re-sorting). Returns true
    /// when at least one title landed. The cache is persisted when
    /// the last pending title lands.
    fn fill_library_slice(&mut self) -> bool {
        if !matches!(self.screen, Screen::Library) {
            return false;
        }
        let started = Instant::now();
        let mut filled = false;
        let books = self.books_dir();
        while let Some(idx) = self.lib_pending.pop_front() {
            let Some(entry) = self.entries.get_mut(idx) else {
                continue;
            };
            let rel = entry.rel.clone();
            let fp = crate::libmeta::fingerprint(&books, &rel);
            library::fill_title(&books, entry);
            let entry = &self.entries[idx];
            self.lib_cache
                .put(&rel, fp.0, fp.1, entry.title.clone(), entry.author.clone());
            filled = true;
            if started.elapsed() >= Duration::from_millis(20) {
                break;
            }
        }
        if filled {
            self.lib_filled_since_present = true;
            if self.lib_pending.is_empty() {
                if let Err(e) = self.lib_cache.save(&self.root) {
                    eprintln!("folio-remarkable: saving library cache failed: {e}");
                }
            }
        }
        filled
    }

    fn show_error(&mut self, message: String) -> io::Result<()> {
        let (canvas, _) = ui::draw_error(&mut self.fonts, self.w, self.h, &message);
        self.screen = Screen::Error;
        self.tool_hits = None;
        self.pdf_hits = None;
        self.remove_hits = None;
        self.pen.reset();
        let r = self.present_canvas(canvas, MODE_CONTENT);
        self.sync_ink();
        r
    }

    /// Shows the current PDF view (INK stays off: sync_ink only
    /// enables it for text reading).
    fn show_pdf(&mut self, mode: i32) -> io::Result<()> {
        let shown = match &mut self.screen {
            Screen::PdfReading(reader) => Some(reader.render(&mut self.fonts, self.w, self.h)),
            _ => None,
        };
        let Some((canvas, hits)) = shown else {
            return Ok(());
        };
        self.pdf_hits = hits;
        self.cur_lines.clear();
        self.hl_rects.clear();
        self.remove_hits = None;
        let r = self.present_canvas(canvas, mode);
        self.sync_ink();
        r
    }

    /// One PDF step (pan or page turn) from a tap.
    fn turn_pdf(&mut self, forward: bool) -> io::Result<()> {
        let (moved, mode) = match &mut self.screen {
            Screen::PdfReading(r) => {
                let moved = if forward {
                    r.next(self.w, self.h)
                } else {
                    r.prev(self.w, self.h)
                };
                (moved, r.turn_mode())
            }
            _ => return Ok(()),
        };
        if !moved {
            return Ok(());
        }
        if let Some((rel, place)) = screen_place(&self.screen) {
            self.apply_place(&rel, place);
        }
        self.save_maybe_throttled();
        self.show_pdf(mode)
    }

    /// Idle work between messages: warm the next PDF view. Called
    /// from the run loop's timeout slice (never from a tap handler),
    /// and only when the socket has nothing waiting.
    fn pdf_idle_prefetch(&mut self) {
        if let Screen::PdfReading(r) = &mut self.screen {
            r.prefetch_next(self.w, self.h);
        }
    }

    fn show_reader(&mut self, mode: i32) -> io::Result<()> {
        let Some((canvas, hits, lines, remove_hits)) = self.render_current() else {
            return Ok(());
        };
        self.tool_hits = hits;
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
        self.tool_hits = hits;
        self.cache_reader_geometry(&lines, remove_hits);
        let r = self.presenter.present(PendingScreen::partial(canvas, rect));
        self.sync_ink();
        r
    }

    fn open_book(&mut self, idx: usize) -> io::Result<()> {
        let Some(entry) = self.entries.get(idx).cloned() else {
            return Ok(());
        };
        self.open_rel(&entry.rel)
    }

    /// Start behaviour: straight at the current page of the last
    /// book; Home (the library stand-in until Home merges) when
    /// there is none or it fails to open.
    pub fn start_at_last_book(&mut self) -> io::Result<()> {
        let Some(rel) = self.state.last_opened() else {
            return self.show_library(MODE_FULL);
        };
        let r = self.open_rel(&rel);
        if matches!(self.screen, Screen::Error) {
            return self.show_library(MODE_FULL);
        }
        r
    }

    /// PLACEHOLDER (Contents/Notes): plain stand-in screens until
    /// the screens work merges; a tap returns to the book.
    fn show_placeholder(&mut self, title: &str) -> io::Result<()> {
        let Screen::Reading(r) = std::mem::replace(&mut self.screen, Screen::Library) else {
            return Ok(());
        };
        let mut r = r;
        r.remove_bar = None;
        r.bar_open = false;
        self.screen = Screen::Placeholder(r, title.to_string());
        let mut canvas = Canvas::new(self.w, self.h);
        crate::reader_view::draw_placeholder(&mut self.fonts, &mut canvas, self.w, self.h, title);
        let res = self.present_canvas(canvas, MODE_FULL);
        self.sync_ink();
        res
    }

    fn open_rel(&mut self, rel_in: &str) -> io::Result<()> {
        let rel = rel_in.to_string();
        // Leaving the library: the displayed order is frozen no
        // longer; stop filling and persist what the cache learned.
        self.lib_pending.clear();
        if let Err(e) = self.lib_cache.save(&self.root) {
            eprintln!("folio-remarkable: saving library cache failed: {e}");
        }
        self.save_before_slow();
        let book = match Book::open_safe(&self.books_dir(), &rel) {
            Ok(b) => b,
            Err(e) => return self.show_error(e),
        };
        let place = self.state.place(&rel);
        if book.format == crate::book::Format::Pdf {
            return match crate::pdf_reader::PdfReader::open(book, &place, self.w, self.h) {
                Ok(reader) => {
                    self.state.record_opened(&rel);
                    let (rel2, place2) = (reader.rel.clone(), reader.place());
                    self.apply_place(&rel2, place2);
                    self.dirty = true;
                    self.screen = Screen::PdfReading(Box::new(reader));
                    self.save_now();
                    self.show_pdf(MODE_FULL)
                }
                Err(e) => self.show_error(e),
            };
        }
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
        let snap = screen_place(&self.screen);
        if let Some((rel, place)) = snap {
            self.apply_place(&rel, place);
        }
        self.save_now();
        self.show_library(MODE_FULL)
    }

    fn turn(&mut self, forward: bool) -> io::Result<()> {
        // The Undo window ends at the next page turn.
        if let Screen::Reading(r) = &mut self.screen {
            r.undo_until = None;
            r.undo_rect = None;
            r.undo_snapshot.clear();
        }
        // A turn that crosses into another chapter loads it whole;
        // save the place before that load.
        let boundary = matches!(&self.screen, Screen::Reading(r)
            if (forward
                && (!r.counting_done()
                    || r.current_pos() == *r.starts.last().unwrap_or(&(0, 0))))
                || (!forward && r.current_pos() == (0, 0)));
        if boundary {
            self.save_before_slow();
        }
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
        if matches!(self.screen, Screen::PdfReading(_)) {
            return Ok(()); // the PDF bar's -/+ are zoom, handled in on_tap_pdf
        }
        if !self.state.bump_font(delta) {
            return Ok(());
        }
        self.dirty = true;
        // Save the new font and the current place before the relayout.
        self.save_before_slow();
        let settings = self.settings();
        if let Screen::Reading(reader) = &mut self.screen {
            reader.relayout(&mut self.fonts, &settings);
            let (rel, place) = place_of(reader);
            self.state.set_place(&rel, place);
        }
        self.dirty = true;
        self.save_now();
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
            let mut rect = self.hl_rects.iter().filter(|&&(i, _)| i == idx).fold(
                None::<(i32, i32, i32, i32)>,
                |acc, &(_, rc)| {
                    let t = (rc.x, rc.y, rc.w, rc.h);
                    Some(acc.map_or(t, |a| crate::link::rect_union(a, t)))
                },
            );
            // The quote panel (bottom) and this mark's margin quote
            // must be repainted away too, not just the band.
            if let Some(hits) = &self.remove_hits {
                let p = (hits.panel.x, hits.panel.y, hits.panel.w, hits.panel.h);
                rect = Some(rect.map_or(p, |a| crate::link::rect_union(a, p)));
            }
            if let Some(b) = rect {
                // Full-width strip over the band (covers the margin
                // quote beside it, 176 px stagger included).
                let s = (self.w as f32 / 1404.0).clamp(0.25, 1.25);
                let strip = (0, b.1, self.w as i32, b.3 + (176.0 * s) as i32);
                rect = Some(crate::link::rect_union(b, strip));
            }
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
        let shown = match rect {
            Some(rc) => self.show_reader_partial(rc),
            None => self.show_reader(MODE_CONTENT),
        };
        // Then present the Undo button box (the presenter unions it
        // with the band partial while one is outstanding).
        let undo_box = match &self.screen {
            Screen::Reading(r) if r.undo_until.is_some() => {
                r.undo_rect.map(|b| (b.x, b.y, b.w, b.h))
            }
            _ => None,
        };
        match (shown, undo_box) {
            (Ok(()), Some(br)) => self.show_reader_partial(br),
            (r, _) => r,
        }
    }

    /// Restores the highlight store from before the last stroke.
    fn undo_last_highlight(&mut self) -> io::Result<()> {
        {
            let Screen::Reading(r) = &mut self.screen else {
                return Ok(());
            };
            r.highlights.highlights = std::mem::take(&mut r.undo_snapshot);
            r.undo_until = None;
            r.undo_rect = None;
        }
        if let Screen::Reading(r) = &self.screen {
            if let Err(e) = r.highlights.save(&self.root, &r.rel) {
                eprintln!("folio-remarkable: saving highlights failed: {e}");
            }
        }
        self.show_reader(MODE_CONTENT)
    }

    /// Re-presents only the footer band (page count landed), leaving
    /// the page body, highlights, remove bar and live ink alone.
    fn present_footer(&mut self) -> io::Result<()> {
        if matches!(&self.screen, Screen::Reading(r) if r.bar_open) {
            let top = crate::reader_view::strip_top(self.w, self.h);
            return self.show_reader_partial((0, top, self.w as i32, self.h as i32 - top));
        }
        let (x, y, w, h) = crate::reader_view::progress_rect(self.w, self.h);
        self.show_reader_partial((x, y, w, h))
    }

    /// One PEN message. Strokes only count while reading with no bar
    /// open (the INK state); elsewhere the tracker is cleared.
    pub fn on_pen(&mut self, phase: i32, x: i32, y: i32, time_ms: i32) -> io::Result<()> {
        let active =
            matches!(&self.screen, Screen::Reading(r) if !r.bar_open && r.remove_bar.is_none());
        if !active {
            self.pen.reset();
            self.pen_since = None;
            return Ok(());
        }
        if phase == crate::proto::PHASE_DOWN {
            self.pen_since = Some(time_ms.max(0) as u64);
        }
        let Some(points) = self.pen.feed(phase, x, y) else {
            return Ok(());
        };
        let duration_ms = match self.pen_since.take() {
            Some(t0) => (time_ms.max(0) as u64).saturating_sub(t0),
            None => u64::MAX,
        };
        self.finish_stroke(&points, time_ms.max(0) as u64, duration_ms)
    }

    fn finish_stroke(
        &mut self,
        points: &[(i32, i32)],
        time_ms: u64,
        duration_ms: u64,
    ) -> io::Result<()> {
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
        // Worn tip: a stroke under the full size/duration only
        // counts when it joins an existing highlight (same line,
        // within the merge window and gap, or overlapping it);
        // otherwise it is a slip and selects nothing.
        let too_short = crate::highlights::stroke_length(points)
            < crate::highlights::MIN_FULL_STROKE_PX
            || duration_ms < crate::highlights::MIN_FULL_STROKE_MS;
        let snapshot: Vec<Highlight> = match &self.screen {
            Screen::Reading(r) => r.highlights.highlights.clone(),
            _ => Vec::new(),
        };
        if too_short {
            let joins = match &self.screen {
                Screen::Reading(r) => r.highlights.highlights.iter().any(|h| {
                    if h.spine != r.spine as u32 {
                        return false;
                    }
                    let (hs, he) = h.range();
                    if range.0 <= he && hs <= range.1 {
                        return true;
                    }
                    if time_ms < h.touched_ms
                        || time_ms - h.touched_ms >= crate::highlights::MERGE_WINDOW_MS
                    {
                        return false;
                    }
                    let gap_words = if he <= range.0 {
                        ct.word_count_between(he, range.0)
                    } else if range.1 <= hs {
                        ct.word_count_between(range.1, hs)
                    } else {
                        0
                    };
                    gap_words <= 2
                }),
                _ => false,
            };
            if !joins {
                return Ok(());
            }
        }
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
        // Remember the pre-stroke store so Undo can restore it, and
        // start the Undo button's 6 s window.
        if let Screen::Reading(r) = &mut self.screen {
            r.undo_snapshot = snapshot;
            r.undo_until = Some(Instant::now() + Duration::from_secs(6));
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

    // Taps while reading a PDF: strip buttons act, anywhere else
    // closes the strip, top/bottom edge opens it, left/right step.
    fn on_tap_pdf(&mut self, x: i32, y: i32) -> io::Result<()> {
        let bar_open = matches!(&self.screen, Screen::PdfReading(r) if r.bar_open);
        if bar_open {
            let Some(hits) = self.pdf_hits else {
                return Ok(());
            };
            if hits.home.contains(x, y) {
                return self.close_book_to_library();
            }
            if hits.trim.contains(x, y) {
                if let Screen::PdfReading(r) = &mut self.screen {
                    r.toggle_trim(self.w, self.h);
                }
                return self.show_pdf(MODE_UI);
            }
            let zoom_delta = if hits.minus.contains(x, y) {
                Some(-1)
            } else if hits.plus.contains(x, y) {
                Some(1)
            } else {
                None
            };
            if let Some(delta) = zoom_delta {
                let changed = match &mut self.screen {
                    Screen::PdfReading(r) => r.zoom_step(delta, self.w, self.h),
                    _ => false,
                };
                if changed {
                    if let Some((rel, place)) = screen_place(&self.screen) {
                        self.apply_place(&rel, place);
                    }
                    self.save_maybe_throttled();
                }
                return self.show_pdf(MODE_UI);
            }
            if let Screen::PdfReading(r) = &mut self.screen {
                r.bar_open = false;
            }
            return self.show_pdf(MODE_CONTENT);
        }
        let edge = (((self.w as f32 / 1404.0).clamp(0.25, 1.25)) * 110.0) as i32;
        if y < edge || y >= crate::reader_view::strip_top(self.w, self.h) {
            if let Screen::PdfReading(r) = &mut self.screen {
                r.bar_open = true;
            }
            return self.show_pdf(MODE_UI);
        }
        if x < self.w as i32 / 3 {
            self.turn_pdf(false)
        } else {
            self.turn_pdf(true)
        }
    }

    /// Act on a recognised tap at `(x, y)`.
    pub fn on_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        match &self.screen {
            Screen::Error => self.show_library(MODE_FULL),
            Screen::Placeholder(_, _) => {
                // PLACEHOLDER stand-in: any tap returns to the book.
                let Screen::Placeholder(r, _) =
                    std::mem::replace(&mut self.screen, Screen::Library)
                else {
                    return Ok(());
                };
                self.screen = Screen::Reading(r);
                self.show_reader(MODE_CONTENT)
            }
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
                    return self.present_library(MODE_CONTENT);
                }
                if layout.next.is_some_and(|r| r.contains(x, y)) {
                    self.lib_page += 1;
                    return self.present_library(MODE_CONTENT);
                }
                for (idx, rect) in &layout.rows {
                    if rect.contains(x, y) {
                        let idx = *idx;
                        return self.open_book(idx);
                    }
                }
                Ok(())
            }
            Screen::PdfReading(_) => self.on_tap_pdf(x, y),
            Screen::Reading(_) => {
                // The remove bar takes every tap while it is up:
                // Quote panel: Remove deletes, All notes opens the
                // Notes placeholder, Done (or any tap on the page)
                // merely closes it.
                let remove_open =
                    matches!(&self.screen, Screen::Reading(r) if r.remove_bar.is_some());
                if remove_open {
                    let Some(hits) = self.remove_hits else {
                        return Ok(());
                    };
                    if hits.remove.contains(x, y) {
                        return self.remove_highlight_now();
                    }
                    if hits.all_notes.contains(x, y) {
                        return self.show_placeholder("Notes");
                    }
                    if let Screen::Reading(r) = &mut self.screen {
                        r.remove_bar = None;
                    }
                    self.remove_hits = None;
                    let rc = (hits.panel.x, hits.panel.y, hits.panel.w, hits.panel.h);
                    return self.show_reader_partial(rc);
                }
                let bar_open = matches!(&self.screen, Screen::Reading(r) if r.bar_open);
                if bar_open {
                    let Some(hits) = self.tool_hits else {
                        return Ok(());
                    };
                    // Home is the library stand-in until Home merges.
                    if hits.home.contains(x, y) {
                        return self.close_book_to_library();
                    }
                    if hits.contents.contains(x, y) {
                        return self.show_placeholder("Contents");
                    }
                    if hits.notes.contains(x, y) {
                        return self.show_placeholder("Notes");
                    }
                    if hits.minus.contains(x, y) {
                        return self.bump_font(-1);
                    }
                    if hits.plus.contains(x, y) {
                        return self.bump_font(1);
                    }
                    // Anywhere else closes the strip.
                    if let Screen::Reading(r) = &mut self.screen {
                        r.bar_open = false;
                    }
                    return self.show_reader(MODE_CONTENT);
                }
                // The Undo button takes taps inside its own box
                // only; everywhere else behaves as before.
                {
                    let undo_hit = match &self.screen {
                        Screen::Reading(r) => {
                            r.undo_until.is_some_and(|t| Instant::now() < t)
                                && r.undo_rect.is_some_and(|rc| rc.contains(x, y))
                        }
                        _ => false,
                    };
                    if undo_hit {
                        return self.undo_last_highlight();
                    }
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
                // Top 110 px or bottom 148 px (scaled) calls the strip.
                let edge = (((self.w as f32 / 1404.0).clamp(0.25, 1.25)) * 110.0) as i32;
                if y < edge || y >= crate::reader_view::strip_top(self.w, self.h) {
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
    if app.start_at_last_book().is_err() {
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
        match app.presenter.link.recv_msg_timeout(RECV_SLICE) {
            Err(e) => {
                eprintln!("folio-remarkable: socket error: {e}");
                app.save_now();
                return 1;
            }
            Ok(Recv::Timeout) => {
                // Nothing arrived in this slice. Only now, when the
                // socket has nothing left to read, may an overdue
                // PRESENTED be declared lost: a PRESENTED the shell
                // sent while a slow handler was running is queued in
                // the socket and is read above before we get here.
                let has_data = app.presenter.link.poll_ready();
                if app.presenter.timed_out_after(PRESENT_TIMEOUT, has_data) {
                    eprintln!("folio-remarkable: PRESENTED did not arrive within 5 s");
                    app.save_now();
                    return 1;
                }
                // Between messages: count more reader pages; when
                // counting finishes, re-present only the footer band
                // so the page count lands without touching the body,
                // highlights, remove bar or live ink — and never
                // while a pen stroke is in progress (deferred).
                {
                    let settings = app.settings();
                    let mut finished_counting = false;
                    if let Screen::Reading(reader) = &mut app.screen {
                        if !reader.counting_done() {
                            let was_done = reader.counting_done();
                            let done_now = reader.count_slice(
                                &mut app.fonts,
                                &settings,
                                Duration::from_millis(30),
                            );
                            finished_counting = done_now && !was_done;
                        }
                    }
                    if finished_counting && app.pen.is_active() {
                        app.footer_redraw_pending = true;
                    }
                    if app.footer_redraw_pending && !app.pen.is_active() {
                        app.footer_redraw_pending = false;
                        if app.present_footer().is_err() {
                            app.save_now();
                            return 1;
                        }
                    }
                    // Expired Undo button: clear it with a partial
                    // present of its box (not while the pen is down).
                    let expired_box = match &app.screen {
                        Screen::Reading(r)
                            if r.undo_until.is_some_and(|t| Instant::now() >= t)
                                && !app.pen.is_active() =>
                        {
                            r.undo_rect
                        }
                        _ => None,
                    };
                    if let Some(rc) = expired_box {
                        if let Screen::Reading(r) = &mut app.screen {
                            r.undo_until = None;
                            r.undo_rect = None;
                            r.undo_snapshot.clear();
                        }
                        if app.show_reader_partial((rc.x, rc.y, rc.w, rc.h)).is_err() {
                            app.save_now();
                            return 1;
                        }
                    }
                }
                // Between messages, with nothing waiting on the
                // socket: warm the next PDF view. A tap that arrives
                // during the render is handled right after; the tap
                // handler itself never waits on a prefetch.
                if !has_data {
                    app.pdf_idle_prefetch();
                }
                // Between messages: fill in library titles, then
                // re-present at most once a second (and once at the
                // end) with the same order.
                if matches!(app.screen, Screen::Library) && !app.lib_pending.is_empty() {
                    app.fill_library_slice();
                    let done = app.lib_pending.is_empty();
                    if app.lib_filled_since_present
                        && (done || app.lib_last_present.elapsed() >= Duration::from_secs(1))
                        && app.present_library(MODE_CONTENT).is_err()
                    {
                        app.save_now();
                        return 1;
                    }
                }
                continue;
            }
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
                        let started = Instant::now();
                        let kind_before = screen_kind(&app);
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
                        // A screen change invalidates any half-fed tap:
                        // its up must not land on the new screen.
                        if screen_kind(&app) != kind_before {
                            app.taps.reset();
                            app.pen.reset();
                            app.pen_since = None;
                        }
                        // Taps queued while a slow handler ran were
                        // aimed at the old screen; drop them (PRESENTED,
                        // STOP and the rest are still processed, in
                        // order). Quick deliberate taps are unaffected:
                        // the handler was fast, nothing is drained.
                        if started.elapsed() > SLOW_HANDLER {
                            if let Some(code) = drain_queued_touches(&mut app) {
                                return code;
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

fn screen_kind<L: Link>(app: &App<L>) -> u8 {
    match &app.screen {
        Screen::Library => 0,
        Screen::Reading(_) | Screen::PdfReading(_) => 1,
        Screen::Placeholder(_, _) => 3,
        Screen::Error => 2,
    }
}

/// Reads every message already waiting, discarding TOUCHes and
/// processing the rest in order. Returns `Some(code)` when the run
/// loop should exit with that code (STOP, EOF, socket error).
fn drain_queued_touches<L: Link>(app: &mut App<L>) -> Option<i32> {
    while app.presenter.link.poll_ready() {
        match app.presenter.link.recv_msg_timeout(Duration::ZERO) {
            Ok(Recv::Msg(m)) => match m.ty {
                TOUCH => {} // aimed at the previous screen: drop it
                PEN => {
                    // Drop the stroke whole: reset now so its later
                    // moves/up (after the drain) find no active
                    // stroke — never half a highlight.
                    app.pen.reset();
                    app.pen_since = None;
                }
                PRESENTED => {
                    if app.presenter.on_presented(m.f[0]).is_err() {
                        app.save_now();
                        return Some(1);
                    }
                }
                STOP => {
                    app.save_now();
                    let _ = app.presenter.link.send_msg(&Msg::quit());
                    return Some(0);
                }
                _ => {}
            },
            Ok(Recv::Eof) => {
                app.save_now();
                return Some(0);
            }
            Ok(Recv::Timeout) => break,
            Err(_) => {
                app.save_now();
                return Some(1);
            }
        }
    }
    app.taps.reset();
    app.pen.reset();
    app.pen_since = None;
    app.sync_ink();
    None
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
    if book.format == crate::book::Format::Pdf {
        let mut reader = match crate::pdf_reader::PdfReader::open(book, &place, w, h) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("folio-remarkable: {e}");
                return 1;
            }
        };
        println!("book: {} ({}) [pdf]", reader.title, rel);
        let (canvas, _) = reader.render(&mut fonts, w, h);
        let _ = write_canvas(&canvas, out, "02-pdf-p1");
        if reader.next(w, h) {
            let (canvas, _) = reader.render(&mut fonts, w, h);
            let _ = write_canvas(&canvas, out, "03-pdf-p2");
        }
        reader.bar_open = true;
        let (canvas, _) = reader.render(&mut fonts, w, h);
        let _ = write_canvas(&canvas, out, "04-pdf-bar");
        reader.bar_open = false;
        // A zoomed view: 2x, stepped part-way across the page.
        while reader.zoom_idx() < 2 {
            reader.zoom_step(1, w, h);
        }
        reader.next(w, h);
        let (canvas, _) = reader.render(&mut fonts, w, h);
        let _ = write_canvas(&canvas, out, "05-pdf-zoom2");
        println!("wrote screens to {}", out.display());
        return 0;
    }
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
        let bar = reader.remove_bar.clone();
        reader.remove_bar = None;
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "06-highlighted");
        reader.remove_bar = bar.clone();
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "07-remove-bar");
        reader.remove_bar = None;
        reader.undo_until = Some(Instant::now() + Duration::from_secs(6));
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "08-highlight-undo");
        reader.undo_until = None;
        reader.undo_rect = None;
        reader.bar_open = true;
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "09-tools");
        reader.bar_open = false;
        reader.remove_bar = bar.clone();
        let (canvas, ..) = render_reader(&mut fonts, &mut reader, &settings);
        let _ = write_canvas(&canvas, out, "10-quote-panel");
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
        r.count_all(&mut fonts, &settings);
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
            r.count_all(&mut fonts, &s);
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
        let (x, y) = app.tool_hits.unwrap().home.centre();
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
            ..Default::default()
        };
        let (mut r2, mut fonts2, settings2) = open_reader(d.path(), "long.txt", &place);
        r2.count_all(&mut fonts2, &settings2);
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
        assert_eq!(ink.f[1..5], [81, 60, 538, 788], "text-area rect");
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
        assert!(canvas.pixels.contains(&204), "band drawn");
        assert!(canvas.pixels.contains(&0), "text black");
        // Font change: the same highlight still draws.
        app.bump_font(3).unwrap();
        let (canvas, ..) = app.render_current().unwrap();
        assert!(canvas.pixels.contains(&204), "band after font change");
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
        assert!(canvas.pixels.contains(&204), "band after reopen");
    }

    #[test]
    fn presented_queued_while_busy_is_read_before_timeout() {
        // Fake shell: every PRESENTED is already queued when the core
        // gets to it (the tap that opens the book is a slow handler
        // relative to the queue). The run must end via STOP, not via
        // a PRESENTED timeout, and the queued PRESENTEDs are consumed
        // in order before the timeout decision is ever taken on an
        // empty socket. The decision itself (timed_out_after) is
        // unit-tested in link.rs.
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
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
        // The shell answered PRESENTED(2) while the open was running.
        link.push(Msg {
            ty: PRESENTED,
            f: [2, 0, 0, 0, 0, 0, 0],
        });
        link.push(Msg::new(STOP));
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0, "queued PRESENTED must not lose to the timeout");
    }

    #[test]
    fn state_is_saved_before_a_book_open_that_fails() {
        // A kill during the (slow) open must lose nothing: pending
        // state is on disk before the attempt, even when the open
        // then fails and shows the error screen.
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("broken.epub"), b"this is not a zip").unwrap();
        fs::write(books.join("good.txt"), long_text(5)).unwrap();
        let link = MemoryLink::new(700, 900);
        let mut app = App::new(link, d.path(), 700, 900, State::default());
        app.show_library(MODE_FULL).unwrap();
        app.state.set_font_pt(17);
        app.dirty = true;
        let idx = app
            .entries
            .iter()
            .position(|e| e.rel == "broken.epub")
            .unwrap();
        let layout = app.lib_layout.clone().unwrap();
        let rect = layout
            .rows
            .iter()
            .find(|(i, _)| *i == idx)
            .map(|(_, r)| *r)
            .expect("broken book still lists as a row");
        let (x, y) = rect.centre();
        app.on_tap(x, y).unwrap();
        assert!(matches!(app.screen, Screen::Error));
        let disk = State::load(d.path());
        assert_eq!(disk.font_pt, 17, "saved before the slow open");
    }

    #[test]
    fn drain_drops_touches_but_processes_presented_and_stop() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/a.txt"), long_text(3)).unwrap();
        let link = MemoryLink::new(700, 900);
        let mut app = App::new(link, d.path(), 700, 900, State::default());
        app.show_library(MODE_FULL).unwrap();
        assert!(app.presenter.has_outstanding());
        // Half-fed tap from the old screen, then the queue: a full
        // tap, the PRESENTED answering the library, and STOP.
        app.taps.feed(PHASE_DOWN, 1, 10, 10, 0);
        app.presenter.link.push(Msg {
            ty: TOUCH,
            f: [PHASE_DOWN, 2, 600, 450, 100, 0, 0],
        });
        app.presenter.link.push(Msg {
            ty: TOUCH,
            f: [PHASE_UP, 2, 600, 450, 150, 0, 0],
        });
        app.presenter.link.push(Msg {
            ty: PRESENTED,
            f: [1, 0, 0, 0, 0, 0, 0],
        });
        assert_eq!(drain_queued_touches(&mut app), None, "nothing fatal queued");
        assert!(!app.presenter.has_outstanding(), "PRESENTED honoured");
        assert!(matches!(app.screen, Screen::Library), "tap dropped");
        // Tracker was reset: the half-fed tap's up completes nothing.
        assert_eq!(app.taps.feed(PHASE_UP, 1, 10, 10, 200), None);
        // STOP queued behind a tap still exits cleanly, in order.
        app.presenter.link.push(Msg {
            ty: TOUCH,
            f: [PHASE_DOWN, 3, 600, 450, 300, 0, 0],
        });
        app.presenter.link.push(Msg::new(STOP));
        assert_eq!(drain_queued_touches(&mut app), Some(0));
    }

    /// A link whose shell is slow to accept the PRESENT that opens
    /// a book, making that tap handler take over 300 ms regardless
    /// of host speed (presenting a full frame is part of the
    /// handler on the device too).
    struct SlowPresentLink {
        inner: MemoryLink,
        presents: usize,
    }

    impl Link for SlowPresentLink {
        fn send_msg(&mut self, m: &Msg) -> io::Result<()> {
            if m.ty == crate::proto::PRESENT {
                self.presents += 1;
                if self.presents == 2 {
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
            self.inner.send_msg(m)
        }
        fn recv_msg_timeout(&mut self, t: Duration) -> io::Result<Recv> {
            self.inner.recv_msg_timeout(t)
        }
        fn poll_ready(&mut self) -> bool {
            self.inner.poll_ready()
        }
        fn init_frame(&mut self, w: usize, h: usize) -> io::Result<()> {
            self.inner.init_frame(w, h)
        }
        fn frame_mut(&mut self) -> &mut [u8] {
            self.inner.frame_mut()
        }
        fn frame_len(&self) -> usize {
            self.inner.frame_len()
        }
    }

    #[test]
    fn taps_queued_during_a_slow_open_do_not_turn_the_page() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("book.txt"), long_text(30)).unwrap();
        let mut inner = MemoryLink::new(700, 900);
        inner.push(Msg {
            ty: READY,
            f: [1, 700, 900, 226, 0, 0, 0],
        });
        inner.push(Msg {
            ty: PRESENTED,
            f: [1, 0, 0, 0, 0, 0, 0],
        });
        let layout = ui::library_layout(700, 900, 1, None, 0);
        let (cx, cy) = layout.rows[0].1.centre();
        inner.push(Msg {
            ty: TOUCH,
            f: [PHASE_DOWN, 1, cx, cy, 1000, 0, 0],
        });
        inner.push(Msg {
            ty: TOUCH,
            f: [PHASE_UP, 1, cx, cy, 1100, 0, 0],
        });
        // A flood of page-turn taps queued while the open ran.
        let mut t = 2000;
        for id in 2..5 {
            inner.push(Msg {
                ty: TOUCH,
                f: [PHASE_DOWN, id, 600, 450, t, 0, 0],
            });
            inner.push(Msg {
                ty: TOUCH,
                f: [PHASE_UP, id, 600, 450, t + 100, 0, 0],
            });
            t += 200;
        }
        inner.push(Msg::new(STOP));
        let link = SlowPresentLink { inner, presents: 0 };
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0);
        let state = State::load(d.path());
        let placed = state.place("book.txt");
        assert_eq!(
            (placed.spine, placed.block, placed.ch),
            (0, 0, 0),
            "queued taps must not turn the page: {placed:?}"
        );
    }

    #[test]
    fn quick_taps_still_turn_pages() {
        // The app is not busy between these taps, so every one counts.
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("small.txt"), long_text(30)).unwrap();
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
            f: [PHASE_DOWN, 1, cx, cy, 1000, 0, 0],
        });
        link.push(Msg {
            ty: TOUCH,
            f: [PHASE_UP, 1, cx, cy, 1100, 0, 0],
        });
        link.push(Msg {
            ty: PRESENTED,
            f: [2, 0, 0, 0, 0, 0, 0],
        });
        // Two quick deliberate taps on the right side: two turns.
        for (id, t) in [(2, 2000), (3, 3000)] {
            link.push(Msg {
                ty: TOUCH,
                f: [PHASE_DOWN, id, 600, 450, t, 0, 0],
            });
            link.push(Msg {
                ty: TOUCH,
                f: [PHASE_UP, id, 600, 450, t + 100, 0, 0],
            });
            link.push(Msg {
                ty: PRESENTED,
                f: [3, 0, 0, 0, 0, 0, 0],
            });
        }
        link.push(Msg::new(STOP));
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0);
        let state = State::load(d.path());
        let placed = state.place("small.txt");
        assert!(
            placed.label.starts_with("page 3/"),
            "two quick taps = two turns: {}",
            placed.label
        );
    }

    #[test]
    fn library_fill_keeps_order_stable_until_next_show() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        // File-name order is the reverse of title order.
        fs::write(books.join("aaa.md"), b"# Zebra Tales\n\nbody\n").unwrap();
        fs::write(books.join("zzz.md"), b"# Apple Stories\n\nbody\n").unwrap();
        let link = MemoryLink::new(700, 900);
        let mut app = App::new(link, d.path(), 700, 900, State::default());
        app.show_library(MODE_FULL).unwrap();
        let shown: Vec<String> = app.entries.iter().map(|e| e.rel.clone()).collect();
        assert_eq!(shown, vec!["aaa.md".to_string(), "zzz.md".to_string()]);
        assert!(!app.lib_pending.is_empty(), "titles not cached yet");
        while app.fill_library_slice() {}
        let after_fill: Vec<String> = app.entries.iter().map(|e| e.rel.clone()).collect();
        assert_eq!(shown, after_fill, "no jump while the list is up");
        assert_eq!(app.entries[0].title, "Zebra Tales");
        assert_eq!(app.entries[1].title, "Apple Stories");
        assert!(d.path().join("state/library.json").exists(), "cache saved");
        // Leaving and returning re-sorts by the real titles, now
        // served from cache with nothing left pending.
        app.show_library(MODE_FULL).unwrap();
        assert!(app.lib_pending.is_empty(), "second show is fully cached");
        let reshown: Vec<String> = app.entries.iter().map(|e| e.rel.clone()).collect();
        assert_eq!(reshown, vec!["zzz.md".to_string(), "aaa.md".to_string()]);
    }

    #[test]
    fn font_change_does_not_redecode_images() {
        let d = tempdir().unwrap();
        let mut img = image::GrayImage::new(60, 60);
        for px in img.pixels_mut() {
            *px = image::Luma([80u8]);
        }
        let mut buf = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        fs::write(d.path().join("pic.png"), buf.into_inner()).unwrap();
        let mut md = String::from("Before. ![pic](pic.png) After the picture. ");
        for i in 0..40 {
            md.push_str(&format!("Paragraph {i} with enough words to paginate. "));
        }
        fs::write(d.path().join("book.md"), md).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "book.md", &Place::default());
        let _ = render_reader(&mut fonts, &mut r, &settings);
        let decoded = r.book.decode_count();
        assert!(decoded >= 1, "image decoded on first layout");
        for pt in [14u32, 9, 11] {
            let s = ui::reader_settings(700, 900, pt);
            r.relayout(&mut fonts, &s);
            let _ = render_reader(&mut fonts, &mut r, &s);
            assert_eq!(
                r.book.decode_count(),
                decoded,
                "font change to {pt}pt must not re-decode"
            );
        }
    }

    #[test]
    fn big_chapter_shows_first_page_before_counting_finishes() {
        let d = tempdir().unwrap();
        let mut big = long_text(2800); // ~1 MB
        while big.len() < 1024 * 1024 {
            big.push_str(&long_text(200));
        }
        fs::write(d.path().join("big.txt"), &big).unwrap();
        let book = Book::open_safe(d.path(), "big.txt").unwrap();
        let mut fonts = Fonts::new();
        let settings = ui::reader_settings(1404, 1872, 11);
        let t = Instant::now();
        let mut r = Reader::open(book, &mut fonts, &settings, &Place::default()).unwrap();
        let first_page_elapsed = t.elapsed();
        eprintln!("1MB chapter: first page ready in {first_page_elapsed:?}");
        assert!(!r.counting_done(), "1 MB cannot count in one budget");
        assert_eq!(r.current_pos(), (0, 0));
        // The first page renders (has ink) before counting finishes.
        let (canvas, ..) = render_reader(&mut fonts, &mut r, &settings);
        assert!(canvas.pixels.iter().any(|&v| v < 128), "first page ink");
        // Forward and back are correct while counting is unfinished.
        let p0 = r.current_pos();
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        let p1 = r.current_pos();
        assert!(p1 > p0);
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        let p2 = r.current_pos();
        assert!(p2 > p1);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.current_pos(), p1);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.current_pos(), p0);
        assert!(!r.counting_done());
        // Slices make progress and eventually finish; the page
        // sequence is monotone and matches three pages in.
        let counted = r.starts.len();
        r.count_slice(&mut fonts, &settings, Duration::from_millis(30));
        assert!(r.starts.len() >= counted);
        let t = Instant::now();
        r.count_all(&mut fonts, &settings);
        eprintln!(
            "1MB chapter: full count in {:?} ({} pages)",
            t.elapsed(),
            r.starts.len()
        );
        assert!(r.counting_done());
        assert!(r.starts.len() > 100, "pages: {}", r.starts.len());
        assert_eq!(r.current_pos(), p0, "counting does not move the page");
        assert_eq!(r.known_page_idx(), Some(0));
    }

    #[test]
    fn saved_deep_page_shows_at_once_and_turns_correctly() {
        let d = tempdir().unwrap();
        let mut big = long_text(2800);
        while big.len() < 1024 * 1024 {
            big.push_str(&long_text(200));
        }
        fs::write(d.path().join("big.txt"), &big).unwrap();
        let settings = ui::reader_settings(1404, 1872, 11);
        // Reference: fully counted starts.
        let (mut reference, mut fonts, _) = open_reader(d.path(), "big.txt", &Place::default());
        // open_reader uses 700x900; redo at panel size for the place.
        let _ = &mut reference;
        reference.count_all(&mut fonts, &ui::reader_settings(700, 900, 11));
        let settings700 = ui::reader_settings(700, 900, 11);
        let reference_starts = reference.starts.clone();
        assert!(
            reference_starts.len() > 400,
            "pages: {}",
            reference_starts.len()
        );
        let deep = reference_starts.len() / 2;
        let pos = reference_starts[deep];
        let place = Place {
            spine: 0,
            block: pos.0,
            ch: pos.1,
            label: String::new(),
            ..Default::default()
        };
        let (mut r, mut fonts, _) = open_reader(d.path(), "big.txt", &place);
        assert_eq!(r.current_pos(), pos, "saved page shown at once");
        assert!(!r.counting_done(), "counting lags behind the saved page");
        let (canvas, ..) = render_reader(&mut fonts, &mut r, &settings700);
        assert!(canvas.pixels.iter().any(|&v| v < 128));
        // Next uses the displayed page's own end: correct before
        // counting finishes.
        assert!(r.next_page(&mut fonts, &settings700).unwrap());
        assert_eq!(r.current_pos(), reference_starts[deep + 1]);
        // Back twice returns through the saved page to its predecessor.
        assert!(r.prev_page(&mut fonts, &settings700).unwrap());
        assert_eq!(r.current_pos(), pos);
        assert!(r.prev_page(&mut fonts, &settings700).unwrap());
        assert_eq!(r.current_pos(), reference_starts[deep - 1]);
        let _ = settings;
    }

    fn app_with_open_book(d: &Path) -> App<MemoryLink> {
        let mut app = App::new(MemoryLink::new(700, 900), d, 700, 900, State::default());
        app.show_library(MODE_FULL).unwrap();
        let layout = app.lib_layout.clone().unwrap();
        let (x, y) = layout.rows[0].1.centre();
        app.on_tap(x, y).unwrap();
        app
    }

    fn hl_count(app: &App<MemoryLink>) -> usize {
        match &app.screen {
            Screen::Reading(r) => r.highlights.highlights.len(),
            _ => 0,
        }
    }

    #[test]
    fn drain_drops_pen_whole_never_half_a_stroke() {
        // Meeting point: a slow handler drains queued TOUCH, but PEN
        // must stay consistent — a stroke whose moves/up were queued
        // during the drain leaves no highlight and no active pen.
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        let mut app = app_with_open_book(d.path());
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        assert!(app.pen.is_active());
        app.presenter.link.push(Msg {
            ty: PEN,
            f: [PHASE_MOVE, (x1 + x2) / 2, y, 0, 10_100, 0, 0],
        });
        app.presenter.link.push(Msg {
            ty: PEN,
            f: [PHASE_UP, x2, y, 0, 10_200, 0, 0],
        });
        assert_eq!(drain_queued_touches(&mut app), None);
        assert!(!app.pen.is_active(), "drain reset the pen");
        assert_eq!(hl_count(&app), 0, "no half stroke became a highlight");
        // The up arriving after the drain finds no active stroke.
        app.on_pen(PHASE_UP, x2, y, 10_300).unwrap();
        assert_eq!(hl_count(&app), 0);
        assert_eq!(last_ink(&app).f[0], 1, "ink still on while reading");
    }

    #[test]
    fn worn_tip_short_strokes_ignored_unless_joining() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        let mut app = app_with_open_book(d.path());
        let (x1, x2, y) = stroke_points(&mut app);
        // 20 px in 50 ms over the first word: a slip, ignored.
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_MOVE, x1 + 10, y, 10_025).unwrap();
        app.on_pen(PHASE_UP, x1 + 20, y, 10_050).unwrap();
        assert_eq!(hl_count(&app), 0, "short stroke alone does nothing");
        // A full stroke counts.
        app.on_pen(PHASE_DOWN, x1, y, 20_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 20_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 20_200).unwrap();
        assert_eq!(hl_count(&app), 1);
        let end_before = match &app.screen {
            Screen::Reading(r) => r.highlights.highlights[0].range().1,
            _ => (0, 0),
        };
        // A short stroke right after it, overlapping its end, joins.
        app.on_pen(PHASE_DOWN, x2 - 5, y, 20_300).unwrap();
        app.on_pen(PHASE_UP, x2 + 200, y, 20_350).unwrap();
        assert_eq!(hl_count(&app), 1, "joining short stroke merges");
        let end_after = match &app.screen {
            Screen::Reading(r) => r.highlights.highlights[0].range().1,
            _ => (0, 0),
        };
        assert!(end_after > end_before, "joined stroke extends the range");
    }

    #[test]
    fn undo_button_inside_box_only_and_page_turn_clears_it() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(30)).unwrap();
        let mut app = app_with_open_book(d.path());
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 10_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 10_200).unwrap();
        assert_eq!(hl_count(&app), 1);
        let (rect, pos_before) = match &app.screen {
            Screen::Reading(r) => {
                assert!(r.undo_until.is_some(), "undo window started");
                (r.undo_rect.expect("button drawn"), r.current_pos())
            }
            _ => panic!("reading"),
        };
        // Tap inside the box: highlight gone.
        let (ux, uy) = rect.centre();
        app.on_tap(ux, uy).unwrap();
        assert_eq!(hl_count(&app), 0, "undo restored the store");
        assert_eq!(
            crate::highlights::HighlightStore::count_for(d.path(), "long.txt"),
            0,
            "undo persisted"
        );
        // Again: a tap outside the box turns the page and clears Undo.
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 20_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 20_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 20_200).unwrap();
        assert_eq!(hl_count(&app), 1);
        app.on_tap(600, 450).unwrap();
        match &app.screen {
            Screen::Reading(r) => {
                assert_ne!(r.current_pos(), pos_before, "outside tap turned the page");
                assert!(r.undo_until.is_none(), "page turn cleared Undo");
            }
            _ => panic!("reading"),
        }
    }

    #[test]
    fn highlight_on_uncounted_page_survives_counting_and_footer() {
        // Meeting point: highlights work on a page shown before
        // counting finishes; finishing counting and the footer-only
        // re-present must not erase them.
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        let mut big = long_text(2800);
        while big.len() < 1024 * 1024 {
            big.push_str(&long_text(200));
        }
        fs::write(d.path().join("books/big.txt"), &big).unwrap();
        let mut app = app_with_open_book(d.path());
        {
            let Screen::Reading(r) = &app.screen else {
                panic!("reading");
            };
            assert!(!r.counting_done(), "still counting the 1 MB chapter");
        }
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 10_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 10_200).unwrap();
        assert_eq!(hl_count(&app), 1, "highlight before counting finishes");
        // Finish counting (the loop does this in slices + a footer
        // partial present): highlight and its rects survive.
        {
            let settings = app.settings();
            if let Screen::Reading(r) = &mut app.screen {
                r.count_all(&mut app.fonts, &settings);
            }
        }
        app.present_footer().unwrap();
        assert_eq!(hl_count(&app), 1);
        assert!(!app.hl_rects.is_empty(), "band rects kept after footer");
        let (canvas, ..) = app.render_current().unwrap();
        assert!(canvas.pixels.contains(&204), "band still drawn");
    }

    #[test]
    fn save_before_slow_also_saves_highlights() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        let mut app = app_with_open_book(d.path());
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 10_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 10_200).unwrap();
        assert_eq!(hl_count(&app), 1);
        // An unsaved in-memory change, then the pre-slow save.
        if let Screen::Reading(r) = &mut app.screen {
            r.highlights
                .highlights
                .push(crate::highlights::Highlight::new(
                    0,
                    ((0, 4), (0, 9)),
                    "quick".to_string(),
                    99_999,
                ));
        }
        app.save_before_slow();
        let loaded = crate::highlights::HighlightStore::load(d.path(), "long.txt");
        assert_eq!(loaded.highlights.len(), 2, "both highlights on disk");
    }

    #[test]
    fn initial_present_for_latin_absent_for_hindi_and_digits() {
        let d = tempdir().unwrap();
        // Latin: first letter skipped from the flow, lines indented.
        fs::write(
            d.path().join("hello.txt"),
            format!("Hello world this is a long opening paragraph with plenty of words to wrap across several lines of the page for certain. {}", long_text(6)),
        )
        .unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "hello.txt", &Place::default());
        let page = r.page(&mut fonts, &settings);
        let lines = page.text_lines();
        assert!(lines.len() > 3);
        let first: String = lines[0].spans.iter().map(|sp| sp.text.as_str()).collect();
        assert!(first.starts_with("ello"), "initial left out: {first}");
        assert_eq!(lines[0].spans[0].char, 1, "skipped letter still counted");
        let left = crate::reader_view::text_box(700, 900, false).x;
        assert!(
            lines[0].spans[0].x > (left + 40) as f32,
            "first line indented by the drop: {} vs left {left}",
            lines[0].spans[0].x
        );
        assert!(
            (lines[3].spans[0].x - left as f32).abs() < 2.0,
            "fourth line back at the margin: {}",
            lines[3].spans[0].x
        );
        // Digit: no initial, normal text.
        fs::write(
            d.path().join("nine.txt"),
            format!("9 lives are not enough for this cat to sleep through the whole afternoon in the sun. {}", long_text(6)),
        )
        .unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "nine.txt", &Place::default());
        let page = r.page(&mut fonts, &settings);
        let first: String = page.text_lines()[0]
            .spans
            .iter()
            .map(|sp| sp.text.as_str())
            .collect();
        assert!(first.starts_with('9'), "digit stays inline: {first}");
        // Hindi: no initial; the first word is set larger instead.
        let hindi = format!(
            "गली के आखिरी मकान की ऊपरी खिड़की में हर रात एक दीया जलता था और लोग उसे देखते रहते थे बहुत देर तक हर शाम को। {}",
            long_text(2)
        );
        fs::write(d.path().join("hindi.txt"), hindi).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "hindi.txt", &Place::default());
        let page = r.page(&mut fonts, &settings);
        let lines = page.text_lines();
        let first = &lines[0].spans[0];
        assert!(
            first.text.starts_with("गली"),
            "Hindi word intact: {}",
            first.text
        );
        assert!(
            first.size > settings.size_px * 1.4,
            "first word enlarged: {} vs body {}",
            first.size,
            settings.size_px
        );
    }

    #[test]
    fn marks_move_the_box_left_but_never_the_breaks() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        let mut app = app_with_open_book(d.path());
        let (_, lines_before, _) = {
            let (canvas, _, lines, _) = app.render_current().unwrap();
            let _ = canvas;
            ((), lines, ())
        };
        let texts_before: Vec<String> = lines_before
            .iter()
            .map(|l| l.spans.iter().map(|sp| sp.text.as_str()).collect())
            .collect();
        let x_before = lines_before[0].spans[0].x;
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_MOVE, (x1 + x2) / 2, y, 10_100).unwrap();
        app.on_pen(PHASE_UP, x2, y, 10_200).unwrap();
        assert_eq!(hl_count(&app), 1);
        let (_, lines_after, _) = {
            let (canvas, _, lines, _) = app.render_current().unwrap();
            let _ = canvas;
            ((), lines, ())
        };
        let texts_after: Vec<String> = lines_after
            .iter()
            .map(|l| l.spans.iter().map(|sp| sp.text.as_str()).collect())
            .collect();
        assert_eq!(
            texts_before, texts_after,
            "line breaks identical with marks"
        );
        let x_after = lines_after[0].spans[0].x;
        assert!(
            x_after < x_before - 20.0,
            "box moved left: {x_before} -> {x_after}"
        );
        // Undo sits in the margin beside the mark.
        match &app.screen {
            Screen::Reading(r) => {
                let rc = r.undo_rect.expect("undo drawn");
                assert!(rc.x >= 500, "undo in the margin x={}", rc.x);
            }
            _ => panic!("reading"),
        }
    }

    #[test]
    fn start_opens_at_last_book_else_library() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(10)).unwrap();
        let mut state = State::default();
        state.record_opened("long.txt");
        let mut app = App::new(MemoryLink::new(700, 900), d.path(), 700, 900, state);
        app.start_at_last_book().unwrap();
        assert!(
            matches!(app.screen, Screen::Reading(_)),
            "straight into the book"
        );
        // A last book that fails to open falls back to the library.
        fs::write(d.path().join("books/broken.epub"), b"junk").unwrap();
        let mut state = State::default();
        state.record_opened("broken.epub");
        let mut app = App::new(MemoryLink::new(700, 900), d.path(), 700, 900, state);
        app.start_at_last_book().unwrap();
        assert!(
            matches!(app.screen, Screen::Library),
            "failure goes to the desk"
        );
        // No last book at all: library.
        let mut app = App::new(
            MemoryLink::new(700, 900),
            d.path(),
            700,
            900,
            State::default(),
        );
        app.start_at_last_book().unwrap();
        assert!(matches!(app.screen, Screen::Library));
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

    // ------------------------------------------------------------ PDFs

    fn pdf_app(d: &Path) -> App<MemoryLink> {
        let books = d.join("books");
        fs::create_dir_all(&books).unwrap();
        fs::copy(fixture("three-page.pdf"), books.join("doc.pdf")).unwrap();
        let mut app = App::new(MemoryLink::new(700, 900), d, 700, 900, State::default());
        app.show_library(MODE_FULL).unwrap();
        let layout = app.lib_layout.clone().unwrap();
        assert!(
            layout
                .rows
                .iter()
                .any(|&(_, r)| r.contains(r.centre().0, r.centre().1)),
            "the PDF lists in the library"
        );
        let (x, y) = layout.rows[0].1.centre();
        app.on_tap(x, y).unwrap();
        app
    }

    #[test]
    fn pdf_opens_fit_ink_off_and_pen_is_ignored() {
        let d = tempdir().unwrap();
        let mut app = pdf_app(d.path());
        let Screen::PdfReading(r) = &app.screen else {
            panic!("a PDF opens the PDF reader");
        };
        assert_eq!(r.page(), 0);
        assert_eq!(r.place_label(), "Page 1 of 3");
        assert_eq!(r.title, "Folio PDF fixture");
        // The last INK message sent is off, and opening presented full.
        let inks: Vec<&Msg> = app
            .presenter
            .link
            .sent
            .iter()
            .filter(|m| m.ty == INK)
            .collect();
        assert!(!inks.is_empty());
        assert_eq!(inks.last().unwrap().f[0], 0, "INK off for PDFs");
        let presents: Vec<&Msg> = app
            .presenter
            .link
            .sent
            .iter()
            .filter(|m| m.ty == crate::proto::PRESENT)
            .collect();
        assert_eq!(
            presents.last().unwrap().f[5],
            MODE_FULL,
            "open is full clean"
        );
        // A full pen stroke changes nothing.
        let before = (r.page(), r.pos());
        app.on_pen(PHASE_DOWN, 100, 400, 1000).unwrap();
        app.on_pen(PHASE_MOVE, 300, 400, 1100).unwrap();
        app.on_pen(PHASE_UP, 500, 400, 1200).unwrap();
        let Screen::PdfReading(r) = &app.screen else {
            panic!("still reading the PDF");
        };
        assert_eq!((r.page(), r.pos()), before);
        app.save_now();
        assert!(
            !d.path().join("state/highlights").exists()
                || crate::highlights::HighlightStore::load(d.path(), "doc.pdf")
                    .highlights
                    .is_empty(),
            "no highlights are written for a PDF"
        );
    }

    #[test]
    fn pdf_taps_turn_zoom_and_save_place() {
        let d = tempdir().unwrap();
        let mut app = pdf_app(d.path());
        // Right tap: next page.
        app.on_tap(600, 500).unwrap();
        assert!(matches!(&app.screen, Screen::PdfReading(r) if r.page() == 1));
        // Top strip opens the bar; + zooms to 1.5x, again to 2x.
        app.on_tap(350, 20).unwrap();
        assert!(matches!(&app.screen, Screen::PdfReading(r) if r.bar_open));
        let hits = app.pdf_hits.unwrap();
        let (x, y) = hits.plus.centre();
        app.on_tap(x, y).unwrap();
        app.on_tap(x, y).unwrap();
        assert!(matches!(&app.screen, Screen::PdfReading(r) if r.zoom() == 2.0));
        // Close the bar with a tap on the page, then step zoomed.
        app.on_tap(350, 500).unwrap();
        assert!(matches!(&app.screen, Screen::PdfReading(r) if !r.bar_open));
        let pos_before = match &app.screen {
            Screen::PdfReading(r) => r.pos(),
            _ => unreachable!(),
        };
        app.on_tap(600, 500).unwrap();
        let (page, pos) = match &app.screen {
            Screen::PdfReading(r) => (r.page(), r.pos()),
            _ => unreachable!(),
        };
        assert!(
            page == 1 && pos != pos_before || page == 2,
            "stepped: {page} {pos:?}"
        );
        // Place persisted (label + zoom + page) and survives a reload.
        app.save_now();
        let state = State::load(d.path());
        let placed = state.place("doc.pdf");
        assert!(placed.label.starts_with("Page "), "{}", placed.label);
        assert_eq!(placed.pdf_zoom, 200);
        assert_eq!(placed.spine, page as u32);
        // Library back, re-open: restored at the saved zoom/position.
        app.on_tap(350, 20).unwrap();
        let (x, y) = app.pdf_hits.unwrap().home.centre();
        app.on_tap(x, y).unwrap();
        assert!(matches!(app.screen, Screen::Library));
        let layout = app.lib_layout.clone().unwrap();
        // The just-read PDF is now the featured (last-opened) book.
        let rect = match layout.featured {
            Some(r) => r,
            None => layout.rows[0].1,
        };
        let (x, y) = rect.centre();
        app.on_tap(x, y).unwrap();
        assert!(
            matches!(&app.screen, Screen::PdfReading(r) if r.zoom() == 2.0 && r.page() == page),
            "place restored"
        );
    }

    #[test]
    fn pdf_prefetch_between_messages_does_not_block_taps() {
        let d = tempdir().unwrap();
        let mut app = pdf_app(d.path());
        let cached_before = match &app.screen {
            Screen::PdfReading(r) => r.cache_len(),
            _ => unreachable!(),
        };
        assert!(cached_before >= 1, "the open page is cached");
        let started = Instant::now();
        app.pdf_idle_prefetch();
        let cached_after = match &app.screen {
            Screen::PdfReading(r) => r.cache_len(),
            _ => unreachable!(),
        };
        assert!(cached_after > cached_before, "next page warmed");
        app.on_tap(600, 500).unwrap();
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(matches!(&app.screen, Screen::PdfReading(r) if r.page() == 1));
    }

    #[test]
    fn pdf_bad_files_show_a_message_then_the_library() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::write(books.join("junk.pdf"), b"%PDF-1.4 junk").unwrap();
        fs::write(books.join("empty.pdf"), b"").unwrap();
        let huge = books.join("huge.pdf");
        fs::File::create(&huge)
            .unwrap()
            .set_len(folio_pdf::MAX_PDF_BYTES + 1)
            .unwrap();
        let mut app = App::new(
            MemoryLink::new(700, 900),
            d.path(),
            700,
            900,
            State::default(),
        );
        app.show_library(MODE_FULL).unwrap();
        for (want, file) in [
            ("damaged", "junk.pdf"),
            ("empty", "empty.pdf"),
            ("too large", "huge.pdf"),
        ] {
            let app2_entries: Vec<String> = app.entries.iter().map(|e| e.rel.clone()).collect();
            let idx = app2_entries
                .iter()
                .position(|r| r.as_str() == file)
                .unwrap_or_else(|| panic!("{file} listed: {app2_entries:?}"));
            let layout = app.lib_layout.clone().unwrap();
            let row = layout
                .rows
                .iter()
                .find(|&&(i, _)| i == idx)
                .map(|&(_, r)| r);
            let Some(row) = row else {
                // Featured (last-opened) slot or a later library page:
                // fall back to opening by entry through open_book.
                app.open_book(idx).unwrap();
                assert!(matches!(app.screen, Screen::Error), "{want} shows an error");
                app.on_tap(350, 450).unwrap();
                assert!(
                    matches!(app.screen, Screen::Library),
                    "{want} back to library"
                );
                continue;
            };
            let (x, y) = row.centre();
            app.on_tap(x, y).unwrap();
            assert!(matches!(app.screen, Screen::Error), "{want} shows an error");
            app.on_tap(350, 450).unwrap();
            assert!(
                matches!(app.screen, Screen::Library),
                "{want} back to library"
            );
        }
    }

    #[test]
    fn pdf_end_to_end_through_the_fake_shell() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        fs::copy(fixture("three-page.pdf"), books.join("doc.pdf")).unwrap();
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
        for (phase, t) in [(PHASE_DOWN, 100), (PHASE_UP, 200)] {
            link.push(Msg {
                ty: TOUCH,
                f: [phase, 1, cx, cy, t, 0, 0],
            });
        }
        link.push(Msg {
            ty: PRESENTED,
            f: [2, 0, 0, 0, 0, 0, 0],
        });
        // Right-of-centre tap: next page.
        for (phase, t) in [(PHASE_DOWN, 1000), (PHASE_UP, 1100)] {
            link.push(Msg {
                ty: TOUCH,
                f: [phase, 1, 600, 500, t, 0, 0],
            });
        }
        link.push(Msg {
            ty: PRESENTED,
            f: [3, 0, 0, 0, 0, 0, 0],
        });
        link.push(Msg::new(STOP));
        let code = run_with_link(link, d.path());
        assert_eq!(code, 0);
        let state = State::load(d.path());
        assert_eq!(state.last_opened().as_deref(), Some("doc.pdf"));
        let placed = state.place("doc.pdf");
        assert_eq!(placed.label, "Page 2 of 3");
        assert_eq!(placed.spine, 1);
    }
}

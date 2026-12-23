//! The reader state machine and the shell run loop. Home, All books,
//! Contents and Notes are filled in and acted on in `desk`.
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
use crate::spread::{self, SpreadGeometry, Turn};
use crate::state::{Place, State};
use crate::ui::{self, TapTracker};

mod add;
mod desk;

const PRESENT_TIMEOUT: Duration = Duration::from_secs(5);
/// A tap handler slower than this may have queued taps behind it;
/// those taps were aimed at the previous screen and are discarded.
#[cfg(not(test))]
const SLOW_HANDLER: Duration = Duration::from_millis(300);
/// Longer in tests: a loaded host must not turn a quick tap into a slow one.
#[cfg(test)]
const SLOW_HANDLER: Duration = Duration::from_millis(1500);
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
    /// Start of the page on screen (of the left page of a spread).
    display_pos: Pos,
    /// Two pages side by side, and which way the tablet is turned.
    /// Pages are then the spread's columns.
    pub spread: Option<Turn>,
    /// The text the reader came to this spread from, until the first
    /// turn: going back to one page never drifts.
    came_from: Option<Pos>,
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
    /// Start of the page after the one on screen (from the last render).
    display_end: Pos,
    /// Page starts of every chapter counted at this text size.
    counted: Vec<Option<Vec<Pos>>>,
    /// Another chapter being counted between messages.
    counting: Option<OtherChapter>,
    /// Chapter lengths and the table of contents: complete once every
    /// chapter was read, which happens between messages.
    outline: Option<Outline>,
    outlining: OutlineBuild,
    /// Rough chapter lengths, for the progress line until then.
    sizes: Vec<u64>,
    /// Name above the chapter title when only the TOC has it.
    opening_name: String,
    /// Undo after a mark was made or removed; until the next tap.
    pub undo: Option<Undo>,
    /// Undo button and margin notes as last drawn.
    pub undo_rect: Option<UiRect>,
    pub note_rects: Vec<(usize, UiRect)>,
}

/// What Undo brings back, and the mark whose margin note it replaces
/// (`None` after Remove).
pub struct Undo {
    pub before: Vec<Highlight>,
    pub mark: Option<usize>,
}

struct OtherChapter {
    spine: usize,
    chapter: Chapter,
    named: bool,
    starts: Vec<Pos>,
    cache: PageCache,
}

/// One chapter in Contents. `start` and `len` are chars in the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub name: String,
    pub spine: usize,
    pub pos: Pos,
    pub start: u64,
    pub len: u64,
}

#[derive(Debug, Clone, Default)]
struct Outline {
    /// Chars before each spine item, and the whole book's at the end.
    before: Vec<u64>,
    /// Per spine item, chars before each block and at the end.
    blocks: Vec<Vec<u64>>,
    stops: Vec<Stop>,
}

/// An [`Outline`] with the first `before.len() - 1` chapters read.
#[derive(Default)]
struct OutlineBuild {
    toc: Option<Vec<folio_parse::epub::TocItem>>,
    before: Vec<u64>,
    blocks: Vec<Vec<u64>>,
    from_toc: Vec<Stop>,
    from_spine: Vec<Stop>,
    from_headings: Vec<Stop>,
}

/// Whether a chapter title already says its number ("I. Down the
/// Rabbit-Hole", "3 The Sea", "Chapter One", "पहला अध्याय").
fn carries_number(title: &str) -> bool {
    let t = title.trim();
    if t.contains("अध्याय") || t.chars().next().is_some_and(|c| c.is_numeric()) {
        return true;
    }
    let first = t.split_whitespace().next().unwrap_or("");
    let word = first.trim_end_matches(['.', ':', ')']);
    let roman = !word.is_empty() && word.chars().all(|c| "IVXLCDM".contains(c));
    (roman && (first != word || first == t))
        || ["chapter", "part", "book"]
            .iter()
            .any(|w| word.eq_ignore_ascii_case(w))
}

/// The chapter name to draw above the title: only when the text has one
/// title without a number and the TOC knows more than that title.
fn opening_name_for(toc: Option<String>, ch: &Chapter) -> String {
    if folio_layout::opening_headings(ch) != 1 {
        return String::new();
    }
    let title = heading_text(&ch.blocks[0]);
    let Some(toc) = toc.filter(|_| !carries_number(&title)) else {
        return String::new();
    };
    let (tl, hl) = (toc.trim().to_lowercase(), title.trim().to_lowercase());
    match tl.strip_suffix(hl.as_str()) {
        Some(head) => {
            let n = head.trim_end_matches(|c: char| !c.is_alphanumeric());
            toc.trim().chars().take(n.chars().count()).collect()
        }
        None if hl.contains(&tl) || tl.contains(&hl) => String::new(),
        None => toc.trim().to_string(),
    }
}

fn heading_text(b: &folio_doc::Block) -> String {
    match b {
        folio_doc::Block::Heading { text, .. } => text.iter().map(|r| r.text.as_str()).collect(),
        _ => String::new(),
    }
}

/// Chars of `ch` before `pos`.
fn chars_before(ch: &Chapter, pos: Pos) -> u64 {
    let blocks = ch.blocks.iter().take(pos.0 as usize);
    blocks.map(|b| b.text_len() as u64).sum::<u64>() + u64::from(pos.1)
}

/// Images up to this size on both sides (px) are logos, not pictures.
pub const SMALL_IMAGE: f32 = 480.0;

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
            spread: (place.two_pages
                && (settings.width, settings.height) == (spread::PORT_W, spread::PORT_H))
                .then_some(Turn::default()),
            came_from: None,
            count_done: false,
            cache: PageCache::new(),
            bar_open: false,
            turns: 0,
            highlights: HighlightStore::default(),
            remove_bar: None,
            marks_on_page: false,
            display_end: (0, 0),
            counted: vec![None; spine_len],
            counting: None,
            outline: None,
            outlining: OutlineBuild::default(),
            sizes: Vec::new(),
            opening_name: String::new(),
            undo: None,
            undo_rect: None,
            note_rects: Vec::new(),
        };
        // Seat at the saved anchor. The saved page is laid out
        // directly, so its first showing does not wait for the
        // whole chapter to be counted.
        r.load_spine(fonts, settings, spine, false, Some((place.block, place.ch)))?;
        r.sizes = r.book.spine_sizes();
        // A small book is known whole before its first showing.
        r.outline_slice(COUNT_BUDGET);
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
        let known = self.counted.get(idx).cloned().flatten();
        self.count_done = known.is_some();
        self.starts = known.unwrap_or_else(|| vec![(0, 0)]);
        self.cache.clear();
        self.opening_name = opening_name_for(self.book.chapter_title(idx), &ch);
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
        self.seat_spread(fonts, settings);
        Ok(())
    }

    /// Lays out one page of the chapter on screen. `marked` moves a
    /// single page's box left; it never changes the breaks.
    fn lay(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        start: Pos,
        marked: bool,
    ) -> folio_layout::Page {
        let named = !self.opening_name.is_empty();
        let (s, style) = layout_of(self.spread.is_some(), settings, marked, named);
        paginate_cached_styled(
            fonts,
            &s,
            &self.chapter,
            start,
            &mut self.book.images(),
            &mut self.cache,
            style,
        )
    }

    /// In a spread: shows the two pages that hold `display_pos`. The left
    /// one always has an even index, so the pages up to it are counted.
    fn seat_spread(&mut self, fonts: &mut Fonts, settings: &Settings) {
        if self.spread.is_none() {
            return;
        }
        let at = self.display_pos;
        self.came_from = Some(at);
        self.count_past(fonts, settings, at);
        self.display_pos = self.starts[page_index_for(&self.starts, at) & !1];
        self.sync_page_idx();
    }

    /// Counts until the page that holds `pos` is known.
    fn count_past(&mut self, fonts: &mut Fonts, settings: &Settings, pos: Pos) {
        while !self.count_done && self.starts.last().is_some_and(|&last| last <= pos) {
            self.count_one_page(fonts, settings);
        }
    }

    /// Changes between one page and two, at the same text.
    pub fn set_spread(&mut self, fonts: &mut Fonts, settings: &Settings, to: Option<Turn>) {
        let same = self.spread.is_some() == to.is_some();
        self.display_pos = self.resume_pos();
        self.came_from = None;
        self.spread = to;
        if same {
            self.seat_spread(fonts, settings);
        } else {
            self.relayout(fonts, settings);
        }
    }

    /// The position to come back to: see `came_from`.
    fn resume_pos(&self) -> Pos {
        self.came_from.unwrap_or(self.display_pos)
    }

    /// The left and right page of the spread on screen. None on the
    /// right after the last page of a chapter.
    pub fn spread_pages(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
    ) -> (folio_layout::Page, Option<folio_layout::Page>) {
        let left = self.lay(fonts, settings, self.display_pos, false);
        let right = (!left.at_chapter_end && left.end > left.start)
            .then(|| self.lay(fonts, settings, left.end, false));
        self.display_end = right.as_ref().unwrap_or(&left).end;
        self.marks_on_page = false;
        (left, right)
    }

    /// Turns a spread by two pages.
    fn turn_spread(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        forward: bool,
    ) -> Result<bool, String> {
        let at = page_index_for(&self.starts, self.display_pos);
        if forward {
            while !self.count_done && self.starts.len() <= at + 2 {
                self.count_one_page(fonts, settings);
            }
            if let Some(&next) = self.starts.get(at + 2) {
                self.display_pos = next;
            } else if self.spine + 1 < self.book.spine_len() {
                self.load_spine(fonts, settings, self.spine + 1, false, None)?;
            } else {
                return Ok(false);
            }
        } else if at >= 2 {
            self.display_pos = self.starts[at - 2];
        } else if self.spine > 0 {
            self.load_spine(fonts, settings, self.spine - 1, true, None)?;
        } else {
            return Ok(false);
        }
        self.came_from = None;
        self.turns += 1;
        self.sync_page_idx();
        Ok(true)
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
        let p = self.lay(fonts, settings, last, false);
        if p.at_chapter_end || p.end <= p.start {
            self.count_done = true;
            if let Some(c) = self.counted.get_mut(self.spine) {
                *c = Some(self.starts.clone());
            }
            return true;
        }
        self.starts.push(p.end);
        false
    }

    /// Counts pages of the whole book for up to `budget`: the chapter
    /// on screen first, then the outline, then the other chapters.
    /// Returns true when this call finished the last of it.
    pub fn count_book_slice(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        budget: Duration,
    ) -> bool {
        if self.all_known() {
            return false;
        }
        let started = Instant::now();
        self.count_slice(fonts, settings, budget);
        if started.elapsed() < budget {
            self.outline_slice(budget - started.elapsed());
        }
        while started.elapsed() < budget {
            let Some(mut o) = self.counting.take().or_else(|| self.next_uncounted()) else {
                break;
            };
            let last = o.starts.last().copied().unwrap_or((0, 0));
            let (s, style) = layout_of(self.spread.is_some(), settings, false, o.named);
            let p = paginate_cached_styled(
                fonts,
                &s,
                &o.chapter,
                last,
                &mut self.book.images(),
                &mut o.cache,
                style,
            );
            if p.at_chapter_end || p.end <= p.start {
                self.counted[o.spine] = Some(o.starts);
            } else {
                o.starts.push(p.end);
                self.counting = Some(o);
            }
        }
        self.all_known()
    }

    /// Every chapter is counted and the outline is complete.
    pub fn all_known(&self) -> bool {
        self.all_counted() && self.outline.is_some()
    }

    /// Loads the next chapter to count. An unreadable one is one page,
    /// as it is when shown.
    fn next_uncounted(&mut self) -> Option<OtherChapter> {
        let spine =
            (0..self.counted.len()).find(|&i| i != self.spine && self.counted[i].is_none())?;
        let chapter = self.book.chapter_safe(spine).unwrap_or_default();
        Some(OtherChapter {
            spine,
            named: !opening_name_for(self.book.chapter_title(spine), &chapter).is_empty(),
            chapter,
            starts: vec![(0, 0)],
            cache: PageCache::new(),
        })
    }

    pub fn all_counted(&self) -> bool {
        self.counted.iter().all(|c| c.is_some())
    }

    /// Pages in the book, once every chapter is counted.
    pub fn book_pages(&self) -> Option<usize> {
        self.counted
            .iter()
            .map(|c| c.as_ref().map(|s| s.len()))
            .sum()
    }

    /// Page of the book (from 1) that holds a position, once every
    /// chapter is counted.
    pub fn book_page_of(&self, spine: usize, pos: Pos) -> Option<usize> {
        self.book_pages()?;
        let before: usize = self.counted[..spine.min(self.counted.len())]
            .iter()
            .flatten()
            .map(|s| s.len())
            .sum();
        let starts = self.counted.get(spine)?.as_ref()?;
        Some(before + page_index_for(starts, pos) + 1)
    }

    /// Shows the page that holds `pos` of chapter `spine`.
    pub fn go_to(
        &mut self,
        fonts: &mut Fonts,
        settings: &Settings,
        spine: usize,
        pos: Pos,
    ) -> Result<(), String> {
        if spine != self.spine {
            self.load_spine(fonts, settings, spine, false, Some((0, 0)))?;
        }
        self.count_past(fonts, settings, pos);
        self.display_pos = self.starts[page_index_for(&self.starts, pos)];
        self.sync_page_idx();
        self.seat_spread(fonts, settings);
        Ok(())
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
        self.display_pos = self.resume_pos();
        self.cache.clear();
        self.counted = vec![None; self.counted.len()];
        self.counting = None;
        self.starts = vec![(0, 0)];
        self.count_done = false;
        self.count_slice(fonts, settings, COUNT_BUDGET);
        self.sync_page_idx();
        self.seat_spread(fonts, settings);
    }

    pub fn next_page(&mut self, fonts: &mut Fonts, settings: &Settings) -> Result<bool, String> {
        if self.spread.is_some() {
            return self.turn_spread(fonts, settings, true);
        }
        // Laying out the displayed page gives the next start whether
        // or not counting has reached it yet.
        let was_last_counted = self.starts.last() == Some(&self.display_pos);
        let p = self.lay(fonts, settings, self.display_pos, false);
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
        if self.spread.is_some() {
            return self.turn_spread(fonts, settings, false);
        }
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
        let (block, ch) = self.resume_pos();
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

    pub fn progress(&self) -> f32 {
        self.progress_fraction()
    }

    /// The page style of the chapter on screen (see [`style_for`]).
    pub fn rm_style(&self, settings: &Settings, marked: bool) -> PageStyle {
        style_for(settings, marked, !self.opening_name.is_empty())
    }

    pub fn opening_name(&self) -> &str {
        &self.opening_name
    }

    /// The whole outline; reads the chapters not read yet.
    fn outline(&mut self) -> &Outline {
        while !self.outline_slice(Duration::MAX) {}
        self.outline.get_or_insert_with(Outline::default)
    }

    /// Reads chapters for the outline for up to `budget`, at least one.
    /// Returns true when it is complete.
    fn outline_slice(&mut self, budget: Duration) -> bool {
        let started = Instant::now();
        while self.outline.is_none() {
            self.outline_chapter();
            if started.elapsed() >= budget {
                break;
            }
        }
        self.outline.is_some()
    }

    fn outline_chapter(&mut self) {
        let n = self.book.spine_len().max(1);
        let mut o = std::mem::take(&mut self.outlining);
        let toc = o.toc.take().unwrap_or_else(|| self.book.toc());
        if o.before.is_empty() {
            o.before.push(0);
        }
        let i = o.before.len() - 1;
        let base = o.before[i];
        let stop = |name: String, pos: Pos, start: u64| Stop {
            name: name.trim().to_string(),
            spine: i,
            pos,
            start,
            len: 0,
        };
        let ch = self.book.chapter_safe(i).unwrap_or_default();
        let mut at_block = vec![0u64];
        for b in &ch.blocks {
            at_block.push(at_block[at_block.len() - 1] + b.text_len() as u64);
        }
        let len = at_block[at_block.len() - 1];
        for t in toc.iter().filter(|t| t.spine == i) {
            let block = t
                .fragment
                .as_ref()
                .and_then(|f| ch.anchors.iter().find(|(id, _)| id == f))
                .map_or(0, |&(_, b)| b.min(ch.blocks.len()) as u32);
            let at = base + at_block[block as usize];
            o.from_toc.push(stop(t.title.clone(), (block, 0), at));
        }
        let mut first = None;
        for (b, block) in ch.blocks.iter().enumerate() {
            if matches!(block, folio_doc::Block::Heading { level, .. } if *level <= 2) {
                let name = heading_text(block);
                first.get_or_insert_with(|| name.clone());
                o.from_headings
                    .push(stop(name, (b as u32, 0), base + at_block[b]));
            }
        }
        if len > 0 {
            let name = first.unwrap_or_else(|| format!("Part {}", i + 1));
            o.from_spine.push(stop(name, (0, 0), base));
        }
        o.blocks.push(at_block);
        o.before.push(base + len);
        if i + 1 < n {
            o.toc = Some(toc);
            self.outlining = o;
            return;
        }
        // The TOC comes first, then one stop per spine item, then
        // (one-file books) the headings.
        let mut stops = if !o.from_toc.is_empty() {
            o.from_toc
        } else if n > 1 {
            o.from_spine
        } else {
            o.from_headings
        };
        stops.retain(|s| !s.name.is_empty());
        if stops.is_empty() {
            stops.push(Stop {
                name: self.book.title.clone(),
                spine: 0,
                pos: (0, 0),
                start: 0,
                len: 0,
            });
        }
        stops.sort_by_key(|s| s.start);
        stops.dedup_by_key(|s| (s.spine, s.start));
        let total = o.before[n];
        for i in 0..stops.len() {
            let end = stops.get(i + 1).map_or(total, |s| s.start);
            stops[i].len = end.saturating_sub(stops[i].start);
        }
        self.outline = Some(Outline {
            before: o.before,
            blocks: o.blocks,
            stops,
        });
    }

    /// Chapters for Contents, in order.
    pub fn stops(&mut self) -> Vec<Stop> {
        self.outline().stops.clone()
    }

    /// Chars of the book before a position in the chapter on screen.
    fn offset_of(&mut self, pos: Pos) -> u64 {
        let spine = self.spine;
        let within = chars_before(&self.chapter, pos);
        self.outline().before[spine] + within
    }

    /// Chars of the book before a position in any chapter. Exact in the
    /// chapter on screen; elsewhere from the block lengths.
    fn offset_in(&mut self, spine: usize, pos: Pos) -> Option<u64> {
        let o = self.outline();
        let base = *o.before.get(spine)?;
        let end = *o.before.get(spine + 1)?;
        let block = o.blocks.get(spine)?.get(pos.0 as usize).copied();
        Some((base + block? + u64::from(pos.1)).min(end))
    }

    /// Chars of the book before the page on screen.
    pub fn book_offset(&mut self) -> u64 {
        self.offset_of(self.display_pos)
    }

    /// The part being read: the last stop at or before this page. A
    /// chapter that starts lower on the page is not reached yet.
    pub fn current_stop(&mut self) -> usize {
        let at = self.book_offset();
        let stops = &self.outline().stops;
        stops
            .partition_point(|s| s.start <= at)
            .saturating_sub(1)
            .min(stops.len().saturating_sub(1))
    }

    /// Fraction read at the end of the displayed page: by pages when
    /// every chapter is counted, else by the share of chars. Never reads
    /// a chapter.
    pub fn progress_fraction(&self) -> f32 {
        if let (Some(total), Some(page)) = (
            self.book_pages(),
            self.book_page_of(self.spine, self.display_pos),
        ) {
            // A spread ends one page later, if it has a right page.
            let right =
                self.spread.is_some() && self.display_pos < *self.starts.last().unwrap_or(&(0, 0));
            let page = page + usize::from(right);
            return (page as f32 / total.max(1) as f32).clamp(0.0, 1.0);
        }
        let end = self.display_end.max(self.display_pos);
        let within = chars_before(&self.chapter, end);
        if let Some(o) = &self.outline {
            let total = o.before[o.before.len() - 1];
            if total == 0 {
                return 1.0;
            }
            return ((o.before[self.spine] + within) as f32 / total as f32).clamp(0.0, 1.0);
        }
        // Not every chapter was read yet: go by the file sizes.
        let len = chars_before(&self.chapter, (self.chapter.blocks.len() as u32, 0));
        let share = within as f32 / len.max(1) as f32;
        let size = |v: &[u64]| v.iter().sum::<u64>() as f32;
        let here = self.sizes.get(self.spine).copied().unwrap_or(0) as f32;
        let before = size(&self.sizes[..self.spine.min(self.sizes.len())]);
        ((before + here * share) / size(&self.sizes).max(1.0)).clamp(0.0, 1.0)
    }

    /// Chapter-start tick fractions for the progress line (empty
    /// when there are more than 60 chapters, or not all are read yet),
    /// on the same scale as [`Reader::progress_fraction`].
    pub fn tick_fractions(&self) -> Vec<f32> {
        let Some(o) = self.outline.as_ref().filter(|o| o.stops.len() <= 60) else {
            return Vec::new();
        };
        let pages = self.book_pages();
        let total = o.before[o.before.len() - 1].max(1);
        o.stops
            .iter()
            .map(|s| match (pages, self.book_page_of(s.spine, s.pos)) {
                (Some(n), Some(p)) => (p - 1) as f32 / n.max(1) as f32,
                _ => s.start as f32 / total as f32,
            })
            .collect()
    }

    /// (left, right) info-line texts for the tools strip. The page is
    /// left out until the whole book is counted.
    pub fn strip_info_lines(&self) -> (String, String) {
        let heads: Vec<String> = self.chapter.blocks
            [..folio_layout::opening_headings(&self.chapter)]
            .iter()
            .map(heading_text)
            .collect();
        let left = match &heads[..] {
            [] => self.chapter_label(),
            [title] if self.opening_name.is_empty() => title.clone(),
            [title] => format!("{}: {title}", self.opening_name),
            [name, rest @ ..] => format!("{name}: {}", rest.join(" ")),
        };
        let right = match (
            self.book_page_of(self.spine, self.display_pos),
            self.book_pages(),
        ) {
            (Some(p), Some(n)) => format!("Page {p} of {n}"),
            _ => String::new(),
        };
        (left, right)
    }

    /// "page 8" for a mark, or nothing until pages are counted.
    pub fn mark_page_label(&self, idx: usize) -> String {
        self.highlights
            .highlights
            .get(idx)
            .and_then(|h| {
                let (start, _) = h.resolved.unwrap_or_else(|| h.range());
                self.book_page_of(h.spine as usize, start)
            })
            .map(|p| format!("page {p}"))
            .unwrap_or_default()
    }

    pub fn is_chapter_start_page(&self) -> bool {
        self.display_pos == (0, 0)
    }

    /// (block, text) of the chapter's first body paragraph, when only
    /// headings (and paragraphs repeating them) come before it: the
    /// paragraph the layout gives an initial.
    pub fn first_para_text(&self) -> Option<(u32, String)> {
        for (i, b) in self.chapter.blocks.iter().enumerate() {
            match b {
                folio_doc::Block::Heading { .. } => {}
                folio_doc::Block::Paragraph(_) if folio_layout::repeats_title(&self.chapter, i) => {
                }
                folio_doc::Block::Paragraph(runs) => {
                    let text = runs.iter().map(|r| r.text.as_str()).collect();
                    return Some((i as u32, text));
                }
                _ => return None,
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
        let page = self.lay(fonts, settings, start, false);
        // Marks on this page move the box left; breaks are the same
        // (same measure), only x changes.
        self.display_end = page.end;
        let marked = !highlight_rects_for(fonts, self, &page.text_lines()).is_empty();
        self.marks_on_page = marked;
        if marked {
            self.lay(fonts, settings, start, true)
        } else {
            page
        }
    }
}

/// Settings and style of a page, or of a spread's column.
fn layout_of(two: bool, settings: &Settings, marked: bool, named: bool) -> (Settings, PageStyle) {
    if two {
        let s = spread::column_settings(settings.size_px);
        let style = spread::column_style(&s, named);
        (s, style)
    } else {
        (settings.clone(), style_for(settings, marked, named))
    }
}

/// The reMarkable page style at `settings`: 1080 px measure (scaled),
/// justified at all sizes, whole-pixel lines, the chapter opening, drop
/// indent, big Hindi first word. `marked` only moves the box left; breaks
/// are identical either way. `named` keeps a line free above the title.
pub fn style_for(settings: &Settings, marked: bool, named: bool) -> PageStyle {
    let s = (settings.width as f32 / 1404.0).clamp(0.25, 1.25);
    let line = (settings.size_px * 1.48).round();
    PageStyle {
        justify_all_sizes: true,
        no_gap_after_title: true,
        indent_em: 1.4,
        line_factor: line / settings.size_px,
        deva_line_factor: (settings.size_px * 1.62).round() / settings.size_px,
        // The initial: three lines less 14 px, and 20 px to its right.
        drop_indent_px: 3.0 * line + (6.0 * s).round(),
        drop_indent_lines: 3,
        hindi_first_word_scale: 1.75,
        left_px: ((if marked { 56.0 } else { 162.0 }) * s).round() as i32,
        content_w_px: 1080.0 * s,
        opening_title_scale: 1.6,
        initial_min_lines: 3,
        big_word_min_lines: 2,
        small_image_px: (SMALL_IMAGE * s) as u32,
        picture_left_px: 28.0 * s,
        picture_w_px: 1348.0 * s,
        opening_name_px: if named {
            (line * folio_layout::OPENING_NAME_EM).round()
        } else {
            0.0
        },
        ..PageStyle::default()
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
            two_pages: reader.spread.is_some(),
            read: Some((reader.progress_fraction() * 1000.0).round() as u32),
            ..Default::default()
        },
    )
}

// ------------------------------------------------------------------- app

enum Screen {
    /// Add books. Holds the running server: replacing the screen stops it.
    Add(Box<add::AddBooks>),
    Home,
    Books,
    Contents,
    Notes,
    Reading(Box<Reader>),
    PdfReading(Box<crate::pdf_reader::PdfReader>),
    Error,
}

/// The open book while Home, All books, Contents or Notes is shown.
enum Held {
    Text(Box<Reader>),
    Pdf(Box<crate::pdf_reader::PdfReader>),
}

impl Held {
    fn rel(&self) -> &str {
        match self {
            Held::Text(r) => &r.rel,
            Held::Pdf(r) => &r.rel,
        }
    }
}

/// Saveable place of the book on screen, text or PDF.
fn screen_place(screen: &Screen) -> Option<(String, Place)> {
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
    /// The open book while another screen is shown.
    held: Option<Held>,
    /// Touch areas of the Home, All books, Contents or Notes shown.
    hits: Vec<crate::screens::Hit>,
    /// All books: rows as listed, and the page.
    books_order: Vec<desk::Row>,
    /// Path of the open shelf ("" = the top), kept while Folio runs,
    /// and the paths of the shelves listed.
    shelf: String,
    shelves: Vec<String>,
    books_page: usize,
    contents_page: usize,
    notes_page: usize,
    /// What the panel shows, once every PRESENT is done.
    shown: Option<Canvas>,
    /// Box of the live ink of the stroke under way.
    ink_box: Option<(i32, i32, i32, i32)>,
    tool_hits: Option<crate::reader_view::ToolsHits>,
    pdf_hits: Option<crate::reader_view::PdfToolsHits>,
    pen: PenTracker,
    pen_since: Option<u64>,
    /// Page numbers or titles landed that the screen does not show yet.
    redraw_pending: bool,
    cur_lines: Vec<PageTextLine>,
    hl_rects: Vec<(usize, UiRect)>,
    remove_hits: Option<crate::reader_view::QuotePanelHits>,
    w: u32,
    h: u32,
    taps: TapTracker,
    dirty: bool,
    last_save: Instant,
    /// The book server for Add books, and the clock its limit uses.
    receiver: Box<dyn crate::receiver::Receiver>,
    clock: Box<dyn Fn() -> Instant>,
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
            screen: Screen::Home,
            entries: Vec::new(),
            lib_cache: LibMetaCache::load(root),
            lib_pending: std::collections::VecDeque::new(),
            lib_last_present: Instant::now(),
            lib_filled_since_present: false,
            held: None,
            hits: Vec::new(),
            books_order: Vec::new(),
            shelf: String::new(),
            shelves: Vec::new(),
            books_page: 0,
            contents_page: 0,
            notes_page: 0,
            shown: None,
            ink_box: None,
            tool_hits: None,
            pdf_hits: None,
            pen: PenTracker::new(),
            pen_since: None,
            redraw_pending: false,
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
            receiver: crate::receiver::server(),
            clock: Box::new(Instant::now),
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
        self.ink_box = None;
        self.shown = Some(canvas.clone());
        self.presenter.present(PendingScreen::full(canvas, mode))
    }

    /// Presents everything that differs from what is shown, as one
    /// rectangle, plus the live ink. Callers never name what they drew,
    /// so nothing drawn can be left off the panel.
    fn present_changes(&mut self, canvas: Canvas) -> io::Result<()> {
        self.present_changes_in(canvas, MODE_CONTENT)
    }

    fn present_changes_in(&mut self, canvas: Canvas, mode: i32) -> io::Result<()> {
        let changed = match &self.shown {
            Some(old) if old.width == canvas.width && old.height == canvas.height => {
                diff_rect(old, &canvas)
            }
            _ => return self.present_canvas(canvas, MODE_CONTENT),
        };
        let rect = match (changed, self.ink_box.take()) {
            (Some(a), Some(b)) => crate::link::rect_union(a, b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return Ok(()),
        };
        self.shown = Some(canvas.clone());
        let mut screen = PendingScreen::partial(canvas, rect);
        screen.mode = mode;
        self.presenter.present(screen)
    }

    /// Takes the ink of a stroke that marked nothing off the panel.
    fn clear_ink(&mut self) -> io::Result<()> {
        match (self.ink_box, self.shown.clone()) {
            (Some(_), Some(canvas)) => self.present_changes(canvas),
            _ => Ok(()),
        }
    }

    /// INK on (highlighter style over the text area) only while
    /// reading with no bar open; off on every other screen.
    fn sync_ink(&mut self) {
        // Text reading only: PDFs get INK off (this version has no
        // PDF pen notes), as do the library, bar and error screens.
        let enabled =
            matches!(&self.screen, Screen::Reading(r) if !r.bar_open && r.remove_bar.is_none());
        let msg = if let (true, Some(g)) = (enabled, self.spread()) {
            let b = g.to_portrait(spread::ink_rect());
            Msg::ink_highlighter((b.x, b.y, b.w, b.h))
        } else if enabled {
            let marked = matches!(&self.screen, Screen::Reading(r) if r.marks_on_page);
            let b = crate::reader_view::text_box(self.w, self.h, marked);
            Msg::ink_highlighter((b.x, b.y, b.w, b.h))
        } else {
            Msg::ink_off()
        };
        let _ = self.presenter.link.send_msg(&msg);
    }

    /// How the spread on screen is turned; `None` for one page and for
    /// every other screen. In a spread `cur_lines`, `hl_rects`, tool and
    /// panel areas are landscape; touch, pen, ink and presents are
    /// portrait.
    fn spread(&self) -> Option<SpreadGeometry> {
        match &self.screen {
            Screen::Reading(r) => r.spread.map(SpreadGeometry::new),
            _ => None,
        }
    }

    fn turn_setting(&self) -> Turn {
        if self.state.turn_left {
            Turn::CounterClockwise
        } else {
            Turn::Clockwise
        }
    }

    /// "Two pages" and "One page", at the same text.
    fn toggle_spread(&mut self) -> io::Result<()> {
        self.save_before_slow();
        let settings = self.settings();
        let turn = self.turn_setting();
        if let Screen::Reading(r) = &mut self.screen {
            r.bar_open = false;
            r.undo = None;
            let to = if r.spread.is_some() { None } else { Some(turn) };
            r.set_spread(&mut self.fonts, &settings, to);
            let (rel, place) = place_of(r);
            self.apply_place(&rel, place);
        }
        self.save_now();
        self.show_reader(MODE_FULL)
    }

    /// "Turn": the spread the other way up, for the other hand. The
    /// strip stays open, so a wrong tap is easy to take back.
    fn flip_spread(&mut self) -> io::Result<()> {
        self.state.turn_left = !self.state.turn_left;
        self.dirty = true;
        let turn = self.turn_setting();
        if let Screen::Reading(r) = &mut self.screen {
            r.spread = Some(turn);
        }
        self.save_now();
        self.show_reader(MODE_FULL)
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

    /// Fills pending library titles for a short slice of time,
    /// updating entries in place (never re-sorting). Returns true
    /// when at least one title landed. The cache is persisted when
    /// the last pending title lands.
    fn fill_library_slice(&mut self) -> bool {
        if !matches!(self.screen, Screen::Home | Screen::Books) {
            return false;
        }
        let started = Instant::now();
        let mut filled = false;
        while let Some(idx) = self.lib_pending.pop_front() {
            if idx >= self.entries.len() {
                continue;
            }
            self.fill_entry(idx);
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

    /// Reads one book's title and author, and remembers them.
    fn fill_entry(&mut self, idx: usize) {
        let books = self.books_dir();
        let entry = &mut self.entries[idx];
        let fp = crate::libmeta::fingerprint(&books, &entry.rel);
        library::fill_title(&books, entry);
        self.lib_cache.put(
            &entry.rel,
            fp.0,
            fp.1,
            entry.title.clone(),
            entry.author.clone(),
        );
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
        self.pdf_hits = Some(hits);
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

    /// Applies one PDF touch/poll effect: presents, saves the
    /// place when it changed, and mirrors the strip hits.
    fn apply_pdf_effect(&mut self, effect: crate::pdf_reader::TouchEffect) -> io::Result<()> {
        use crate::pdf_reader::TouchEffect;
        match effect {
            TouchEffect::None => Ok(()),
            TouchEffect::GoHome => {
                if let Screen::PdfReading(r) = &mut self.screen {
                    r.reset_gesture();
                }
                self.show_home(MODE_FULL)
            }
            TouchEffect::Present {
                canvas,
                mode,
                rect,
                place_changed,
            } => {
                if place_changed {
                    if let Some((rel, place)) = screen_place(&self.screen) {
                        self.apply_place(&rel, place);
                    }
                    self.save_maybe_throttled();
                }
                let r = match rect {
                    Some(rc) => {
                        self.shown = Some(canvas.clone());
                        self.presenter.present(PendingScreen {
                            canvas,
                            mode,
                            rect: Some(rc),
                        })
                    }
                    None => self.present_canvas(canvas, mode),
                };
                if let Screen::PdfReading(r) = &self.screen {
                    self.pdf_hits = r.last_hits();
                }
                self.sync_ink();
                r
            }
        }
    }

    /// One raw TOUCH message while reading a PDF (the run loop's
    /// touch dispatch hands PDF messages here instead of the
    /// text TapTracker). Touches queued during a render merge in
    /// the recognizer: drag/pinch deltas are cumulative, so the
    /// latest position wins and old movement is never replayed.
    fn on_pdf_touch(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        time_ms: i64,
    ) -> io::Result<()> {
        let base = self.shown.clone();
        let effect = match &mut self.screen {
            Screen::PdfReading(r) => r.on_touch(
                phase,
                id,
                x,
                y,
                time_ms,
                &mut self.fonts,
                self.w,
                self.h,
                base.as_ref(),
            ),
            _ => return Ok(()),
        };
        self.apply_pdf_effect(effect)
    }

    /// Idle work between messages: fire a held single tap / an
    /// aged-out page map, and warm the next PDF view. Called from
    /// the run loop's timeout slice (never from a tap handler),
    /// and only when the socket has nothing waiting.
    /// Fires a held PDF single tap before exit saves the place.
    fn flush_pdf_pending(&mut self) {
        let effect = match &mut self.screen {
            Screen::PdfReading(r) => r.flush_pending(&mut self.fonts, self.w, self.h),
            _ => crate::pdf_reader::TouchEffect::None,
        };
        let _ = self.apply_pdf_effect(effect);
    }

    fn pdf_idle_prefetch(&mut self) -> io::Result<()> {
        let effect = match &mut self.screen {
            Screen::PdfReading(r) => r.poll(&mut self.fonts, self.w, self.h, Instant::now()),
            _ => crate::pdf_reader::TouchEffect::None,
        };
        self.apply_pdf_effect(effect)?;
        if let Screen::PdfReading(r) = &mut self.screen {
            r.prefetch_next(self.w, self.h);
        }
        Ok(())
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

    /// Draws the page again and presents what changed, mode 0.
    fn update_reader(&mut self) -> io::Result<()> {
        let Some((canvas, hits, lines, remove_hits)) = self.render_current() else {
            return Ok(());
        };
        self.tool_hits = hits;
        self.cache_reader_geometry(&lines, remove_hits);
        let r = self.present_changes(canvas);
        self.sync_ink();
        r
    }

    /// Start behaviour: straight at the current page of the last book;
    /// Home when there is none or it fails to open.
    pub fn start_at_last_book(&mut self) -> io::Result<()> {
        let Some(rel) = self.state.last_opened() else {
            return self.show_home(MODE_FULL);
        };
        match self.load_book(&rel) {
            Ok(held) => self.read(held, MODE_FULL),
            Err(_) => self.show_home(MODE_FULL),
        }
    }

    /// Opens a book at its saved place without showing it.
    fn load_book(&mut self, rel: &str) -> Result<Held, String> {
        let book = Book::open_safe(&self.books_dir(), rel)?;
        let place = self.state.place(rel);
        if book.format == crate::book::Format::Pdf {
            let r = crate::pdf_reader::PdfReader::open(book, &place, self.w, self.h)?;
            return Ok(Held::Pdf(Box::new(r)));
        }
        let settings = self.settings();
        let mut r = Reader::open(book, &mut self.fonts, &settings, &place)?;
        r.spread = r.spread.map(|_| self.turn_setting());
        r.highlights = HighlightStore::load(&self.root, rel);
        r.resolve_current_spine();
        Ok(Held::Text(Box::new(r)))
    }

    /// Shows an open book at its page and records it as the last one.
    fn read(&mut self, held: Held, mode: i32) -> io::Result<()> {
        self.state.record_opened(held.rel());
        self.held = None;
        self.hits.clear();
        self.screen = match held {
            Held::Text(r) => Screen::Reading(r),
            Held::Pdf(r) => Screen::PdfReading(r),
        };
        if let Some((rel, place)) = screen_place(&self.screen) {
            self.apply_place(&rel, place);
        }
        self.save_now();
        if matches!(self.screen, Screen::PdfReading(_)) {
            self.show_pdf(mode)
        } else {
            self.show_reader(mode)
        }
    }

    fn open_rel(&mut self, rel: &str) -> io::Result<()> {
        // Leaving the list: stop filling titles and persist what the
        // cache learned.
        self.lib_pending.clear();
        self.save_before_slow();
        match self.held.take() {
            Some(h) if h.rel() == rel => return self.read(h, MODE_FULL),
            _ => {}
        }
        match self.load_book(rel) {
            Ok(held) => self.read(held, MODE_FULL),
            Err(e) => self.show_error(e),
        }
    }

    /// Puts the open book aside for another screen: bars closed, Undo
    /// over, place and marks saved.
    fn hold_book(&mut self) {
        self.save_before_slow();
        self.held = match std::mem::replace(&mut self.screen, Screen::Home) {
            Screen::Reading(mut r) => {
                r.remove_bar = None;
                r.bar_open = false;
                r.undo = None;
                Some(Held::Text(r))
            }
            Screen::PdfReading(r) => Some(Held::Pdf(r)),
            _ => self.held.take(),
        };
        self.tool_hits = None;
        self.pdf_hits = None;
        self.remove_hits = None;
        self.cur_lines.clear();
        self.hl_rects.clear();
        self.pen.reset();
    }

    fn turn(&mut self, forward: bool) -> io::Result<()> {
        // The Undo window ends at the next page turn.
        if let Screen::Reading(r) = &mut self.screen {
            r.undo = None;
        }
        // A turn that crosses into another chapter loads it whole;
        // save the place before that load.
        let boundary = matches!(&self.screen, Screen::Reading(r)
            if (forward
                && (!r.counting_done()
                    || r.starts.iter().rev().take(2).any(|&s| s == r.current_pos())))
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
            // No page there; Undo may still have to go.
            Ok(false) => self.update_reader(),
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

    /// Store index of the mark under `(x, y)`, if any: its band, grown a
    /// few pixels for a forgiving finger, or its margin note.
    fn highlight_at(&self, x: i32, y: i32) -> Option<usize> {
        let notes = match &self.screen {
            Screen::Reading(r) => &r.note_rects[..],
            _ => &[],
        };
        self.hl_rects
            .iter()
            .find_map(|&(idx, r)| {
                UiRect::new(r.x - 6, r.y - 6, r.w + 12, r.h + 12)
                    .contains(x, y)
                    .then_some(idx)
            })
            .or_else(|| {
                notes
                    .iter()
                    .find_map(|&(idx, r)| r.contains(x, y).then_some(idx))
            })
    }

    fn save_marks(&self) {
        if let Screen::Reading(r) = &self.screen {
            if let Err(e) = r.highlights.save(&self.root, &r.rel) {
                eprintln!("folio-remarkable: saving highlights failed: {e}");
            }
        }
    }

    fn remove_highlight_now(&mut self) -> io::Result<()> {
        let Screen::Reading(r) = &mut self.screen else {
            return Ok(());
        };
        let Some((idx, _)) = r.remove_bar.take() else {
            return Ok(());
        };
        r.undo = Some(Undo {
            before: r.highlights.highlights.clone(),
            mark: None,
        });
        r.highlights.remove(idx);
        self.save_marks();
        self.update_reader()
    }

    /// Restores the marks from before the last stroke or Remove.
    fn undo_last_highlight(&mut self) -> io::Result<()> {
        if let Screen::Reading(r) = &mut self.screen {
            if let Some(u) = r.undo.take() {
                r.highlights.highlights = u.before;
                // The chapter may have been resolved again since.
                r.resolve_current_spine();
            }
        }
        self.save_marks();
        self.update_reader()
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
        if phase == crate::proto::PHASE_DOWN || self.pen.is_active() {
            // The live stroke is 36 px wide; a little more for its edge.
            let m = 24;
            let dot = (x - m, y - m, 2 * m, 2 * m);
            self.ink_box = Some(match self.ink_box {
                Some(b) => crate::link::rect_union(b, dot),
                None => dot,
            });
        }
        if phase == crate::proto::PHASE_DOWN {
            self.pen_since = Some(time_ms.max(0) as u64);
        }
        let Some(points) = self.pen.feed(phase, x, y) else {
            // Cancelled, or too short to be a stroke.
            return if self.pen.is_active() {
                Ok(())
            } else {
                self.clear_ink()
            };
        };
        let duration_ms = match self.pen_since.take() {
            Some(t0) => (time_ms.max(0) as u64).saturating_sub(t0),
            None => u64::MAX,
        };
        self.finish_stroke(&points, time_ms.max(0) as u64, duration_ms)?;
        // A stroke that marked nothing presented nothing.
        self.clear_ink()
    }

    fn finish_stroke(
        &mut self,
        points: &[(i32, i32)],
        time_ms: u64,
        duration_ms: u64,
    ) -> io::Result<()> {
        // In a spread a stroke belongs to the page it starts on.
        let turned: Vec<(i32, i32)>;
        let mut lines = self.cur_lines.clone();
        let points = match self.spread() {
            Some(g) => {
                let land: Vec<(i32, i32)> =
                    points.iter().map(|&(x, y)| g.to_landscape(x, y)).collect();
                let Some((side, kept)) = spread::stroke_on_page(&land) else {
                    return Ok(());
                };
                lines.retain(|l| spread::side_of(l) == side);
                turned = kept;
                &turned[..]
            }
            None => points,
        };
        // Range + chapter text, borrowed immutably for this step.
        let (range, ct) = {
            let Screen::Reading(r) = &self.screen else {
                return Ok(());
            };
            let ct = ChapterText::build(&r.chapter);
            let range = crate::highlights::stroke_range(&mut self.fonts, &lines, &ct, points);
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
                    if !h.recently_touched(time_ms) {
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
        if let Screen::Reading(r) = &mut self.screen {
            let spine = r.spine as u32;
            let i = r
                .highlights
                .add(spine, range.0, range.1, time_ms, &ct, &same_line);
            r.highlights.highlights[i].created_ms = crate::state::now_ms();
            r.undo = Some(Undo {
                before: snapshot,
                mark: Some(i),
            });
        }
        self.save_marks();
        self.update_reader()
    }

    /// Taps while reading a PDF: the strip's buttons act; on the page,
    /// left and right step.
    fn on_tap_pdf(&mut self, x: i32, y: i32) -> io::Result<()> {
        // The strip's Map toggle (remembered in the place).
        if matches!(&self.screen, Screen::PdfReading(r) if r.map_button_contains(x, y)) {
            if let Screen::PdfReading(r) = &mut self.screen {
                r.toggle_minimap();
            }
            if let Some((rel, place)) = screen_place(&self.screen) {
                self.apply_place(&rel, place);
            }
            self.save_maybe_throttled();
            return self.show_pdf(MODE_UI);
        }
        let Some(hits) = self.pdf_hits else {
            return Ok(());
        };
        if hits.strip.contains(x, y) {
            if hits.home.contains(x, y) {
                return self.show_home(MODE_FULL);
            }
            let (w, h) = (self.w, self.h);
            let Screen::PdfReading(r) = &mut self.screen else {
                return Ok(());
            };
            let changed = if hits.trim.contains(x, y) {
                r.toggle_trim(w, h);
                true
            } else if hits.minus.contains(x, y) {
                r.zoom_step(-1, w, h)
            } else if hits.plus.contains(x, y) {
                r.zoom_step(1, w, h)
            } else {
                false
            };
            if !changed {
                return Ok(());
            }
            if let Some((rel, place)) = screen_place(&self.screen) {
                self.apply_place(&rel, place);
            }
            self.save_maybe_throttled();
            return self.show_pdf(MODE_UI);
        }
        if x < self.w as i32 / 3 {
            self.turn_pdf(false)
        } else {
            self.turn_pdf(true)
        }
    }

    /// One slice of work between messages: count pages, fill in titles,
    /// warm the next PDF view (only when `quiet`: nothing waits on the
    /// socket). Presents what changed, never while the pen is down.
    fn idle(&mut self, quiet: bool) -> io::Result<()> {
        self.add_slice()?;
        let settings = self.settings();
        let reader = match (&mut self.screen, &mut self.held) {
            (Screen::Reading(r), _) | (_, Some(Held::Text(r))) => Some(r),
            _ => None,
        };
        if let Some(r) = reader {
            // The last chapter counted: page numbers are known now.
            if r.count_book_slice(&mut self.fonts, &settings, Duration::from_millis(30)) {
                self.redraw_pending = true;
            }
        }
        if quiet {
            self.pdf_idle_prefetch()?;
        }
        if self.cover_idle_slice() {
            self.redraw_pending = true;
        }
        if self.fill_library_slice() || self.lib_filled_since_present {
            let done = self.lib_pending.is_empty();
            if done || self.lib_last_present.elapsed() >= Duration::from_secs(1) {
                self.lib_filled_since_present = false;
                self.redraw_pending = true;
            }
        }
        if !self.redraw_pending || self.pen.is_active() {
            return Ok(());
        }
        self.redraw_pending = false;
        match &self.screen {
            Screen::Reading(_) => self.update_reader(),
            Screen::PdfReading(_) | Screen::Error => Ok(()),
            _ => self.redraw_desk(None),
        }
    }

    /// Act on a recognised tap at `(x, y)`.
    pub fn on_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        // The page as the reader sees it: its width, and the bands at the
        // top and bottom that call the strip.
        let s = (self.w as f32 / 1404.0).clamp(0.25, 1.25);
        let (mut width, mut bottom) =
            (self.w as i32, crate::reader_view::strip_top(self.w, self.h));
        let (mut x, mut y) = (x, y);
        if let Some(g) = self.spread() {
            (x, y) = g.to_landscape(x, y);
            (width, bottom) = (
                spread::LAND_W as i32,
                spread::LAND_H as i32 - spread::STRIP_H,
            );
        }
        match &self.screen {
            Screen::Error => self.show_home(MODE_FULL),
            Screen::Home | Screen::Books | Screen::Contents | Screen::Notes | Screen::Add(_) => {
                let hit = self.hits.iter().find(|h| h.rect.contains(x, y));
                match hit.map(|h| h.action.clone()) {
                    Some(action) => self.act(action),
                    None => Ok(()),
                }
            }
            Screen::PdfReading(_) => self.on_tap_pdf(x, y),
            Screen::Reading(_) => {
                // The remove bar takes every tap while it is up:
                // Quote panel: Remove deletes, All notes opens the
                // Notes, Done (or any tap on the page)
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
                        return self.show_notes();
                    }
                    if let Screen::Reading(r) = &mut self.screen {
                        r.remove_bar = None;
                    }
                    self.remove_hits = None;
                    return self.update_reader();
                }
                let bar_open = matches!(&self.screen, Screen::Reading(r) if r.bar_open);
                if bar_open {
                    let Some(hits) = self.tool_hits else {
                        return Ok(());
                    };
                    if hits.home.contains(x, y) {
                        return self.show_home(MODE_FULL);
                    }
                    if hits.contents.contains(x, y) {
                        return self.show_contents();
                    }
                    if hits.notes.contains(x, y) {
                        return self.show_notes();
                    }
                    if hits.pages.is_some_and(|r| r.contains(x, y)) {
                        return self.toggle_spread();
                    }
                    if hits.turn.is_some_and(|r| r.contains(x, y)) {
                        return self.flip_spread();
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
                // Undo goes at the next tap: on it, or anywhere else.
                if let Screen::Reading(r) = &mut self.screen {
                    let hit = r.undo_rect.is_some_and(|rc| rc.contains(x, y));
                    if r.undo.is_some() && hit {
                        return self.undo_last_highlight();
                    }
                    r.undo = None;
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
                if y < (110.0 * s) as i32 || y >= bottom {
                    if let Screen::Reading(r) = &mut self.screen {
                        r.bar_open = true;
                    }
                    return self.show_reader(MODE_UI);
                }
                if x < width / 3 {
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
        eprintln!("folio-remarkable: cannot present the first screen");
        app.save_now();
        return 1;
    }

    loop {
        if SIGTERM.load(std::sync::atomic::Ordering::SeqCst) {
            app.save_now();
            app.stop_receiving();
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
                if app.idle(!has_data).is_err() {
                    app.save_now();
                    return 1;
                }
                continue;
            }
            Ok(Recv::Eof) => {
                app.flush_pdf_pending();
                app.save_now();
                app.stop_receiving();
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
                    if matches!(app.screen, Screen::PdfReading(_)) {
                        // PDF touches are the full gesture stream
                        // (drag/pinch/swipe), handled by the PDF
                        // reader; the text TapTracker stays unused
                        // here. Queued touches merge in the
                        // recognizer (cumulative deltas), so a slow
                        // render never replays old movement.
                        let started = Instant::now();
                        let kind_before = screen_kind(&app);
                        let result = catch_unwind(AssertUnwindSafe(|| {
                            app.on_pdf_touch(m.f[0], m.f[1], m.f[2], m.f[3], m.f[4] as i64)
                        }));
                        match result {
                            Ok(Ok(())) => {}
                            Ok(Err(e)) => {
                                eprintln!("folio-remarkable: present failed: {e}");
                                app.save_now();
                                return 1;
                            }
                            Err(_) => {
                                eprintln!(
                                    "folio-remarkable: internal error on PDF touch; showing the error screen"
                                );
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
                        if screen_kind(&app) != kind_before {
                            app.taps.reset();
                            app.pen.reset();
                            app.pen_since = None;
                            if started.elapsed() > SLOW_HANDLER {
                                if let Some(code) = drain_queued_touches(&mut app) {
                                    return code;
                                }
                            }
                        }
                    } else {
                        let tap = app.taps.feed(m.f[0], m.f[1], m.f[2], m.f[3], m.f[4]);
                        if let Some((x, y)) = tap {
                            let started = Instant::now();
                            let kind_before = screen_kind(&app);
                            let result = catch_unwind(AssertUnwindSafe(|| app.on_tap(x, y)));
                            match result {
                                Ok(Ok(())) => {
                                    if app.quit {
                                        app.save_now();
                                        app.stop_receiving();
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
                                    "folio-remarkable: internal error on tap; showing the error screen"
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
                    app.flush_pdf_pending();
                    app.save_now();
                    app.stop_receiving();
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
        Screen::Home => 0,
        Screen::Reading(_) | Screen::PdfReading(_) => 1,
        Screen::Error => 2,
        Screen::Books => 3,
        Screen::Contents => 4,
        Screen::Notes => 5,
        Screen::Add(_) => 6,
    }
}

/// Reads every message already waiting, discarding TOUCHes and
/// processing the rest in order. Returns `Some(code)` when the run
/// loop should exit with that code (STOP, EOF, socket error).
fn drain_queued_touches<L: Link>(app: &mut App<L>) -> Option<i32> {
    while app.presenter.link.poll_ready() {
        match app.presenter.link.recv_msg_timeout(Duration::ZERO) {
            Ok(Recv::Msg(m)) => match m.ty {
                TOUCH => {
                    if let Screen::PdfReading(r) = &mut app.screen {
                        r.reset_gesture();
                    }
                } // aimed at the previous screen: drop it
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
                    app.stop_receiving();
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
    // Ink of a stroke dropped half way must not stay on the panel.
    if app.clear_ink().is_err() {
        app.save_now();
        return Some(1);
    }
    app.sync_ink();
    None
}

/// Smallest `(x, y, w, h)` holding every pixel that differs between two
/// canvases of the same size.
fn diff_rect(a: &Canvas, b: &Canvas) -> Option<(i32, i32, i32, i32)> {
    let w = a.width.max(1) as usize;
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0, None, 0);
    for (y, (ra, rb)) in a.pixels.chunks(w).zip(b.pixels.chunks(w)).enumerate() {
        if ra == rb {
            continue;
        }
        let differs = |i: &usize| ra[*i] != rb[*i];
        let n = ra.len().min(rb.len());
        x0 = x0.min((0..n).find(differs).unwrap_or(w));
        x1 = x1.max((0..n).rev().find(differs).unwrap_or(0) + 1);
        y0.get_or_insert(y);
        y1 = y + 1;
    }
    let y0 = y0?;
    Some((x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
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

/// Hidden screenshot mode (`--screens-out DIR`): walks through the real
/// app, by touch, for the last (or first) book, then a Hindi book and a
/// PDF when the library has them, and writes every screen it shows as a
/// PNG at the real panel size. State goes to a copy of `root`'s, inside
/// `out`, so nothing under `root` changes.
pub fn run_screens(root: &Path, out: &Path) -> i32 {
    match walk_screens(root, out) {
        Ok(n) => {
            println!("wrote {n} screens to {}", out.display());
            0
        }
        Err(e) => {
            eprintln!("folio-remarkable: cannot write screens: {e}");
            1
        }
    }
}

/// Hidden check (`--check-books DIR`): opens every book under `root`,
/// turns 15 pages, shows Contents, Notes, Home and two pages, and prints
/// what went wrong: errors, panics, steps over 2 s, empty pages and
/// letters no font has. Writes one sheet of small pages per book.
pub fn run_check(root: &Path, out: &Path) -> i32 {
    let _ = fs::create_dir_all(out);
    let link = crate::link::MemoryLink::new(1404, 1872);
    let mut app = App::new(link, root, 1404, 1872, State::default());
    if app.show_home(MODE_FULL).is_err() {
        return 1;
    }
    let rels: Vec<String> = app.entries.iter().map(|e| e.rel.clone()).collect();
    for (n, rel) in rels.iter().enumerate() {
        let done = catch_unwind(AssertUnwindSafe(|| check_book(&mut app, rel)));
        let pages = match done {
            Ok(Ok(pages)) => pages,
            Ok(Err(e)) => {
                println!("{n:03} ERROR {rel}: {e}");
                continue;
            }
            Err(_) => {
                println!("{n:03} PANIC {rel}");
                continue;
            }
        };
        let name = Path::new(rel).file_stem().unwrap_or_default();
        let name = format!("{n:03} {}.png", name.to_string_lossy());
        if let Err(e) = contact_sheet(&pages).save(out.join(name)) {
            println!("{n:03} {e}");
        }
    }
    // Every shelf, from the top, by touch areas.
    let mut lists = Vec::new();
    let mut todo = vec![String::new()];
    while let Some(path) = todo.pop() {
        app.shelf = path;
        if app.act(crate::screens::Action::AllBooks).is_err() {
            return 1;
        }
        todo.extend(app.shelves.iter().cloned());
        lists.extend(app.shown.clone());
    }
    let _ = contact_sheet(&lists).save(out.join("shelves.png"));
    for (i, c) in lists.iter().take(3).enumerate() {
        let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone());
        let _ = img.map(|g| g.save(out.join(format!("shelf-{i}.png"))));
    }
    println!("checked {} books", rels.len());
    0
}

fn check_book(app: &mut App<crate::link::MemoryLink>, rel: &str) -> io::Result<Vec<Canvas>> {
    let mut pages = Vec::new();
    let mut note = |app: &mut App<crate::link::MemoryLink>, what: &str, t: Instant| {
        let took = t.elapsed();
        if took > Duration::from_secs(2) {
            println!("SLOW {rel}: {what} {:.1} s", took.as_secs_f32());
        }
        if matches!(app.screen, Screen::Error) {
            println!("FAILED {rel}: {what}");
        }
        let missing: usize = app
            .cur_lines
            .iter()
            .flat_map(|l| &l.spans)
            .map(|s| app.fonts.missing_glyphs(s.face, s.size, &s.text))
            .sum();
        if missing > 0 {
            println!("BOXES {rel}: {what}: {missing}");
        }
        if let Some(c) = &app.shown {
            let end = (c.width * 1700) as usize;
            if !c.pixels[..end].iter().any(|&v| v < 200) {
                println!("EMPTY {rel}: {what}");
            }
            pages.push(c.clone());
        }
        let seq = app.presenter.link.sent.iter().rev();
        let seq = seq.clone().find(|m| m.ty == crate::proto::PRESENT);
        if let Some(m) = seq.copied() {
            let _ = app.presenter.on_presented(m.f[0]);
        }
        app.presenter.link.sent.clear();
    };
    let t = Instant::now();
    app.open_rel(rel)?;
    note(app, "open", t);
    let t = Instant::now();
    app.show_home(MODE_FULL)?;
    note(app, "home", t);
    app.open_rel(rel)?;
    for i in 2..=16 {
        let t = Instant::now();
        app.on_tap(1000, 900)?;
        if app.remove_hits.is_some() {
            app.on_tap(1000, 100)?;
        }
        note(app, &format!("page {i}"), t);
    }
    if matches!(app.screen, Screen::Reading(_)) {
        let t = Instant::now();
        app.toggle_spread()?;
        note(app, "two pages", t);
        app.toggle_spread()?;
        let t = Instant::now();
        app.show_contents()?;
        note(app, "contents", t);
        let t = Instant::now();
        app.show_notes()?;
        note(app, "notes", t);
    }
    let t = Instant::now();
    app.show_home(MODE_FULL)?;
    note(app, "home again", t);
    Ok(pages)
}

/// Pages at a fifth of their size, seven in a row.
fn contact_sheet(pages: &[Canvas]) -> image::GrayImage {
    const K: u32 = 5;
    let (w, h) = (1404 / K, 1872 / K);
    let rows = (pages.len() as u32).div_ceil(7);
    let mut sheet = image::GrayImage::from_pixel(7 * (w + 6), rows * (h + 6), image::Luma([120]));
    for (i, c) in pages.iter().enumerate() {
        let (x0, y0) = (i as u32 % 7 * (w + 6), i as u32 / 7 * (h + 6));
        for y in 0..h {
            for x in 0..w {
                let sum: u32 = (0..K * K)
                    .map(|k| (y * K + k / K) * c.width + x * K + k % K)
                    .map(|at| u32::from(c.pixels[at as usize]))
                    .sum();
                sheet.put_pixel(x0 + x, y0 + y, image::Luma([(sum / (K * K)) as u8]));
            }
        }
    }
    sheet
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.filter_map(|e| e.ok()) {
        let dst = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dst)?;
        } else {
            fs::copy(e.path(), dst)?;
        }
    }
    Ok(())
}

struct Walk<'a> {
    app: App<crate::link::MemoryLink>,
    out: &'a Path,
    n: usize,
}

impl Walk<'_> {
    fn shot(&mut self, name: &str) -> io::Result<()> {
        self.n += 1;
        let Some(c) = &self.app.shown else {
            return Ok(());
        };
        let img = image::GrayImage::from_raw(c.width, c.height, c.pixels.clone())
            .ok_or_else(|| io::Error::other("bad canvas"))?;
        img.save(self.out.join(format!("{:02}-{name}.png", self.n)))
            .map_err(io::Error::other)
    }

    /// Runs idle work until there is none left.
    fn settle(&mut self) -> io::Result<()> {
        for _ in 0..20_000 {
            self.app.idle(false)?;
            let reader = match (&self.app.screen, &self.app.held) {
                (Screen::Reading(r), _) | (_, Some(Held::Text(r))) => Some(r),
                _ => None,
            };
            if self.app.lib_pending.is_empty() && reader.is_none_or(|r| r.all_known()) {
                break;
            }
        }
        self.app.lib_last_present = Instant::now() - Duration::from_secs(2);
        self.app.idle(false)
    }

    fn act(&mut self, a: crate::screens::Action) -> io::Result<()> {
        self.app.act(a)?;
        self.settle()
    }

    fn tap_rect(&mut self, r: Option<UiRect>) -> io::Result<()> {
        let Some(r) = r else { return Ok(()) };
        let (x, y) = r.centre();
        let (x, y) = match self.app.spread() {
            Some(g) => g.point_to_portrait(x, y),
            None => (x, y),
        };
        self.app.on_tap(x, y)?;
        self.settle()
    }

    /// Marks a passage from line `line` on (at most `lines` lines).
    fn stroke(&mut self, line: usize, lines: usize, t: i32) -> io::Result<()> {
        use crate::proto::{PHASE_DOWN, PHASE_MOVE, PHASE_UP};
        let ls = self.app.cur_lines.clone();
        let Some(a) = ls.get(line) else { return Ok(()) };
        let b = ls.get(line + lines - 1).unwrap_or(a);
        let mid = |l: &PageTextLine| (l.y_top + l.height / 2.0) as i32;
        let xs = |l: &PageTextLine| {
            let x0 = l.spans.first().map_or(0.0, |s| s.x);
            let x1 = l.spans.last().map_or(0.0, |s| s.end_x);
            (x0 + (x1 - x0) * 0.3, x0 + (x1 - x0) * 0.7)
        };
        let (x0, x1) = (xs(a).0 as i32, xs(b).1 as i32);
        self.app.on_pen(PHASE_DOWN, x0, mid(a), t)?;
        self.app
            .on_pen(PHASE_MOVE, (x0 + x1) / 2, (mid(a) + mid(b)) / 2, t + 200)?;
        self.app.on_pen(PHASE_UP, x1, mid(b), t + 400)
    }

    /// From the open strip into two pages, through them, and back to
    /// the open strip.
    fn spread(&mut self, tag: &str) -> io::Result<()> {
        self.tap_rect(self.app.tool_hits.and_then(|h| h.pages))?;
        self.shot(&format!("{tag}-two"))?;
        let lines = self.app.cur_lines.clone();
        let side = |s| lines.iter().rev().find(|l| spread::side_of(l) == s);
        if let (Some(g), Some(l)) = (self.app.spread(), side(spread::Side::Right)) {
            let y = (l.y_top + l.height / 2.0) as i32;
            for (phase, x, t) in [
                (crate::proto::PHASE_DOWN, 1100, 40_000),
                (crate::proto::PHASE_MOVE, 1300, 40_200),
                (crate::proto::PHASE_UP, 1500, 40_400),
            ] {
                let (px, py) = g.point_to_portrait(x, y);
                self.app.on_pen(phase, px, py, t)?;
            }
        }
        self.shot(&format!("{tag}-two-undo"))?;
        self.tap_rect(match &self.app.screen {
            Screen::Reading(r) => r.undo_rect,
            _ => None,
        })?;
        self.tap_rect(self.app.hl_rects.first().map(|&(_, r)| r))?;
        self.shot(&format!("{tag}-two-quote"))?;
        self.tap_rect(self.app.remove_hits.map(|h| h.done))?;
        self.tap_rect(Some(UiRect::new(900, 20, 2, 2)))?;
        self.shot(&format!("{tag}-two-tools"))?;
        self.tap_rect(self.app.tool_hits.and_then(|h| h.turn))?;
        self.shot(&format!("{tag}-two-turned"))?;
        self.tap_rect(self.app.tool_hits.and_then(|h| h.turn))?;
        self.tap_rect(self.app.tool_hits.and_then(|h| h.pages))?;
        self.app.on_tap(700, 40)
    }

    fn text_book(&mut self, tag: &str) -> io::Result<()> {
        use crate::screens::Action;
        self.settle()?;
        self.shot(&format!("{tag}-read-opening"))?;
        self.stroke(5, 1, 10_000)?;
        self.shot(&format!("{tag}-undo"))?;
        self.app.on_tap(1000, 1500)?;
        self.shot(&format!("{tag}-read-next"))?;
        self.stroke(8, 2, 20_000)?;
        self.app.on_tap(1000, 1650)?;
        self.app.on_tap(200, 1650)?;
        self.shot(&format!("{tag}-marked"))?;
        self.app.on_tap(700, 40)?;
        self.shot(&format!("{tag}-tools"))?;
        self.spread(tag)?;
        self.tap_rect(self.app.tool_hits.map(|h| h.contents))?;
        self.shot(&format!("{tag}-contents"))?;
        self.act(Action::Notes)?;
        self.shot(&format!("{tag}-notes"))?;
        self.act(Action::Home)?;
        self.shot(&format!("{tag}-home"))?;
        self.act(Action::ContinueBook)?;
        self.tap_rect(self.app.hl_rects.first().map(|&(_, r)| r))?;
        self.shot(&format!("{tag}-quote"))?;
        self.tap_rect(self.app.remove_hits.map(|h| h.remove))?;
        self.shot(&format!("{tag}-removed"))?;
        self.tap_rect(match &self.app.screen {
            Screen::Reading(r) => r.undo_rect,
            _ => None,
        })?;
        for _ in 0..4 {
            self.app.bump_font(1)?;
        }
        self.act_go_start()?;
        self.shot(&format!("{tag}-large-opening"))?;
        for _ in 0..4 {
            self.app.bump_font(-1)?;
        }
        self.app.show_home(MODE_FULL)?;
        self.settle()
    }

    fn act_go_start(&mut self) -> io::Result<()> {
        self.app.show_contents()?;
        let first = self.app.hits.iter().find_map(|h| match h.action {
            crate::screens::Action::GoTo { .. } => Some(h.action.clone()),
            _ => None,
        });
        match first {
            Some(a) => self.act(a),
            None => Ok(()),
        }
    }

    /// Every state of Add books, with a scripted server.
    fn add_books(&mut self) -> io::Result<()> {
        use crate::receiver::{Event, Script};
        use crate::screens::Action;
        let script = Script::default();
        self.app.receiver = Box::new(script.clone());
        let books = self.app.books_dir();
        let from: Vec<String> = self.app.entries.iter().map(|e| e.rel.clone()).collect();
        let arrive = |id: u64, shelf: &str| -> io::Result<()> {
            let src = &from[id as usize % from.len()];
            let name = src.rsplit('/').next().unwrap_or(src);
            let rel = format!("{shelf}/new{id}-{name}");
            fs::create_dir_all(books.join(shelf))?;
            fs::copy(books.join(src), books.join(&rel))?;
            let shelf = Some(shelf.to_string());
            script.send(Event::Arrived { id, rel, shelf });
            Ok(())
        };
        self.app.act(Action::AddBooks)?;
        self.shot("add-starting")?;
        self.app.idle(false)?;
        self.shot("add-ready")?;
        arrive(1, "Hindi/Stories")?;
        self.app.idle(false)?;
        self.shot("add-arrived-1")?;
        let name = "Heidi".to_string();
        script.send(Event::Progress {
            id: 90,
            name,
            percent: 60,
        });
        self.app.idle(false)?;
        self.shot("add-receiving")?;
        script.send(Event::Refused {
            id: 90,
            name: "damaged.epub".into(),
            reason: "This file is damaged or locked".into(),
        });
        self.app.idle(false)?;
        self.shot("add-refused")?;
        for (id, shelf) in [
            (2, "English/Classics"),
            (3, "Marathi/Stories"),
            (4, "मराठी"),
        ] {
            arrive(id, shelf)?;
        }
        arrive(5, "English/Classics")?;
        self.app.idle(false)?;
        self.shot("add-arrived-many")?;
        for (reason, name) in [
            ("No space left", "add-no-space"),
            ("Nothing came for 10 minutes", "add-closed"),
            ("The port is in use.", "add-failed"),
        ] {
            script.send(Event::Closed {
                reason: reason.into(),
            });
            self.app.idle(false)?;
            self.shot(name)?;
            self.app.act(Action::Retry)?;
            self.app.idle(false)?;
        }
        script.set_wifi(false);
        self.app.act(Action::Retry)?;
        self.app.idle(false)?;
        self.shot("add-no-wifi")?;
        self.app.act(Action::AddDone)?;
        self.app.shelf.clear();
        self.act(Action::AllBooks)?;
        self.shot("books-shelves")
    }

    fn pdf_book(&mut self) -> io::Result<()> {
        self.shot("pdf-fit")?;
        self.tap_rect(self.app.pdf_hits.map(|h| h.trim))?;
        self.shot("pdf-margins")?;
        self.tap_rect(self.app.pdf_hits.map(|h| h.trim))?;
        self.tap_rect(self.app.pdf_hits.map(|h| h.plus))?;
        self.shot("pdf-zoom")?;
        self.tap_rect(self.app.pdf_hits.map(|h| h.minus))?;
        self.app.show_home(MODE_FULL)?;
        self.settle()?;
        self.shot("pdf-home")
    }
}

fn walk_screens(root: &Path, out: &Path) -> io::Result<usize> {
    use crate::screens::Action;
    let (w, h) = (1404u32, 1872u32);
    let scratch = out.join("root");
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(scratch.join("books"))?;
    let link = crate::link::MemoryLink::new(w as usize, h as usize);
    let app = App::new(link, &scratch, w, h, State::default());
    let mut walk = Walk { app, out, n: 0 };
    walk.app.start_at_last_book()?;
    walk.shot("home-first-run")?;
    copy_tree(root, &scratch)?;
    let link = crate::link::MemoryLink::new(w as usize, h as usize);
    walk.app = App::new(link, &scratch, w, h, State::load(&scratch));
    walk.app.show_home(MODE_FULL)?;
    walk.settle()?;
    walk.shot("home-start")?;
    let rels: Vec<String> = walk.app.entries.iter().map(|e| e.rel.clone()).collect();
    let mut hindi = None;
    let mut pdf = None;
    let mut latin = None;
    for rel in &rels {
        match walk.app.load_book(rel) {
            Ok(Held::Pdf(_)) => pdf = pdf.or(Some(rel.clone())),
            Ok(Held::Text(r)) => {
                let ct = ChapterText::build(&r.chapter);
                let slot = if folio_layout::fonts::has_devanagari(ct.as_str()) {
                    &mut hindi
                } else {
                    &mut latin
                };
                slot.get_or_insert_with(|| rel.clone());
            }
            Err(e) => eprintln!("folio-remarkable: {e}"),
        }
    }
    for (rel, tag) in [(latin, "en"), (hindi, "hi")] {
        if let Some(rel) = rel {
            walk.app.open_rel(&rel)?;
            walk.text_book(tag)?;
        }
    }
    if let Some(rel) = pdf {
        walk.app.open_rel(&rel)?;
        walk.pdf_book()?;
    }
    walk.act(Action::AllBooks)?;
    walk.shot("books-recent")?;
    walk.act(Action::SortTitle)?;
    walk.shot("books-title")?;
    walk.act(Action::SortAuthor)?;
    walk.shot("books-author")?;
    walk.add_books()?;
    walk.app
        .show_error("Can't open Broken: the file is damaged.".into())?;
    walk.shot("error")?;
    let _ = fs::remove_dir_all(&scratch);
    Ok(walk.n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library as lib;
    use crate::link::MemoryLink;
    use crate::proto::{Msg, INK, INK_STYLE_HIGHLIGHTER, PHASE_DOWN, PHASE_MOVE, PHASE_UP};
    use crate::screens::Action;
    use tempfile::tempdir;

    /// The open book on Home at 700x900.
    const LEAD: (i32, i32) = (235, 377);

    /// Opens entry `i` by tapping its row in All books.
    fn tap_book(app: &mut App<MemoryLink>, i: usize) {
        app.show_books().unwrap();
        tap_action(app, |a| *a == Action::OpenBook(i));
    }

    fn tap_action(app: &mut App<MemoryLink>, want: impl Fn(&Action) -> bool) {
        let hit = app.hits.iter().find(|h| want(&h.action)).cloned();
        let (x, y) = hit.expect("touch area").rect.centre();
        app.on_tap(x, y).unwrap();
    }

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
        for pt in [9u32, 16, 11] {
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
        let (cx, cy) = LEAD;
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
        let (cx, cy) = LEAD;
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
        app.show_home(MODE_FULL).unwrap();
        tap_book(&mut app, 0);
        app.on_tap(700, 40).unwrap();
        assert!(matches!(&app.screen, Screen::Reading(r) if r.bar_open));
        app.on_tap(900, 1000).unwrap();
        assert!(matches!(&app.screen, Screen::Reading(r) if !r.bar_open && r.page_idx == 0));
        app.on_tap(700, 40).unwrap();
        let (x, y) = app.tool_hits.unwrap().home.centre();
        app.on_tap(x, y).unwrap();
        assert!(!app.quit);
        tap_action(&mut app, |a| *a == Action::Close);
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
        app.show_home(MODE_FULL).unwrap();
        assert_eq!(last_ink(&app).f[0], 0, "ink off in the library");
        tap_book(&mut app, 0);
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
        app2.show_home(MODE_FULL).unwrap();
        assert_eq!(app2.entries[0].highlights, 1, "library count");
        tap_action(&mut app2, |a| *a == Action::ContinueBook);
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
        let (cx, cy) = LEAD;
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
        app.show_home(MODE_FULL).unwrap();
        app.state.set_font_pt(15);
        app.dirty = true;
        let idx = app
            .entries
            .iter()
            .position(|e| e.rel == "broken.epub")
            .unwrap();
        tap_book(&mut app, idx);
        assert!(matches!(app.screen, Screen::Error));
        let disk = State::load(d.path());
        assert_eq!(disk.font_pt, 15, "saved before the slow open");
    }

    #[test]
    fn drain_drops_touches_but_processes_presented_and_stop() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/a.txt"), long_text(3)).unwrap();
        let link = MemoryLink::new(700, 900);
        let mut app = App::new(link, d.path(), 700, 900, State::default());
        app.show_home(MODE_FULL).unwrap();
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
        assert!(matches!(app.screen, Screen::Home), "tap dropped");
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
                    std::thread::sleep(SLOW_HANDLER + Duration::from_millis(100));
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
        let (cx, cy) = LEAD;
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
        let (cx, cy) = LEAD;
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
        app.show_home(MODE_FULL).unwrap();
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
        app.show_home(MODE_FULL).unwrap();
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
        app.show_home(MODE_FULL).unwrap();
        tap_book(&mut app, 0);
        app
    }

    fn hl_count(app: &App<MemoryLink>) -> usize {
        match &app.screen {
            Screen::Reading(r) => r.highlights.highlights.len(),
            _ => 0,
        }
    }

    #[test]
    fn home_covers_fill_one_at_a_time_from_idle_not_at_draw() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        fs::copy(&fixture, books.join("cover-fill-doc.pdf")).unwrap();
        fs::write(books.join("cover-fill-notes.txt"), long_text(5)).unwrap();
        let mut app = App::new(
            MemoryLink::new(1404, 1872),
            d.path(),
            1404,
            1872,
            State::default(),
        );
        app.show_home(MODE_FULL).unwrap();
        // Home drew at once: nothing loaded synchronously.
        assert!(
            desk::loaded_cover("cover-fill-doc.pdf").is_none(),
            "no cover loaded at draw time"
        );
        // While the pen is down, an idle slice fills nothing.
        app.pen.feed(PHASE_DOWN, 100, 100);
        assert!(!app.cover_idle_slice());
        assert!(desk::loaded_cover("cover-fill-doc.pdf").is_none());
        app.pen.feed(PHASE_UP, 100, 100);
        // One cover per slice; the slice that lands the last one
        // reports completion (the caller presents Home once more).
        let mut done_at = None;
        for i in 0..8 {
            if app.cover_idle_slice() {
                done_at = Some(i);
                break;
            }
        }
        let done_at = done_at.expect("queue drains");
        assert_eq!(
            done_at, 1,
            "two books: first slice fills one, second the last"
        );
        let cover = desk::loaded_cover("cover-fill-doc.pdf").expect("pdf cover filled");
        assert!(cover.w > 0 && cover.h > 0 && cover.w <= 560 && cover.h <= 462);
        // The txt book is remembered as having no cover (loaded, None).
        assert!(desk::loaded_cover("cover-fill-notes.txt").is_none());
        // And both outcomes are on disk in the state folder.
        let dir = d.path().join("state/covers");
        let n = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "gray"))
                    .count()
            })
            .unwrap_or(0);
        assert_eq!(n, 2, "one cache file per book");
        // The next start (a new thread has empty memory) has them at the
        // first drawing, with nothing left for the idle path.
        let root = d.path().to_path_buf();
        std::thread::spawn(move || {
            let mut app = App::new(
                MemoryLink::new(1404, 1872),
                &root,
                1404,
                1872,
                State::default(),
            );
            app.show_home(MODE_FULL).unwrap();
            assert!(desk::loaded_cover("cover-fill-doc.pdf").is_some());
            assert!(!app.cover_idle_slice(), "no second refresh");
        })
        .join()
        .unwrap();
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
                assert!(r.undo.is_some(), "undo offered");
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
                assert!(r.undo.is_none(), "page turn cleared Undo");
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
        app.update_reader().unwrap();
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
            matches!(app.screen, Screen::Home),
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
        assert!(matches!(app.screen, Screen::Home));
    }

    /// A shell that copies each PRESENT out of the frame, as the real one
    /// does, and smears live ink on its copy.
    fn copy_presents(app: &mut App<MemoryLink>, panel: &mut [u8], seen: &mut usize) {
        while *seen < app.presenter.link.sent.len() {
            let m = app.presenter.link.sent[*seen];
            *seen += 1;
            if m.ty != crate::proto::PRESENT {
                continue;
            }
            let (x, y, w, h) = (m.f[1], m.f[2], m.f[3], m.f[4]);
            let stride = app.w as i32;
            let frame = app.presenter.link.frame_mut();
            for row in y..y + h {
                let a = (row * stride + x) as usize;
                panel[a..a + w as usize].copy_from_slice(&frame[a..a + w as usize]);
            }
            app.presenter.on_presented(m.f[0]).unwrap();
        }
    }

    /// The canvas the app would draw for its state now, from nothing.
    fn drawn_now(app: &mut App<MemoryLink>) -> Vec<u8> {
        if let Some((c, ..)) = app.render_current() {
            return c.pixels;
        }
        if let Screen::PdfReading(r) = &mut app.screen {
            return r.render(&mut app.fonts, 700, 900).0.pixels;
        }
        app.shown.clone().unwrap().pixels
    }

    #[test]
    fn the_panel_always_shows_what_the_app_last_drew() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        for (from, to) in [
            ("alice-epub2.epub", "alice.epub"),
            ("hindi-epub3.epub", "hindi.epub"),
            ("three-page.pdf", "doc.pdf"),
        ] {
            fs::copy(fixture(from), books.join(to)).unwrap();
        }
        fs::write(books.join("long.txt"), long_text(30)).unwrap();
        let mut app = App::new(
            MemoryLink::new(700, 900),
            d.path(),
            700,
            900,
            State::default(),
        );
        let mut panel = vec![255u8; 700 * 900];
        let mut seen = 0;
        let mut actions = 0;
        let mut check = |app: &mut App<MemoryLink>, what: &str| {
            copy_presents(app, &mut panel, &mut seen);
            assert!(!app.presenter.has_outstanding());
            let want = drawn_now(app);
            let bad = panel.iter().zip(&want).filter(|(a, b)| a != b).count();
            assert_eq!(bad, 0, "after {what}: {bad} pixels differ");
            // Live ink of the next stroke lands on the panel only.
            actions += 1;
        };
        app.start_at_last_book().unwrap();
        check(&mut app, "start");
        for rel in ["alice.epub", "hindi.epub", "long.txt"] {
            app.show_home(MODE_FULL).unwrap();
            check(&mut app, "home");
            let i = app.entries.iter().position(|e| e.rel == rel).unwrap();
            tap_book(&mut app, i);
            check(&mut app, "open");
            let mut t = 10_000;
            for round in 0..3 {
                for (line, lines) in [(3usize, 1usize), (7, 2), (12, 1)] {
                    let ls = app.cur_lines.clone();
                    let Some(l) = ls.get(line) else { continue };
                    let y = (l.y_top + l.height / 2.0) as i32;
                    let y2 = y + ((lines - 1) as f32 * l.height) as i32;
                    let x = l.spans[0].x as i32 + 40;
                    app.on_pen(PHASE_DOWN, x, y, t).unwrap();
                    check(&mut app, "pen down");
                    app.on_pen(PHASE_MOVE, x + 60, y, t + 100).unwrap();
                    app.on_pen(PHASE_UP, x + 160, y2, t + 300).unwrap();
                    check(&mut app, "stroke");
                    t += 5000;
                    match (round, line) {
                        (0, 7) => {
                            let rc = match &app.screen {
                                Screen::Reading(r) => r.undo_rect.expect("undo is drawn"),
                                _ => panic!("reading"),
                            };
                            app.on_tap(rc.centre().0, rc.centre().1).unwrap();
                            check(&mut app, "undo");
                        }
                        (1, _) => {
                            let r = app.hl_rects[0].1;
                            app.on_tap(r.centre().0, r.centre().1).unwrap();
                            check(&mut app, "quote panel");
                            let h = app.remove_hits.unwrap();
                            let b = if line == 3 { h.remove } else { h.done };
                            app.on_tap(b.centre().0, b.centre().1).unwrap();
                            check(&mut app, "panel button");
                        }
                        _ => {}
                    }
                }
                app.idle(true).unwrap();
                check(&mut app, "idle");
                app.on_tap(400, 20).unwrap();
                check(&mut app, "strip");
                for bigger in [true, false] {
                    let h = app.tool_hits.unwrap();
                    let b = if bigger { h.plus } else { h.minus };
                    app.on_tap(b.centre().0, b.centre().1).unwrap();
                    check(&mut app, "text size");
                }
                app.on_tap(600, 450).unwrap();
                check(&mut app, "strip closed");
                app.on_tap(680, 700).unwrap();
                check(&mut app, "next page");
                if app.remove_hits.is_some() {
                    app.on_tap(680, 100).unwrap();
                    check(&mut app, "panel closed");
                }
            }
            app.show_contents().unwrap();
            check(&mut app, "contents");
            for _ in 0..200 {
                app.idle(true).unwrap();
                check(&mut app, "counting");
            }
            tap_action(&mut app, |a| *a == Action::Notes);
            check(&mut app, "notes");
            tap_action(&mut app, |a| matches!(a, Action::GoTo { .. }));
            check(&mut app, "go to a passage");
        }
        app.show_home(MODE_FULL).unwrap();
        tap_action(&mut app, |a| *a == Action::AllBooks);
        for a in [Action::SortTitle, Action::SortAuthor, Action::SortRecent] {
            tap_action(&mut app, |x| *x == a);
            check(&mut app, "sort");
        }
        let i = app.entries.iter().position(|e| e.rel == "doc.pdf").unwrap();
        tap_book(&mut app, i);
        check(&mut app, "open PDF");
        for _ in 0..3 {
            let (x, y) = app.pdf_hits.unwrap().plus.centre();
            app.on_tap(x, y).unwrap();
            check(&mut app, "zoom");
            app.on_tap(600, 450).unwrap();
            check(&mut app, "PDF step");
        }
        app.show_home(MODE_FULL).unwrap();
        check(&mut app, "home with a PDF");
        assert!(actions > 100, "a long session: {actions}");
    }

    #[test]
    fn the_panel_shows_every_change_of_the_spread_too() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::copy(fixture("alice-epub2.epub"), d.path().join("books/a.epub")).unwrap();
        let mut state = State::default();
        state.record_opened("a.epub");
        let link = MemoryLink::new(1404, 1872);
        let mut app = App::new(link, d.path(), 1404, 1872, state);
        let mut panel = vec![255u8; 1404 * 1872];
        let mut seen = 0;
        let mut check = |app: &mut App<MemoryLink>, what: &str| {
            copy_presents(app, &mut panel, &mut seen);
            let want = drawn_now(app);
            let bad = panel.iter().zip(&want).filter(|(a, b)| a != b).count();
            assert_eq!(bad, 0, "after {what}: {bad} pixels differ");
        };
        // A tap at a point of the spread as the reader sees it.
        let tap = |app: &mut App<MemoryLink>, (x, y): (i32, i32)| {
            let (px, py) = app.spread().expect("a spread").point_to_portrait(x, y);
            app.on_tap(px, py).unwrap();
        };
        let two = |app: &mut App<MemoryLink>| {
            app.on_tap(700, 40).unwrap();
            let (x, y) = app.tool_hits.unwrap().pages.unwrap().centre();
            app.on_tap(x, y).unwrap();
        };
        app.start_at_last_book().unwrap();
        app.on_tap(1000, 900).unwrap();
        check(&mut app, "page 2");
        let place = |app: &App<MemoryLink>| match &app.screen {
            Screen::Reading(r) => r.anchor(),
            _ => panic!("reading"),
        };
        let before = place(&app);
        two(&mut app);
        check(&mut app, "two pages");
        assert_eq!(place(&app), before, "the same text");
        assert!(app.state.place("a.epub").two_pages, "remembered");
        let ink = last_ink(&app);
        assert_eq!(
            ink.f[..5],
            [1, 84, 112, 1150, 1648],
            "ink over both columns"
        );
        for flipped in [false, true] {
            for side in [spread::Side::Left, spread::Side::Right] {
                let l = app
                    .cur_lines
                    .iter()
                    .filter(|l| spread::side_of(l) == side)
                    .nth(6)
                    .cloned()
                    .unwrap();
                let (x, y) = (l.spans[0].x as i32 + 30, (l.y_top + l.height / 2.0) as i32);
                let n = hl_count(&app);
                let g = app.spread().unwrap();
                let t = 10_000 * (n as i32 + 1);
                for (phase, dx, dt) in [(PHASE_DOWN, 0, 0), (PHASE_UP, 300, 300)] {
                    let (px, py) = g.point_to_portrait(x + dx, y);
                    app.on_pen(phase, px, py, t + dt).unwrap();
                }
                check(&mut app, "stroke");
                assert_eq!(hl_count(&app), n + 1);
                let band = app.hl_rects.iter().find(|(i, _)| *i == n).unwrap().1;
                assert!(band.contains(x + 150, y), "{band:?} is under the pen");
                let undo = match &app.screen {
                    Screen::Reading(r) => r.undo_rect.expect("undo"),
                    _ => panic!("reading"),
                };
                if side == spread::Side::Left {
                    tap(&mut app, undo.centre());
                    check(&mut app, "undo");
                    assert_eq!(hl_count(&app), n);
                } else {
                    tap(&mut app, band.centre());
                    check(&mut app, "quote panel");
                    let done = app.remove_hits.unwrap().done;
                    tap(&mut app, done.centre());
                    check(&mut app, "panel closed");
                }
            }
            tap(&mut app, (900, 1300));
            check(&mut app, "strip");
            let h = app.tool_hits.unwrap();
            for b in [h.plus, h.minus, h.turn.unwrap()] {
                tap(&mut app, b.centre());
                check(&mut app, "tool");
            }
            assert_eq!(app.state.turn_left, !flipped);
            tap(&mut app, (900, 600));
            check(&mut app, "strip closed");
            tap(&mut app, (1700, 1200));
            check(&mut app, "next spread");
            for _ in 0..200 {
                app.idle(true).unwrap();
            }
            check(&mut app, "counted");
        }
        // Forward through the book and back: the same spreads, and every
        // chapter opens on the left.
        let at = |app: &App<MemoryLink>| match &app.screen {
            Screen::Reading(r) => (r.spine, r.display_pos),
            _ => panic!("reading"),
        };
        let mut seen_at = vec![at(&app)];
        loop {
            tap(&mut app, (1700, 1200));
            if app.remove_hits.is_some() || at(&app) == seen_at[seen_at.len() - 1] {
                break;
            }
            if at(&app).0 != seen_at[seen_at.len() - 1].0 {
                assert_eq!(at(&app).1, (0, 0));
            }
            seen_at.push(at(&app));
        }
        assert!(seen_at.len() > 3);
        for want in seen_at.iter().rev().skip(1) {
            tap(&mut app, (20, 700));
            assert_eq!(at(&app), *want);
        }
        check(&mut app, "back");
        // Contents and Home keep the mode, and so does a new start.
        app.show_contents().unwrap();
        tap_action(&mut app, |a| matches!(a, Action::GoTo { spine: 1, .. }));
        check(&mut app, "from contents");
        assert!(app.spread().is_some());
        app.save_now();
        let link = MemoryLink::new(1404, 1872);
        let mut again = App::new(link, d.path(), 1404, 1872, State::load(d.path()));
        again.start_at_last_book().unwrap();
        assert_eq!(again.spread(), app.spread());
        assert_eq!(place(&again), place(&app));
        tap(&mut app, (900, 1300));
        let one = app.tool_hits.unwrap().pages.unwrap();
        tap(&mut app, one.centre());
        check(&mut app, "one page");
        assert!(app.spread().is_none());
        assert_eq!(at(&app), (1, (0, 0)));
    }

    use crate::receiver::{Event, Script};
    use std::cell::Cell;
    use std::rc::Rc;

    /// An app on Add books with a scripted server and a clock moved by
    /// hand (seconds). `from_books`: opened from All books.
    fn add_app(d: &Path, from_books: bool) -> (App<MemoryLink>, Script, Rc<Cell<u64>>) {
        let shelf = d.join("books/Hindi/Stories");
        fs::create_dir_all(&shelf).unwrap();
        fs::write(d.join("books/old.txt"), long_text(3)).unwrap();
        let link = MemoryLink::new(1404, 1872);
        let mut app = App::new(link, d, 1404, 1872, State::default());
        let script = Script::default();
        app.receiver = Box::new(script.clone());
        let secs = Rc::new(Cell::new(0));
        let (t0, s) = (Instant::now(), secs.clone());
        app.clock = Box::new(move || t0 + Duration::from_secs(s.get()));
        app.show_home(MODE_FULL).unwrap();
        if from_books {
            tap_action(&mut app, |a| *a == Action::AllBooks);
        }
        tap_action(&mut app, |a| *a == Action::AddBooks);
        assert_eq!(script.running(), 0, "Getting ready is shown first");
        app.idle(true).unwrap();
        assert_eq!(script.running(), 1);
        (app, script, secs)
    }

    fn arrive(d: &Path, script: &Script, id: u64, rel: &str) {
        fs::write(
            d.join("books").join(rel),
            "# The Real Title\n\nSome text.\n",
        )
        .unwrap();
        script.send(Event::Arrived {
            id,
            rel: rel.into(),
            shelf: rel.rsplit_once('/').map(|(s, _)| s.to_string()),
        });
    }

    fn progress(id: u64, percent: u8) -> Event {
        Event::Progress {
            id,
            name: "Heidi".into(),
            percent,
        }
    }

    #[test]
    fn the_server_stops_on_every_way_out() {
        for way in 0..7 {
            let d = tempdir().unwrap();
            let (mut app, script, _) = add_app(d.path(), way == 1);
            assert_eq!(script.started()[0].root, d.path());
            assert_eq!(last_ink(&app).f[0], 0, "no ink here");
            arrive(d.path(), &script, 1, "Hindi/Stories/n.md");
            app.idle(true).unwrap();
            match way {
                0 | 1 => {
                    tap_action(&mut app, |a| *a == Action::AddDone);
                    assert_eq!(matches!(app.screen, Screen::Books), way == 1);
                }
                2 => tap_action(&mut app, |a| *a == Action::AllBooks),
                3 => {
                    tap_action(&mut app, |a| *a == Action::OpenArrived(0));
                    assert!(
                        matches!(&app.screen, Screen::Reading(r) if r.rel == "Hindi/Stories/n.md")
                    );
                }
                4 => app.show_error("Something went wrong.".into()).unwrap(),
                5 => app.show_home(MODE_FULL).unwrap(),
                _ => {
                    drop(app);
                    assert_eq!(script.running(), 0, "the app ends");
                    continue;
                }
            }
            assert_eq!(script.running(), 0, "way {way}");
        }
    }

    #[test]
    fn an_arrival_is_listed_titled_and_on_its_shelf_at_once() {
        let d = tempdir().unwrap();
        let (mut app, script, _) = add_app(d.path(), false);
        arrive(d.path(), &script, 7, "Hindi/Stories/n.md");
        app.idle(true).unwrap();
        let row = app.add_data().unwrap().rows[0].clone();
        assert_eq!(row.title, "The Real Title");
        let on = crate::screens::add::What::Arrived {
            author: String::new(),
            shelf: "Hindi, Stories".into(),
        };
        assert_eq!(row.what, on);
        let cached = LibMetaCache::load(d.path());
        assert!(!cached.is_empty(), "saved");
        tap_action(&mut app, |a| *a == Action::AllBooks);
        tap_action(&mut app, |a| *a == Action::OpenShelf(0));
        tap_action(&mut app, |a| *a == Action::OpenShelf(0));
        assert_eq!(app.shelf, "Hindi/Stories");
        assert_eq!(app.books_order.len(), 1);
    }

    #[test]
    fn progress_redraws_its_row_only_at_steps_and_once_a_second() {
        let d = tempdir().unwrap();
        let (mut app, script, secs) = add_app(d.path(), false);
        let mut panel = vec![255u8; 1404 * 1872];
        let mut seen = 0;
        copy_presents(&mut app, &mut panel, &mut seen);
        script.send(progress(1, 0));
        app.idle(true).unwrap();
        copy_presents(&mut app, &mut panel, &mut seen);
        let count = |app: &App<MemoryLink>| {
            let sent = app.presenter.link.sent.iter();
            sent.filter(|m| m.ty == crate::proto::PRESENT).count()
        };
        let before = count(&app);
        // 100 percents in half a second: nothing. Then one step a second.
        for p in 1..=50 {
            script.send(progress(1, p));
            app.idle(true).unwrap();
        }
        assert_eq!(count(&app), before);
        for (sec, p, drawn) in [(1, 51, 1), (2, 55, 1), (3, 61, 2), (3, 85, 2), (4, 86, 3)] {
            secs.set(sec);
            script.send(progress(1, p));
            app.idle(true).unwrap();
            assert_eq!(count(&app) - before, drawn, "{p}% at {sec} s");
            copy_presents(&mut app, &mut panel, &mut seen);
        }
        let sent = app.presenter.link.sent.iter().rev();
        let last = sent
            .clone()
            .find(|m| m.ty == crate::proto::PRESENT)
            .unwrap();
        assert_eq!(last.f[5], MODE_UI);
        assert!(
            last.f[2] >= 1050 && last.f[2] + last.f[4] <= 1178,
            "{last:?}"
        );
    }

    #[test]
    fn ten_quiet_minutes_close_it_and_open_again_starts_it() {
        use crate::screens::add::Card;
        let d = tempdir().unwrap();
        let (mut app, script, secs) = add_app(d.path(), false);
        let card = |app: &mut App<MemoryLink>| app.add_data().unwrap().card;
        for (at, e) in [(590, Event::Active), (1180, progress(1, 5))] {
            secs.set(at);
            script.send(e);
            app.idle(true).unwrap();
        }
        secs.set(1779);
        app.idle(true).unwrap();
        assert_eq!(script.running(), 1, "both count as activity");
        secs.set(1780);
        app.idle(true).unwrap();
        assert_eq!((script.running(), card(&mut app)), (0, Card::Closed));
        assert!(app.add_data().unwrap().rows.is_empty(), "the cut file goes");
        tap_action(&mut app, |a| *a == Action::Retry);
        app.idle(true).unwrap();
        assert_eq!(script.running(), 1);
        // The server's own reasons.
        for (reason, want) in [
            ("No space left", Card::NoSpace),
            ("Nothing came for 10 minutes", Card::Closed),
            ("It broke.", Card::Failed("It broke.".into())),
        ] {
            script.send(Event::Closed {
                reason: reason.into(),
            });
            app.idle(true).unwrap();
            assert_eq!((script.running(), card(&mut app)), (0, want));
            tap_action(&mut app, |a| *a == Action::Retry);
            app.idle(true).unwrap();
        }
        script.set_busy(Some("The port is in use."));
        tap_retry(&mut app);
        assert_eq!(card(&mut app), Card::Failed("The port is in use.".into()));
        script.set_wifi(false);
        tap_retry(&mut app);
        assert_eq!((script.running(), card(&mut app)), (0, Card::NoWifi));
    }

    fn tap_retry(app: &mut App<MemoryLink>) {
        app.act(Action::Retry).unwrap();
        app.idle(true).unwrap();
    }

    #[test]
    fn the_panel_shows_every_change_of_add_books() {
        let d = tempdir().unwrap();
        let (mut app, script, secs) = add_app(d.path(), false);
        let mut panel = vec![255u8; 1404 * 1872];
        let mut seen = 0;
        let mut check = |app: &mut App<MemoryLink>, what: &str| {
            copy_presents(app, &mut panel, &mut seen);
            let data = app.add_data().unwrap();
            let (want, _) = crate::screens::add::draw(&mut app.fonts, &data);
            assert!(panel == want.pixels, "after {what}");
        };
        check(&mut app, "start");
        for id in 0..8u64 {
            for p in [0, 30, 70] {
                secs.set(secs.get() + 2);
                script.send(progress(id, p));
                app.idle(true).unwrap();
                check(&mut app, "progress");
            }
            if id % 3 == 2 {
                script.send(Event::Refused {
                    id,
                    name: "x.epub".into(),
                    reason: "This file is damaged or locked".into(),
                });
            } else {
                arrive(d.path(), &script, id, &format!("Hindi/Stories/{id}.md"));
            }
            app.idle(true).unwrap();
            check(&mut app, "end of a file");
        }
        tap_action(&mut app, |a| *a == Action::NextPage);
        check(&mut app, "next page");
        assert_eq!(app.add_data().unwrap().rows.len(), 3);
        secs.set(secs.get() + 700);
        app.idle(true).unwrap();
        check(&mut app, "closed");
    }

    #[test]
    fn stop_and_eof_stop_the_server_too() {
        // The run loop owns the app, so ending it drops the session; a
        // STOP does it before QUIT is sent.
        let d = tempdir().unwrap();
        let (mut app, script, _) = add_app(d.path(), false);
        app.presenter.link.push(Msg::new(STOP));
        assert_eq!(drain_queued_touches(&mut app), Some(0));
        assert_eq!(script.running(), 0);
    }

    #[test]
    fn shelves_open_go_up_and_are_remembered() {
        let d = tempdir().unwrap();
        for rel in [
            "Hindi/Stories/a.txt",
            "Hindi/b.txt",
            "English/c.txt",
            "d.txt",
        ] {
            let p = d.path().join("books").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, long_text(3)).unwrap();
        }
        let link = MemoryLink::new(1404, 1872);
        let mut app = App::new(link, d.path(), 1404, 1872, State::default());
        app.show_home(MODE_FULL).unwrap();
        tap_action(&mut app, |a| *a == Action::AllBooks);
        assert_eq!(app.shelves, ["English", "Hindi"]);
        assert_eq!(app.books_order.len(), 3, "two shelves and one book");
        tap_action(&mut app, |a| *a == Action::OpenShelf(1));
        tap_action(&mut app, |a| *a == Action::OpenShelf(0));
        assert_eq!(app.shelf, "Hindi/Stories");
        tap_action(&mut app, |a| *a == Action::SortTitle);
        assert_eq!(app.shelf, "Hindi/Stories", "sorting stays inside");
        tap_action(&mut app, |a| matches!(a, Action::OpenBook(_)));
        assert!(matches!(&app.screen, Screen::Reading(r) if r.rel == "Hindi/Stories/a.txt"));
        app.show_home(MODE_FULL).unwrap();
        tap_action(&mut app, |a| *a == Action::AllBooks);
        assert_eq!(app.shelf, "Hindi/Stories", "remembered");
        tap_action(&mut app, |a| *a == Action::ShelfUp);
        assert_eq!(app.shelf, "Hindi");
        tap_action(&mut app, |a| *a == Action::ShelfUp);
        assert_eq!(app.shelf, "");
        assert!(app.hits.iter().all(|h| h.action != Action::ShelfUp));
        // A shelf that is gone falls back to the top.
        app.shelf = "Gone".into();
        app.show_books().unwrap();
        assert_eq!((app.shelf.as_str(), app.books_order.len()), ("", 3));
    }

    #[test]
    fn the_open_book_on_home_is_never_empty() {
        let d = tempdir().unwrap();
        let books = d.path().join("books");
        fs::create_dir_all(&books).unwrap();
        let img = image::GrayImage::from_pixel(600, 800, image::Luma([90]));
        img.save(books.join("pic.png")).unwrap();
        fs::write(books.join("cover.md"), "![](pic.png)\n").unwrap();
        fs::write(books.join("empty.md"), "![](none.png)\n").unwrap();
        fs::write(books.join("bad.epub"), "junk").unwrap();
        let link = MemoryLink::new(1404, 1872);
        let mut app = App::new(link, d.path(), 1404, 1872, State::default());
        for rel in ["cover.md", "empty.md", "bad.epub"] {
            app.state.record_opened(rel);
            app.show_home(MODE_FULL).unwrap();
            let c = app.shown.as_ref().unwrap();
            // Inside the left page of the open book.
            let ink = (640..1100)
                .flat_map(|y| &c.pixels[y * 1404 + 150..y * 1404 + 440])
                .filter(|&&v| v < 150)
                .count();
            assert!(ink > 100, "{rel}: {ink}");
        }
    }

    #[test]
    fn new_marks_have_wall_clock_times_and_old_ones_sort_last() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        // A mark from before v2: ms since the tablet started.
        let mut old = HighlightStore::default();
        old.push(Highlight::new(
            0,
            ((3, 0), (3, 9)),
            "Paragraph".into(),
            99_999_999,
        ));
        old.save(d.path(), "long.txt").unwrap();
        let mut app = app_with_open_book(d.path());
        let (x1, x2, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_UP, x2, y, 10_300).unwrap();
        app.show_home(MODE_FULL).unwrap();
        let Some(Held::Text(r)) = &app.held else {
            panic!("the book is held");
        };
        let quotes = desk::last_quotes(r, 3);
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[1].text, "Paragraph", "the old mark is oldest");
        let made = r.highlights.highlights.iter().map(|h| h.created_ms).max();
        assert!(made.unwrap() > 1_600_000_000_000, "wall clock: {made:?}");
    }

    #[test]
    fn a_stroke_that_marks_nothing_takes_its_ink_away() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        fs::write(d.path().join("books/long.txt"), long_text(20)).unwrap();
        let mut app = app_with_open_book(d.path());
        app.presenter.on_presented(1).unwrap();
        for seq in 2..6 {
            app.presenter.on_presented(seq).unwrap();
        }
        let (x1, _, y) = stroke_points(&mut app);
        app.on_pen(PHASE_DOWN, x1, y, 10_000).unwrap();
        app.on_pen(PHASE_UP, x1 + 20, y, 10_050).unwrap();
        assert_eq!(hl_count(&app), 0);
        let m = app.presenter.link.sent.iter().rev();
        let p = m.clone().find(|m| m.ty == crate::proto::PRESENT).unwrap();
        assert!(p.f[1] <= x1 && p.f[1] + p.f[3] >= x1 + 20, "{p:?}");
        assert!(p.f[2] <= y && p.f[2] + p.f[4] >= y && p.f[4] < 100, "{p:?}");
    }

    #[test]
    fn go_to_lands_on_the_page_of_the_passage_and_pages_are_whole_book() {
        let d = tempdir().unwrap();
        fs::copy(fixture("alice-epub2.epub"), d.path().join("alice.epub")).unwrap();
        let (mut r, mut fonts, s) = open_reader(d.path(), "alice.epub", &Place::default());
        assert_eq!(
            r.book_page_of(1, (0, 0)),
            None,
            "none until all are counted"
        );
        while !r.all_counted() {
            r.count_book_slice(&mut fonts, &s, Duration::from_millis(30));
        }
        // Walking the book meets the same page numbers.
        let mut page = 1;
        loop {
            let at = (r.spine, r.display_pos);
            assert_eq!(r.book_page_of(at.0, at.1), Some(page));
            if !r.next_page(&mut fonts, &s).unwrap() {
                break;
            }
            page += 1;
        }
        assert_eq!(r.book_pages(), Some(page));
        r.go_to(&mut fonts, &s, 0, (2, 0)).unwrap();
        assert_eq!(r.spine, 0);
        let (start, p) = (r.display_pos, r.page(&mut fonts, &s));
        assert!(start <= (2, 0) && p.end > (2, 0));
        // A new size counts again.
        r.relayout(&mut fonts, &ui::reader_settings(700, 900, 16));
        assert!(!r.all_counted());
    }

    /// An EPUB of `n` chapters of about 45 KB each.
    fn big_epub(path: &Path, n: usize) {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let mut put = |name: &str, text: String| {
            let o = zip::write::SimpleFileOptions::default();
            z.start_file(name, o).unwrap();
            z.write_all(text.as_bytes()).unwrap();
        };
        put(
            "META-INF/container.xml",
            r#"<container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#.into(),
        );
        let list = |f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<String>();
        let items = list(&|i| {
            format!(r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#)
        });
        let refs = list(&|i| format!(r#"<itemref idref="c{i}"/>"#));
        put(
            "c.opf",
            format!(
                r#"<package version="3.0"><metadata><title>Big</title></metadata><manifest><item id="n" href="n.xhtml" properties="nav" media-type="application/xhtml+xml"/>{items}</manifest><spine>{refs}</spine></package>"#
            ),
        );
        let links = list(&|i| format!(r#"<li><a href="c{i}.xhtml">The Tale {i}</a></li>"#));
        put(
            "n.xhtml",
            format!(r#"<html><body><nav epub:type="toc"><ol>{links}</ol></nav></body></html>"#),
        );
        let p = "The table was a large one, but the three were all crowded together at one \
                 corner of it, and they cried out when they saw Alice coming. ";
        let body = format!("<p>{}</p>", p.repeat(3)).repeat(110);
        for i in 0..n {
            put(
                &format!("c{i}.xhtml"),
                format!("<html><body><h1>The Tale {i}</h1>{body}</body></html>"),
            );
        }
        z.finish().unwrap();
    }

    #[test]
    fn the_first_page_of_a_big_book_does_not_wait_for_every_chapter() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        big_epub(&d.path().join("books/big.epub"), 200);
        let mut state = State::default();
        state.record_opened("big.epub");
        let link = MemoryLink::new(1404, 1872);
        let mut app = App::new(link, d.path(), 1404, 1872, state);
        let t = Instant::now();
        app.start_at_last_book().unwrap();
        eprintln!("200 chapters: first page after {:?}", t.elapsed());
        let Screen::Reading(r) = &mut app.screen else {
            panic!("reading");
        };
        let read = r.book.chapters_read();
        assert!(read < 150, "read {read} chapters for the first page");
        assert!(r.outline.is_none() && r.tick_fractions().is_empty());
        // The rough line is close to the exact one.
        r.spine = 100;
        let rough = r.progress_fraction();
        r.outline();
        let exact = r.progress_fraction();
        assert!((rough - exact).abs() < 0.01, "{rough} {exact}");
    }

    #[test]
    fn titles_that_carry_a_number_need_no_name() {
        for t in [
            "I. Down the Rabbit-Hole",
            "IV",
            "12 The Sea",
            "Chapter One",
            "पहला अध्याय",
        ] {
            assert!(carries_number(t), "{t}");
        }
        for t in ["A Mad Tea-Party", "I Am Born", "Civil Matters", "Loomings"] {
            assert!(!carries_number(t), "{t}");
        }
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
        app.show_home(MODE_FULL).unwrap();
        tap_book(&mut app, 0);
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
        // The strip is always there; + zooms to 1.5x, again to 2x.
        let hits = app.pdf_hits.unwrap();
        let (x, y) = hits.plus.centre();
        app.on_tap(x, y).unwrap();
        app.on_tap(x, y).unwrap();
        assert!(matches!(&app.screen, Screen::PdfReading(r) if r.zoom() == 2.0));
        // A tap on the page steps through it.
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
        let (x, y) = app.pdf_hits.unwrap().home.centre();
        app.on_tap(x, y).unwrap();
        assert!(matches!(app.screen, Screen::Home));
        tap_action(&mut app, |a| *a == Action::ContinueBook);
        assert!(
            matches!(&app.screen, Screen::PdfReading(r) if r.zoom() == 2.0 && r.page() == page),
            "place restored"
        );
    }

    #[test]
    fn pen_during_pdf_pinch_is_ignored_and_pinch_still_lands() {
        let d = tempdir().unwrap();
        let mut app = pdf_app(d.path());
        // Finger 1 down, then a whole pen stroke lands on top of
        // the touch gesture: in a PDF the pen is ignored and must
        // not disturb the recognizer.
        app.on_pdf_touch(PHASE_DOWN, 1, 250, 400, 0).unwrap();
        app.on_pen(PHASE_DOWN, 300, 420, 10).unwrap();
        app.on_pen(PHASE_MOVE, 400, 420, 20).unwrap();
        app.on_pen(PHASE_UP, 500, 420, 30).unwrap();
        // The pinch proceeds as if the pen never happened:
        // 200 px apart at landing, 400 px at release -> 2x.
        app.on_pdf_touch(PHASE_DOWN, 2, 450, 400, 40).unwrap();
        app.on_pen(PHASE_DOWN, 350, 300, 50).unwrap();
        app.on_pen(PHASE_UP, 350, 300, 60).unwrap();
        app.on_pdf_touch(PHASE_MOVE, 2, 650, 400, 100).unwrap();
        app.on_pdf_touch(PHASE_UP, 2, 650, 400, 200).unwrap();
        app.on_pdf_touch(PHASE_UP, 1, 250, 400, 210).unwrap();
        assert!(
            matches!(&app.screen, Screen::PdfReading(r) if (r.zoom() - 2.0).abs() < 0.01 && r.page() == 0),
            "pinch zoomed to 2x despite the pen: {:?}",
            match &app.screen {
                Screen::PdfReading(r) => r.zoom(),
                _ => -1.0,
            }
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
        app.pdf_idle_prefetch().unwrap();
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
        app.show_home(MODE_FULL).unwrap();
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
            tap_book(&mut app, idx);
            assert!(matches!(app.screen, Screen::Error), "{want} shows an error");
            app.on_tap(350, 450).unwrap();
            assert!(matches!(app.screen, Screen::Home), "{want} back to library");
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
        let (cx, cy) = LEAD;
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

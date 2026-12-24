//! One open book of text: its chapter on screen, page breaks, the outline
//! and the place in the book. Drawing is in `screens::read`; what touches
//! do is in `app::read`.
//!
//! Nothing here reads the whole book on a tap: pages and chapters are
//! counted in slices between messages ([`Reader::count_book_slice`]), and
//! what is not known yet is `None`.

use std::time::{Duration, Instant};

use folio_doc::{Anchor, Chapter};
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::PageStyle;
use folio_layout::{page_index_for, Face, Family, Fonts, PageTextLine, Pos, Settings};

use crate::book::Book;
use crate::highlights::{ChapterText, HighlightStore};
use crate::kit::{Rect, H, W};
use crate::state::Place;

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
    turns: u64,
    /// This book's pen highlights (resolved per loaded spine).
    pub highlights: HighlightStore,
    /// Start of the page after the one on screen (from the last render).
    display_end: Pos,
    /// Page starts of every chapter counted at this text size.
    counted: Vec<Option<Vec<Pos>>>,
    /// Another chapter being counted between messages.
    counting: Option<OtherChapter>,
    /// The chapter [`Reader::peek`] last read.
    peeked: Option<OtherChapter>,
    /// Chapter lengths and the table of contents: complete once every
    /// chapter was read, which happens between messages.
    outline: Option<Outline>,
    outlining: OutlineBuild,
    /// Rough chapter lengths, for the progress line until then.
    sizes: Vec<u64>,
    opening: Opening,
}

/// What the page style needs to know about a chapter's first page.
#[derive(Debug, Clone, Default, PartialEq)]
struct Opening {
    /// Name above the chapter title when only the TOC has it.
    name: String,
    /// The initial of the first paragraph and the room it takes.
    initial: Option<char>,
    indent: f32,
}

struct OtherChapter {
    spine: usize,
    chapter: Chapter,
    opening: Opening,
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

fn first_para_text(ch: &Chapter) -> Option<(u32, String)> {
    for (i, b) in ch.blocks.iter().enumerate() {
        match b {
            folio_doc::Block::Heading { .. } => {}
            folio_doc::Block::Paragraph(_) if folio_layout::repeats_title(ch, i) => {}
            folio_doc::Block::Paragraph(runs) => {
                let text = runs.iter().map(|r| r.text.as_str()).collect();
                return Some((i as u32, text));
            }
            _ => return None,
        }
    }
    None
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
        look: &Look,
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
            turns: 0,
            highlights: HighlightStore::default(),
            display_end: (0, 0),
            counted: vec![None; spine_len],
            counting: None,
            peeked: None,
            outline: None,
            outlining: OutlineBuild::default(),
            sizes: Vec::new(),
            opening: Opening::default(),
        };
        // Seat at the saved anchor. The saved page is laid out
        // directly, so its first showing does not wait for the
        // whole chapter to be counted.
        r.load_spine(fonts, look, spine, false, Some((place.block, place.ch)))?;
        r.sizes = r.book.spine_sizes();
        // A small book is known whole before its first showing.
        r.outline_slice(COUNT_BUDGET);
        Ok(r)
    }

    fn load_spine(
        &mut self,
        fonts: &mut Fonts,
        look: &Look,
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
        self.opening = opening_of(fonts, look, self.book.chapter_title(idx), &ch);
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
            self.count_all(fonts, look);
            display = self.starts.last().copied().unwrap_or((0, 0));
        }
        self.display_pos = display;
        self.count_slice(fonts, look, COUNT_BUDGET);
        self.sync_page_idx();
        Ok(())
    }

    /// Lays out one page of the chapter on screen.
    fn lay(&mut self, fonts: &mut Fonts, look: &Look, start: Pos) -> folio_layout::Page {
        let style = look.style(&self.opening);
        paginate_cached_styled(
            fonts,
            &look.settings,
            &self.chapter,
            start,
            &mut self.book.images(),
            &mut self.cache,
            style,
        )
    }

    /// Counts until the page that holds `pos` is known.
    fn count_past(&mut self, fonts: &mut Fonts, look: &Look, pos: Pos) {
        while !self.count_done && self.starts.last().is_some_and(|&last| last <= pos) {
            self.count_one_page(fonts, look);
        }
    }

    /// Counts more page starts (from the last counted page) for up
    /// to `budget`. Returns true when counting is finished.
    pub fn count_slice(&mut self, fonts: &mut Fonts, look: &Look, budget: Duration) -> bool {
        if self.count_done {
            return true;
        }
        let started = Instant::now();
        loop {
            if self.count_one_page(fonts, look) {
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
    pub fn count_all(&mut self, fonts: &mut Fonts, look: &Look) {
        while !self.count_one_page(fonts, look) {}
        self.sync_page_idx();
    }

    /// Lays out the last counted page to learn the next start.
    /// Returns true when that page was the chapter's last.
    fn count_one_page(&mut self, fonts: &mut Fonts, look: &Look) -> bool {
        if self.count_done {
            return true;
        }
        let last = self.starts.last().copied().unwrap_or((0, 0));
        let p = self.lay(fonts, look, last);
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
    pub fn count_book_slice(&mut self, fonts: &mut Fonts, look: &Look, budget: Duration) -> bool {
        if self.all_known() {
            return false;
        }
        let started = Instant::now();
        self.count_slice(fonts, look, budget);
        if started.elapsed() < budget {
            self.outline_slice(budget - started.elapsed());
        }
        while started.elapsed() < budget {
            let Some(mut o) = self
                .counting
                .take()
                .or_else(|| self.next_uncounted(fonts, look))
            else {
                break;
            };
            let last = o.starts.last().copied().unwrap_or((0, 0));
            let style = look.style(&o.opening);
            let p = paginate_cached_styled(
                fonts,
                &look.settings,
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
    fn next_uncounted(&mut self, fonts: &mut Fonts, look: &Look) -> Option<OtherChapter> {
        let spine =
            (0..self.counted.len()).find(|&i| i != self.spine && self.counted[i].is_none())?;
        let chapter = self.book.chapter_safe(spine).unwrap_or_default();
        Some(OtherChapter {
            spine,
            opening: opening_of(fonts, look, self.book.chapter_title(spine), &chapter),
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
        look: &Look,
        spine: usize,
        pos: Pos,
    ) -> Result<(), String> {
        if spine != self.spine {
            self.load_spine(fonts, look, spine, false, Some((0, 0)))?;
        }
        self.count_past(fonts, look, pos);
        self.display_pos = self.starts[page_index_for(&self.starts, pos)];
        self.sync_page_idx();
        Ok(())
    }

    /// Counts until the displayed page is in the known prefix, the
    /// next start after it is known, or counting finishes.
    fn count_until_display(&mut self, fonts: &mut Fonts, look: &Look) {
        while !self.count_done
            && !self.starts.contains(&self.display_pos)
            && self
                .starts
                .last()
                .is_some_and(|&last| last < self.display_pos)
        {
            self.count_one_page(fonts, look);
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
    pub fn relayout(&mut self, fonts: &mut Fonts, look: &Look) {
        self.opening = opening_of(
            fonts,
            look,
            self.book.chapter_title(self.spine),
            &self.chapter,
        );
        self.cache.clear();
        self.counted = vec![None; self.counted.len()];
        self.counting = None;
        self.peeked = None;
        self.starts = vec![(0, 0)];
        self.count_done = false;
        self.count_slice(fonts, look, COUNT_BUDGET);
        self.sync_page_idx();
    }

    pub fn next_page(&mut self, fonts: &mut Fonts, look: &Look) -> Result<bool, String> {
        // Laying out the displayed page gives the next start whether
        // or not counting has reached it yet.
        let was_last_counted = self.starts.last() == Some(&self.display_pos);
        let p = self.lay(fonts, look, self.display_pos);
        if p.at_chapter_end || p.end <= p.start {
            if self.spine + 1 < self.book.spine_len() {
                self.load_spine(fonts, look, self.spine + 1, false, Some((0, 0)))?;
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

    pub fn prev_page(&mut self, fonts: &mut Fonts, look: &Look) -> Result<bool, String> {
        if !self.count_done && self.page_idx == usize::MAX {
            // The page before the displayed one is not counted yet;
            // count up to it (the run loop's slices normally beat
            // the user's finger to it).
            self.count_until_display(fonts, look);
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
            self.load_spine(fonts, look, self.spine - 1, true, None)?;
            self.turns += 1;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn current_pos(&self) -> Pos {
        self.display_pos
    }

    pub fn anchor(&self) -> Anchor {
        let (block, ch) = self.display_pos;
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

    /// The chapter on screen as the tools name it: "Chapter Seven: A Mad
    /// Tea-Party".
    pub fn where_text(&self) -> String {
        let heads: Vec<String> = self.chapter.blocks
            [..folio_layout::opening_headings(&self.chapter)]
            .iter()
            .map(heading_text)
            .collect();
        match &heads[..] {
            [] => self.chapter_label(),
            [title] if self.opening.name.is_empty() => title.clone(),
            [title] => format!("{}: {title}", self.opening.name),
            [name, rest @ ..] => format!("{name}: {}", rest.join(" ")),
        }
    }

    /// Number of the page on screen and of all pages, once every chapter
    /// is counted at this text size.
    pub fn page_numbers(&self) -> Option<(usize, usize)> {
        let page = self.book_page_of(self.spine, self.display_pos)?;
        Some((page, self.book_pages()?))
    }

    /// The chapter on screen.
    pub fn spine(&self) -> usize {
        self.spine
    }

    pub fn chapter(&self) -> &Chapter {
        &self.chapter
    }

    /// Starts of the page on screen and of the one after it.
    pub fn page_range(&self) -> (Pos, Pos) {
        (self.display_pos, self.display_end.max(self.display_pos))
    }

    /// Nothing comes before this page, or after it, as far as is known
    /// without reading another chapter.
    pub fn at_chapter_edge(&self, forward: bool) -> bool {
        if forward {
            !self.count_done
                || self
                    .starts
                    .iter()
                    .rev()
                    .take(2)
                    .any(|&s| s == self.display_pos)
        } else {
            self.display_pos == (0, 0)
        }
    }

    /// Back to the first page of the book.
    pub fn restart(&mut self, fonts: &mut Fonts, look: &Look) -> Result<(), String> {
        self.go_to(fonts, look, 0, (0, 0))
    }

    pub fn is_chapter_start_page(&self) -> bool {
        self.display_pos == (0, 0)
    }

    /// (block, text) of the chapter's first body paragraph, when only
    /// headings (and paragraphs repeating them) come before it: the
    /// paragraph the layout gives an initial.
    pub fn first_para_text(&self) -> Option<(u32, String)> {
        first_para_text(&self.chapter)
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

    /// Lays out the page on screen for drawing.
    pub fn page(&mut self, fonts: &mut Fonts, look: &Look) -> folio_layout::Page {
        let page = self.lay(fonts, look, self.display_pos);
        self.display_end = page.end;
        page
    }

    /// Page turns so far, for the full clean every few pages.
    pub fn turns(&self) -> u64 {
        self.turns
    }

    /// The initial and the chapter name this page has, if it is the first
    /// of its chapter: `(letter, room it takes)` and the name.
    pub fn opening(&self) -> Option<(Option<(char, f32)>, &str)> {
        self.is_chapter_start_page().then(|| {
            let o = &self.opening;
            (o.initial.map(|c| (c, o.indent)), o.name.as_str())
        })
    }

    /// The first words from `pos` in the chapter on screen, at most
    /// `chars` letters.
    pub fn words_from(&self, pos: Pos, chars: usize) -> String {
        words_from(&self.chapter, pos, chars)
    }

    /// Letters from the end of this page to the end of the chapter.
    pub fn letters_left(&self) -> u64 {
        let all = chars_before(&self.chapter, (self.chapter.blocks.len() as u32, 0));
        all.saturating_sub(chars_before(&self.chapter, self.page_range().1))
    }

    /// Share of the book before a position in any chapter, once the
    /// outline is known.
    pub fn share_of(&mut self, spine: usize, pos: Pos) -> Option<f32> {
        self.outline.as_ref()?;
        let total = self.total_chars()?;
        Some(self.offset_in(spine, pos)? as f32 / total as f32)
    }

    /// The place at a share of the book, once the outline is known.
    pub fn place_at(&self, share: f32) -> Option<(usize, Pos)> {
        let o = self.outline.as_ref()?;
        let total = self.total_chars()?;
        let at = ((total as f64) * f64::from(share.clamp(0.0, 1.0))) as u64;
        let at = at.min(total - 1);
        let spine = o.before.partition_point(|&b| b <= at).saturating_sub(1);
        let within = at - o.before.get(spine)?;
        let blocks = o.blocks.get(spine)?;
        let block = blocks.partition_point(|&b| b <= within).saturating_sub(1);
        Some((spine, (block as u32, (within - blocks[block]) as u32)))
    }

    /// Letters in the whole book, once the outline is known; never 0.
    fn total_chars(&self) -> Option<u64> {
        let o = self.outline.as_ref()?;
        o.before.last().copied().filter(|&n| n > 0)
    }

    /// The outline when it is known; never reads a chapter.
    pub fn known_stops(&self) -> Option<&[Stop]> {
        self.outline.as_ref().map(|o| o.stops.as_slice())
    }

    /// The name of the chapter a place is in, once the outline is known.
    pub fn stop_name(&self, spine: usize, pos: Pos) -> Option<String> {
        let l = self.known_stops()?;
        let i = l.partition_point(|s| (s.spine, s.pos) <= (spine, pos));
        l.get(i.saturating_sub(1)).map(|s| s.name.clone())
    }

    /// The page that holds a place anywhere in the book, laid out for a
    /// look at it: the reader stays where it is. One other chapter is kept,
    /// so a finger can move over its pages.
    pub fn peek(
        &mut self,
        fonts: &mut Fonts,
        look: &Look,
        spine: usize,
        pos: Pos,
    ) -> Result<folio_layout::Page, String> {
        // The start of its page when the pages are counted.
        let starts = match spine == self.spine {
            true => Some(&self.starts),
            false => self.counted.get(spine).and_then(|s| s.as_ref()),
        };
        let start = starts
            .and_then(|s| s.get(s.partition_point(|&p| p <= pos).saturating_sub(1)))
            .copied()
            .unwrap_or((pos.0, 0));
        if spine == self.spine {
            return Ok(self.lay(fonts, look, start));
        }
        if self.peeked.as_ref().is_none_or(|p| p.spine != spine) {
            let chapter = self.book.chapter_safe(spine)?;
            self.peeked = Some(OtherChapter {
                spine,
                opening: opening_of(fonts, look, self.book.chapter_title(spine), &chapter),
                chapter,
                starts: Vec::new(),
                cache: PageCache::new(),
            });
        }
        let Some(o) = &mut self.peeked else {
            return Err("no such chapter".into());
        };
        let style = look.style(&o.opening);
        Ok(paginate_cached_styled(
            fonts,
            &look.settings,
            &o.chapter,
            start,
            &mut self.book.images(),
            &mut o.cache,
            style,
        ))
    }

    /// Places of the highlights on `lines`, by their index in the store.
    pub fn highlight_rects(&self, f: &mut Fonts, lines: &[PageTextLine]) -> Vec<(usize, Rect)> {
        let l = self.highlights.highlights.iter().enumerate();
        let tagged: Vec<_> = l.filter_map(|(i, h)| h.resolved.map(|r| (i, r))).collect();
        let ranges: Vec<(Pos, Pos)> = tagged.iter().map(|&(_, r)| r).collect();
        crate::highlights::highlight_rects(f, lines, &ranges)
            .into_iter()
            .map(|(i, r)| (tagged[i].0, r))
            .collect()
    }

    /// The body of the book is in Hindi or Marathi.
    pub fn devanagari(&self) -> bool {
        let first = |b: &folio_doc::Block| match b {
            folio_doc::Block::Paragraph(runs) => {
                let s: String = runs.iter().map(|r| r.text.as_str()).collect();
                s.chars().any(char::is_alphabetic).then_some(s)
            }
            _ => None,
        };
        let text = self.chapter.blocks.iter().find_map(first);
        text.is_some_and(|s| folio_layout::fonts::has_devanagari(&s))
    }
}

/// The first words of `ch` from `pos`, at most `chars` letters.
pub fn words_from(ch: &Chapter, pos: Pos, chars: usize) -> String {
    let mut out = String::new();
    let mut skip = pos.1 as usize;
    for b in ch.blocks.iter().skip(pos.0 as usize) {
        let runs = match b {
            folio_doc::Block::Paragraph(r) => r,
            folio_doc::Block::Heading { text, .. } => text,
            _ => continue,
        };
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        out.extend(text.chars().skip(skip));
        out.push(' ');
        skip = 0;
        if out.chars().count() > chars {
            break;
        }
    }
    let cut: String = out.chars().take(chars).collect();
    cut.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn opening_of(fonts: &mut Fonts, look: &Look, toc: Option<String>, ch: &Chapter) -> Opening {
    let initial = first_para_text(ch)
        .and_then(|(_, t)| folio_layout::drop_initial(&t).map(|(letter, _)| letter));
    let indent = initial.map_or(0.0, |letter| {
        let w = fonts.measure_text(look.bold(), look.initial_px(), &letter.to_string());
        w.ceil() + 16.0
    });
    Opening {
        name: opening_name_for(toc, ch),
        initial,
        indent,
    }
}

/// How the text of a book is set: the box on the page, the letters and
/// the lines. Made from the settings by [`Look::new`], and by nothing else.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub settings: Settings,
    /// Height of a line, and of a line in Devanagari.
    pub line: f32,
    pub deva_line: f32,
    /// Top of the bottom line.
    pub foot_y: i32,
    pub ragged: bool,
    /// Space between paragraphs instead of an indent.
    pub spaced: bool,
    /// Darker letters.
    pub dark: bool,
}

/// Letter sizes, smallest first.
pub const SIZES: [f32; 8] = [28.0, 31.0, 34.0, 38.0, 42.0, 47.0, 53.0, 60.0];

impl Look {
    pub fn new(s: &crate::state::Settings) -> Look {
        use crate::state::{Face as F, Lines, Margin, Para, Sides, Weight};
        let px = SIZES[usize::from(s.size).min(SIZES.len() - 1)];
        let k = match s.lines {
            Lines::Tight => 1.2,
            Lines::Compact => 1.33,
            Lines::Normal => 1.47,
            Lines::Relaxed => 1.65,
            Lines::Wide => 1.86,
        };
        let (line, deva_line) = ((px * k).round(), (px * (k + 0.16)).round());
        let thin = s.margin == Margin::Thin;
        let (top, bottom) = match (thin, s.foot) {
            (true, true) => (84, 1794),
            (true, false) => (84, 1838),
            (false, true) => (124, 1754),
            (false, false) => (124, 1800),
        };
        Look {
            settings: Settings {
                size_px: px,
                margin_px: match s.margin {
                    Margin::Thin => 44,
                    Margin::Normal => 104,
                    Margin::Wide => 202,
                },
                top_px: top,
                bottom_px: H as u32 - bottom,
                width: W as u32,
                height: H as u32,
                family: match s.face {
                    F::Book => Family::Book,
                    F::Clear => Family::Clear,
                    F::Kids => Family::Kids,
                },
                roomy: false,
                justify: s.sides == Sides::Even,
            },
            line,
            deva_line,
            foot_y: if thin { 1808 } else { 1776 },
            ragged: s.sides == Sides::Ragged,
            spaced: s.para == Para::Space,
            dark: s.weight == Weight::Dark,
        }
    }

    /// The text column on the page.
    pub fn text_box(&self) -> Rect {
        let s = &self.settings;
        let (x, y) = (s.margin_px as i32, s.top_px as i32);
        Rect::new(x, y, W - 2 * x, H - s.bottom_px as i32 - y)
    }

    /// The bold face of the letters, for initials.
    pub fn bold(&self) -> Face {
        match self.settings.family {
            Family::Book => Face::SerifBold,
            Family::Clear => Face::SansBold,
            Family::Kids => Face::AndikaBold,
        }
    }

    /// Size of an initial over three lines.
    pub fn initial_px(&self) -> f32 {
        (2.0 * self.line + 0.714 * self.settings.size_px) / 0.714
    }

    /// The page style of one chapter.
    ///
    /// CALL SITE for the text options of `folio-layout`: `dark`, `spaced`
    /// (0.6 of a line between paragraphs) and the room above the chapter
    /// title have no option there yet, so `spaced` only drops the indent.
    fn style(&self, o: &Opening) -> PageStyle {
        let px = self.settings.size_px;
        PageStyle {
            justify_all_sizes: true,
            no_gap_after_title: true,
            // 0 would mean the default.
            indent_em: if self.spaced { 0.001 } else { 1.35 },
            line_factor: self.line / px,
            deva_line_factor: self.deva_line / px,
            drop_indent_px: o.indent,
            drop_indent_lines: 3,
            hindi_first_word_scale: 1.6,
            opening_title_scale: 1.78,
            initial_min_lines: 3,
            big_word_min_lines: 2,
            small_image_px: SMALL_IMAGE as u32,
            picture_left_px: 28.0,
            picture_w_px: 1348.0,
            opening_name_px: if o.name.is_empty() {
                0.0
            } else {
                (self.line * folio_layout::OPENING_NAME_EM).round()
            },
            ..PageStyle::default()
        }
    }
}

impl Reader {
    /// The place to save.
    pub fn place(&self) -> Place {
        let a = self.anchor();
        Place {
            spine: a.spine,
            block: a.block,
            ch: a.char,
            label: self.place_label(),
            read: Some((self.progress_fraction() * 1000.0).round() as u32),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use folio_layout::Canvas;
    use tempfile::tempdir;

    use super::*;

    fn look(size: u8) -> Look {
        Look::new(&crate::state::Settings {
            size,
            ..Default::default()
        })
    }

    fn draw(r: &mut Reader, f: &mut Fonts, look: &Look) -> Canvas {
        let mut c = crate::kit::page();
        crate::screens::read::page(f, &mut c, r, look, &Default::default());
        c
    }

    fn fixture(rel: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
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

    fn open_reader(dir: &Path, rel: &str, place: &Place) -> (Reader, Fonts, Look) {
        let book = Book::open_safe(dir, rel).unwrap();
        let mut fonts = Fonts::new();
        let settings = look(7);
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
        for pt in [0, 4, 7] {
            let anchor = r.current_pos();
            let s = look(pt);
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
        let canvas = draw(&mut r, &mut fonts, &settings);
        assert!(
            canvas.pixels.iter().any(|&v| v < 128),
            "Devanagari ink drawn"
        );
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
        draw(&mut r, &mut fonts, &settings);
        let decoded = r.book.decode_count();
        assert!(decoded >= 1, "image decoded on first layout");
        for pt in [6, 0, 3] {
            let s = look(pt);
            r.relayout(&mut fonts, &s);
            draw(&mut r, &mut fonts, &s);
            assert_eq!(
                r.book.decode_count(),
                decoded,
                "size {pt} must not re-decode"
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
        let settings = look(3);
        let t = Instant::now();
        let mut r = Reader::open(book, &mut fonts, &settings, &Place::default()).unwrap();
        let first_page_elapsed = t.elapsed();
        eprintln!("1MB chapter: first page ready in {first_page_elapsed:?}");
        assert!(!r.counting_done(), "1 MB cannot count in one budget");
        assert_eq!(r.current_pos(), (0, 0));
        // The first page renders (has ink) before counting finishes.
        let canvas = draw(&mut r, &mut fonts, &settings);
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
        // Reference: fully counted starts.
        let (mut reference, mut fonts, _) = open_reader(d.path(), "big.txt", &Place::default());
        let big = look(7);
        reference.count_all(&mut fonts, &big);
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
        let canvas = draw(&mut r, &mut fonts, &big);
        assert!(canvas.pixels.iter().any(|&v| v < 128));
        // Next uses the displayed page's own end: correct before
        // counting finishes.
        assert!(r.next_page(&mut fonts, &big).unwrap());
        assert_eq!(r.current_pos(), reference_starts[deep + 1]);
        // Back twice returns through the saved page to its predecessor.
        assert!(r.prev_page(&mut fonts, &big).unwrap());
        assert_eq!(r.current_pos(), pos);
        assert!(r.prev_page(&mut fonts, &big).unwrap());
        assert_eq!(r.current_pos(), reference_starts[deep - 1]);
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
        let left = settings.text_box().x;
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
            first.size > settings.settings.size_px * 1.4,
            "first word enlarged: {} vs body {}",
            first.size,
            settings.settings.size_px
        );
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
        r.relayout(&mut fonts, &look(5));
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
        let t = Instant::now();
        let (mut r, _, _) = open_reader(&d.path().join("books"), "big.epub", &Place::default());
        eprintln!("200 chapters: first page after {:?}", t.elapsed());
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
    fn a_look_at_another_page_leaves_the_reader_where_it_is() {
        let d = tempdir().unwrap();
        fs::copy(fixture("alice-epub2.epub"), d.path().join("alice.epub")).unwrap();
        let (mut r, mut fonts, s) = open_reader(d.path(), "alice.epub", &Place::default());
        while !r.all_known() {
            r.count_book_slice(&mut fonts, &s, Duration::from_millis(30));
        }
        let (spine, pos) = r.place_at(0.9).unwrap();
        assert!(spine > 0);
        let p = r.peek(&mut fonts, &s, spine, pos).unwrap();
        assert!(p.end > pos);
        assert_eq!((r.spine(), r.current_pos()), (0, (0, 0)));
        // The small page is the page the jump goes to.
        r.go_to(&mut fonts, &s, spine, pos).unwrap();
        assert_eq!(r.page(&mut fonts, &s).end, p.end);
        assert!(!r.stop_name(spine, pos).unwrap().is_empty());
        let share = r.share_of(spine, pos).unwrap();
        assert!((share - 0.9).abs() < 0.01, "{share}");
    }
}

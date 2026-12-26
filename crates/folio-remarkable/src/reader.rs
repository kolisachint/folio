//! One open book of text: its chapter on screen, page breaks, the outline
//! and the place in the book. Drawing is in `book_page`; what touches do is
//! in `app::read`.
//!
//! Nothing here reads the whole book on a tap: pages and chapters are
//! counted in slices between messages ([`Reader::count_book_slice`]), and
//! what is not known yet is `None`.
//!
//! Two places. The *anchor* is the stored one: the first word of the page
//! the reader turned or jumped to. It moves only then, so changing a text
//! setting back and forth always comes back to the same page. The *page on
//! screen* is the page that holds the anchor at the settings of now. In a
//! very long chapter whose pages are not counted that far, it is laid out
//! from the anchor itself and falls in line at the next turn.

use std::rc::Rc;
use std::time::{Duration, Instant};

use folio_doc::{Block, Chapter};
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::{opening_title, Fonts, Page, PageTextLine, Pos};
use folio_parse::epub::TocItem;
use serde::{Deserialize, Serialize};

use crate::book::Book;
use crate::book_page::{bookmark_words, first_word, page_of, ChapterWords, Lang};
use crate::counts::{Counted, Known, LAYOUTS};
use crate::highlights::{block_text, ChapterText, HighlightStore};
use crate::state::{Bookmark, Place, Settings};

/// How long a chapter load counts pages before showing the page; the rest
/// is counted between messages.
const COUNT_BUDGET: Duration = Duration::from_millis(25);
/// How long the page of a place is looked for before the page is laid out
/// from the place itself, and the letters that can be counted in that time.
const SEAT_BUDGET: Duration = Duration::from_millis(300);
const SEAT_LETTERS: u64 = 60_000;

pub struct Reader {
    pub book: Book,
    pub rel: String,
    pub lang: Lang,
    /// This book's pen highlights (resolved per loaded chapter).
    pub highlights: HighlightStore,
    /// The chapter on screen.
    text: Text,
    words: ChapterWords,
    /// The chapters of Contents that start in it.
    here: Vec<Stop>,
    /// See the head of this file.
    anchor: Pos,
    /// Start of the page on screen.
    from: Pos,
    /// The page last laid out, with the settings it is for.
    laid: Option<(Pos, Settings, Rc<Page>)>,
    /// Page starts counted so far, from `(0, 0)`: a prefix of the
    /// chapter's pages until `count_done`.
    starts: Vec<Pos>,
    count_done: bool,
    turns: u64,
    /// Page starts of every chapter counted at this text setting.
    counted: Counted,
    /// The same for settings used before, newest last.
    before: Vec<(Settings, Counted)>,
    /// A chapter was counted since the counts were last written.
    unkept: bool,
    /// Another chapter being counted between messages.
    counting: Option<(Text, Vec<Pos>)>,
    /// The chapter [`Reader::peek`] last read.
    peeked: Option<Text>,
    toc: Vec<TocItem>,
    /// Chapter lengths and the table of contents: complete once every
    /// chapter was read, which happens between messages.
    outline: Option<Outline>,
    outlining: Outline,
    /// Rough chapter lengths, for the place in the book until then.
    sizes: Vec<u64>,
}

/// A chapter that pages are laid out from.
struct Text {
    spine: usize,
    chapter: Rc<Chapter>,
    /// Name above the chapter title when only the table of contents has it.
    name: String,
    cache: PageCache,
}

impl Text {
    fn load(book: &mut Book, spine: usize) -> Result<Text, String> {
        let chapter = book.chapter_safe(spine)?;
        Ok(Text {
            spine,
            name: opening_name_for(book.chapter_title(spine), &chapter),
            chapter,
            cache: PageCache::new(),
        })
    }

    fn page(
        &mut self,
        book: &mut Book,
        fonts: &mut Fonts,
        set: &Settings,
        lang: Lang,
        start: Pos,
    ) -> Page {
        let (s, style) = set.layout(lang, !self.name.is_empty());
        let (ch, cache) = (&self.chapter, &mut self.cache);
        paginate_cached_styled(fonts, &s, ch, start, &mut book.images(), cache, style)
    }

    /// The page after `page`; `None` when it is the chapter's last.
    fn next(page: &Page) -> Option<Pos> {
        (!page.at_chapter_end && page.end > page.start).then_some(page.end)
    }
}

/// One chapter in Contents. `start` and `len` are letters in the book.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    pub name: String,
    pub spine: usize,
    pub pos: Pos,
    pub start: u64,
    pub len: u64,
}

/// The chapters of a book and how long everything is, in letters. While it
/// is made it holds the first `blocks.len()` files.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Outline {
    /// Letters before each file of the book, and the whole book's at the
    /// end.
    before: Vec<u64>,
    /// Per file, letters before each block and at the end.
    blocks: Vec<Vec<u64>>,
    stops: Vec<Stop>,
}

impl Outline {
    /// A stored one can be used.
    pub fn is_sound(&self) -> bool {
        !self.stops.is_empty()
            && self.before.len() == self.blocks.len() + 1
            && self.blocks.iter().all(|b| !b.is_empty())
            && self.stops.iter().all(|s| s.spine < self.blocks.len())
    }

    #[cfg(test)]
    pub fn of_one_chapter(blocks: &[u64]) -> Outline {
        Outline {
            before: vec![0, blocks[blocks.len() - 1]],
            blocks: vec![blocks.to_vec()],
            stops: vec![Stop::default()],
        }
    }

    fn total(&self) -> u64 {
        self.before.last().copied().unwrap_or(0)
    }

    /// Letters before a place.
    fn offset(&self, spine: usize, pos: Pos) -> Option<u64> {
        let (base, end) = (*self.before.get(spine)?, *self.before.get(spine + 1)?);
        let blocks = self.blocks.get(spine)?;
        let block = blocks.get(pos.0 as usize).or(blocks.last())?;
        Some((base + block + u64::from(pos.1)).min(end))
    }

    /// The last stop at or before a place.
    fn stop_at(&self, spine: usize, pos: Pos) -> usize {
        self.stops
            .partition_point(|s| (s.spine, s.pos) <= (spine, pos))
            .saturating_sub(1)
    }

    fn add(&mut self, title: &str, files: usize, ch: &Chapter, toc: &[TocItem]) {
        if self.before.is_empty() {
            self.before.push(0);
        }
        let i = self.blocks.len();
        let base = self.total();
        let mut at_block = Vec::with_capacity(ch.blocks.len() + 1);
        let mut n = 0u64;
        for b in &ch.blocks {
            at_block.push(n);
            n += b.text_len() as u64;
        }
        at_block.push(n);
        for mut s in stops_of(i, files, ch, toc) {
            s.start = base + at_block[(s.pos.0 as usize).min(ch.blocks.len())];
            self.stops.push(s);
        }
        self.blocks.push(at_block);
        self.before.push(base + n);
        if self.blocks.len() < files {
            return;
        }
        if self.stops.is_empty() {
            self.stops.push(Stop {
                name: title.to_string(),
                ..Stop::default()
            });
        }
        self.stops.sort_by_key(|s| (s.spine, s.pos));
        self.stops.dedup_by_key(|s| (s.spine, s.pos));
        for i in 0..self.stops.len() {
            let end = self.stops.get(i + 1).map_or(self.total(), |s| s.start);
            self.stops[i].len = end.saturating_sub(self.stops[i].start);
        }
    }
}

/// The chapters that start in file `i` of a book of `files`: what the table
/// of contents says; without one, one for each file; in a book of one file
/// its headings.
fn stops_of(i: usize, files: usize, ch: &Chapter, toc: &[TocItem]) -> Vec<Stop> {
    let stop = |name: String, pos: Pos| Stop {
        name,
        spine: i,
        pos,
        ..Stop::default()
    };
    let mut out = Vec::new();
    if !toc.is_empty() {
        for t in toc.iter().filter(|t| t.spine == i) {
            let block = t
                .fragment
                .as_ref()
                .and_then(|f| ch.anchors.iter().find(|(id, _)| id == f))
                .map_or(0, |&(_, b)| b.min(ch.blocks.len()) as u32);
            out.push(stop(t.title.trim().to_string(), (block, 0)));
        }
    } else {
        let heads = ch.blocks.iter().enumerate().filter_map(|(b, x)| match x {
            Block::Heading { level, .. } if *level <= 2 => Some((b as u32, one_line(x))),
            _ => None,
        });
        if files == 1 {
            out.extend(heads.map(|(b, name)| stop(name, (b, 0))));
        } else if ch.blocks.iter().any(|b| b.text_len() > 0) {
            let first = heads.map(|h| h.1).find(|h| !h.is_empty());
            let name = opening_title(ch).map(|t| t.1).filter(|t| !t.is_empty());
            let name = name.or(first).unwrap_or_else(|| format!("Part {}", i + 1));
            out.push(stop(name, (0, 0)));
        }
    }
    out.retain(|s| !s.name.is_empty());
    out.sort_by_key(|s| s.pos);
    out.dedup_by_key(|s| s.pos);
    out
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
/// title without a number and the table of contents knows more than that
/// title.
fn opening_name_for(toc: Option<String>, ch: &Chapter) -> String {
    if folio_layout::opening_headings(ch) != 1 {
        return String::new();
    }
    let Some((label, title)) = opening_title(ch) else {
        return String::new();
    };
    let Some(toc) = toc.filter(|_| label.is_empty() && !carries_number(&title)) else {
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

fn one_line(b: &Block) -> String {
    let text = block_text(b);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Letters of `ch` before `pos`.
fn letters_before(ch: &Chapter, pos: Pos) -> u64 {
    let blocks = ch.blocks.iter().take(pos.0 as usize);
    blocks.map(|b| b.text_len() as u64).sum::<u64>() + u64::from(pos.1)
}

/// The place `at` letters into a chapter whose blocks start at `before`.
fn place_in(before: &[u64], at: u64) -> Pos {
    let block = before.partition_point(|&b| b <= at).saturating_sub(1);
    (block as u32, (at - before[block]) as u32)
}

/// The place about `letters` before `pos`, at the start of a paragraph or
/// inside a long one.
fn back_by(ch: &Chapter, pos: Pos, letters: u64) -> Pos {
    let mut left = letters.saturating_sub(u64::from(pos.1));
    if left == 0 {
        return (pos.0, pos.1 - letters as u32);
    }
    for b in (0..(pos.0 as usize).min(ch.blocks.len())).rev() {
        let len = ch.blocks[b].text_len() as u64;
        if len >= left {
            // Not worth cutting a short paragraph.
            let at = if len > 1500 { (len - left) as u32 } else { 0 };
            return (b as u32, at);
        }
        left -= len;
    }
    (0, 0)
}

impl Reader {
    pub fn open(
        book: Book,
        fonts: &mut Fonts,
        set: &Settings,
        place: &Place,
    ) -> Result<Reader, String> {
        Reader::open_known(book, fonts, set, place, None)
    }

    /// Opens a book at its saved place. `known`: what was kept of the last
    /// time.
    pub fn open_known(
        mut book: Book,
        fonts: &mut Fonts,
        set: &Settings,
        place: &Place,
        known: Option<Known>,
    ) -> Result<Reader, String> {
        let files = book.spine_len().max(1);
        let spine = (place.spine as usize).min(files - 1);
        let text = Text::load(&mut book, spine)?;
        let known = known.filter(|k| k.outline.blocks.len() == files);
        let lang = match &known {
            Some(k) => k.lang,
            None => guess_lang(&mut book, &text.chapter),
        };
        let mut r = Reader {
            rel: book.rel.clone(),
            lang,
            highlights: HighlightStore::default(),
            words: ChapterWords::default(),
            here: Vec::new(),
            anchor: (0, 0),
            from: (0, 0),
            laid: None,
            starts: vec![(0, 0)],
            count_done: false,
            turns: 0,
            counted: vec![None; files],
            before: Vec::new(),
            unkept: false,
            counting: None,
            peeked: None,
            toc: book.toc(),
            outline: None,
            outlining: Outline::default(),
            sizes: book.spine_sizes(),
            text,
            book,
        };
        if let Some(k) = known {
            r.outline = Some(k.outline);
            r.before = k.layouts;
            r.take_counts(set);
        }
        r.enter_chapter();
        // A saved place past the end of the chapter (another file by the
        // same name) shows the chapter from its start.
        let at = (place.block, place.ch);
        r.anchor = if at.0 as usize <= r.text.chapter.blocks.len() {
            at
        } else {
            (0, 0)
        };
        r.seat(fonts, set);
        // A small book is known whole before its first showing.
        r.outline_slice(COUNT_BUDGET);
        Ok(r)
    }

    /// The parts of the state that belong to the chapter just loaded.
    fn enter_chapter(&mut self) {
        let i = self.text.spine;
        let known = self.counted.get(i).cloned().flatten();
        self.count_done = known.is_some();
        self.starts = known.unwrap_or_else(|| vec![(0, 0)]);
        self.laid = None;
        self.words = ChapterWords::new(&self.text.chapter);
        self.here = stops_of(i, self.counted.len(), &self.text.chapter, &self.toc);
        self.resolve_current_spine();
    }

    /// Shows chapter `spine`; the caller seats the page.
    fn load_spine(&mut self, spine: usize) -> Result<(), String> {
        let spine = spine.min(self.counted.len() - 1);
        self.text = match self.peeked.take().filter(|t| t.spine == spine) {
            Some(t) => t,
            None => Text::load(&mut self.book, spine)?,
        };
        self.enter_chapter();
        Ok(())
    }

    // ------------------------------------------------------------- pages

    /// The page that starts at `start`.
    fn lay(&mut self, fonts: &mut Fonts, set: &Settings, start: Pos) -> Rc<Page> {
        let same = |(at, s, _): &&(Pos, Settings, Rc<Page>)| {
            *at == start && s.same_pages(set) && s.weight == set.weight
        };
        if let Some((_, _, p)) = self.laid.as_ref().filter(same) {
            return p.clone();
        }
        let p = Rc::new(self.text.page(&mut self.book, fonts, set, self.lang, start));
        self.laid = Some((start, *set, p.clone()));
        p
    }

    /// The page on screen.
    pub fn page(&mut self, fonts: &mut Fonts, set: &Settings) -> Rc<Page> {
        self.lay(fonts, set, self.from)
    }

    /// Starts of the page on screen and of the one after it. The second is
    /// known once the page was laid out.
    pub fn page_range(&self) -> (Pos, Pos) {
        let end = self.laid.as_ref().filter(|l| l.0 == self.from);
        (self.from, end.map_or(self.from, |l| l.2.end))
    }

    /// Finds the page that holds the anchor. Pages are counted up to it,
    /// but not for long.
    fn seat(&mut self, fonts: &mut Fonts, set: &Settings) {
        let started = Instant::now();
        let last = |r: &Reader| r.starts[r.starts.len() - 1];
        let far = letters_before(&self.text.chapter, self.anchor)
            .saturating_sub(letters_before(&self.text.chapter, last(self)));
        if far < SEAT_LETTERS {
            while !self.count_done && last(self) < self.anchor && started.elapsed() < SEAT_BUDGET {
                self.count_one_page(fonts, set);
            }
        }
        self.from = if self.count_done || last(self) >= self.anchor {
            self.starts[page_of(&self.starts, self.anchor)]
        } else {
            self.anchor
        };
    }

    /// The reader has gone to the page at `from`: this is the place now.
    fn arrive(&mut self, from: Pos) {
        self.from = from;
        self.anchor = match from.1 {
            0 => from,
            // Not inside a word that was cut in two.
            _ => first_word(&self.text.chapter, from, (from.0, u32::MAX)),
        };
    }

    /// Lays out the last counted page to learn the next start.
    /// Returns true when that page was the chapter's last.
    fn count_one_page(&mut self, fonts: &mut Fonts, set: &Settings) -> bool {
        if self.count_done {
            return true;
        }
        let last = self.starts[self.starts.len() - 1];
        let p = match last == self.from {
            true => self.lay(fonts, set, last),
            false => Rc::new(self.text.page(&mut self.book, fonts, set, self.lang, last)),
        };
        match Text::next(&p) {
            Some(end) => self.starts.push(end),
            None => {
                self.count_done = true;
                self.counted[self.text.spine] = Some(self.starts.clone());
                self.unkept = true;
            }
        }
        self.count_done
    }

    /// Counts more pages of the chapter on screen for up to `budget`.
    /// Returns true when it is counted.
    pub fn count_slice(&mut self, fonts: &mut Fonts, set: &Settings, budget: Duration) -> bool {
        let started = Instant::now();
        while !self.count_one_page(fonts, set) && started.elapsed() < budget {}
        self.count_done
    }

    /// Counts to the end of the chapter.
    pub fn count_all(&mut self, fonts: &mut Fonts, set: &Settings) {
        while !self.count_one_page(fonts, set) {}
    }

    /// Counts pages of the whole book for up to `budget`: the chapter
    /// on screen first, then the outline, then the other chapters.
    /// Returns true when this call finished the last of it.
    pub fn count_book_slice(
        &mut self,
        fonts: &mut Fonts,
        set: &Settings,
        budget: Duration,
    ) -> bool {
        if self.all_known() {
            return false;
        }
        let started = Instant::now();
        self.count_slice(fonts, set, budget);
        if started.elapsed() < budget {
            self.outline_slice(budget - started.elapsed());
        }
        while started.elapsed() < budget {
            let next = self.counting.take().or_else(|| self.next_uncounted());
            let Some((mut t, mut starts)) = next else {
                break;
            };
            let last = starts[starts.len() - 1];
            let p = t.page(&mut self.book, fonts, set, self.lang, last);
            match Text::next(&p) {
                Some(end) => {
                    starts.push(end);
                    self.counting = Some((t, starts));
                }
                None => {
                    self.counted[t.spine] = Some(starts);
                    self.unkept = true;
                }
            }
        }
        self.all_known()
    }

    /// Loads the next chapter to count. An unreadable one is one page,
    /// as it is when shown.
    fn next_uncounted(&mut self) -> Option<(Text, Vec<Pos>)> {
        let here = self.text.spine;
        let spine = (0..self.counted.len()).find(|&i| i != here && self.counted[i].is_none())?;
        let t = Text::load(&mut self.book, spine).unwrap_or_else(|_| Text {
            spine,
            chapter: Rc::default(),
            name: String::new(),
            cache: PageCache::new(),
        });
        Some((t, vec![(0, 0)]))
    }

    /// Every chapter is counted and the outline is complete.
    pub fn all_known(&self) -> bool {
        self.outline.is_some() && self.all_counted()
    }

    pub fn all_counted(&self) -> bool {
        self.counted.iter().all(|c| c.is_some())
    }

    pub fn counting_done(&self) -> bool {
        self.count_done
    }

    /// What is worth keeping for the next time: with the outline known,
    /// every chapter counted since the last [`Reader::counts_kept`].
    pub fn to_keep(&self, set: &Settings) -> Option<(&Outline, Vec<(Settings, Counted)>)> {
        let outline = self.outline.as_ref().filter(|_| self.unkept)?;
        let mut l = self.before.clone();
        l.retain(|(_, c)| c.iter().any(|c| c.is_some()));
        l.push((*set, self.counted.clone()));
        Some((outline, l))
    }

    /// The counts at the settings of now.
    #[cfg(test)]
    pub fn to_keep_all(&self, set: &Settings) -> (Settings, Counted) {
        (*set, self.counted.clone())
    }

    /// [`Reader::to_keep`] is on the disk.
    pub fn counts_kept(&mut self) {
        self.unkept = false;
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
        let starts = self.counted.get(spine)?.as_ref()?;
        let before: usize = self.counted[..spine]
            .iter()
            .flatten()
            .map(|s| s.len())
            .sum();
        Some(before + page_of(starts, pos) + 1)
    }

    /// Number of the page on screen and of all pages, once every chapter
    /// is counted at this text setting.
    pub fn page_numbers(&self) -> Option<(usize, usize)> {
        Some((
            self.book_page_of(self.text.spine, self.from)?,
            self.book_pages()?,
        ))
    }

    // ------------------------------------------------------------- moving

    /// The text settings are now `set`; `old` are those before. The anchor
    /// stays, and the page that holds it is shown.
    pub fn relayout(&mut self, fonts: &mut Fonts, old: &Settings, set: &Settings) {
        if old.same_pages(set) {
            return;
        }
        let files = self.counted.len();
        let done = std::mem::replace(&mut self.counted, vec![None; files]);
        if done.iter().any(|c| c.is_some()) {
            self.before.push((*old, done));
        }
        self.take_counts(set);
        self.counting = None;
        self.laid = None;
        let known = self.counted[self.text.spine].clone();
        self.count_done = known.is_some();
        self.starts = known.unwrap_or_else(|| vec![(0, 0)]);
        self.seat(fonts, set);
    }

    /// Takes the page starts of settings used before.
    fn take_counts(&mut self, set: &Settings) {
        if let Some(i) = self.before.iter().rposition(|(s, _)| s.same_pages(set)) {
            let (_, c) = self.before.remove(i);
            if c.len() == self.counted.len() {
                self.counted = c;
            }
        }
        while self.before.len() >= LAYOUTS {
            self.before.remove(0);
        }
    }

    /// To the next page. False at the end of the book.
    pub fn next_page(&mut self, fonts: &mut Fonts, set: &Settings) -> Result<bool, String> {
        let p = self.page(fonts, set);
        let Some(end) = Text::next(&p) else {
            if self.text.spine + 1 >= self.counted.len() {
                return Ok(false);
            }
            self.load_spine(self.text.spine + 1)?;
            self.arrive((0, 0));
            self.turns += 1;
            return Ok(true);
        };
        if self.starts.last() == Some(&self.from) && !self.count_done {
            self.starts.push(end);
        }
        // A page laid out from the anchor falls in line again as soon as
        // the counted pages reach it: a few lines may show twice, none is
        // left out.
        let counted = self.starts[page_of(&self.starts, end)];
        let known = self.count_done || self.starts[self.starts.len() - 1] >= end;
        self.arrive(if known && counted > self.from {
            counted
        } else {
            end
        });
        self.turns += 1;
        Ok(true)
    }

    /// To the page before. False at the start of the book.
    pub fn prev_page(&mut self, fonts: &mut Fonts, set: &Settings) -> Result<bool, String> {
        if self.from == (0, 0) {
            if self.text.spine == 0 {
                return Ok(false);
            }
            self.load_spine(self.text.spine - 1)?;
            self.count_slice(fonts, set, SEAT_BUDGET);
            let end = (self.text.chapter.blocks.len() as u32, 0);
            let at = match self.count_done {
                true => self.starts[self.starts.len() - 1],
                false => self.page_before(fonts, set, end),
            };
            self.arrive(at);
        } else {
            let known = self.count_done || self.starts[self.starts.len() - 1] >= self.from;
            let i = page_of(&self.starts, self.from);
            let at = match known {
                // It was laid out from inside this page.
                true if self.starts[i] < self.from => self.starts[i],
                true => self.starts[i.saturating_sub(1)],
                false => self.page_before(fonts, set, self.from),
            };
            self.arrive(at);
        }
        self.turns += 1;
        Ok(true)
    }

    /// The start of the page that ends at `end`, or as little after it as
    /// can be, in a chapter whose pages are not counted that far.
    fn page_before(&mut self, fonts: &mut Fonts, set: &Settings, end: Pos) -> Pos {
        let per_page = {
            let g = set.geometry(self.lang);
            let lines = g.text.h as f32 / g.line_h;
            (lines * g.text.w as f32 / (g.size * 0.42)) as u64
        };
        // Every line of the text before `end`, from about two pages back.
        let mut at = back_by(&self.text.chapter, end, per_page * 2);
        let mut page = |at| self.text.page(&mut self.book, fonts, set, self.lang, at);
        let mut lines = Vec::new();
        while at < end {
            let p = page(at);
            lines.push(at);
            let l = p.text_lines();
            let start = |l: &PageTextLine| l.spans.first().map(|s| (l.block, s.char));
            lines.extend(l.iter().filter_map(start).filter(|s| *s > at && *s < end));
            match Text::next(&p) {
                Some(next) => at = next,
                None => break,
            }
        }
        lines.dedup();
        let i = lines.partition_point(|&s| page(s).end < end);
        lines.get(i).copied().unwrap_or(at)
    }

    /// Shows the page that holds `pos` of chapter `spine`.
    pub fn go_to(
        &mut self,
        fonts: &mut Fonts,
        set: &Settings,
        spine: usize,
        pos: Pos,
    ) -> Result<(), String> {
        if spine != self.text.spine {
            self.load_spine(spine)?;
        }
        self.anchor = pos;
        self.seat(fonts, set);
        Ok(())
    }

    /// Back to the first page of the book.
    pub fn restart(&mut self, fonts: &mut Fonts, set: &Settings) -> Result<(), String> {
        self.go_to(fonts, set, 0, (0, 0))
    }

    /// The next turn that way goes into another chapter, as far as is known
    /// without laying out a page.
    pub fn at_chapter_edge(&self, forward: bool) -> bool {
        if !forward {
            return self.from == (0, 0);
        }
        match self.laid.as_ref().filter(|l| l.0 == self.from) {
            Some((_, _, p)) => Text::next(p).is_none(),
            None => true,
        }
    }

    /// Page turns so far, for the full clean every few pages.
    pub fn turns(&self) -> u64 {
        self.turns
    }

    /// The page that holds a place anywhere in the book, laid out for a
    /// look at it: the reader stays where it is. One other chapter is kept,
    /// so a finger can move over its pages. Also the name above its title.
    pub fn peek(
        &mut self,
        fonts: &mut Fonts,
        set: &Settings,
        spine: usize,
        pos: Pos,
    ) -> Result<(Page, String), String> {
        // The start of its page when the pages are counted.
        let starts = match spine == self.text.spine {
            true if self.count_done => Some(&self.starts),
            true => None,
            false => self.counted.get(spine).and_then(|s| s.as_ref()),
        };
        let start = starts.map_or((pos.0, 0), |s| s[page_of(s, pos)]);
        let t = if spine == self.text.spine {
            &mut self.text
        } else {
            if self.peeked.as_ref().is_none_or(|p| p.spine != spine) {
                self.peeked = Some(Text::load(&mut self.book, spine)?);
            }
            match &mut self.peeked {
                Some(t) => t,
                None => return Err("no such chapter".into()),
            }
        };
        let page = t.page(&mut self.book, fonts, set, self.lang, start);
        Ok((page, t.name.clone()))
    }

    // -------------------------------------------------- the place in words

    /// The chapter on screen: its place in the book's files.
    pub fn spine(&self) -> usize {
        self.text.spine
    }

    pub fn chapter(&self) -> &Chapter {
        &self.text.chapter
    }

    /// The stored place in the chapter.
    pub fn current_pos(&self) -> Pos {
        self.anchor
    }

    /// Name above the chapter title when only the table of contents has it.
    pub fn opening_name(&self) -> &str {
        &self.text.name
    }

    /// The first place on the page that is not a heading: a chapter whose
    /// title opens the page has begun, one that starts lower has not.
    fn label_pos(&self) -> Pos {
        let (from, end) = self.page_range();
        let heading = |b: u32| {
            matches!(
                self.text.chapter.blocks.get(b as usize),
                Some(Block::Heading { .. })
            )
        };
        let mut at = from;
        while at.1 == 0 && heading(at.0) {
            at.0 += 1;
        }
        if at < end {
            at
        } else {
            from
        }
    }

    /// The chapter of Contents on screen that starts in this file.
    fn stop_here(&self) -> Option<&Stop> {
        let at = self.label_pos();
        self.here.iter().rfind(|s| s.pos <= at)
    }

    /// The chapter on screen, for the bottom line.
    pub fn chapter_label(&self) -> String {
        if let Some(s) = self.stop_here() {
            return s.name.clone();
        }
        // It goes on from an earlier file.
        let spine = self.text.spine;
        if let Some(t) = self.toc.iter().rfind(|t| t.spine < spine) {
            return t.title.trim().to_string();
        }
        let heading = self.text.chapter.heading_at_or_before(self.from.0 as usize);
        match heading {
            Some(h) => h.split_whitespace().collect::<Vec<_>>().join(" "),
            None if self.counted.len() > 1 && self.toc.is_empty() => format!("Part {}", spine + 1),
            None => self.book.title.clone(),
        }
    }

    /// The chapter's number and title apart: "Chapter Seven" and "A Mad
    /// Tea-Party". The number is empty when the book has none.
    fn chapter_parts(&self) -> (String, String) {
        let label = self.chapter_label();
        let opens = self.stop_here().is_none_or(|s| s.pos.0 == 0);
        if !opens || self.here.len() > 1 {
            return (String::new(), label);
        }
        match opening_title(&self.text.chapter) {
            Some((n, t)) if !n.is_empty() && !t.is_empty() => (n, t),
            Some((_, t)) if !self.text.name.is_empty() => (self.text.name.clone(), t),
            _ => (String::new(), label),
        }
    }

    /// The chapter on screen as the tools name it: "Chapter Seven: A Mad
    /// Tea-Party".
    pub fn where_text(&self) -> String {
        match self.chapter_parts() {
            (n, t) if n.is_empty() => t,
            (n, t) => format!("{n}: {t}"),
        }
    }

    /// The place as Home names it: "Chapter Seven · page 41 / 84".
    pub fn place_label(&self) -> String {
        let (n, t) = self.chapter_parts();
        let mut name = if n.is_empty() { t } else { n };
        // Home says the title of the book already.
        if name == self.book.title {
            name.clear();
        }
        // The word the prototype has; Hindi says पृष्ठ, Marathi पान.
        let page = match self.lang {
            Lang::Indic if self.is_marathi() => "पान",
            Lang::Indic => "पृष्ठ",
            _ => "page",
        };
        let num = |n| self.lang.digits(n);
        let page = match self.page_numbers() {
            Some((p, all)) => format!("{page} {} / {}", num(p), num(all)),
            None => String::new(),
        };
        let dot = if name.is_empty() || page.is_empty() {
            ""
        } else {
            " · "
        };
        format!("{name}{dot}{page}")
    }

    /// Told from words that are common in one of the two and not used in
    /// the other.
    fn is_marathi(&self) -> bool {
        let mut n = 0i32;
        for b in self.text.chapter.blocks.iter().take(40) {
            for w in block_text(b).split_whitespace() {
                match w.trim_matches(|c: char| !c.is_alphanumeric() && c != 'ं') {
                    "आहे" | "होते" | "होती" | "होता" | "आणि" | "नाही" | "मी" | "ते" | "ती" => {
                        n += 1
                    }
                    "है" | "हैं" | "था" | "थी" | "थे" | "और" | "नहीं" | "मैं" | "वह" | "का" | "की" => {
                        n -= 1
                    }
                    _ => {}
                }
            }
        }
        n > 0
    }

    /// Minutes of reading from this page to the end of the chapter; `None`
    /// when the chapter ends here.
    pub fn minutes_left(&self) -> Option<u32> {
        let ch = &self.text.chapter;
        let end = self.page_range().1;
        let at = self.label_pos();
        let last = (ch.blocks.len() as u32, 0);
        let to = self.here.iter().map(|s| s.pos).find(|p| *p > at);
        let to = to.unwrap_or(last);
        (end < to).then(|| self.words.minutes(ch, end, to))
    }

    /// Share of the book before the page on screen. By letters,
    /// so it is the same at every text setting; by the sizes of the files
    /// until every chapter was read once. Never reads a chapter.
    pub fn progress_fraction(&self) -> f32 {
        self.fraction_to(self.from)
    }

    /// The same share at the end of the page, for the page edge.
    pub fn fraction_read(&self) -> f32 {
        self.fraction_to(self.page_range().1.max(self.from))
    }

    fn fraction_to(&self, from: Pos) -> f32 {
        let spine = self.text.spine;
        if let Some(o) = &self.outline {
            let at = o.offset(spine, from).unwrap_or(0);
            return (at as f64 / o.total().max(1) as f64) as f32;
        }
        let ch = &self.text.chapter;
        let len = letters_before(ch, (ch.blocks.len() as u32, 0));
        let part = letters_before(ch, from) as f64 / len.max(1) as f64;
        let all: u64 = self.sizes.iter().sum();
        let before: u64 = self.sizes.iter().take(spine).sum();
        let own = self.sizes.get(spine).copied().unwrap_or(0);
        ((before as f64 + own as f64 * part.min(1.0)) / all.max(1) as f64) as f32
    }

    // ------------------------------------------------------------ outline

    /// Reads chapters for the outline for up to `budget`, at least one.
    /// Returns true when it is complete.
    pub fn outline_slice(&mut self, budget: Duration) -> bool {
        let started = Instant::now();
        while self.outline.is_none() {
            let (i, files) = (self.outlining.blocks.len(), self.counted.len());
            let ch = match i == self.text.spine {
                true => self.text.chapter.clone(),
                false => self.book.chapter_safe(i).unwrap_or_default(),
            };
            self.outlining.add(&self.book.title, files, &ch, &self.toc);
            if i + 1 == files {
                self.outline = Some(std::mem::take(&mut self.outlining));
            }
            if started.elapsed() >= budget {
                break;
            }
        }
        self.outline.is_some()
    }

    /// The outline when it is known; never reads a chapter.
    pub fn known_stops(&self) -> Option<&[Stop]> {
        self.outline.as_ref().map(|o| o.stops.as_slice())
    }

    /// Chapters for Contents, in order, and whether their places are exact.
    /// Before every chapter was read they are the table of contents as it
    /// stands, and `pos.1` counts the rows of one file:
    /// [`Reader::find_stop`] then finds the place.
    pub fn stops(&self) -> (Vec<Stop>, bool) {
        if let Some(l) = self.known_stops() {
            return (l.to_vec(), true);
        }
        let mut l: Vec<Stop> = Vec::new();
        for t in self.toc.iter().filter(|t| !t.title.trim().is_empty()) {
            l.push(Stop {
                name: t.title.trim().to_string(),
                spine: t.spine,
                ..Stop::default()
            });
        }
        l.sort_by_key(|s| s.spine);
        if l.is_empty() {
            l = self.outlining.stops.clone();
        }
        for i in 1..l.len() {
            if l[i].spine == l[i - 1].spine {
                l[i].pos = (0, l[i - 1].pos.1 + 1);
            } else {
                l[i].pos = (0, 0);
            }
        }
        if l.is_empty() {
            l.push(Stop {
                name: self.book.title.clone(),
                ..Stop::default()
            });
        }
        (l, false)
    }

    /// The place of the `nth` row of a file. Reads the file.
    pub fn find_stop(&mut self, spine: usize, nth: usize) -> Pos {
        let files = self.counted.len();
        let row = self.toc.iter().filter(|t| t.spine == spine);
        let row = row.filter(|t| !t.title.trim().is_empty()).nth(nth).cloned();
        let Some(ch) = self.chapter_of(spine) else {
            return (0, 0);
        };
        let l = stops_of(spine, files, &ch, row.as_slice());
        let l = match row {
            Some(_) => l.first(),
            None => l.get(nth),
        };
        l.map_or((0, 0), |s| s.pos)
    }

    /// The chapter on screen, by its place in [`Reader::stops`].
    pub fn current_stop(&self) -> usize {
        if let Some(o) = &self.outline {
            return o.stop_at(self.text.spine, self.label_pos());
        }
        let (l, _) = self.stops();
        let here = self.stop_here().map(|s| s.name.as_str());
        l.iter()
            .position(|s| s.spine == self.text.spine && Some(s.name.as_str()) == here)
            .unwrap_or_else(|| {
                l.partition_point(|s| s.spine < self.text.spine)
                    .saturating_sub(1)
            })
    }

    /// The name of the chapter a place is in, once the outline is known.
    pub fn stop_name(&self, spine: usize, pos: Pos) -> Option<String> {
        let o = self.outline.as_ref()?;
        // A place on the heading itself belongs to the chapter below it.
        o.stops.get(o.stop_at(spine, pos)).map(|s| s.name.clone())
    }

    /// Where the chapters start, as shares of the book, without the first.
    /// Empty until the outline is known.
    pub fn tick_fractions(&self) -> Vec<f32> {
        let Some(o) = &self.outline else {
            return Vec::new();
        };
        let all = o.total().max(1) as f64;
        o.stops
            .iter()
            .skip(1)
            .map(|s| (s.start as f64 / all) as f32)
            .collect()
    }

    /// Share of the book before a place in any chapter, once the outline is
    /// known.
    pub fn share_of(&self, spine: usize, pos: Pos) -> Option<f32> {
        let o = self.outline.as_ref()?;
        Some((o.offset(spine, pos)? as f64 / o.total().max(1) as f64) as f32)
    }

    /// The place at a share of the book. Until the outline is known it
    /// goes by the sizes of the files and reads one chapter.
    pub fn place_at(&mut self, share: f32) -> Option<(usize, Pos)> {
        let share = f64::from(share.clamp(0.0, 1.0));
        if let Some(o) = &self.outline {
            let at = ((o.total() as f64 * share) as u64).min(o.total().checked_sub(1)?);
            let spine = o.before.partition_point(|&b| b <= at).saturating_sub(1);
            return Some((spine, place_in(o.blocks.get(spine)?, at - o.before[spine])));
        }
        let all: u64 = self.sizes.iter().sum();
        let mut left = ((all as f64 * share) as u64).min(all.checked_sub(1)?);
        let mut spine = 0;
        while left >= self.sizes[spine] {
            left -= self.sizes[spine];
            spine += 1;
        }
        let part = left as f64 / self.sizes[spine] as f64;
        let ch = self.chapter_of(spine)?;
        let mut before = Vec::with_capacity(ch.blocks.len() + 1);
        let mut n = 0;
        for b in &ch.blocks {
            before.push(n);
            n += b.text_len() as u64;
        }
        before.push(n);
        Some((spine, place_in(&before, (n as f64 * part) as u64)))
    }

    /// A chapter of the book, from the ones at hand if it is there.
    fn chapter_of(&mut self, spine: usize) -> Option<Rc<Chapter>> {
        if spine == self.text.spine {
            return Some(self.text.chapter.clone());
        }
        if self.peeked.as_ref().is_none_or(|p| p.spine != spine) {
            self.peeked = Some(Text::load(&mut self.book, spine).ok()?);
        }
        self.peeked.as_ref().map(|t| t.chapter.clone())
    }

    /// A bookmark with its words, at the place where they are now.
    pub fn find_mark(&mut self, m: &Bookmark) -> Bookmark {
        let Some(ch) = self.chapter_of(m.spine as usize) else {
            return m.clone();
        };
        let (block, at) = m.find(&ch);
        let mut m = Bookmark {
            block,
            ch: at,
            ..m.clone()
        };
        if m.words.is_empty() {
            m.words = bookmark_words(&ch, (block, at));
        }
        m
    }

    // --------------------------------------------------------- highlights

    /// Resolves stored highlights against the loaded chapter's text.
    pub fn resolve_current_spine(&mut self) {
        let spine = self.text.spine as u32;
        if self.highlights.highlights.iter().any(|h| h.spine == spine) {
            let ct = ChapterText::build(&self.text.chapter);
            self.highlights.resolve_spine_text(spine, &ct);
        }
    }

    /// The highlights in the chapter on screen, by their index in the
    /// store.
    pub fn highlight_ranges(&self) -> Vec<(usize, (Pos, Pos))> {
        // Those of chapters seen before are still resolved.
        let spine = self.text.spine as u32;
        let l = self.highlights.highlights.iter().enumerate();
        l.filter(|(_, h)| h.spine == spine)
            .filter_map(|(i, h)| Some((i, h.resolved?)))
            .collect()
    }

    /// The body of the book is in Hindi or Marathi.
    pub fn devanagari(&self) -> bool {
        self.lang == Lang::Indic
    }

    /// The place to save.
    pub fn place(&self) -> Place {
        Place {
            spine: self.text.spine as u32,
            block: self.anchor.0,
            ch: self.anchor.1,
            label: self.place_label(),
            read: Some((self.progress_fraction() * 1000.0).round() as u32),
            ..Default::default()
        }
    }
}

/// The language of the book, from the chapter it opens at, or from its
/// longest file when that has hardly any text (a title page).
fn guess_lang(book: &mut Book, ch: &Chapter) -> Lang {
    let letters: usize = ch.blocks.iter().take(50).map(|b| b.text_len()).sum();
    if letters >= 400 || book.spine_len() < 2 {
        return Lang::of_chapter(ch);
    }
    let sizes = book.spine_sizes();
    let longest = (0..sizes.len()).max_by_key(|&i| sizes[i].min(60_000));
    match longest.map(|i| book.chapter_safe(i)) {
        Some(Ok(long)) => Lang::of_chapter(&long),
        _ => Lang::of_chapter(ch),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use folio_layout::Canvas;
    use tempfile::tempdir;

    use super::*;

    fn look(size: u8) -> Settings {
        Settings {
            size,
            ..Default::default()
        }
    }

    fn draw(r: &mut Reader, f: &mut Fonts, set: &Settings) -> Canvas {
        let page = r.page(f, set);
        let info = crate::book_page::PageInfo {
            set: *set,
            lang: r.lang,
            ..Default::default()
        };
        crate::book_page::draw(f, &page, &info).canvas
    }

    impl Reader {
        /// The page on screen, counted in its chapter.
        fn idx(&self) -> usize {
            page_of(&self.starts, self.from)
        }
        fn read_all(&mut self) {
            while !self.outline_slice(Duration::from_secs(9)) {}
        }
    }

    fn know_all(r: &mut Reader, fonts: &mut Fonts, set: &Settings) {
        while !r.all_known() {
            r.count_book_slice(fonts, set, Duration::from_millis(30));
        }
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

    fn open_reader(dir: &Path, rel: &str, place: &Place) -> (Reader, Fonts, Settings) {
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
        assert_eq!(r.idx(), 0);
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.idx(), 1);
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.idx(), 2);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.idx(), 1);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.idx(), 0);
        assert!(!r.prev_page(&mut fonts, &settings).unwrap(), "at the start");
        // Settings page chain: pages advance monotonically.
        let mut last = (0u32, 0u32);
        for _ in 0..r.starts.len() {
            let pos = r.from;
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
        while r.spine() == 0 {
            assert!(r.next_page(&mut fonts, &settings).unwrap());
        }
        assert_eq!(r.spine(), 1);
        assert_eq!(r.idx(), 0);
        // Back across the boundary lands on chapter 0's last page.
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.spine(), 0);
        assert_eq!(r.idx(), r.starts.len() - 1);
        // And forward again.
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.spine(), 1);
    }

    fn settings_to_try() -> Vec<Settings> {
        use crate::state::{Face, Lines, Margin, Para, Quick, Sides};
        let t = Settings::default();
        let mut l = vec![look(0), look(4), look(7)];
        l.extend(Quick::ALL.map(|q| q.with(t)));
        l.push(Settings {
            face: Face::Kids,
            ..t
        });
        l.push(Settings {
            lines: Lines::Wide,
            ..t
        });
        l.push(Settings {
            margin: Margin::Thin,
            ..t
        });
        l.push(Settings {
            para: Para::Space,
            ..t
        });
        l.push(Settings {
            sides: Sides::Ragged,
            ..t
        });
        l.push(Settings { foot: false, ..t });
        l
    }

    #[test]
    fn settings_back_and_forth_do_not_move_the_place() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("long.txt"), long_text(60)).unwrap();
        let (mut r, mut fonts, mut now) = open_reader(d.path(), "long.txt", &Place::default());
        for _ in 0..5 {
            r.next_page(&mut fonts, &now).unwrap();
        }
        let (at, page) = (r.current_pos(), r.from);
        let first = now;
        for s in settings_to_try() {
            r.relayout(&mut fonts, &now, &s);
            assert_eq!(r.current_pos(), at, "{s:?}");
            let p = r.page(&mut fonts, &s);
            assert!(p.start <= at && at < p.end, "{s:?}: the place is shown");
            r.count_all(&mut fonts, &s);
            assert_eq!(r.from, r.starts[page_of(&r.starts, at)], "{s:?}");
            now = s;
        }
        r.relayout(&mut fonts, &now, &first);
        assert_eq!((r.from, r.current_pos()), (page, at));
        assert_eq!(r.place().block, at.0);
    }

    #[test]
    fn pages_counted_before_are_taken_again() {
        let d = tempdir().unwrap();
        fs::copy(fixture("alice-epub2.epub"), d.path().join("alice.epub")).unwrap();
        let (mut r, mut fonts, s) = open_reader(d.path(), "alice.epub", &Place::default());
        know_all(&mut r, &mut fonts, &s);
        let pages = r.book_pages();
        let big = look(2);
        r.relayout(&mut fonts, &s, &big);
        assert_eq!(r.book_pages(), None);
        r.relayout(&mut fonts, &big, &s);
        assert_eq!(r.book_pages(), pages, "at once");
        // Darkness breaks no page.
        let dark = Settings {
            weight: crate::state::Weight::Dark,
            ..s
        };
        r.relayout(&mut fonts, &s, &dark);
        assert_eq!(r.book_pages(), pages);
        // The next time the book opens they are there too.
        let books = d.path();
        let (outline, layouts) = r.to_keep(&s).unwrap();
        crate::counts::save(d.path(), books, "alice.epub", r.lang, outline, layouts).unwrap();
        let known = crate::counts::load(d.path(), books, "alice.epub");
        assert!(known.is_some());
        let book = Book::open_safe(books, "alice.epub").unwrap();
        let r2 = Reader::open_known(book, &mut fonts, &s, &r.place(), known).unwrap();
        assert!(r2.all_known());
        assert_eq!(r2.page_numbers(), r.page_numbers());
        assert_eq!(r2.stops(), r.stops());
        assert_eq!(r2.book.chapters_read(), 1);
    }

    #[test]
    fn reader_open_from_saved_place() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("long.txt"), long_text(30)).unwrap();
        let (mut r, mut fonts, settings) = open_reader(d.path(), "long.txt", &Place::default());
        r.next_page(&mut fonts, &settings).unwrap();
        r.next_page(&mut fonts, &settings).unwrap();
        let (mut r2, mut fonts2, settings2) = open_reader(d.path(), "long.txt", &r.place());
        r2.count_all(&mut fonts2, &settings2);
        assert_eq!((r2.idx(), r2.from), (2, r.from));
        assert_eq!(r2.current_pos(), r.from);
        // A place that the file does not have is its start.
        let gone = Place {
            block: 9000,
            ..Default::default()
        };
        let (r3, ..) = open_reader(d.path(), "long.txt", &gone);
        assert_eq!(r3.from, (0, 0));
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
            r.relayout(&mut fonts, &settings, &s);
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
        assert_eq!(r.from, (0, 0));
        // The first page renders (has ink) before counting finishes.
        let canvas = draw(&mut r, &mut fonts, &settings);
        assert!(canvas.pixels.iter().any(|&v| v < 128), "first page ink");
        // Forward and back are correct while counting is unfinished.
        let p0 = r.from;
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        let p1 = r.from;
        assert!(p1 > p0);
        assert!(r.next_page(&mut fonts, &settings).unwrap());
        let p2 = r.from;
        assert!(p2 > p1);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.from, p1);
        assert!(r.prev_page(&mut fonts, &settings).unwrap());
        assert_eq!(r.from, p0);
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
        assert_eq!(r.from, p0, "counting does not move the page");
        assert_eq!(r.idx(), 0);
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
        assert_eq!(r.from, pos, "saved page shown at once");
        assert!(!r.counting_done(), "counting lags behind the saved page");
        let canvas = draw(&mut r, &mut fonts, &big);
        assert!(canvas.pixels.iter().any(|&v| v < 128));
        // Next uses the displayed page's own end: correct before
        // counting finishes.
        assert!(r.next_page(&mut fonts, &big).unwrap());
        assert_eq!(r.from, reference_starts[deep + 1]);
        // Back twice returns through the saved page to its predecessor.
        assert!(r.prev_page(&mut fonts, &big).unwrap());
        assert_eq!(r.from, pos);
        assert!(r.prev_page(&mut fonts, &big).unwrap());
        assert_eq!(r.from, reference_starts[deep - 1]);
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
        let left = settings.geometry(Lang::English).text.x;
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
            first.size > settings.size_px() * 1.4,
            "first word enlarged: {} vs body {}",
            first.size,
            settings.size_px()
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
        know_all(&mut r, &mut fonts, &s);
        // Walking the book meets the same page numbers.
        let mut page = 1;
        loop {
            let at = (r.spine(), r.from);
            assert_eq!(r.book_page_of(at.0, at.1), Some(page));
            if !r.next_page(&mut fonts, &s).unwrap() {
                break;
            }
            page += 1;
        }
        assert_eq!(r.book_pages(), Some(page));
        r.go_to(&mut fonts, &s, 0, (2, 0)).unwrap();
        assert_eq!(r.spine(), 0);
        let (start, p) = (r.from, r.page(&mut fonts, &s));
        assert!(start <= (2, 0) && p.end > (2, 0));
        // A new size counts again.
        r.relayout(&mut fonts, &s, &look(5));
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
    fn a_highlight_shows_in_its_own_chapter_only() {
        use crate::highlights::Highlight;
        let d = tempdir().unwrap();
        big_epub(&d.path().join("b.epub"), 2);
        let (mut r, mut fonts, set) = open_reader(d.path(), "b.epub", &Place::default());
        let quote = "The table was a large one,".to_string();
        let h = Highlight::new(0, ((1, 0), (1, 26)), quote, 1);
        r.highlights.highlights.push(h);
        r.resolve_current_spine();
        assert_eq!(r.highlight_ranges(), [(0, ((1, 0), (1, 26)))]);
        r.go_to(&mut fonts, &set, 1, (0, 0)).unwrap();
        assert_eq!(r.highlight_ranges(), []);
        r.go_to(&mut fonts, &set, 0, (0, 0)).unwrap();
        assert_eq!(r.highlight_ranges().len(), 1);
    }

    #[test]
    fn the_first_page_of_a_big_book_does_not_wait_for_every_chapter() {
        let d = tempdir().unwrap();
        fs::create_dir_all(d.path().join("books")).unwrap();
        big_epub(&d.path().join("books/big.epub"), 200);
        let t = Instant::now();
        let (mut r, mut f, s) = open_reader(&d.path().join("books"), "big.epub", &Place::default());
        eprintln!("200 chapters: first page after {:?}", t.elapsed());
        let read = r.book.chapters_read();
        assert!(read < 150, "read {read} chapters for the first page");
        assert!(r.outline.is_none() && r.tick_fractions().is_empty());
        // The rough line is close to the exact one.
        r.go_to(&mut f, &s, 100, (0, 0)).unwrap();
        let rough = r.progress_fraction();
        let (spine, _) = r.place_at(0.25).unwrap();
        assert!((49..=51).contains(&spine), "{spine}");
        // Contents opens before the book was read through.
        let (l, exact) = r.stops();
        assert_eq!((l.len(), exact, r.current_stop()), (200, false, 100));
        assert_eq!(r.find_stop(7, 0), (0, 0));
        r.read_all();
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
        know_all(&mut r, &mut fonts, &s);
        let (spine, pos) = r.place_at(0.9).unwrap();
        assert!(spine > 0);
        let (p, _) = r.peek(&mut fonts, &s, spine, pos).unwrap();
        assert!(p.end > pos);
        assert_eq!((r.spine(), r.from), (0, (0, 0)));
        // The small page is the page the jump goes to.
        r.go_to(&mut fonts, &s, spine, pos).unwrap();
        assert_eq!(r.page(&mut fonts, &s).end, p.end);
        assert!(!r.stop_name(spine, pos).unwrap().is_empty());
        let share = r.share_of(spine, pos).unwrap();
        assert!((share - 0.9).abs() < 0.01, "{share}");
    }

    fn epub_of(path: &Path, chapters: &[(&str, &str)]) {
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
        let (mut items, mut refs, mut links) = (String::new(), String::new(), String::new());
        for (i, (toc, body)) in chapters.iter().enumerate() {
            items += &format!(
                r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#
            );
            refs += &format!(r#"<itemref idref="c{i}"/>"#);
            for (k, name) in toc.split('|').filter(|n| !n.is_empty()).enumerate() {
                links += &format!(r##"<li><a href="c{i}.xhtml#s{k}">{name}</a></li>"##);
            }
            put(
                &format!("c{i}.xhtml"),
                format!("<html><body>{body}</body></html>"),
            );
        }
        put(
            "c.opf",
            format!(
                r#"<package version="3.0"><metadata><title>Some Book</title></metadata><manifest><item id="n" href="n.xhtml" properties="nav" media-type="application/xhtml+xml"/>{items}</manifest><spine>{refs}</spine></package>"#
            ),
        );
        put(
            "n.xhtml",
            format!(r#"<html><body><nav epub:type="toc"><ol>{links}</ol></nav></body></html>"#),
        );
        z.finish().unwrap();
    }

    #[test]
    fn a_chapter_is_named_from_the_books_own_words() {
        let d = tempdir().unwrap();
        let p = "<p>There was a table set out under a tree in front of the house.</p>";
        let long = p.repeat(60);
        let two = format!("<h2 id='s0'>Loomings</h2>{long}<h2 id='s1'>The Bag</h2>{long}");
        let l = [
            (
                "A Mad Tea-Party",
                format!("<h2 id='s0'>Chapter Seven<br/>A Mad Tea-Party</h2>{p}"),
            ),
            (
                "Chapter Two: The Pool",
                format!("<h2 id='s0'>The Pool</h2>{p}"),
            ),
            (
                "III. The Race",
                format!("<h2 id='s0'>III. The Race</h2>{p}"),
            ),
            ("Loomings|The Bag", two),
            ("", p.to_string()),
        ];
        let l: Vec<(&str, &str)> = l.iter().map(|(a, b)| (*a, b.as_str())).collect();
        epub_of(&d.path().join("a.epub"), &l);
        let (mut r, mut f, s) = open_reader(d.path(), "a.epub", &Place::default());
        r.read_all();
        let mut at = |spine, pos| {
            r.go_to(&mut f, &s, spine, pos).unwrap();
            r.page(&mut f, &s);
            let left = r.minutes_left().is_some();
            (r.chapter_label(), r.where_text(), r.place_label(), left)
        };
        let it = |a: &str, b: &str, c: &str, left| (a.into(), b.into(), c.into(), left);
        let (tea, pool) = ("A Mad Tea-Party", "Chapter Two: The Pool");
        assert_eq!(
            at(0, (0, 0)),
            it(
                tea,
                "Chapter Seven: A Mad Tea-Party",
                "Chapter Seven",
                false
            )
        );
        assert_eq!(at(1, (0, 0)), it(pool, pool, "Chapter Two", false));
        let race = at(2, (0, 0));
        assert_eq!(race.0, "III. The Race");
        // Two chapters in one file: each ends where the next begins.
        assert_eq!(at(3, (0, 0)), it("Loomings", "Loomings", "Loomings", true));
        assert_eq!(at(3, (70, 0)).0, "The Bag");
        // No name of its own: the chapter goes on.
        assert_eq!(at(4, (0, 0)).0, "The Bag");
        let names: Vec<String> = r.stops().0.into_iter().map(|s| s.name).collect();
        assert_eq!(names, [tea, pool, "III. The Race", "Loomings", "The Bag"]);
        assert_eq!(r.find_stop(3, 1).0, 61);
    }

    #[test]
    fn going_back_into_a_very_long_chapter_does_not_count_it() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("big.txt"), long_text(3000)).unwrap();
        let (mut r, mut fonts, s) = open_reader(d.path(), "big.txt", &Place::default());
        r.go_to(&mut fonts, &s, 0, (2000, 40)).unwrap();
        assert_eq!(r.from, (2000, 40), "shown from the place itself");
        for _ in 0..4 {
            let (from, end) = (r.from, r.page(&mut fonts, &s).start);
            assert_eq!(from, end);
            assert!(r.prev_page(&mut fonts, &s).unwrap());
            let p = r.page(&mut fonts, &s);
            assert!(r.from < from && p.end >= from, "nothing is left out");
        }
        assert!(!r.counting_done());
        // Counted, the pages are the ones from the start of the chapter.
        r.count_all(&mut fonts, &s);
        r.next_page(&mut fonts, &s).unwrap();
        assert!(r.starts.contains(&r.from));
        r.prev_page(&mut fonts, &s).unwrap();
        assert!(r.starts.contains(&r.from));
    }
}

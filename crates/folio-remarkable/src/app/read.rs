//! Reading a book: opening it, its pages, highlights and bookmarks.

use std::io;
use std::time::{Duration, Instant};

use folio_layout::{PageTextLine, Pos};

use super::zones::{zone, Zone};
use super::{App, Float, LiveInk, OpenBook, Sheet};
use crate::book::{Book, Format};
use crate::gesture::PhaseKind;
use crate::highlights::{self, ChapterText, Highlight, HighlightStore};
use crate::kit::{self, Rect};
use crate::link::{rect_union, Link};
use crate::pdf_reader::PdfReader;
use crate::proto::{INK_STYLE_HIGHLIGHTER, MODE_CONTENT, MODE_FULL, PHASE_DOWN};
use crate::reader::{words_from, Look, Reader};
use crate::screens::read::{self, Act, Around};
use crate::screens::{Drawn, Hits, Screen};
use crate::state::{Bookmark, Margin, SIZE_MAX};

/// Every this many turns the whole page is cleaned.
pub(super) const FULL_EVERY: u64 = 6;
/// Minutes without a turn are not reading.
const PAUSE: Duration = Duration::from_secs(180);
/// The small page under a finger changes at most this often.
const FLOAT_EVERY: Duration = Duration::from_millis(180);

pub(super) struct Read {
    /// The first-book page is up.
    pub tip: bool,
    /// Lines and highlight places of the page on screen.
    pub lines: Vec<PageTextLine>,
    pub bands: Vec<(usize, Rect)>,
    /// What Undo brings back; there until the next tap or turn.
    pub undo: Option<Vec<Highlight>>,
    /// Where "Back to page" goes.
    pub back: Option<(usize, Pos)>,
    /// The share of the book under the finger on the scrub line, and when
    /// the small page was last drawn.
    pub at: Option<f32>,
    floated: Instant,
    /// When the page on screen came up, for the reading time.
    pub since: Instant,
    /// The text size the pinch under way began at.
    pub pinch: Option<u8>,
}

impl Read {
    pub(super) fn new(now: Instant) -> Read {
        Read {
            tip: false,
            lines: Vec::new(),
            bands: Vec::new(),
            undo: None,
            back: None,
            at: None,
            floated: now,
            since: now,
            pinch: None,
        }
    }
}

impl<L: Link> App<L> {
    // -------------------------------------------------------------- opening

    /// Opens a book at its saved place, without showing it.
    pub(super) fn load_book(&mut self, rel: &str) -> Result<(), String> {
        let book = Book::open_safe(&self.books_dir(), rel)?;
        let place = self.state.place(rel);
        let open = if book.format == Format::Pdf {
            let r = PdfReader::open(book, &place, kit::W as u32, kit::H as u32)?;
            OpenBook::Pdf(Box::new(r))
        } else {
            let look = Look::new(&self.state.set);
            let mut r = Reader::open(book, &mut self.fonts, &look, &place)?;
            r.highlights = HighlightStore::load(&self.root, rel);
            r.resolve_current_spine();
            OpenBook::Text(Box::new(r))
        };
        self.open = Some(open);
        self.read.back = None;
        self.write.on = false;
        Ok(())
    }

    /// Opens a book, at its first page when `again`.
    pub(super) fn open_book(&mut self, rel: &str, again: bool) -> io::Result<()> {
        let mut lifting = match self.rel().as_deref() == Some(rel) {
            // It is there already: nothing to wait for.
            true => None,
            false => self.cover_lifts(rel)?,
        };
        self.save_before_slow();
        // The server stops before a book is read.
        if self.screen == Screen::Add {
            self.leave_add();
        }
        if self.rel().as_deref() != Some(rel) {
            if let Err(e) = self.load_book(rel) {
                return self.trouble(rel, &e);
            }
        }
        if let Some(l) = &mut lifting {
            self.lift(l)?;
        }
        self.state.record_opened(rel);
        if again {
            self.state.book_mut(rel).finished = false;
            self.read.back = None;
            if let Some((r, fonts, look)) = self.text_parts() {
                if let Err(e) = r.restart(fonts, &look) {
                    return self.trouble(rel, &e);
                }
            }
            if let Some((r, _)) = self.pdf_parts() {
                r.go_to_page(0);
            }
        }
        // The first book ever: where to tap.
        if self.text().is_some() && !self.state.set.tip_seen {
            self.state.set.tip_seen = true;
            self.read.tip = true;
        }
        self.note_place();
        self.save_now();
        self.go(Screen::Read)
    }

    /// The page comes on screen.
    pub(super) fn enter_read(&mut self) {
        self.read.undo = None;
        self.read.since = self.now();
    }

    pub(super) fn leave_read(&mut self) {
        self.count_time();
        self.read.undo = None;
        self.read.tip = false;
        self.write.on = false;
        if let Some((r, _)) = self.pdf_parts() {
            r.reset_gesture();
        }
    }

    /// Adds the time the page was up to the book's reading time.
    fn count_time(&mut self) {
        let now = self.now();
        let spent = now.saturating_duration_since(self.read.since).min(PAUSE);
        self.read.since = now;
        if let Some(rel) = self.rel() {
            self.state.book_mut(&rel).read_ms += spent.as_millis() as u64;
            self.dirty = true;
        }
    }

    // -------------------------------------------------------------- drawing

    pub(super) fn draw_read(&mut self) -> Drawn {
        if self.read.tip {
            let (canvas, hits) = read::tip(&mut self.fonts);
            return Drawn { canvas, hits };
        }
        let around = self.around();
        let undo = self.read.undo.is_some();
        let mut canvas = kit::page();
        let mut hits = Hits::new();
        if let Some((r, fonts, look)) = self.text_parts() {
            let (lines, bands) = read::page(fonts, &mut canvas, r, &look, &around);
            if undo {
                read::undo(fonts, &mut canvas, false, &mut hits);
            }
            self.read.lines = lines;
            self.read.bands = bands;
        }
        Drawn { canvas, hits }
    }

    /// What stands around the text of the page.
    fn around(&mut self) -> Around {
        let set = self.state.set.clone();
        let marks = self
            .rel()
            .map_or(Vec::new(), |rel| self.state.bookmarks(&rel));
        let kept = self.bookmark_here().is_some();
        let Some((r, fonts, look)) = self.text_parts() else {
            return Around::default();
        };
        // The end of the page is known once it is laid out.
        r.page(fonts, &look);
        let deva = r.devanagari();
        let place = |r: &mut Reader, m: &Bookmark| r.share_of(m.spine as usize, (m.block, m.ch));
        Around {
            share: r.progress_fraction(),
            bookmarks: marks.iter().filter_map(|m| place(r, m)).collect(),
            kept,
            edge: set.edge,
            foot: set.foot.then(|| {
                let page = r.page_numbers().map(|(p, _)| p);
                read::foot(r.chapter_label(), r.letters_left(), page, deva)
            }),
            thin: set.margin == Margin::Thin,
        }
    }

    /// Where the highlighter leaves ink: over the text.
    pub(super) fn read_ink(&self) -> Option<LiveInk> {
        self.text()?;
        let look = Look::new(&self.state.set);
        Some((vec![look.text_box().grow(20)], INK_STYLE_HIGHLIGHTER, 0))
    }

    /// Pages are counted between messages, whatever is on screen. What can
    /// be shown changes three times: the chapter is counted, the length of
    /// the book is known, the book is counted.
    pub(super) fn count_idle(&mut self) {
        if let Some((r, fonts, look)) = self.text_parts() {
            let known = |r: &Reader| {
                (
                    r.counting_done(),
                    r.known_stops().is_some(),
                    r.all_counted(),
                )
            };
            let before = known(r);
            r.count_book_slice(fonts, &look, Duration::from_millis(30));
            self.stale |= known(r) != before;
        }
    }

    // ---------------------------------------------------------------- pages

    pub(super) fn read_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        let z = zone(x, y, true);
        if z == Zone::Mark {
            return self.toggle_mark();
        }
        if z == Zone::Tools {
            return self.open_tools();
        }
        if let Some(i) = self.highlight_at(x, y) {
            self.read.undo = None;
            return self.open_sheet(Sheet::Highlight(i));
        }
        self.read_turn(z == Zone::Next)
    }

    pub(super) fn read_turn(&mut self, forward: bool) -> io::Result<()> {
        let had_undo = self.read.undo.take().is_some();
        // A turn into another chapter loads it whole: save first.
        if self.text().is_some_and(|r| r.at_chapter_edge(forward)) {
            self.save_before_slow();
        }
        let Some((r, fonts, look)) = self.text_parts() else {
            return Ok(());
        };
        let turned = match forward {
            true => r.next_page(fonts, &look),
            false => r.prev_page(fonts, &look),
        };
        let clean = r.turns().is_multiple_of(FULL_EVERY);
        match turned {
            Ok(true) => {
                self.count_time();
                self.note_place();
                self.save_sometimes();
                // CALL SITE for the sweep: with `set.turn == Turn::Sweep`
                // the shell may present this page in strips.
                self.show(if clean { MODE_FULL } else { MODE_CONTENT })
            }
            Ok(false) if forward => self.go(Screen::End),
            Ok(false) => {
                if had_undo {
                    self.draw_base();
                }
                self.say("This is the first page", 1100)
            }
            Err(e) => {
                let rel = self.rel().unwrap_or_default();
                self.trouble(&rel, &e)
            }
        }
    }

    /// Goes to a place in the book, from Contents, a bookmark, a highlight
    /// or the scrub line. `back`: "Back to page" returns to this one.
    pub(super) fn jump(&mut self, spine: usize, pos: Pos, back: bool) -> io::Result<()> {
        self.save_before_slow();
        self.read.undo = None;
        let Some((r, fonts, look)) = self.text_parts() else {
            return Ok(());
        };
        let from = (r.spine(), r.current_pos());
        if let Err(e) = r.go_to(fonts, &look, spine, pos) {
            let rel = self.rel().unwrap_or_default();
            return self.trouble(&rel, &e);
        }
        let moved = (r.spine(), r.current_pos()) != from;
        self.read.back = match (back, moved) {
            (true, true) => Some(from),
            (true, false) => self.read.back,
            (false, _) => None,
        };
        self.count_time();
        self.note_place();
        self.save_sometimes();
        self.sheet = None;
        self.screen = Screen::Read;
        self.show(if moved { MODE_FULL } else { MODE_CONTENT })
    }

    /// The text is set anew, at the same words.
    pub(super) fn relayout(&mut self) {
        self.dirty = true;
        self.save_before_slow();
        if let Some((r, fonts, look)) = self.text_parts() {
            r.relayout(fonts, &look);
        }
        self.read.undo = None;
        self.note_place();
        self.save_now();
    }

    /// Two fingers on a page of a book: the text size, four steps for each
    /// doubling. The page is set anew once, when they lift.
    pub(super) fn on_pinch(&mut self, scale: f32, phase: PhaseKind) -> io::Result<()> {
        if !self.reading() || self.text().is_none() {
            return Ok(());
        }
        let now = i32::from(self.state.set.size);
        let from = i32::from(*self.read.pinch.get_or_insert(now as u8));
        let steps = (scale.max(0.01).log2() * 4.0).round() as i32;
        let size = (from + steps).clamp(0, i32::from(SIZE_MAX));
        if phase == PhaseKind::End {
            self.read.pinch = None;
            self.bubble = None;
            if self.state.bump_size(size - now) {
                self.relayout();
                return self.show(MODE_CONTENT);
            }
            return self.update_sheet();
        }
        let name = format!("Text size {} of {}", size + 1, SIZE_MAX + 1);
        match &self.bubble {
            Some(b) if b.text == name => Ok(()),
            _ => self.say(name, 5000),
        }
    }

    // ----------------------------------------------- pages under the finger

    /// The finger is at a share of the book: shows a small page of it.
    pub(super) fn scrub_to(&mut self, share: f32) -> io::Result<()> {
        self.read.at = Some(share);
        let now = self.now();
        let due = now.saturating_duration_since(self.read.floated) >= FLOAT_EVERY;
        if self.float.is_some() && !due {
            return Ok(());
        }
        self.read.floated = now;
        self.float = match self.open {
            Some(OpenBook::Pdf(_)) => self.pdf_float(share),
            _ => self.text_float(share),
        };
        self.update_sheet()
    }

    fn text_float(&mut self, share: f32) -> Option<Float> {
        let (r, fonts, look) = self.text_parts()?;
        let (spine, pos) = r.place_at(share)?;
        let laid = r.peek(fonts, &look, spine, pos).ok()?;
        let mut page = kit::page();
        folio_layout::render(fonts, &laid, &mut page);
        Some(Float {
            page,
            title: r.stop_name(spine, pos).unwrap_or_default(),
            number: r
                .book_page_of(spine, pos)
                .map(|p| p.to_string())
                .unwrap_or_default(),
        })
    }

    /// The finger lifts: goes there when `go`.
    pub(super) fn end_float(&mut self, go: bool) -> io::Result<()> {
        let at = self.read.at.take();
        let floating = self.float.take().is_some();
        let Some(share) = at.filter(|_| go) else {
            return if floating {
                self.update_sheet()
            } else {
                Ok(())
            };
        };
        let tools = self.sheet.is_some();
        if self.pdf().is_some() {
            self.pdf_go_share(share)?;
        } else {
            let place = self.text().and_then(|r| r.place_at(share));
            match place {
                Some((spine, pos)) => self.jump(spine, pos, true)?,
                // The book is still being read through.
                None => return self.update_sheet(),
            }
        }
        // The tools stay open to look further.
        if tools && self.screen == Screen::Read {
            return self.open_tools();
        }
        Ok(())
    }

    // ------------------------------------------------------------ bookmarks

    /// The bookmark on the page on screen.
    pub(super) fn bookmark_here(&self) -> Option<Bookmark> {
        let marks = self.state.bookmarks(self.open.as_ref()?.rel());
        match &self.open {
            Some(OpenBook::Pdf(r)) => marks.into_iter().find(|m| m.spine as usize == r.page()),
            Some(OpenBook::Text(r)) => {
                let (from, to) = r.page_range();
                let last = to <= from;
                marks.into_iter().find(|m| {
                    let at = (m.block, m.ch);
                    m.spine as usize == r.spine() && at >= from && (last || at < to)
                })
            }
            None => None,
        }
    }

    /// The ribbon: keeps the page, or lets it go.
    pub(super) fn toggle_mark(&mut self) -> io::Result<()> {
        let Some(rel) = self.rel() else {
            return Ok(());
        };
        let here = self.bookmark_here();
        match &here {
            Some(m) => self.state.remove_bookmark(&rel, m),
            None => {
                let (spine, (block, ch)) = match &self.open {
                    Some(OpenBook::Text(r)) => (r.spine(), r.current_pos()),
                    Some(OpenBook::Pdf(r)) => (r.page(), (0, 0)),
                    None => return Ok(()),
                };
                let mark = Bookmark {
                    spine: spine as u32,
                    block,
                    ch,
                    made_ms: crate::state::now_ms(),
                };
                self.state.add_bookmark(&rel, mark);
            }
        }
        self.dirty = true;
        self.save_now();
        self.read.undo = None;
        self.update()?;
        let s = match here {
            Some(_) => "Bookmark taken out",
            None => "Page bookmarked",
        };
        self.say(s, 1100)
    }

    /// The first words at a bookmark, for the list. Reads its chapter.
    pub(super) fn words_at(&mut self, m: &Bookmark) -> String {
        let Some((r, _, _)) = self.text_parts() else {
            return String::new();
        };
        let (spine, pos) = (m.spine as usize, (m.block, m.ch));
        let s = match spine == r.spine() {
            true => r.words_from(pos, 90),
            false => match r.book.chapter_safe(spine) {
                Ok(ch) => words_from(&ch, pos, 90),
                Err(_) => String::new(),
            },
        };
        format!("{s}…")
    }

    // ----------------------------------------------------------- highlights

    pub(super) fn read_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Undo if self.pdf().is_some() => self.write_undo(),
            Act::Undo => {
                if let (Some(before), Some(OpenBook::Text(r))) =
                    (self.read.undo.take(), &mut self.open)
                {
                    r.highlights.highlights = before;
                    // The chapter may have been resolved again since.
                    r.resolve_current_spine();
                }
                self.save_marks();
                self.update()
            }
            Act::TipDone => {
                self.read.tip = false;
                self.show(MODE_CONTENT)
            }
            Act::Write => self.start_writing(),
        }
    }

    pub(super) fn save_marks(&mut self) {
        if let Some(r) = self.text() {
            if let Err(e) = r.highlights.save(&self.root, &r.rel) {
                eprintln!("folio-remarkable: saving highlights failed: {e}");
            }
        }
    }

    /// The highlight under a point, a little grown for a finger.
    fn highlight_at(&self, x: i32, y: i32) -> Option<usize> {
        let hit = |(_, r): &&(usize, Rect)| r.grow(6).contains(x, y);
        self.read.bands.iter().find(hit).map(|(i, _)| *i)
    }

    pub(super) fn remove_highlight(&mut self, i: usize) -> io::Result<()> {
        if let Some(OpenBook::Text(r)) = &mut self.open {
            let before = r.highlights.highlights.clone();
            if r.highlights.remove(i).is_some() {
                self.read.undo = Some(before);
            }
        }
        self.save_marks();
        self.sheet = None;
        self.update()
    }

    /// The pen over a page of a book.
    pub(super) fn read_pen(&mut self, phase: i32, x: i32, y: i32, ms: u64) -> io::Result<()> {
        if phase == PHASE_DOWN || self.pen.is_active() {
            // The live stroke is 36 px wide; a little more for its edge.
            let dot = (x - 24, y - 24, 48, 48);
            self.ink_box = Some(self.ink_box.map_or(dot, |b| rect_union(b, dot)));
        }
        if phase == PHASE_DOWN {
            self.pen_since = Some(ms);
        }
        let Some(points) = self.pen.feed(phase, x, y) else {
            // Cancelled, or too short to be a stroke.
            return match self.pen.is_active() {
                true => Ok(()),
                false => self.clear_ink(),
            };
        };
        let took = self
            .pen_since
            .take()
            .map_or(u64::MAX, |t0| ms.saturating_sub(t0));
        self.finish_stroke(&points, ms, took)?;
        // A stroke that marked nothing presented nothing.
        self.clear_ink()
    }

    fn finish_stroke(&mut self, points: &[(i32, i32)], ms: u64, took: u64) -> io::Result<()> {
        let Some(OpenBook::Text(r)) = &mut self.open else {
            return Ok(());
        };
        let lines = &self.read.lines;
        let ct = ChapterText::build(r.chapter());
        let Some(range) = highlights::stroke_range(&mut self.fonts, lines, &ct, points) else {
            return Ok(());
        };
        // A stroke under the full size or time counts only when it joins a
        // highlight that is there; else it is a slip.
        let slip = highlights::stroke_length(points) < highlights::MIN_FULL_STROKE_PX
            || took < highlights::MIN_FULL_STROKE_MS;
        let spine = r.spine() as u32;
        if slip
            && !r
                .highlights
                .highlights
                .iter()
                .any(|h| joins(h, spine, range, ms, &ct))
        {
            return Ok(());
        }
        let before = r.highlights.highlights.clone();
        // Two strokes on one line soon after each other are one.
        let overlaps = |a: (Pos, Pos), b: (Pos, Pos)| a.0 < b.1 && b.0 < a.1;
        let same_line = |_: usize, h: &Highlight| {
            let Some(hr) = h.resolved else {
                return false;
            };
            let spans = lines.iter().filter_map(line_range);
            spans
                .into_iter()
                .any(|l| overlaps(l, range) && overlaps(l, hr))
        };
        let i = r
            .highlights
            .add(spine, range.0, range.1, ms, &ct, &same_line);
        r.highlights.highlights[i].created_ms = crate::state::now_ms();
        self.read.undo = Some(before);
        self.save_marks();
        self.update()
    }
}

/// Whether a short stroke goes on with a highlight.
fn joins(h: &Highlight, spine: u32, range: (Pos, Pos), ms: u64, ct: &ChapterText) -> bool {
    if h.spine != spine {
        return false;
    }
    let (from, to) = h.range();
    if range.0 <= to && from <= range.1 {
        return true;
    }
    let gap = if to <= range.0 {
        ct.word_count_between(to, range.0)
    } else {
        ct.word_count_between(range.1, from)
    };
    h.recently_touched(ms) && gap <= 2
}

/// The chars of the chapter a line holds.
fn line_range(line: &PageTextLine) -> Option<(Pos, Pos)> {
    let (first, last) = (line.spans.first()?, line.spans.last()?);
    let end = last.char + last.text.chars().count() as u32;
    Some(((line.block, first.char), (line.block, end)))
}

//! Reading a book: opening it, its pages, highlights and bookmarks.

use std::io;
use std::time::{Duration, Instant};

use folio_layout::{Face, PageTextLine, Pos};

use super::zones::{zone, Zone};
use super::{App, Float, LiveInk, OpenBook, Sheet, COUNT_AFTER_INPUT, FLOAT_EVERY, SCRUB_REST};
use crate::book::{Book, Format};
use crate::book_page::{self, PageInfo};
use crate::counts;
use crate::gesture::PhaseKind;
use crate::highlights::{self, ChapterText, Highlight, HighlightStore};
use crate::kit::{self, Rect};
use crate::link::{rect_union, Link};
use crate::pdf_reader::PdfReader;
use crate::proto::{INK_STYLE_HIGHLIGHTER, MODE_CONTENT, MODE_FULL, PHASE_DOWN};
use crate::reader::Reader;
use crate::screens::read::{self, Act};
use crate::screens::{Drawn, Hits, Screen};
use crate::state::{Bookmark, Margin, Settings, SIZE_MAX};

/// Every this many turns the whole page is cleaned.
pub(super) const FULL_EVERY: u64 = 6;
/// Minutes without a turn are not reading.
const PAUSE: Duration = Duration::from_secs(180);
/// A stroke of the pen that stays within this box is a dot: a tap.
const DOT: i32 = 24;

pub(super) struct Read {
    /// The first-book page is up.
    pub tip: bool,
    /// Lines and highlight places of the page on screen.
    pub lines: Vec<PageTextLine>,
    pub bands: Vec<(usize, Rect)>,
    /// What Undo brings back; there until the next tap or turn.
    pub undo: Option<Vec<Highlight>>,
    /// Highlights that could not be saved, by book: tried again.
    pub unsaved: Vec<(String, HighlightStore)>,
    /// Where "Back to page" goes.
    pub back: Option<(usize, Pos)>,
    /// The share of the book under the finger on the scrub line, and when
    /// the small page was last drawn.
    pub at: Option<f32>,
    floated: Instant,
    /// When the finger last moved on the scrub line, the share its small
    /// page shows, and what the knob alone has presented since: the
    /// number it stands at, the page edge's share, and whether any
    /// animation step went out. All cleared when the finger lifts.
    moved: Instant,
    preview_at: Option<f32>,
    knob_number: String,
    knob_share: Option<f32>,
    /// The share the knob last presented stands at, when it has
    /// presented one since the finger went down.
    pub(super) knob_at: Option<f32>,
    knobbed: bool,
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
            unsaved: Vec::new(),
            back: None,
            at: None,
            floated: now,
            moved: now,
            preview_at: None,
            knob_number: String::new(),
            knob_share: None,
            knob_at: None,
            knobbed: false,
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
        self.flush_ink();
        let place = self.state.place(rel);
        let open = if book.format == Format::Pdf {
            let mut r = PdfReader::open_with(book, &place, &self.root, self.unsaved_ink(rel))?;
            if let Some(n) = self.paper_size(rel, r.sizes()) {
                r.go_to_size(n);
            }
            if self.draw_ahead {
                r.start_helper(super::pdf::give_way);
            }
            OpenBook::Pdf(Box::new(r))
        } else {
            let known = counts::load(&self.root, &self.books_dir(), rel);
            let set = self.state.set;
            let mut r = Reader::open_known(book, &mut self.fonts, &set, &place, known)?;
            let left = self.read.unsaved.iter().find(|u| u.0 == rel);
            r.highlights = match left {
                Some((_, marks)) => marks.clone(),
                None => HighlightStore::load(&self.root, rel),
            };
            r.resolve_current_spine();
            OpenBook::Text(Box::new(r))
        };
        self.put_book(Some(open));
        self.read.back = None;
        self.write.on = false;
        self.write.wrote_on = None;
        self.set_pdf_look();
        self.zoom_is_known();
        Ok(())
    }

    /// Opens a book, at its first page when `again`.
    pub(super) fn open_book(&mut self, rel: &str, again: bool) -> io::Result<()> {
        self.drop_old_paper(rel);
        let mut lifting = match self.rel().as_deref() == Some(rel) {
            // It is there already: nothing to wait for.
            true => None,
            false => self.cover_lifts(rel)?,
        };
        self.save_before_slow();
        if self.lib.index(rel).is_none() {
            // Not looked at yet: notes that wait for it come back first.
            self.rescan();
        }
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
            if let Some((r, fonts, set)) = self.text_parts() {
                if let Err(e) = r.restart(fonts, &set) {
                    return self.trouble(rel, &e);
                }
            }
            if let Some((r, _)) = self.pdf_parts() {
                r.go_to_page(r.part().start);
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
        self.enter_pdf();
    }

    pub(super) fn leave_read(&mut self) {
        self.count_time();
        self.keep_counts();
        self.read.undo = None;
        self.read.tip = false;
        self.end_writing();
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
        // Which bookmarks lie on the page is known once it is laid out.
        if let Some((r, fonts, set)) = self.text_parts() {
            r.page(fonts, &set);
        }
        let undo = self.read.undo.is_some();
        let marks = self.marks();
        let kept = self.bookmark_here().is_some();
        let mut canvas = kit::page();
        let mut hits = Hits::new();
        if let Some((r, fonts, set)) = self.text_parts() {
            let page = r.page(fonts, &set);
            let share = |m: &Bookmark| r.share_of(m.spine as usize, m.pos());
            let bookmarks: Vec<f32> = marks.iter().filter_map(share).collect();
            let info = PageInfo {
                set,
                lang: r.lang,
                name: r.opening_name(),
                chapter: &r.chapter_label(),
                page: r.page_numbers().map(|(p, _)| p),
                minutes_left: r.minutes_left(),
                place: r.fraction_read(),
                bookmarks: &bookmarks,
                bookmarked: kept,
                highlights: &r.highlight_ranges(),
            };
            let d = book_page::draw(fonts, &page, &info);
            canvas = d.canvas;
            if undo {
                read::undo(fonts, &mut canvas, false, &mut hits);
            }
            self.read.lines = d.lines;
            self.read.bands = d.highlights;
        }
        Drawn { canvas, hits }
    }

    /// Where the highlighter leaves ink: over the text.
    pub(super) fn read_ink(&self) -> Option<LiveInk> {
        let area = book_page::pen_area(&self.state.set, self.text()?.lang);
        Some((vec![area], INK_STYLE_HIGHLIGHTER, 0))
    }

    /// Pages are counted between messages, whatever is on screen. What can
    /// be shown changes three times: the chapter is counted, the length of
    /// the book is known, the book is counted.
    pub(super) fn count_idle(&mut self) {
        if let Some((r, fonts, set)) = self.text_parts() {
            let known = |r: &Reader| {
                (
                    r.counting_done(),
                    r.known_stops().is_some(),
                    r.all_counted(),
                )
            };
            let before = known(r);
            let done = r.count_book_slice(fonts, &set, Duration::from_millis(30));
            self.stale |= known(r) != before;
            if done {
                self.keep_counts();
            }
        }
    }

    /// Pages are still to be counted.
    pub(super) fn counting(&self) -> bool {
        self.text().is_some_and(|r| !r.all_known())
    }

    /// Counting may run now: there is work, and no finger or pen is busy
    /// or was a moment ago.
    pub(super) fn may_count(&self) -> bool {
        let busy = self.touch.is_active()
            || self.touch.pen_down.is_some()
            || self.pen.is_active()
            || self.write_pen_busy();
        let recent = |at| self.now().saturating_duration_since(at) < COUNT_AFTER_INPUT;
        // A trouble in the book behind a game must not end the game.
        let playing = self.screen == Screen::Play;
        self.counting() && !playing && !busy && !self.last_input.is_some_and(recent)
    }

    /// Writes what is counted, whole or in part, when there is news.
    pub(super) fn keep_counts(&mut self) {
        let books = self.books_dir();
        let set = self.state.set;
        let Some(OpenBook::Text(r)) = &mut self.open else {
            return;
        };
        let Some((outline, layouts)) = r.to_keep(&set) else {
            return;
        };
        match counts::save(&self.root, &books, &r.rel, r.lang, outline, layouts) {
            Ok(()) => r.counts_kept(),
            Err(e) => eprintln!("folio-remarkable: keeping the page counts failed: {e}"),
        }
    }

    // ---------------------------------------------------------------- pages

    pub(super) fn read_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        let z = zone(x, y, true);
        if self.turns.rushed() && matches!(z, Zone::Next | Zone::Back) {
            return self.read_turn(z == Zone::Next);
        }
        self.settle()?;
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
        if self.turns.full() {
            return Ok(());
        }
        let had_undo = self.read.undo.take().is_some();
        // A turn into another chapter loads it whole: save first.
        if self.text().is_some_and(|r| r.at_chapter_edge(forward)) {
            self.save_before_slow();
        }
        let Some((r, fonts, set)) = self.text_parts() else {
            return Ok(());
        };
        let turned = match forward {
            true => r.next_page(fonts, &set),
            false => r.prev_page(fonts, &set),
        };
        let clean = r.turns().is_multiple_of(FULL_EVERY);
        match turned {
            Ok(true) => {
                self.count_time();
                self.note_place();
                self.save_sometimes();
                self.show_turn(forward, clean)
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
        match self.jump_to(spine, pos, back)? {
            Some(moved) => self.show(if moved { MODE_FULL } else { MODE_CONTENT }),
            None => Ok(()),
        }
    }

    /// Goes to a place without showing it: the caller presents the page,
    /// and whatever sheet or float stays over it, in one picture.
    /// Whether the page changed; `None` when the chapter could not be
    /// loaded and trouble is already on the panel.
    fn jump_to(&mut self, spine: usize, pos: Pos, back: bool) -> io::Result<Option<bool>> {
        self.save_before_slow();
        self.read.undo = None;
        let Some((r, fonts, set)) = self.text_parts() else {
            return Ok(Some(false));
        };
        let from = (r.spine(), r.current_pos());
        let page = (r.spine(), r.page_range().0);
        if let Err(e) = r.go_to(fonts, &set, spine, pos) {
            let rel = self.rel().unwrap_or_default();
            self.trouble(&rel, &e)?;
            return Ok(None);
        }
        let moved = (r.spine(), r.page_range().0) != page;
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
        Ok(Some(moved))
    }

    /// The settings of the text are no longer `old`: the same place is
    /// shown with the new ones.
    pub(super) fn relayout(&mut self, old: &Settings) {
        self.dirty = true;
        self.save_before_slow();
        if let Some((r, fonts, set)) = self.text_parts() {
            r.relayout(fonts, old, &set);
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
            let old = self.state.set;
            if self.state.bump_size(size - now) {
                self.relayout(&old);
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

    /// The finger is at a share of the book. The knob follows it at
    /// once, in one strip, for the newest share only: while the panel
    /// still has a step, moves are only noted, and laying out the small
    /// page waits for the finger to rest (`scrub_idle`). Drawing that
    /// page for every move made the bar lag a whole layout behind the
    /// finger, with the moves piling up in the socket behind it.
    pub(super) fn scrub_to(&mut self, share: f32) -> io::Result<()> {
        self.note_scrub(share);
        self.knob_present(share)
    }

    /// Notes where the finger is, and from where it started moving:
    /// the number and the edge ring it moves away from.
    pub(super) fn note_scrub(&mut self, share: f32) {
        if self.read.at.is_none() {
            self.read.knob_number = self.scrub_current_number();
            self.read.knob_share = self.text().map(|r| r.fraction_read());
        }
        self.read.at = Some(share);
        self.read.moved = self.now();
    }

    /// The knob (and, in the tools, the number) at `share`, in the one
    /// strip that holds them, mode animation. Nothing while a step is
    /// still outstanding: the newest move is presented next, and the
    /// moves between are skipped, never queued.
    fn knob_present(&mut self, share: f32) -> io::Result<()> {
        if self.presenter.has_outstanding() {
            return Ok(());
        }
        // A small page drawn for another share comes away cleanly
        // first, in its own rectangle: it would otherwise stand showing
        // its old page and number beside a knob that has moved on. It
        // meets neither strip (the page ends above the tools, well
        // short of the edge ring), so nothing is cut in it; it is
        // simply stale. The knob follows when that step is answered.
        if self.float.is_some() && self.read.preview_at != Some(share) {
            return self.leave_float();
        }
        match self.sheet {
            Some(Sheet::Tools) => self.tools_knob(share),
            None if self.edge_knob() => self.edge_step(share),
            _ => Ok(()),
        }
    }

    /// Presents the knob for the newest share, when the one standing
    /// is not it: after a move that was only noted, when its step is
    /// answered (`on_presented`) or between messages (`scrub_idle`).
    pub(super) fn knob_catchup(&mut self) -> io::Result<()> {
        let Some(share) = self.read.at else {
            return Ok(());
        };
        if self.read.knob_at == Some(share) {
            return Ok(());
        }
        self.knob_present(share)
    }

    /// The edge ring as the base page draws it, and where the knob
    /// stands from there: a picture composed over the page (a small
    /// page drawn or taken away) puts the ring back at the page's
    /// place, so the next step must wipe *that* ring, not the one it
    /// last presented by itself, and must present the finger's.
    fn ring_home(&mut self) {
        self.read.knob_share = self.text().map(|r| r.fraction_read());
        self.read.knob_at = None;
    }

    /// Takes the small page away: the picture without it (its knob and
    /// number already at the finger's share), its rectangle clean.
    fn leave_float(&mut self) -> io::Result<()> {
        self.float = None;
        self.read.preview_at = None;
        // The strip was not in that rectangle: a cancel must still
        // take it clean (see `end_float`).
        self.read.knobbed = true;
        let c = self.compose();
        if self.edge_scrub() {
            // The composed picture carries the ring at the page's
            // place, the panel the finger's: presenting only the
            // small page's rectangle would record the page's ring as
            // shown while the finger's ring stays up beside where the
            // next step draws its own. Present everything that differs.
            self.ring_home();
            return self.present_changes(c, crate::proto::MODE_UI);
        }
        self.shown = Some(c);
        self.present_shown(crate::screens::read::preview_rect(), crate::proto::MODE_UI)
    }

    /// An edge scrub is under way: no sheet stands over the page.
    fn edge_scrub(&self) -> bool {
        self.sheet.is_none() && self.edge_knob()
    }

    /// Whether the ring at the page's edge can be moved by itself.
    fn edge_knob(&self) -> bool {
        self.screen == Screen::Read
            && self.state.set.edge
            && matches!(self.open, Some(OpenBook::Text(_)))
            && !self.read.tip
    }

    /// Top of the tools' first row, where its number stands.
    fn tools_row(&self) -> i32 {
        let chips = self.kind() != crate::screens::submenu::Kind::Picture;
        let sheet = 8 + 112 + if chips { 112 } else { 0 } + 128 + crate::kit::BAR_H;
        crate::kit::H - sheet + 8 + 10
    }

    /// The strip holding the number row and the scrub line.
    pub(super) fn tools_strip(&self) -> Rect {
        let y = self.tools_row();
        Rect::new(
            0,
            y,
            crate::kit::W,
            crate::screens::submenu::SCRUB_Y + 128 - y,
        )
    }

    fn tools_knob(&mut self, share: f32) -> io::Result<()> {
        if self.shown.is_none() {
            return Ok(());
        }
        let (number, line) = self.scrub_line(share);
        let row = self.tools_row();
        // The number's place, cleared as wide as either number, then the
        // new one right-aligned where the tools put it.
        let width = |f: &mut folio_layout::Fonts, s: &str| {
            crate::kit::text::measure(f, Face::Sans, 31.0, s).ceil() as i32
        };
        let wide =
            width(&mut self.fonts, &self.read.knob_number).max(width(&mut self.fonts, &number));
        // The picture on the panel changed in place: taken out, changed,
        // and put straight back — no copy on this hottest path.
        let Some(mut c) = self.shown.take() else {
            return Ok(());
        };
        crate::kit::block(&mut c, Rect::new(1340 - wide - 8, row, wide + 8, 102), 255);
        crate::kit::text::text_right(
            &mut self.fonts,
            &mut c,
            Face::Sans,
            31.0,
            1340.0,
            row as f32,
            102.0,
            &number,
            0,
        );
        // The line again on its cleared row: ticks, marks and ring are
        // as the tools drew them, only the knob has moved.
        crate::kit::block(
            &mut c,
            Rect::new(0, crate::screens::submenu::SCRUB_Y, crate::kit::W, 128),
            255,
        );
        crate::kit::shapes::scrub(&mut c, crate::screens::submenu::SCRUB_Y, &line);
        self.shown = Some(c);
        self.read.knob_number = number;
        self.read.knob_at = Some(share);
        self.read.knobbed = true;
        let strip = self.tools_strip();
        self.present_shown(strip, crate::proto::MODE_ANIMATION)
    }

    fn edge_step(&mut self, share: f32) -> io::Result<()> {
        if self.shown.is_none() {
            return Ok(());
        }
        // Everything needed is gathered before the picture is taken
        // out, so no path can leave it out.
        // The ring as it stands, and where it goes: the old is rubbed
        // out (the edge's leaves and tabs are redrawn over the rub),
        // then the edge is drawn again with the ring at the finger.
        let was = self.read.knob_share.unwrap_or(share);
        let marks = self.marks();
        let (shares, thin) = match self.text() {
            Some(r) => (
                marks
                    .iter()
                    .filter_map(|m| r.share_of(m.spine as usize, m.pos()))
                    .collect::<Vec<f32>>(),
                self.state.set.margin == Margin::Thin,
            ),
            None => return Ok(()),
        };
        let ring = |s: f32| {
            let y = crate::kit::shapes::edge_y(s) as i32;
            Rect::new(crate::kit::W - 26, y - 26, 26, 52)
        };
        let (a, b) = (ring(was), ring(share));
        let Some(mut c) = self.shown.take() else {
            return Ok(());
        };
        crate::kit::block(&mut c, a, 255);
        crate::kit::shapes::page_edge(&mut c, share, &shares, thin);
        self.shown = Some(c);
        self.read.knob_share = Some(share);
        self.read.knob_at = Some(share);
        self.read.knobbed = true;
        let (y0, y1) = (a.y.min(b.y), a.bottom().max(b.bottom()));
        self.present_shown(
            Rect::new(crate::kit::W - 26, y0, 26, y1 - y0),
            crate::proto::MODE_ANIMATION,
        )
    }

    /// When this scrub next has timed work: its small page at the
    /// newest share, or a knob still lagging behind it. `None` when
    /// the finger is not scrubbing, or both stand at its share.
    pub(super) fn scrub_due(&self) -> Option<Instant> {
        let share = self.read.at?;
        if self.read.preview_at != Some(share) {
            let rest = self.read.moved + SCRUB_REST;
            return Some(match self.float.is_some() {
                true => rest.max(self.read.floated + FLOAT_EVERY),
                false => rest,
            });
        }
        match self.read.knob_at {
            Some(at) if at == share => None,
            // No picture to change: idle work could not advance this.
            _ if self.shown.is_none() => None,
            _ => match self.sheet {
                Some(Sheet::Tools) => Some(self.read.moved),
                None if self.edge_knob() => Some(self.read.moved),
                _ => None,
            },
        }
    }

    /// Between messages: the knob for a move that was only noted, and
    /// the small page for the newest share when the finger rests or
    /// slows and no input is waiting ahead of it. The small page, when
    /// due, draws the knob with it, so it comes first.
    pub(super) fn scrub_idle(&mut self) -> io::Result<()> {
        let Some(share) = self.read.at else {
            return Ok(());
        };
        let now = self.now();
        let rested = now.saturating_duration_since(self.read.moved) >= SCRUB_REST;
        let spaced =
            self.float.is_none() || now.saturating_duration_since(self.read.floated) >= FLOAT_EVERY;
        let preview_due = self.read.preview_at != Some(share) && rested && spaced;
        if preview_due && !self.presenter.has_outstanding() && !self.presenter.link.poll_ready() {
            self.read.floated = now;
            self.read.preview_at = Some(share);
            self.float = match self.open {
                Some(OpenBook::Pdf(_)) => self.pdf_float(share),
                _ => self.text_float(share),
            };
            // The sheet drawn with the page puts the tools' knob
            // right, but the edge ring back at the page's place: the
            // catch-up then moves it to the finger's share.
            match self.edge_scrub() {
                true => self.ring_home(),
                false => self.read.knob_at = Some(share),
            }
            self.read.knobbed = true;
            return self.update_sheet();
        }
        self.knob_catchup()
    }

    fn text_float(&mut self, share: f32) -> Option<Float> {
        let (r, fonts, set) = self.text_parts()?;
        let (spine, pos) = r.place_at(share)?;
        let (laid, name) = r.peek(fonts, &set, spine, pos).ok()?;
        let info = PageInfo {
            set: Settings {
                edge: false,
                foot: false,
                ..set
            },
            lang: r.lang,
            name: &name,
            ..PageInfo::default()
        };
        Some(Float {
            page: book_page::draw(fonts, &laid, &info).canvas,
            title: r.stop_name(spine, pos).unwrap_or_default(),
            number: r
                .book_page_of(spine, pos)
                .map(|p| p.to_string())
                .unwrap_or_default(),
        })
    }

    /// The finger lifts: goes there when `go`. One picture at the end,
    /// page and tools together, clean over whatever the knob steps and
    /// the small page left in the fast mode; the tools stay open to
    /// look further.
    pub(super) fn end_float(&mut self, go: bool) -> io::Result<()> {
        let knobbed = self.read.knobbed;
        let at = self.read.at.take();
        let floating = self.float.take().is_some();
        self.read.preview_at = None;
        self.read.knob_number.clear();
        self.read.knob_share = None;
        self.read.knob_at = None;
        self.read.knobbed = false;
        let Some(share) = at.filter(|_| go) else {
            if floating {
                return self.update_sheet();
            }
            // The knob moved in the fast mode; everything that differs
            // from what is shown is taken clean — the moved ring and
            // the original ring it rubbed out are not in one small
            // rectangle, and `shown` must not record either as drawn
            // when the panel has not got it.
            return match knobbed {
                true => {
                    let c = self.compose();
                    self.present_changes(c, crate::proto::MODE_UI)
                }
                false => Ok(()),
            };
        };
        let tools = self.sheet.is_some();
        let moved = if self.pdf().is_some() {
            self.pdf_go_share_quiet(share)
        } else {
            let place = self.text_parts().and_then(|(r, ..)| r.place_at(share));
            match place {
                Some((spine, pos)) => match self.jump_to(spine, pos, true)? {
                    Some(moved) => moved,
                    // Trouble is already on the panel.
                    None => return Ok(()),
                },
                None => return self.update_sheet(),
            }
        };
        if tools && self.screen == Screen::Read {
            // What `open_tools` did, in the same picture: undo and the
            // pen are finished with (the sheet's hits, its top and the
            // live ink areas come from `compose` and `sync_ink` in
            // `show`, as they did from `update_sheet`).
            self.read.undo = None;
            self.pen.reset();
            self.sheet = Some(Sheet::Tools);
        };
        // No full clean for a jump the finger made: the count of turns
        // decides, as it does for a tap. (Jumps from Contents, a
        // bookmark or a highlight keep theirs in `jump`.)
        let clean = moved
            && self
                .text()
                .is_some_and(|r| r.turns() > 0 && r.turns().is_multiple_of(FULL_EVERY));
        self.show(if clean { MODE_FULL } else { MODE_CONTENT })?;
        // As `pdf_go` does: the quiet go noted the place, and the
        // picture is up, so sometime now is when it is saved.
        if self.pdf().is_some() {
            self.save_sometimes();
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
                let spine = r.spine() as u32;
                marks.into_iter().find(|m| {
                    m.on_page(spine, from, to) || last && m.spine == spine && m.pos() >= from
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
                let mut mark = match &self.open {
                    Some(OpenBook::Text(r)) => {
                        let (from, to) = r.page_range();
                        Bookmark::new(r.chapter(), r.spine() as u32, from, to)
                    }
                    Some(OpenBook::Pdf(r)) => Bookmark {
                        spine: r.page() as u32,
                        ..Bookmark::default()
                    },
                    None => return Ok(()),
                };
                mark.made_ms = crate::state::now_ms();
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

    /// A bookmark with its first words, at the place they are now. Reads
    /// its chapter. What was learned is kept.
    pub(super) fn found(&mut self, m: &Bookmark) -> Bookmark {
        let Some((r, _, _)) = self.text_parts() else {
            return m.clone();
        };
        let now = r.find_mark(m);
        if now != *m {
            if let Some(rel) = self.rel() {
                self.state.update_bookmark(&rel, m, now.clone());
                self.dirty = true;
            }
        }
        now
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
        let mut left = std::mem::take(&mut self.read.unsaved);
        if let Some(r) = self.text() {
            // What is open now is newer.
            left.retain(|u| u.0 != r.rel);
            left.push((r.rel.clone(), r.highlights.clone()));
        }
        left.retain(|(rel, marks)| {
            let saved = marks.save(&self.root, rel);
            if let Err(e) = &saved {
                eprintln!("folio-remarkable: saving highlights failed: {e}");
            }
            saved.is_err()
        });
        self.read.unsaved = left;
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
        if phase == PHASE_DOWN {
            self.read.undo = None;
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
        let from = points[0];
        if points
            .iter()
            .all(|p| (p.0 - from.0).abs() <= DOT && (p.1 - from.1).abs() <= DOT)
        {
            // Its ink goes first: a tap may change nothing.
            self.clear_ink()?;
            return self.on_tap(from.0, from.1);
        }
        let area = book_page::pen_area(
            &self.state.set,
            self.text().map_or_else(Default::default, |r| r.lang),
        );
        if area.contains(from.0, from.1) {
            self.finish_stroke(&points, ms, took)?;
        }
        // The stroke took Undo away; one that marked nothing presented
        // nothing.
        if self.read.undo.is_none() && !self.base_hits.0.is_empty() {
            return self.update();
        }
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

//! Writing on a PDF: the bar, the pen, answer pages, the question over the
//! paper ("split"), and Done.
//!
//! The shell draws the line under the pen by itself. When the pen lifts, the
//! same line is kept in page units (`crate::ink`), as wide as the live one was
//! on the glass, and drawn by the core in its place, so nothing jumps. The pen
//! writes on a page that is only read too: then Undo and "Writing tools" come
//! up.
//!
//! Strokes go to the disk about a second after they are made, on a thread of
//! their own ([`Saver`]): a tap never waits for the disk.

use std::io;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use folio_layout::Canvas;

use super::zones::at_foot;
use super::{App, LiveInk, OpenBook, Sheet};
use crate::ink::{self, InkView, LiveStroke};
use crate::kit::{Rect, H, W};
use crate::link::{rect_union, Link};
use crate::pdf_reader::{area_of, Pane};
use crate::pen::{PenFile, PenSizes};
use crate::proto::{
    INK_STYLE_ERASER, INK_STYLE_HIGHLIGHTER, INK_STYLE_PEN, MODE_CONTENT, MODE_UI, PHASE_CANCEL,
    PHASE_DOWN, PHASE_UP,
};
use crate::screens::write::{self, Act, AddPages, Bar, Tool};
use crate::screens::{Hits, Screen};
use crate::state::{Bookmark, Place};
use crate::worksheet::{self, InkFile, Mark, Worksheet};

/// The writing is saved this long after the last time.
const SAVE_EVERY: Duration = Duration::from_millis(1000);
/// After a save that failed.
const SAVE_AGAIN: Duration = Duration::from_secs(15);
/// Longest wait for the disk when the book or Folio closes.
const SAVE_WAIT: Duration = Duration::from_secs(5);
/// The pen may come back soon: no work ahead for this long.
const NEAR: Duration = Duration::from_millis(1500);
/// On a page that is only read, a touch of the pen this soon after a stroke is
/// a dot; later it is a tap.
const DOTS: Duration = Duration::from_secs(4);
/// The pen counts as still within this distance.
const STILL: i32 = 8;
/// On what is there to be tapped (the tools, the ribbon, a link) it may slip
/// this far.
const SLIP: i32 = 24;
/// At the foot of the page, where the tools are called, this far; and there it
/// is no dot either, however soon after a stroke.
const SLIP_FOOT: i32 = 60;
/// What the eraser took off is shown at most this often.
const RUB_EVERY: Duration = Duration::from_millis(90);

#[derive(Default)]
pub(super) struct Write {
    /// The bar is up.
    pub on: bool,
    /// The page that was written on while reading: Undo stands on it.
    pub wrote_on: Option<usize>,
    bar: Bar,
    /// `state/pen.conf`, read when the bar opens and after a stroke.
    pens: Option<PenFile>,
    add: AddPages,
    stroke: Option<Stroke>,
    /// The pen's last message, and the end of the last stroke.
    near: Option<Instant>,
    inked: Option<Instant>,
    saver: Saver,
    /// The next page comes up with the bar.
    next_on: bool,
}

/// The pen is down on the paper.
struct Stroke {
    pane: Pane,
    view: InkView,
    /// Added to the pen's whole-pixel place: the live line of an odd width
    /// lies half a pixel further on. Unused when the shell sends
    /// sub-pixel places (the live line is then centred on the place).
    nudge: f32,
    /// Smoothing of the pen's place, in panel pixels: the same filter the
    /// shell draws its live line with, fed the same places and times.
    smooth: ink::Smooth,
    /// Kernel time of the last pen message of this stroke.
    last_ms: i64,
    what: What,
    from: (i32, i32),
    /// Furthest the pen has been from there.
    far: i32,
}

enum What {
    Line(LiveStroke),
    Rub {
        last: (f32, f32),
        /// Box on the page that lost ink and is not shown yet.
        lost: Option<[f32; 4]>,
        shown: Option<Instant>,
    },
}

// ------------------------------------------------------------------- saving

/// How a save went; a file that could not be kept comes back.
type Kept = Result<(), InkFile>;

/// Writes the ink to the disk, one file after the other.
#[derive(Default)]
struct Saver {
    thread: Option<(Sender<InkFile>, Receiver<Kept>)>,
    /// Files on their way.
    out: usize,
    next: Option<Instant>,
    failed: bool,
    /// Not written, of books that are no longer open: tried again.
    kept: Vec<InkFile>,
}

impl Saver {
    /// `Err`: there is no thread to take it.
    fn send(&mut self, f: InkFile) -> Kept {
        if self.thread.is_none() {
            let (to, files) = channel::<InkFile>();
            let (done, from) = channel();
            let work = move || {
                for f in files {
                    let r = f.write().map_err(|e| {
                        eprintln!("folio-remarkable: the writing was not saved: {e}");
                        f
                    });
                    if done.send(r).is_err() {
                        return;
                    }
                }
            };
            let named = std::thread::Builder::new().name("ink".into());
            if named.spawn(work).is_ok() {
                self.thread = Some((to, from));
            }
        }
        let f = match &self.thread {
            Some((to, _)) => match to.send(f) {
                Ok(()) => {
                    self.out += 1;
                    return Ok(());
                }
                Err(e) => e.0,
            },
            None => f,
        };
        self.thread = None;
        Err(f)
    }

    /// What came back; with `wait`, until everything has.
    fn results(&mut self, wait: Option<Duration>) -> Vec<Kept> {
        let until = wait.map(|d| Instant::now() + d);
        let mut l = Vec::new();
        while self.out > 0 {
            let Some((_, from)) = &self.thread else {
                self.out = 0;
                break;
            };
            let left = until.map_or(Duration::ZERO, |u| {
                u.saturating_duration_since(Instant::now())
            });
            match from.recv_timeout(left) {
                Ok(r) => {
                    self.out -= 1;
                    l.push(r);
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.thread = None;
                    self.out = 0;
                }
            }
        }
        l
    }
}

impl<L: Link> App<L> {
    /// Hands the writing to the disk if it changed and it is time.
    pub(super) fn save_ink(&mut self, now: bool) {
        let clock = self.now();
        if !now && self.write.saver.next.is_some_and(|t| clock < t) {
            return;
        }
        self.saved_ink(None);
        let mut files = std::mem::take(&mut self.write.saver.kept);
        if let Some((r, _)) = self.pdf_parts() {
            // What is open now is newer.
            files.retain(|f| !r.owns(f));
            files.extend(r.to_save());
        }
        if !files.is_empty() {
            let s = &mut self.write.saver;
            s.next = Some(clock + if s.failed { SAVE_AGAIN } else { SAVE_EVERY });
            let went: Vec<Kept> = files.into_iter().map(|f| s.send(f)).collect();
            went.into_iter()
                .filter(Kept::is_err)
                .for_each(|r| self.came_back(r));
        }
    }

    /// Waits for what is on its way to the disk, and starts nothing new.
    #[cfg(test)]
    pub(super) fn saved_for_test(&mut self) {
        self.saved_ink(Some(SAVE_WAIT));
    }

    /// Hands it over, and waits until it is on the disk.
    pub(super) fn flush_ink(&mut self) {
        self.save_ink(true);
        self.saved_ink(Some(SAVE_WAIT));
    }

    /// A book is filed under another name: writing and highlights that could
    /// not be saved so far go there when the disk takes them.
    pub(super) fn ink_follows(&mut self, from: &str, to: &str) {
        for u in self.read.unsaved.iter_mut().filter(|u| u.0 == from) {
            u.0 = to.to_string();
        }
        let left = self
            .pdf_parts()
            .filter(|(r, _)| r.rel == from)
            .and_then(|(r, _)| r.to_save());
        let old = Worksheet::file_path(&self.root, from);
        let new = Worksheet::file_path(&self.root, to);
        let kept = &mut self.write.saver.kept;
        kept.extend(left);
        for f in kept.iter_mut().filter(|f| f.path() == old) {
            f.move_to(new.clone());
        }
    }

    fn saved_ink(&mut self, wait: Option<Duration>) {
        for r in self.write.saver.results(wait) {
            self.came_back(r);
        }
    }

    /// How a save went. What was not written is tried again.
    fn came_back(&mut self, r: Kept) {
        self.write.saver.failed = r.is_err();
        let Err(f) = r else { return };
        match self.pdf_parts() {
            Some((r, _)) if r.owns(&f) => r.not_saved(&f),
            _ => self.write.saver.kept.push(f),
        }
    }

    /// Another book comes in the place of the open one, or none. Writing that
    /// could not be saved stays in memory until the disk takes it.
    pub(super) fn put_book(&mut self, open: Option<OpenBook>) {
        self.keep_counts();
        let left = self.pdf_parts().and_then(|(r, _)| r.to_save());
        self.open = open;
        // What was read from there is the newest.
        let kept = std::mem::take(&mut self.write.saver.kept);
        let pdf = self.pdf();
        let kept: Vec<InkFile> = kept
            .into_iter()
            .filter(|f| !pdf.is_some_and(|r| r.owns(f)))
            .chain(left)
            .collect();
        self.write.saver.kept = kept;
    }

    /// The newest writing on a PDF, when it is not on the disk yet.
    pub(super) fn unsaved_ink(&self, rel: &str) -> Option<&InkFile> {
        let path = Worksheet::file_path(&self.root, rel);
        self.write
            .saver
            .kept
            .iter()
            .rev()
            .find(|f| f.path() == path)
    }

    /// Between messages.
    pub(super) fn write_idle(&mut self) -> io::Result<()> {
        if self.pdf().is_none() || self.write_pen_busy() {
            return Ok(());
        }
        let was = self.write.saver.failed;
        self.save_ink(false);
        if self.write.saver.failed && !was {
            return self.say("The writing could not be saved. Is there space left?", 4000);
        }
        Ok(())
    }

    // ------------------------------------------------------------- the mode

    pub(super) fn start_writing(&mut self) -> io::Result<()> {
        if self.pdf().is_none_or(|r| r.is_picture_book()) {
            return Ok(());
        }
        self.sheet = None;
        self.enter_writing();
        self.show(MODE_CONTENT)
    }

    fn enter_writing(&mut self) {
        self.write.on = true;
        self.write.wrote_on = None;
        if let Some((r, _)) = self.pdf_parts() {
            r.reset_gesture();
            r.set_writing(true);
        }
        self.zoom_is_known();
    }

    fn stop_writing(&mut self) -> io::Result<()> {
        self.end_writing();
        self.sheet = None;
        self.show(MODE_CONTENT)
    }

    /// The bar goes, without drawing.
    pub(super) fn end_writing(&mut self) {
        self.write.wrote_on = None;
        self.write.stroke = None;
        if !std::mem::take(&mut self.write.on) {
            return;
        }
        if let Some((r, _)) = self.pdf_parts() {
            r.set_writing(false);
        }
        self.zoom_is_known();
    }

    /// `state/pen.conf`, begun on first use: one stat, and a read only
    /// when the file changed since the last look.
    fn pen_file(&mut self) -> &mut PenFile {
        let path = self.root.join("state/pen.conf");
        self.write.pens.get_or_insert_with(|| PenFile::new(path))
    }

    /// The nib sizes as last read; nothing is re-read here.
    fn pen_sizes(&mut self) -> PenSizes {
        self.pen_file().sizes()
    }

    /// Looks at `pen.conf` again. Never while a stroke is on the way: a
    /// stroke is written with the sizes it started with.
    fn refresh_pens(&mut self) {
        if self.write.stroke.is_some() {
            return;
        }
        self.pen_file().refresh();
    }

    /// The three nibs on the glass at the page's zoom now, for the bar.
    /// Opening the bar is a moment `pen.conf` is looked at again.
    fn pen_px(&mut self) -> [i32; 3] {
        self.refresh_pens();
        let sizes = self.pen_sizes();
        let scale = self
            .pdf_parts()
            .and_then(|(r, _)| r.panes().last().map(|p| p.at.scale))
            .unwrap_or(1.0);
        ink::pen_glass(sizes.nibs, scale)
    }

    /// Draws the bar, and what stands on the page, over it.
    pub(super) fn draw_writing(&mut self, c: &mut Canvas, hits: &mut Hits) {
        let pen_px = self.pen_px();
        let Some(r) = self.pdf() else { return };
        let (w, page) = (r.worksheet(), r.page());
        let bar = Bar {
            tool: self.write.bar.tool,
            pen: self.write.bar.pen,
            pen_px,
            can_undo: w.can_undo(),
            page,
            pages: w.len(),
            name: w.bar_name(page),
            last_answer: w.offers_new(page),
        };
        let split = r.is_split().then(|| (r.question_number(), r.half()));
        let answer = r.is_answer(r.page());
        write::bar(&mut self.fonts, c, hits, &bar);
        match split {
            Some((q, half)) => write::between(&mut self.fonts, c, hits, q, half),
            None if answer => write::show_question(&mut self.fonts, c, hits),
            None => {}
        }
        self.write.bar = bar;
    }

    pub(super) fn draw_write_sheet(&mut self, c: &mut Canvas, s: &Sheet) -> Hits {
        match s {
            Sheet::AddPages => {
                self.write.add.on_answer = self.pdf().is_some_and(|r| r.is_answer(r.page()));
                write::add_pages(&mut self.fonts, c, &self.write.add)
            }
            _ => {
                let counts = self.pdf().map(|r| r.worksheet().count_text());
                write::done(&mut self.fonts, c, &counts.unwrap_or_default())
            }
        }
    }

    pub(super) fn write_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Tool(t) => {
                self.write.bar.tool = t;
                self.bar_changed()
            }
            Act::Pen(i) => {
                self.write.bar.tool = Tool::Pen;
                self.write.bar.pen = i;
                self.bar_changed()
            }
            Act::Undo => self.write_undo(),
            Act::Turn(by) => {
                let e = self.pdf_parts().map(|(r, _)| r.next_page(by > 0));
                self.pdf_effect(e.unwrap_or(crate::pdf_reader::TouchEffect::None))
            }
            Act::AddPage => self.open_sheet(Sheet::AddPages),
            Act::AddNow => {
                let AddPages {
                    paper,
                    many,
                    at_end,
                    ..
                } = self.write.add;
                let place = match at_end {
                    true => worksheet::Place::AtEnd,
                    false => worksheet::Place::AfterThis,
                };
                self.sheet = None;
                self.pages_added(|r, marks| r.add_answers(paper, many, place, marks))
            }
            Act::More => self.pages_added(|r, marks| r.add_same(marks)),
            Act::Paper(p) => {
                self.write.add.paper = p;
                self.update_sheet()
            }
            Act::Many(n) => {
                self.write.add.many = n;
                self.update_sheet()
            }
            Act::AtEnd(v) => {
                self.write.add.at_end = v;
                self.update_sheet()
            }
            Act::RemovePage => {
                self.sheet = None;
                if !self.with_marks(|r, marks| r.remove_answer(marks)) {
                    return self.update();
                }
                self.show(MODE_CONTENT)?;
                self.say("Page removed. Undo brings it back", 1800)
            }
            Act::Split(v) => {
                if let Some((r, _)) = self.pdf_parts() {
                    r.set_split(v);
                }
                self.zoom_is_known();
                self.show(MODE_CONTENT)
            }
            Act::Question(by) => {
                if let Some((r, _)) = self.pdf_parts() {
                    r.move_question(by);
                }
                self.update()
            }
            Act::Half(i) => {
                if let Some((r, _)) = self.pdf_parts() {
                    r.set_half(i);
                }
                self.update()
            }
            Act::Done => {
                self.save_ink(true);
                self.open_sheet(Sheet::Done)
            }
            Act::Close => {
                self.stop_writing()?;
                self.note_place();
                self.save_now();
                Ok(())
            }
        }
    }

    /// Another tool or pen: only the bar changes.
    fn bar_changed(&mut self) -> io::Result<()> {
        self.write.bar.pen_px = self.pen_px();
        let mut hits = Hits::new();
        let mut c = std::mem::replace(&mut self.base, Canvas::new(1, 1));
        write::bar(&mut self.fonts, &mut c, &mut hits, &self.write.bar);
        self.base = c;
        self.update_sheet()
    }

    fn pages_added(
        &mut self,
        add: impl FnOnce(&mut crate::pdf_reader::PdfReader, &mut Vec<Mark>) -> bool,
    ) -> io::Result<()> {
        if !self.with_marks(add) {
            return self.update();
        }
        self.zoom_is_known();
        self.show(MODE_CONTENT)?;
        let name = self.pdf().map_or(String::new(), |r| r.page_name(r.page()));
        self.say(format!("{name} is ready"), 1100)
    }

    /// Changes the pages: the bookmarks move with theirs, and all is saved.
    fn with_marks(
        &mut self,
        change: impl FnOnce(&mut crate::pdf_reader::PdfReader, &mut Vec<Mark>) -> bool,
    ) -> bool {
        let Some(rel) = self.rel() else {
            return false;
        };
        let mut marks = marks_of(&self.state.bookmarks(&rel));
        let before = marks.clone();
        let done = match self.pdf_parts() {
            Some((r, _)) => change(r, &mut marks),
            None => return false,
        };
        if marks != before {
            self.state.book_mut(&rel).bookmarks = bookmarks_of(&marks);
        }
        if done {
            self.read.back = None;
            self.note_place();
            self.save_ink(true);
            self.save_now();
        }
        done
    }

    pub(super) fn write_undo(&mut self) -> io::Result<()> {
        self.write.wrote_on = None;
        let from = self.pdf().map(|r| (r.page(), r.page_count()));
        if !self.with_marks(|r, marks| r.undo(marks)) {
            return self.update();
        }
        match self.pdf().map(|r| (r.page(), r.page_count())) == from {
            true => self.update(),
            false => self.show(MODE_CONTENT),
        }
    }

    // ------------------------------------------------------------------ pen

    /// Where the pen leaves ink now, and how it looks.
    pub(super) fn write_ink(&mut self) -> Option<LiveInk> {
        let tool = self.tool();
        let pen = self.write.bar.pen;
        let sizes = self.pen_sizes();
        let (r, _) = self.pdf_parts()?;
        if r.is_picture_book() {
            return None;
        }
        let panes = r.panes();
        // The page being answered says how wide the line is.
        let scale = panes.last()?.at.scale;
        let rects = panes.iter().map(Pane::paper).collect();
        Some(match tool {
            Tool::Pen => (rects, INK_STYLE_PEN, ink::pen_glass(sizes.nibs, scale)[pen]),
            Tool::Highlight => (
                rects,
                INK_STYLE_HIGHLIGHTER,
                on_glass(sizes.highlighter, scale),
            ),
            // Rubbing out leaves no ink.
            Tool::Eraser => (rects, INK_STYLE_ERASER, 0),
        })
    }

    /// While reading the pen only writes.
    fn tool(&self) -> Tool {
        match self.write.on {
            true => self.write.bar.tool,
            false => Tool::Pen,
        }
    }

    pub(super) fn write_pen_busy(&self) -> bool {
        self.write.stroke.is_some()
    }

    /// The pen was here a moment ago, so it may be back at once.
    pub(super) fn pen_is_near(&self) -> bool {
        let near = |t: Instant| self.now().saturating_duration_since(t) < NEAR;
        self.write_pen_busy() || self.write.near.is_some_and(near)
    }

    /// The pen on the paper. `sub` is its sub-pixel place in panel pixels
    /// when the shell sends one; `t_ms` its kernel time.
    pub(super) fn write_pen(
        &mut self,
        phase: i32,
        x: i32,
        y: i32,
        t_ms: i64,
        sub: Option<(f32, f32)>,
    ) -> io::Result<()> {
        self.write.near = Some(self.now());
        self.ink_at(x, y);
        match phase {
            PHASE_DOWN => {
                self.pen_down(x, y, t_ms, sub);
                Ok(())
            }
            PHASE_UP => {
                self.pen_moved(x, y, t_ms, sub)?;
                self.pen_up()
            }
            PHASE_CANCEL => self.pen_up(),
            _ => self.pen_moved(x, y, t_ms, sub),
        }
    }

    /// The shell may have drawn here.
    pub(super) fn ink_at(&mut self, x: i32, y: i32) {
        let room = match self.tool() {
            Tool::Eraser => return,
            Tool::Pen => 30,
            Tool::Highlight => 76,
        };
        let dot = (x - room, y - room, 2 * room, 2 * room);
        let b = self.ink_box.map_or(dot, |b| rect_union(b, dot));
        let (x0, y0) = (b.0.max(0), b.1.max(0));
        let (x1, y1) = ((b.0 + b.2).min(W), (b.1 + b.3).min(H));
        self.ink_box = Some((x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)));
    }

    fn pen_down(&mut self, x: i32, y: i32, t_ms: i64, sub: Option<(f32, f32)>) {
        let (tool, pen) = (self.tool(), self.write.bar.pen);
        // The sizes this stroke is written with, taken now: `pen.conf` is
        // looked at again when the bar opens and after the stroke.
        let sizes = self.pen_sizes();
        let Some((r, _)) = self.pdf_parts() else {
            return;
        };
        // The shell takes every finger back before the pen comes. One that is
        // still there is at a pinch or a move, and the pen waits for it.
        if r.is_touched() {
            return;
        }
        r.reset_gesture();
        let panes = self.seen_panes();
        let live = panes.last().map_or(1.0, |p| p.at.scale);
        let pane = panes.into_iter().find(|p| p.paper().contains(x, y));
        self.write.stroke = pane.map(|pane| {
            let view = pane.ink_view(pane.area);
            // The stroke is kept as wide on the glass as the shell draws
            // it live (see `on_glass` in `crate::ink`), so the line the
            // core draws when the pen lifts is the line that was there.
            let line = |kind, px: i32| {
                // A sub-pixel place is centred as it comes; a whole-pixel
                // place keeps the nudge the shell's disc line needs.
                let nudge = if sub.is_some() {
                    0.0
                } else if px % 2 == 1 {
                    0.5
                } else {
                    0.0
                };
                let here = sub.unwrap_or((x as f32 + nudge, y as f32 + nudge));
                let at = view.to_page(here.0, here.1);
                let mut l = LiveStroke::new(kind, px as f32 / view.scale, at);
                l.stamp(t_ms);
                let mut smooth = ink::Smooth::new();
                smooth.push(here, t_ms);
                (What::Line(l), nudge, smooth)
            };
            let (what, nudge, smooth) = match tool {
                Tool::Pen => line(ink::Kind::Pen, ink::pen_glass(sizes.nibs, live)[pen]),
                Tool::Highlight => line(ink::Kind::Highlight, on_glass(sizes.highlighter, live)),
                Tool::Eraser => {
                    let last = view.to_page(x as f32, y as f32);
                    let (lost, shown) = (None, None);
                    (What::Rub { last, lost, shown }, 0.0, ink::Smooth::new())
                }
            };
            Stroke {
                pane,
                view,
                nudge,
                smooth,
                last_ms: t_ms,
                what,
                from: (x, y),
                far: 0,
            }
        });
        if tool == Tool::Eraser {
            self.rub(x, y, sub);
        }
    }

    fn pen_moved(&mut self, x: i32, y: i32, t_ms: i64, sub: Option<(f32, f32)>) -> io::Result<()> {
        let Some(s) = &mut self.write.stroke else {
            return Ok(());
        };
        s.far = s.far.max((x - s.from.0).abs()).max((y - s.from.1).abs());
        s.last_ms = t_ms;
        if matches!(s.what, What::Line(_)) {
            let here = sub.unwrap_or((x as f32 + s.nudge, y as f32 + s.nudge));
            let smoothed = s.smooth.push(here, t_ms);
            let at = s.view.to_page(smoothed.0, smoothed.1);
            if let What::Line(l) = &mut s.what {
                l.add_t(at, Some(t_ms));
            }
            return Ok(());
        }
        self.rub(x, y, sub);
        let now = self.now();
        if let Some(Stroke {
            what: What::Rub { lost, shown, .. },
            pane,
            view,
            ..
        }) = &mut self.write.stroke
        {
            if shown.is_some_and(|t| now.saturating_duration_since(t) < RUB_EVERY) {
                return Ok(());
            }
            if let Some(b) = lost.take() {
                *shown = Some(now);
                let (pane, view) = (*pane, *view);
                return self.redraw(&pane, &view, b, MODE_UI);
            }
        }
        Ok(())
    }

    /// The eraser goes on to a place: whole strokes it meets are gone.
    fn rub(&mut self, x: i32, y: i32, sub: Option<(f32, f32)>) {
        let Some(Stroke {
            what: What::Rub { last, .. },
            pane,
            view,
            ..
        }) = &mut self.write.stroke
        else {
            return;
        };
        let to = sub.map_or_else(
            || view.to_page(x as f32, y as f32),
            |p| view.to_page(p.0, p.1),
        );
        let from = std::mem::replace(last, to);
        let page = pane.page;
        let gone = self.pdf_parts().and_then(|(r, _)| r.erase(page, from, to));
        if let (
            Some(b),
            Some(Stroke {
                what: What::Rub { lost, .. },
                ..
            }),
        ) = (gone, &mut self.write.stroke)
        {
            *lost = Some(lost.map_or(b, |a| {
                [
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]
            }));
        }
    }

    fn pen_up(&mut self) -> io::Result<()> {
        let now = self.now();
        let Some(s) = self.write.stroke.take() else {
            return self.clear_ink();
        };
        // The stroke is done: `pen.conf` may be looked at again, so the
        // next one is written with new sizes.
        let was = self.pen_sizes();
        self.refresh_pens();
        let mut live = match s.what {
            What::Line(l) => l,
            What::Rub { lost, .. } => {
                if let Some((r, _)) = self.pdf_parts() {
                    r.erase_done();
                }
                let done = match lost {
                    Some(b) => {
                        self.redraw(&s.pane, &s.view, b, MODE_CONTENT)?;
                        self.undo_shown()
                    }
                    None => self.undo_shown(),
                };
                self.pens_changed(was)?;
                return done;
            }
        };
        let soon = |t: Instant| now.saturating_duration_since(t) < DOTS;
        let (x, y) = s.from;
        let tap = if at_foot(x, y) {
            s.far <= SLIP_FOOT
        } else if self.write.inked.is_some_and(soon) {
            false
        } else {
            s.far <= STILL
                || s.far <= SLIP && self.pdf_parts().is_some_and(|(r, _)| r.is_for_taps(x, y))
        };
        if !self.write.on && tap {
            self.clear_ink()?;
            let tapped = self.pdf_tap(s.from.0, s.from.1);
            self.pens_changed(was)?;
            return tapped;
        }
        self.write.inked = Some(now);
        let kind = live.kind();
        // The stroke ends where the pen really lifted: the unfiltered
        // last place, past the <1-unit step test that governs the rest.
        let end = s.view.to_page(s.smooth.last_raw().0, s.smooth.last_raw().1);
        live.add_end(end, Some(s.last_ms));
        let stroke = live.finish();
        let (b, r) = (stroke.bounds(), stroke.width() / 2.0);
        let bounds = [b[0] - r, b[1] - r, b[2] + r, b[3] + r];
        let kept = std::sync::Arc::new(stroke.clone());
        let page = s.pane.page;
        // A piece that joins the last stroke levels the whole line
        // again: the redraw below must cover the old piece and the
        // joined stroke too, or the first piece stays at its old
        // height on the screen.
        let mut bounds = bounds;
        if let Some(whole) = self.pdf().and_then(|r| {
            let last = r.worksheet().pages().get(page)?.ink.last()?;
            let whole = ink::joined_highlight(last, &stroke)?;
            let grow = |b: [f32; 4], w: f32| [b[0] - w, b[1] - w, b[2] + w, b[3] + w];
            let (a, b) = (
                grow(last.bounds(), last.width() / 2.0),
                grow(whole.bounds(), whole.width() / 2.0),
            );
            Some([
                bounds[0].min(a[0]).min(b[0]),
                bounds[1].min(a[1]).min(b[1]),
                bounds[2].max(a[2]).max(b[2]),
                bounds[3].max(a[3]).max(b[3]),
            ])
        }) {
            bounds = whole;
        }
        let added = self
            .pdf_parts()
            .is_some_and(|(r, _)| r.add_stroke(page, stroke));
        if !added {
            self.clear_ink()?;
            return self.pens_changed(was);
        }
        let first = !self.write.on && self.write.wrote_on != Some(page);
        if first {
            // Undo and "Writing tools" come up.
            self.write.wrote_on = Some(page);
            self.update()?;
        } else if kind == ink::Kind::Pen
            && self.lies_there(&s.pane)
            && !self.meets_controls(&s.view, bounds)
        {
            // A pen stroke lies over all the others: it alone is drawn.
            kept.draw(&mut self.base, &s.view);
            let c = self.compose();
            self.present_changes(c, MODE_CONTENT)?;
        } else {
            self.redraw(&s.pane, &s.view, bounds, MODE_CONTENT)?;
        }
        self.undo_shown()?;
        self.dirty = true;
        self.save_ink(false);
        self.pens_changed(was)
    }

    /// `pen.conf` changed sizes under the stroke just finished: the
    /// shell still draws the old width, so send the new INK now (never
    /// during a stroke), and redraw the bar, whose buttons show the
    /// widths. Called only from `pen_up`, stroke already taken.
    fn pens_changed(&mut self, was: PenSizes) -> io::Result<()> {
        if was == self.pen_sizes() {
            return Ok(());
        }
        self.sync_ink();
        match self.write.on {
            true => self.update(),
            false => Ok(()),
        }
    }

    /// "Undo" in the bar turns black with the first stroke.
    fn undo_shown(&mut self) -> io::Result<()> {
        let can = self.pdf().is_some_and(|r| r.worksheet().can_undo());
        if !self.write.on || self.write.bar.can_undo == can {
            return Ok(());
        }
        self.update()
    }

    /// The page still lies where it did when the pen came down.
    fn lies_there(&mut self, pane: &Pane) -> bool {
        self.pdf_parts()
            .is_some_and(|(r, _)| r.panes().contains(pane))
    }

    /// Whether something stands on the page there that the ink goes under.
    fn meets_controls(&self, view: &InkView, b: [f32; 4]) -> bool {
        let a = view.area(b, 2.0);
        let meets = |r: Rect| !area_of(r).cut(a).is_empty();
        let map = self.pdf().and_then(|r| r.map_area());
        self.base_hits.0.iter().any(|h| meets(h.rect))
            || map.is_some_and(|m| meets(m.grow(20)))
            // The ribbon and the handle.
            || (!self.write.on && (a.y0 < 140 || a.y1 > H - 60))
    }

    /// Draws the box `b` of a page again and shows it.
    fn redraw(&mut self, pane: &Pane, view: &InkView, b: [f32; 4], mode: i32) -> io::Result<()> {
        if !self.lies_there(pane) || self.meets_controls(view, b) {
            self.draw_base();
        } else {
            let a = view.area(b, 2.0);
            let part = Rect::new(a.x0, a.y0, a.x1 - a.x0, a.y1 - a.y0);
            let mut c = std::mem::replace(&mut self.base, Canvas::new(1, 1));
            if let Some((r, fonts)) = self.pdf_parts() {
                r.draw_part(fonts, &mut c, pane, part);
            }
            self.base = c;
        }
        let c = self.compose();
        self.present_changes(c, mode)
    }

    // ---------------------------------------------------- what is written

    /// Whether a file has writing on it.
    pub(super) fn has_writing(&self, rel: &str) -> bool {
        match self.pdf().filter(|r| r.rel == rel) {
            Some(r) => r.worksheet().has_work(),
            None => Worksheet::exists(&self.root, rel),
        }
    }

    /// Question pages and answer pages of a file with writing.
    pub(super) fn page_counts(&self, rel: &str) -> Option<(usize, usize)> {
        match self.pdf().filter(|r| r.rel == rel) {
            Some(r) => {
                let w = Some(r.worksheet()).filter(|w| w.has_work())?;
                Some(w.counts())
            }
            None => worksheet::stored_counts(&self.root, rel),
        }
    }

    /// "2 question pages and 1 answer page" for a file with writing.
    pub(super) fn writing_counts(&self, rel: &str) -> Option<String> {
        self.page_counts(rel).map(worksheet::count_text)
    }

    /// Takes all writing and answer pages off a file.
    pub(super) fn clear_writing(&mut self, rel: &str) {
        if self.rel().as_deref() == Some(rel) && self.pdf().is_some() {
            self.with_marks(|r, marks| {
                r.clear(marks);
                true
            });
            self.flush_ink();
            return;
        }
        let path = Worksheet::file_path(&self.root, rel);
        // An older save must not bring it back.
        self.saved_ink(Some(SAVE_WAIT));
        self.write.saver.kept.retain(|f| f.path() != path);
        let sources = worksheet::stored_counts(&self.root, rel).map_or(0, |c| c.0);
        match Worksheet::load(&path, sources) {
            Ok((mut w, _)) => {
                let mut marks = marks_of(&self.state.bookmarks(rel));
                w.clear(&mut marks);
                self.state.book_mut(rel).bookmarks = bookmarks_of(&marks);
                self.state.set_place(
                    rel,
                    Place {
                        label: format!("page 1 / {}", sources.max(1)),
                        read: Some(1000 / sources.max(1) as u32),
                        ..Place::default()
                    },
                );
                self.dirty = true;
                if let Err(e) = w.save(&path) {
                    eprintln!("folio-remarkable: {}: {e}", path.display());
                }
            }
            Err(e) => eprintln!("folio-remarkable: {}: {e}", path.display()),
        }
    }

    /// Back to the page after Export, with the bar up.
    pub(super) fn after_export(&mut self) -> io::Result<()> {
        let to = match self.pdf().is_some() {
            true => Screen::Read,
            false => Screen::Home,
        };
        self.write.next_on = to == Screen::Read;
        self.go(to)
    }

    /// The page comes on screen: with the bar when it comes from Export.
    pub(super) fn enter_pdf(&mut self) {
        if std::mem::take(&mut self.write.next_on) {
            self.enter_writing();
        }
    }
}

/// How wide a line is on the glass.
fn on_glass(units: f32, scale: f32) -> i32 {
    ((units * scale).round() as i32).clamp(1, 200)
}

fn marks_of(l: &[Bookmark]) -> Vec<Mark> {
    l.iter().map(|m| (m.spine as usize, m.made_ms)).collect()
}

fn bookmarks_of(l: &[Mark]) -> Vec<Bookmark> {
    l.iter()
        .map(|&(page, made_ms)| Bookmark {
            spine: page as u32,
            block: 0,
            ch: 0,
            made_ms,
            words: String::new(),
        })
        .collect()
}

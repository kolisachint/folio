//! An open PDF: its page list, where each page lies on the glass, zoom,
//! gestures, and drawing.
//!
//! The pages are those of the file with answer pages between them
//! ([`Worksheet`]); every page number here is a place in that list. This
//! module knows nothing of the socket, the menus or the pen: what is not a
//! change of the view comes back to the app as a [`TouchEffect`].
//!
//! Where a page lies comes from `folio_pdf::Frame`, as in the prototype's
//! `view()`: the zoom is a multiple of the whole page (1 to 4) and `(cx, cy)`
//! is the point of the page's box in the middle of the glass. A page keeps its
//! box while it is on the glass, so writing outside it moves nothing; the next
//! time it is opened the box holds the writing too.
//!
//! Three ways to look at a page: reading (the whole glass), writing (below the
//! bar), and split (writing, with the question above an answer page).
//!
//! What may be shown next is drawn between taps ([`PdfReader::work_ahead`]):
//! by the caller a little at a time, or all of it by a thread of its own
//! ([`PdfReader::start_helper`]).
//!
//! Touch: [`PdfReader::on_touch`] turns raw TOUCH messages into at most one
//! effect each. A drag shows the page at most six times a second and once
//! cleanly at the end; a pinch names the zoom and draws once. A tap that turns
//! waits [`DOUBLE_TAP_MS`], as a second one means zoom; a tap within
//! [`EDGE_TAP_W`] of either side turns at once. While writing, a hand
//! can only press buttons, use the page map and zoom with two fingers.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use folio_layout::{Canvas, Fonts, GrayImage};
use folio_pdf::{Frame, LinkTo, Margins, Pdf, Placement, Survey, MAX_DIM, PAGE_UNITS};

use crate::app::zones::{move_of, on_handle, zone, Move, Zone};
use crate::book::Book;
use crate::gesture::{Gesture, GestureRecognizer, PhaseKind};
use crate::highlights::safe_file_name;
use crate::ink::{self, Area, InkView, Stroke};
use crate::kit::{self, Rect, H, W};
use crate::minimap;
use crate::proto::{MODE_CONTENT, MODE_FULL, PHASE_DOWN};
use crate::screens::write::{BAR, BETWEEN, QUESTION};
use crate::state::Place;
use crate::worksheet::{self, ExportJob, ExportWhat, InkFile, Kind, Loaded, Mark, Worksheet};

/// Highest zoom (pinch and + both stop here).
pub const MAX_ZOOM: f32 = 4.0;
/// A pinch ending below this zoom becomes the whole page.
pub const WHOLE_BELOW: f32 = 1.05;
/// What a step over an enlarged page leaves on the glass, in pixels.
const OVERLAP: f32 = 220.0;
/// Full clean refresh every this many page changes.
pub const FULL_EVERY_PAGES: u64 = 6;
/// Two taps this close in time are a double tap.
pub const DOUBLE_TAP_MS: i64 = 300;
/// A turning tap this close to either side of the glass turns at once, on an
/// enlarged page too; nearer the middle it waits [`DOUBLE_TAP_MS`].
pub const EDGE_TAP_W: i32 = W / 5;
/// A moving page is shown at most this often (message clock).
pub const MOVING_EVERY_MS: i64 = 167;
/// The zoom of a pinch is named at most this often.
pub const NAMED_EVERY_MS: i64 = 250;
/// Longest look for the margins while a file opens. The rest is done between
/// messages.
const SURVEY_ON_OPEN: Duration = Duration::from_millis(1200);
/// How far beside a link a finger may land, in pixels.
const LINK_SLACK: f32 = 14.0;
/// White around the question in the split.
const SPLIT_PAD: f32 = 14.0;
/// Print of a question longer than this is not drawn in one piece.
const QUESTION_MAX: u32 = 3000;
/// An enlarged page of at most this many pixels is drawn whole by the helper.
const WHOLE_AHEAD_MAX: u64 = 12_000_000;
/// The helper starts on a whole enlarged page, which takes seconds and cannot
/// be stopped, only when nothing was turned, zoomed or dragged for this long.
const REST: Duration = Duration::from_millis(1500);
/// Longest a drag waits for the helper before the place is drawn here.
const MOVE_WAIT: Duration = Duration::from_millis(400);
/// At most three whole enlarged pages are wanted at once (the one before, this
/// one and the next) beside three views, and they fit in the cache: nothing
/// wanted has to push out another.
const _: () = assert!(
    3 * WHOLE_AHEAD_MAX + 3 * (W as u64 * H as u64) <= folio_pdf::DEFAULT_CACHE_BYTES as u64
);

/// What one touch wants the app to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchEffect {
    None,
    /// The page moves under a finger: show it, quickly.
    Moving,
    /// Show the page. `moved`: at another place, which is to be saved.
    Show {
        mode: i32,
        moved: bool,
    },
    /// Another page is up; `clean`: with a full refresh.
    Turned {
        forward: bool,
        clean: bool,
    },
    /// Two fingers are at this zoom.
    Zooming(f32),
    /// A tap on a button of the app.
    Button(i32, i32),
    /// The tools are called.
    Tools,
    /// The ribbon was tapped.
    Mark,
    /// The Refresh of a newspaper was tapped.
    Refresh,
    /// A finger drawn down from the top.
    GoHome,
    /// There is no page further on (`true`) or back.
    AtEnd(bool),
}

/// What a link under a finger does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Link {
    /// Place in the page list.
    Page(usize),
    Refresh,
}

#[derive(Clone, Copy)]
struct PendingTap {
    at: (i32, i32),
    at_ms: i64,
    deadline: Instant,
}

#[derive(Clone, Copy)]
struct Pinch {
    zoom: f32,
    centre: (f32, f32),
    /// The page point between the fingers when they came down.
    point: (f32, f32),
}

/// A page on the glass: where it lies, and the part of the glass it may use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pane {
    /// Place in the page list.
    pub page: usize,
    /// On the whole screen, on whole pixels.
    pub at: Placement,
    pub area: Rect,
    /// Height of the page in page units.
    height: f32,
}

impl Pane {
    /// The part of the glass that is this page's paper.
    pub fn paper(&self) -> Rect {
        let k = self.at.scale;
        let a = Rect::new(
            self.at.x as i32,
            self.at.y as i32,
            (PAGE_UNITS * k).ceil() as i32,
            (self.height * k).ceil() as i32,
        );
        let (x, y) = (a.x.max(self.area.x), a.y.max(self.area.y));
        let r = a.right().min(self.area.right());
        let b = a.bottom().min(self.area.bottom());
        Rect::new(x, y, (r - x).max(0), (b - y).max(0))
    }

    pub fn ink_view(&self, clip: Rect) -> InkView {
        let clip = area_of(clip).cut(area_of(self.area));
        InkView::placed(&self.at, (0, 0), clip)
    }
}

pub fn area_of(r: Rect) -> Area {
    Area::new(r.x, r.y, r.right(), r.bottom())
}

/// One thing for the helper to have ready.
enum Want {
    /// The margins of a page.
    Look(usize),
    /// The small page of the map.
    Map(usize),
    /// A view of a page: where it lies, its size, and more on every side.
    View(usize, Placement, (u32, u32), (u32, u32)),
}

pub struct PdfReader {
    pdf: Pdf,
    pub rel: String,
    pub title: String,
    sheet: Worksheet,
    /// The front pages, in the file, of a newspaper; none in any other file.
    /// It may be there in several sizes of text; each size is read as a paper of its own.
    fronts: Vec<usize>,
    /// Counts changes of pages and ink, for pictures kept elsewhere.
    revision: u64,
    ink_file: PathBuf,
    survey_file: PathBuf,

    page: usize,
    zoom: f32,
    cx: f32,
    cy: f32,
    /// The place in a state file of an older Folio, in pixels, until the
    /// first drawing says what it means.
    old_pos: Option<(f32, f32)>,
    turns: u64,

    margins: Margins,
    /// Print is half as strong while writing.
    faded: bool,
    writing: bool,
    split: bool,
    /// Bottom half of the answer page in the split.
    half: usize,
    /// How far the question is moved up in the split.
    question_y: f32,

    /// Boxes of the pages since the page on the glass was opened.
    frames: Vec<(usize, Frame)>,
    /// The map as last drawn, for touches.
    map_at: Option<Rect>,

    gesture: GestureRecognizer,
    pending_tap: Option<PendingTap>,
    drag_from: Option<(f32, f32)>,
    pinch: Option<Pinch>,
    /// A preview of the gesture under way (a moved page, or the zoom
    /// bubble) has been shown. A cancel then owes the panel one clean
    /// picture; without a preview it owes nothing.
    preview_shown: bool,
    last_shown_ms: Option<i64>,
    on_map: bool,
    /// Since when a place a finger moved the page to is awaited from the
    /// helper.
    waiting: Option<Instant>,
    move_wait: Duration,
    /// A wait ran out in this drag: its later moves do not wait.
    gave_up: bool,
    /// The last turn, zoom or drag.
    stirred: Instant,
    /// The margins are found and the page has not been drawn with them.
    margins_due: bool,
}

impl PdfReader {
    /// Opens the PDF carried by `book` at the saved `place`, with what was
    /// written on it. `root` holds the state.
    pub fn open(book: Book, place: &Place, root: &Path) -> Result<PdfReader, String> {
        PdfReader::open_with(book, place, root, None)
    }

    /// `unsaved`: writing on it that is newer than what is on the disk.
    pub fn open_with(
        book: Book,
        place: &Place,
        root: &Path,
        unsaved: Option<&InkFile>,
    ) -> Result<PdfReader, String> {
        let rel = book.rel.clone();
        let title = book.title.clone();
        let mut pdf = book.into_pdf().ok_or("not a PDF book")?;
        let survey_file = Self::survey_path(root, &rel);
        let known = fs::read_to_string(&survey_file)
            .ok()
            .and_then(|t| Survey::from_text(&t))
            .is_some_and(|s| pdf.set_survey(s));
        let ink_file = Worksheet::file_path(root, &rel);
        let stored = match unsaved {
            Some(f) => Ok((Worksheet::of_unsaved(f, pdf.page_count()), Loaded::Whole)),
            None => Worksheet::load(&ink_file, pdf.page_count()),
        };
        let sheet = match stored {
            Ok((w, how)) => {
                if how == Loaded::Damaged {
                    eprintln!("folio-remarkable: the writing on {rel} is read as far as it goes");
                }
                w
            }
            Err(e) => {
                eprintln!(
                    "folio-remarkable: reading {} failed: {e}",
                    ink_file.display()
                );
                let mut w = Worksheet::new(pdf.page_count());
                w.keep_old_file();
                w
            }
        };
        let page = (place.spine as usize).min(sheet.len().saturating_sub(1));
        let zoom = match place.pdf_zoom {
            0 => 1.0,
            z => (z as f32 / 100.0).clamp(1.0, MAX_ZOOM),
        };
        let centre = place.pdf_centre;
        let share = |v: u32| v as f32 / 10_000.0;
        let fronts = pdf.pages_with("refresh");
        let mut r = PdfReader {
            pdf,
            fronts,
            rel,
            title,
            sheet,
            revision: 0,
            ink_file,
            survey_file,
            page,
            zoom,
            cx: centre.map_or(0.5, |c| share(c.0)),
            cy: centre.map_or(0.0, |c| share(c.1)),
            old_pos: centre
                .is_none()
                .then_some((place.pdf_x as f32, place.pdf_y as f32)),
            turns: 0,
            margins: Margins::Thin,
            faded: false,
            writing: false,
            split: false,
            half: 0,
            question_y: 0.0,
            frames: Vec::new(),
            map_at: None,
            gesture: GestureRecognizer::new(),
            pending_tap: None,
            drag_from: None,
            pinch: None,
            preview_shown: false,
            last_shown_ms: None,
            on_map: false,
            waiting: None,
            move_wait: MOVE_WAIT,
            gave_up: false,
            stirred: Instant::now(),
            margins_due: false,
        };
        if !known {
            let begun = Instant::now();
            while begun.elapsed() < SURVEY_ON_OPEN && !r.pdf.survey_step() {}
            r.keep_survey();
        }
        Ok(r)
    }

    /// Where the margins of a PDF are kept.
    pub fn survey_path(root: &Path, rel: &str) -> PathBuf {
        let name = format!("{}.txt", safe_file_name(rel));
        root.join("state").join("margins").join(name)
    }

    /// Writes the margins down, so that they are found once only. A disk that
    /// is full only means that they are found again.
    fn keep_survey(&mut self) {
        let Some(s) = self.pdf.known_survey() else {
            return;
        };
        let write = || {
            fs::create_dir_all(self.survey_file.parent()?).ok()?;
            let tmp = self
                .survey_file
                .with_extension(format!("tmp{}", std::process::id()));
            fs::write(&tmp, s.to_text()).ok()?;
            fs::rename(&tmp, &self.survey_file).ok()
        };
        if write().is_none() {
            eprintln!(
                "folio-remarkable: the margins of {} were not kept",
                self.rel
            );
        }
    }

    /// Has a thread look at pages and draw them ahead from now on
    /// ([`Pdf::start_helper`]).
    pub fn start_helper(&mut self, prepare: fn()) {
        self.pdf.start_helper(prepare);
    }

    pub fn has_helper(&self) -> bool {
        self.pdf.has_helper()
    }

    /// Whether the helper is at work or has something to hand over
    /// ([`PdfReader::take_in`]).
    pub fn helper_pending(&self) -> bool {
        self.pdf.helper_pending()
    }

    /// Takes in what the helper has finished. Never renders.
    pub fn take_in(&mut self) {
        self.pdf.take_in();
    }

    #[cfg(test)]
    pub(crate) fn set_move_wait(&mut self, wait: Duration) {
        self.move_wait = wait;
    }

    #[cfg(test)]
    pub(crate) fn pdf(&self) -> &Pdf {
        &self.pdf
    }

    // ------------------------------------------------------------ the pages

    /// Place in the page list.
    pub fn page(&self) -> usize {
        self.page
    }

    pub fn page_count(&self) -> usize {
        self.sheet.len()
    }

    pub fn worksheet(&self) -> &Worksheet {
        &self.sheet
    }

    /// Goes up whenever a page or the ink on it changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// "1", or "Question 1" and "Answer 2" once there are answer pages.
    pub fn page_name(&self, page: usize) -> String {
        match self.sizes() > 1 && self.sheet.len() == self.pdf.page_count() {
            true => self.number(page).to_string(),
            false => self.sheet.name(page),
        }
    }

    /// In how many sizes of text the file has its pages.
    pub fn sizes(&self) -> usize {
        self.fronts.len().max(1)
    }

    /// The size that is read.
    pub fn size(&self) -> usize {
        self.size_of(self.page)
    }

    fn size_of(&self, page: usize) -> usize {
        // An answer page belongs to the page before it.
        let at = (0..=page).rev().find_map(|p| self.source(p)).unwrap_or(0);
        self.fronts
            .iter()
            .rposition(|f| *f <= at)
            .unwrap_or_default()
    }

    /// The pages of the size that is read: all, for any other file.
    pub fn part(&self) -> std::ops::Range<usize> {
        self.part_of(self.page)
    }

    fn part_of(&self, page: usize) -> std::ops::Range<usize> {
        let size = self.size_of(page);
        let front = |n: usize| {
            let f = *self.fronts.get(n)?;
            (0..self.page_count()).find(|p| self.source(*p) == Some(f))
        };
        let from = if size == 0 {
            0
        } else {
            front(size).unwrap_or(0)
        };
        from..front(size + 1).unwrap_or(self.page_count())
    }

    /// The number of a page in its own size, from 1.
    pub fn number(&self, page: usize) -> usize {
        page + 1 - self.part_of(page).start.min(page)
    }

    /// Goes to the front page of another size; nothing if it is read already.
    pub fn go_to_size(&mut self, size: usize) {
        if size != self.size() && size < self.sizes() {
            let to = self.fronts[size];
            if let Some(p) = (0..self.page_count()).find(|p| self.source(*p) == Some(to)) {
                self.goto(p, 0.0);
                self.zoom = 1.0;
            }
        }
    }

    /// A book of pictures drawn to the edges: nothing stands on its pages and
    /// the pen writes nothing on them.
    pub fn is_picture_book(&self) -> bool {
        !self.sheet.has_work() && self.pdf.known_survey().is_some_and(Survey::is_picture_book)
    }

    pub fn is_answer(&self, page: usize) -> bool {
        self.sheet.answer_number(page).is_some()
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The point of the page's box in the middle of the glass, as shares.
    pub fn centre(&self) -> (f32, f32) {
        (self.cx, self.cy)
    }

    pub fn cache_len(&self) -> usize {
        self.pdf.cache_len()
    }

    pub fn cache_bytes(&self) -> usize {
        self.pdf.cache_bytes()
    }

    /// Place for the state: `spine` is the page.
    pub fn place(&self) -> Place {
        let share = |v: f32| (v.clamp(0.0, 1.0) * 10_000.0).round() as u32;
        Place {
            spine: self.page as u32,
            label: self.place_label(),
            pdf_zoom: (self.zoom * 100.0).round() as u32,
            pdf_centre: Some((share(self.cx), share(self.cy))),
            read: Some((self.progress() * 1000.0).round() as u32),
            ..Place::default()
        }
    }

    pub fn place_label(&self) -> String {
        format!("page {} / {}", self.number(self.page), self.part().len())
    }

    pub fn progress(&self) -> f32 {
        (self.number(self.page) as f32 / self.part().len().max(1) as f32).clamp(0.0, 1.0)
    }

    /// Mode for showing a page after a turn: a full clean every
    /// [`FULL_EVERY_PAGES`]-th time, and always in a picture book.
    pub fn turn_mode(&self) -> i32 {
        let clean = self.turns > 0 && self.turns.is_multiple_of(FULL_EVERY_PAGES);
        match clean || self.is_picture_book() {
            true => MODE_FULL,
            false => MODE_CONTENT,
        }
    }

    // --------------------------------------------------------- how it looks

    pub fn set_look(&mut self, margins: Margins, darker: bool, faded: bool) {
        if self.margins != margins {
            self.margins = margins;
            self.frames.clear();
        }
        self.pdf.set_darker(darker);
        self.faded = faded;
    }

    /// The bar comes or goes; the page is whole again.
    pub fn set_writing(&mut self, on: bool) {
        self.writing = on;
        self.split = false;
        self.whole();
        self.frames.clear();
    }

    fn whole(&mut self) {
        self.stirred = Instant::now();
        self.zoom = 1.0;
        (self.cx, self.cy) = (0.5, 0.0);
        self.old_pos = None;
    }

    /// The question over the answer page.
    pub fn set_split(&mut self, on: bool) {
        self.split = on;
        self.question_y = 0.0;
        self.half = 0;
        self.whole();
    }

    pub fn is_split(&self) -> bool {
        self.writing && self.split && self.is_answer(self.page)
    }

    /// Top (0) or bottom half of the answer page.
    pub fn half(&self) -> usize {
        self.half
    }

    pub fn set_half(&mut self, half: usize) {
        self.half = half.min(1);
    }

    /// Moves the question up or down.
    pub fn move_question(&mut self, by: i32) {
        self.question_y += by as f32 * 380.0;
        self.panes();
    }

    /// The file's page number of the question in the split, from 1.
    pub fn question_number(&self) -> usize {
        let i = self.sheet.question_of(self.page);
        match self.sheet.pages().get(i).map(|p| p.kind) {
            Some(Kind::Source(s)) => s + 1,
            _ => 1,
        }
    }

    // --------------------------------------------------- where the page lies

    /// The glass for the page being read or written on.
    fn window(&self) -> Rect {
        let top = match (self.is_split(), self.writing) {
            (true, _) => BAR + QUESTION + BETWEEN,
            (_, true) => BAR,
            _ => 0,
        };
        Rect::new(0, top, W, H - top)
    }

    /// The box of a page when it is whole on the glass.
    fn frame(&mut self, page: usize) -> Frame {
        if let Some((_, f)) = self.frames.iter().find(|(p, _)| *p == page) {
            return *f;
        }
        let vh = if self.writing { H - BAR } else { H };
        let whole = |h: f32| Frame::whole(h, W as f32, vh as f32);
        let f = match self.sheet.pages().get(page).map(|p| p.kind) {
            Some(Kind::Answer { height, .. }) => whole(height),
            Some(Kind::Source(s)) => {
                // Until the margins are known the page is whole: finding them
                // here would hold up the page.
                // A newspaper is made for this very glass.
                let known = self.pdf.known_survey().is_some()
                    && !self.is_picture_book()
                    && self.fronts.is_empty();
                let m = if known {
                    self.margins
                } else {
                    Margins::Printed
                };
                let ink = self.sheet.ink_boxes();
                self.pdf
                    .frame(s, m, (W as u32, vh as u32), &ink)
                    .unwrap_or_else(|_| whole(worksheet::ANSWER_HEIGHT))
            }
            None => whole(worksheet::ANSWER_HEIGHT),
        };
        self.frames.push((page, f));
        f
    }

    /// Places `page` with the zoom and centre given.
    fn place_at(&mut self, page: usize, zoom: f32, (cx, cy): (f32, f32)) -> (Frame, Placement) {
        let f = self.frame(page);
        let win = self.window();
        let at = f.place(zoom, cx, cy, win.w as f32, win.h as f32, self.writing);
        (f, at)
    }

    /// The current page in its window, with `(cx, cy)` brought into range.
    fn view(&mut self) -> (Frame, Placement) {
        if let Some((x, y)) = self.old_pos.take().filter(|_| self.zoom > 1.0) {
            let f = self.frame(self.page);
            let k = f.scale * self.zoom;
            let (bw, bh) = ((f.shown[2] - f.shown[0]) * k, (f.shown[3] - f.shown[1]) * k);
            self.cx = (x + W as f32 / 2.0) / bw;
            self.cy = (y + H as f32 / 2.0) / bh;
        }
        let (f, at) = self.place_at(self.page, self.zoom, (self.cx, self.cy));
        (self.cx, self.cy) = (at.cx, at.cy);
        (f, at)
    }

    /// What is on the glass, the question first.
    pub fn panes(&mut self) -> Vec<Pane> {
        let win = self.window();
        if !self.is_split() {
            let (f, mut at) = self.view();
            at.x += win.x as f32;
            at.y += win.y as f32;
            return vec![Pane {
                page: self.page,
                at: at.snapped(),
                area: win,
                height: f.page_h,
            }];
        }
        let page = self.sheet.question_of(self.page);
        let f = self.frame(page);
        let k = (W as f32 - 2.0 * SPLIT_PAD) / (f.shown[2] - f.shown[0]);
        let high = (f.shown[3] - f.shown[1]) * k + 2.0 * SPLIT_PAD;
        self.question_y = self
            .question_y
            .clamp(0.0, (high - QUESTION as f32).max(0.0));
        let at = |scale: f32, x: f32, y: f32| Placement {
            scale,
            x,
            y,
            cx: 0.5,
            cy: 0.0,
        };
        let question = Pane {
            page,
            at: at(
                k,
                SPLIT_PAD - f.shown[0] * k,
                BAR as f32 + SPLIT_PAD - self.question_y.round() - f.shown[1] * k,
            )
            .snapped(),
            area: Rect::new(0, BAR, W, QUESTION),
            height: f.page_h,
        };
        let a = self.frame(self.page);
        let k = W as f32 / PAGE_UNITS;
        let up = match self.half {
            0 => 0.0,
            _ => (a.page_h * k - win.h as f32).max(0.0),
        };
        let answer = Pane {
            page: self.page,
            at: at(k, 0.0, win.y as f32 - up).snapped(),
            area: win,
            height: a.page_h,
        };
        vec![question, answer]
    }

    /// The page under a place on the glass, if its paper is there.
    pub fn pane_at(&mut self, x: i32, y: i32) -> Option<Pane> {
        self.panes().into_iter().find(|p| p.paper().contains(x, y))
    }

    // -------------------------------------------------------------- moving

    fn goto(&mut self, page: usize, cy: f32) {
        if page != self.page {
            self.turns += 1;
        }
        self.stirred = Instant::now();
        self.page = page.min(self.page_count().saturating_sub(1));
        self.cy = cy;
        self.half = 0;
        self.question_y = 0.0;
        self.old_pos = None;
        self.frames.clear();
    }

    /// Goes to the top of a page. True when it is another one.
    pub fn go_to_page(&mut self, page: usize) -> bool {
        let from = self.page;
        self.goto(page, 0.0);
        self.page != from
    }

    /// One page on or back, whatever the zoom.
    pub fn next_page(&mut self, forward: bool) -> TouchEffect {
        let part = self.part();
        let to = match forward {
            true => Some(self.page + 1),
            false => self.page.checked_sub(1),
        }
        .filter(|p| part.contains(p));
        let Some(to) = to else {
            return TouchEffect::AtEnd(forward);
        };
        self.goto(to, if forward { 0.0 } else { 1.0 });
        TouchEffect::Turned {
            forward,
            clean: self.turn_mode() == MODE_FULL,
        }
    }

    /// One step in reading order: over an enlarged page by most of a view,
    /// then to the next page.
    pub fn turn(&mut self, forward: bool) -> TouchEffect {
        match self.step(forward) {
            Some(cy) => {
                self.stirred = Instant::now();
                self.cy = cy;
                TouchEffect::Show {
                    mode: MODE_CONTENT,
                    moved: true,
                }
            }
            None => self.next_page(forward),
        }
    }

    /// Where a step on the same page leads. None: to the next page.
    fn step(&mut self, forward: bool) -> Option<f32> {
        self.view();
        self.step_on(self.page, (self.cx, self.cy), forward)
    }

    /// [`PdfReader::step`] from `(cx, cy)`, already in range, on any page.
    fn step_on(&mut self, page: usize, (cx, cy): (f32, f32), forward: bool) -> Option<f32> {
        let (f, at) = self.place_at(page, self.zoom, (cx, cy));
        let (vh, bh) = (self.window().h as f32, (f.shown[3] - f.shown[1]) * at.scale);
        if self.zoom <= 1.0 || bh + 68.0 <= vh {
            return None;
        }
        let by = (vh - OVERLAP) / bh * if forward { 1.0 } else { -1.0 };
        let (_, to) = self.place_at(page, self.zoom, (cx, cy + by));
        ((to.cy - cy).abs() >= 0.02).then_some(to.cy)
    }

    /// Zooms so that the page point under `at` on the glass stays there.
    pub fn set_zoom_at(&mut self, zoom: f32, at: (f32, f32)) {
        if self.is_split() {
            return;
        }
        let (_, v) = self.view();
        let win = self.window();
        let here = (at.0 - win.x as f32, at.1 - win.y as f32);
        self.zoom_to(zoom, v.to_page(here), at);
    }

    fn zoom_to(&mut self, zoom: f32, point: (f32, f32), at: (f32, f32)) {
        let zoom = settled(zoom);
        if zoom <= 1.0 {
            return self.whole();
        }
        self.stirred = Instant::now();
        self.zoom = zoom;
        let f = self.frame(self.page);
        let win = self.window();
        let here = (at.0 - win.x as f32, at.1 - win.y as f32);
        (self.cx, self.cy) = f.aim(zoom, point, here, win.w as f32, win.h as f32);
        self.view();
    }

    // --------------------------------------------------------------- touch

    /// A finger is down.
    pub fn is_touched(&self) -> bool {
        self.gesture.is_active()
    }

    pub fn reset_gesture(&mut self) {
        self.gesture.reset();
        self.pending_tap = None;
        self.drag_from = None;
        self.pinch = None;
        self.preview_shown = false;
        self.on_map = false;
        self.waiting = None;
        self.gave_up = false;
    }

    /// One raw TOUCH message. `button`: a button of the app is under it.
    pub fn on_touch(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        ms: i64,
        button: bool,
    ) -> TouchEffect {
        if phase == PHASE_DOWN && !self.gesture.is_active() && self.map_holds(x, y) {
            self.on_map = true;
        }
        let mut effect = TouchEffect::None;
        for g in self.gesture.feed(phase, id, x, y, ms) {
            let e = match g {
                Gesture::Tap { x, y, .. } if button => TouchEffect::Button(x, y),
                Gesture::Tap { x, y, at_ms } => self.on_tap(x, y, at_ms),
                Gesture::Drag { phase, .. } if self.on_map => self.map_drag((x, y), phase, ms),
                Gesture::Drag { from, delta, phase } => self.on_drag(from, delta, phase, ms),
                // Reported in place of the end of a drag.
                Gesture::Swipe { .. } if self.on_map => self.map_drag((x, y), PhaseKind::End, ms),
                Gesture::Swipe { dx, dy, .. } => {
                    self.on_drag((x - dx, y - dy), (dx, dy), PhaseKind::End, ms)
                }
                Gesture::Pinch {
                    centre,
                    scale,
                    phase,
                } => self.on_pinch(centre, scale, phase, ms),
                Gesture::Cancelled => self.cancel(),
            };
            if e != TouchEffect::None {
                effect = e;
            }
        }
        if !self.gesture.is_active() {
            self.on_map = false;
            self.waiting = None;
            self.gave_up = false;
        }
        effect
    }

    /// The hand was taken back: the view is as it was before. A pinch
    /// never moved the view (its zoom lands only on lift), and a drag
    /// that became a pinch was put back at the pinch's Begin, so what
    /// decides the redraw is whether a preview reached the panel: one
    /// clean picture to take it away, and none when nothing was shown
    /// (the pen took a resting palm before it moved anything).
    fn cancel(&mut self) -> TouchEffect {
        self.pending_tap = None;
        self.on_map = false;
        self.waiting = None;
        let moved = self.drag_from.take();
        self.pinch = None;
        if let Some((cx, cy)) = moved {
            (self.cx, self.cy) = (cx, cy);
        }
        match std::mem::take(&mut self.preview_shown) {
            true => TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: false,
            },
            false => TouchEffect::None,
        }
    }

    fn on_tap(&mut self, x: i32, y: i32, at_ms: i64) -> TouchEffect {
        if self.map_holds(x, y) {
            return self.map_drag((x, y), PhaseKind::End, at_ms);
        }
        if self.writing {
            return TouchEffect::None;
        }
        let turns = matches!(self.zone(x, y), Zone::Back | Zone::Next);
        if !turns || self.is_picture_book() {
            return self.tap(x, y);
        }
        if self.link_at(x, y).is_some() {
            self.pending_tap = None;
            return self.tap(x, y);
        }
        if !(EDGE_TAP_W..W - EDGE_TAP_W).contains(&x) {
            // A pending tap is applied first; both turns happen and the later
            // effect redraws the page as it now is.
            let first = self.flush_pending();
            let second = self.tap(x, y);
            return if second == TouchEffect::None {
                first
            } else {
                second
            };
        }
        if let Some(p) = self.pending_tap.take() {
            let near = (x - p.at.0).abs() <= 48 && (y - p.at.1).abs() <= 48;
            if near && (0..=DOUBLE_TAP_MS).contains(&(at_ms - p.at_ms)) {
                return self.double_tap(x, y);
            }
        }
        self.pending_tap = Some(PendingTap {
            at: (x, y),
            at_ms,
            deadline: Instant::now() + Duration::from_millis(DOUBLE_TAP_MS as u64),
        });
        TouchEffect::None
    }

    fn zone(&self, x: i32, y: i32) -> Zone {
        zone(x, y, !self.is_picture_book())
    }

    /// A tap that waited for a second one acts now.
    pub fn flush_pending(&mut self) -> TouchEffect {
        match self.pending_tap.take() {
            Some(p) => self.tap(p.at.0, p.at.1),
            None => TouchEffect::None,
        }
    }

    /// [`PdfReader::flush_pending`], once its time is over.
    pub fn poll(&mut self, now: Instant) -> TouchEffect {
        match self.pending_tap {
            Some(p) if now >= p.deadline => self.flush_pending(),
            _ => TouchEffect::None,
        }
    }

    /// What a single tap on the page does.
    pub fn tap(&mut self, x: i32, y: i32) -> TouchEffect {
        if self.map_holds(x, y) {
            return self.map_drag((x, y), PhaseKind::End, 0);
        }
        if self.writing {
            return TouchEffect::None;
        }
        // In the bands of the tools, but not on their handle, a link that is
        // printed there goes first.
        match self.zone(x, y) {
            Zone::Mark => TouchEffect::Mark,
            Zone::Tools if on_handle(x, y) || self.link_near(x, y, 4.0).is_none() => {
                TouchEffect::Tools
            }
            z => match self.link_at(x, y) {
                Some(Link::Page(to)) => self.follow(to),
                Some(Link::Refresh) => TouchEffect::Refresh,
                None => self.turn(z == Zone::Next),
            },
        }
    }

    /// The place in the page list that a link under a finger leads to; none
    /// for a link to the page that is up.
    fn link_at(&mut self, x: i32, y: i32) -> Option<Link> {
        self.link_near(x, y, LINK_SLACK)
    }

    /// Whether a touch here is for something to tap, not for the paper.
    pub fn is_for_taps(&mut self, x: i32, y: i32) -> bool {
        matches!(self.zone(x, y), Zone::Tools | Zone::Mark) || self.link_near(x, y, 0.0).is_some()
    }

    fn link_near(&mut self, x: i32, y: i32, slack: f32) -> Option<Link> {
        if self.is_split() {
            return None;
        }
        let pane = self.pane_at(x, y)?;
        let from = self.source(pane.page)?;
        let at = pane.at.to_page((x as f32, y as f32));
        let to = self.pdf.link_at(from, at, slack / pane.at.scale)?;
        let to = match to {
            LinkTo::Page(p) => p,
            LinkTo::Folio(word) => return (word == "refresh").then_some(Link::Refresh),
        };
        (0..self.page_count())
            .find(|p| self.source(*p) == Some(to))
            .filter(|p| *p != self.page)
            .map(Link::Page)
    }

    /// Goes where a link leads.
    fn follow(&mut self, to: usize) -> TouchEffect {
        let forward = to > self.page;
        self.goto(to, 0.0);
        TouchEffect::Turned {
            forward,
            clean: self.turn_mode() == MODE_FULL,
        }
    }

    /// Whole page to 2× at that place, and back.
    fn double_tap(&mut self, x: i32, y: i32) -> TouchEffect {
        let to = if self.zoom <= 1.0 { 2.0 } else { 1.0 };
        self.set_zoom_at(to, (x as f32, y as f32));
        TouchEffect::Show {
            mode: MODE_CONTENT,
            moved: true,
        }
    }

    /// Whether it is time to show something again; the first time always.
    fn due(&mut self, ms: i64, every: i64) -> bool {
        let due = self.last_shown_ms.is_none_or(|t| ms - t >= every || ms < t);
        if due {
            self.last_shown_ms = Some(ms);
        }
        due
    }

    fn on_drag(
        &mut self,
        from: (i32, i32),
        by: (i32, i32),
        phase: PhaseKind,
        ms: i64,
    ) -> TouchEffect {
        if self.writing {
            return TouchEffect::None;
        }
        if phase == PhaseKind::Begin {
            self.pending_tap = None;
            self.last_shown_ms = None;
            self.preview_shown = false;
        }
        if self.zoom <= 1.0 {
            return match phase {
                PhaseKind::End => self.on_swipe(from, by),
                _ => TouchEffect::None,
            };
        }
        let start = *self.drag_from.get_or_insert((self.cx, self.cy));
        let (f, at) = self.view();
        let box_w = (f.shown[2] - f.shown[0]) * at.scale;
        let box_h = (f.shown[3] - f.shown[1]) * at.scale;
        self.stirred = Instant::now();
        self.cx = start.0 - by.0 as f32 / box_w;
        self.cy = start.1 - by.1 as f32 / box_h;
        self.view();
        if phase == PhaseKind::End {
            self.drag_from = None;
            self.preview_shown = false;
            return TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: true,
            };
        }
        match self.due(ms, MOVING_EVERY_MS) {
            true => {
                self.preview_shown = true;
                TouchEffect::Moving
            }
            false => TouchEffect::None,
        }
    }

    /// A finger drawn over a whole page has lifted.
    fn on_swipe(&mut self, from: (i32, i32), by: (i32, i32)) -> TouchEffect {
        match move_of(from, by) {
            Some(Move::Next) => self.next_page(true),
            Some(Move::Back) => self.next_page(false),
            Some(Move::Down { top: true }) => TouchEffect::GoHome,
            Some(Move::Up { bottom: true }) => TouchEffect::Tools,
            _ => TouchEffect::None,
        }
    }

    fn on_pinch(
        &mut self,
        centre: (f32, f32),
        scale: f32,
        phase: PhaseKind,
        ms: i64,
    ) -> TouchEffect {
        if self.is_split() {
            return TouchEffect::None;
        }
        if phase == PhaseKind::Begin {
            // A drag that became a pinch is put back first. Its preview
            // (if one was shown) is still on the panel, so it stays
            // owed a clean picture; a pinch from rest owes nothing yet.
            match self.drag_from.take() {
                Some((cx, cy)) => (self.cx, self.cy) = (cx, cy),
                None => self.preview_shown = false,
            }
            self.on_map = false;
            self.waiting = None;
            self.pending_tap = None;
            self.last_shown_ms = None;
            let (_, v) = self.view();
            let win = self.window();
            self.pinch = Some(Pinch {
                zoom: self.zoom,
                centre,
                point: v.to_page((centre.0 - win.x as f32, centre.1 - win.y as f32)),
            });
            return TouchEffect::None;
        }
        let Some(p) = self.pinch else {
            return TouchEffect::None;
        };
        let zoom = settled(p.zoom * scale);
        if phase == PhaseKind::Move {
            return match self.due(ms, NAMED_EVERY_MS) {
                true => {
                    self.preview_shown = true;
                    TouchEffect::Zooming(zoom)
                }
                false => TouchEffect::None,
            };
        }
        self.pinch = None;
        self.preview_shown = false;
        let still = (centre.0 - p.centre.0).hypot(centre.1 - p.centre.1) < 24.0;
        let moved = !(still && (zoom - self.zoom).abs() < 0.01);
        if moved {
            self.zoom_to(zoom, p.point, centre);
        }
        TouchEffect::Show {
            mode: MODE_CONTENT,
            moved,
        }
    }

    /// Whether the place a finger moved the page to can be shown at once: it
    /// is drawn already, there is no helper drawing it, or a wait for it ran
    /// out in this drag (then it is drawn by the caller). Else
    /// [`PdfReader::owes_move`] holds.
    pub fn move_ready(&mut self) -> bool {
        self.move_ready_at(Instant::now())
    }

    fn move_ready_at(&mut self, now: Instant) -> bool {
        let since = self.waiting.unwrap_or(now);
        let coming = self.ask_for_move() && !self.gave_up;
        let wait = coming && now.saturating_duration_since(since) < self.move_wait;
        self.gave_up |= coming && !wait;
        self.waiting = wait.then_some(since);
        !wait
    }

    /// A moved page is still to be shown, and the finger is still down.
    pub fn owes_move(&self) -> bool {
        self.waiting.is_some() && self.gesture.is_active()
    }

    /// `true`: the helper has the page where it lies now on its way. A drag
    /// does not start a whole page, which takes seconds: that is left for a
    /// hand at rest. Surroundings it does ask an idle helper for.
    fn ask_for_move(&mut self) -> bool {
        if !self.pdf.has_helper() {
            return false;
        }
        let pane = self.panes()[0];
        let Some(s) = self.source(pane.page) else {
            return false;
        };
        let (at, _, (w, h)) = self.print_view(&pane);
        // Looking may find that the helper is gone.
        if self.pdf.is_drawn(s, &at, w, h) || !self.pdf.has_helper() {
            return false;
        }
        if self.whole_of(pane.page).is_none() {
            // Taken on only by an idle helper.
            let _ = self.pdf.print_ahead(s, &at, (w, h), (w / 4, h / 4));
        }
        self.pdf.is_coming(s, &at, w, h)
    }

    // ----------------------------------------------------------------- map

    /// Where the map is, while there is one.
    pub fn map_area(&self) -> Option<Rect> {
        self.map_at
    }

    pub fn map_holds(&self, x: i32, y: i32) -> bool {
        self.map_at.is_some_and(|r| r.contains(x, y))
    }

    /// Brings the place under a finger on the map to the middle.
    fn map_drag(&mut self, at: (i32, i32), phase: PhaseKind, ms: i64) -> TouchEffect {
        let Some(map) = self.map_at else {
            return TouchEffect::None;
        };
        if phase == PhaseKind::Begin {
            self.preview_shown = false;
        }
        self.drag_from.get_or_insert((self.cx, self.cy));
        let f = self.frame(self.page);
        let k = PAGE_UNITS / map.w as f32;
        let (px, py) = ((at.0 - map.x) as f32 * k, (at.1 - map.y) as f32 * k);
        self.stirred = Instant::now();
        self.cx = (px - f.shown[0]) / (f.shown[2] - f.shown[0]);
        self.cy = (py - f.shown[1]) / (f.shown[3] - f.shown[1]);
        self.view();
        if phase == PhaseKind::End {
            self.drag_from = None;
            self.preview_shown = false;
            return TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: true,
            };
        }
        match self.due(ms, MOVING_EVERY_MS) {
            true => {
                self.preview_shown = true;
                TouchEffect::Moving
            }
            false => TouchEffect::None,
        }
    }

    // ------------------------------------------------------------- drawing

    /// Draws the pages on the glass, and the map of an enlarged one.
    pub fn draw(&mut self, fonts: &mut Fonts, c: &mut Canvas) {
        for p in self.panes() {
            self.draw_part(fonts, c, &p, p.area);
        }
        self.draw_map(c);
    }

    /// Draws one part of a page on the glass again: paper, print and ink.
    /// Nothing outside `part` changes.
    pub fn draw_part(&mut self, fonts: &mut Fonts, c: &mut Canvas, pane: &Pane, part: Rect) {
        let view = pane.ink_view(part);
        let k = view.clip.cut(Area::of(c));
        if k.is_empty() {
            return;
        }
        let Some(page) = self.sheet.pages().get(pane.page).cloned() else {
            return;
        };
        c.fill_rect(k.x0, k.y0, (k.x1 - k.x0) as u32, (k.y1 - k.y0) as u32, 255);
        match page.kind {
            Kind::Source(s) => self.draw_print(c, s, pane, k),
            Kind::Answer { paper, height, .. } => {
                let head = self.sheet.heading(pane.page, &self.title);
                worksheet::draw_paper(c, fonts, paper, head.as_deref(), height, &view);
            }
        }
        ink::draw_strokes(c, &page.ink, &view);
    }

    fn draw_print(&mut self, c: &mut Canvas, page: usize, pane: &Pane, k: Area) {
        let (at, (x, y), (w, h)) = self.print_view(pane);
        // What is asked for lies inside the view, but the page may end first.
        let (y0, y1) = (k.y0.max(y), k.y1.min(y + h as i32));
        let faded = self.faded && self.writing;
        match self.pdf.print(page, &at, w, h) {
            Ok(p) => {
                for row in y0..y1 {
                    let from =
                        &p.row((row - y) as u32, w)[(k.x0 - x) as usize..(k.x1 - x) as usize];
                    let to = row as usize * c.width as usize + k.x0 as usize;
                    let to = &mut c.pixels[to..to + from.len()];
                    to.copy_from_slice(from);
                    if faded {
                        ink::fade(to);
                    }
                }
            }
            Err(e) => eprintln!("folio-remarkable: page {} is not drawn: {e}", page + 1),
        }
    }

    /// The view the print of a pane is taken from: where the page lies in it,
    /// its corner on the glass and its size. It is the pane's part of the
    /// glass, or for a question the whole of it, so that it moves without
    /// waiting.
    fn print_view(&self, pane: &Pane) -> (Placement, (i32, i32), (u32, u32)) {
        let (mut x, mut y) = (pane.area.x, pane.area.y);
        let (mut w, mut h) = (pane.area.w as u32, pane.area.h as u32);
        let mut at = pane.at;
        if self.is_split() {
            let all = (pane.height * at.scale).ceil().max(1.0) as u32;
            if all <= QUESTION_MAX {
                (x, y) = (0, pane.at.y as i32);
                (w, h) = (W as u32, all);
            }
        }
        at.x -= x as f32;
        at.y -= y as f32;
        (at, (x, y), (w.max(1), h.max(1)))
    }

    /// The page map: the whole page, small, with a frame around the view.
    fn draw_map(&mut self, c: &mut Canvas) {
        self.map_at = None;
        if self.zoom <= 1.01 || self.is_split() {
            return;
        }
        let pane = self.panes()[0];
        let r = minimap::place(pane.height);
        let small = self.small(pane.page, r.w as u32);
        minimap::draw(
            c,
            r,
            small.as_ref(),
            minimap::frame(r, &pane.at, pane.area, pane.height),
        );
        self.map_at = Some(r);
    }

    /// The print of a page, `w` pixels wide; white for an answer page.
    fn small(&mut self, page: usize, w: u32) -> Option<GrayImage> {
        self.pdf.small_kept(self.source(page)?, w, w * 8).ok()
    }

    /// Asks the helper for the map's small picture of a page. `true`: it is at
    /// work.
    fn map_ahead(&mut self, page: usize) -> bool {
        let Some(s) = self.source(page) else {
            return false;
        };
        let Ok(height) = self.pdf.page_units_height(s) else {
            return false;
        };
        let w = minimap::place(height).w as u32;
        self.pdf.small_ahead(s, w, w * 8)
    }

    /// Any page, whole and with its ink, at most `w` x `h`, for lists.
    pub fn thumb(&self, fonts: &mut Fonts, page: usize, w: u32, h: u32) -> Option<GrayImage> {
        self.thumb_with(fonts, page, (w, h), false)
    }

    /// [`PdfReader::thumb`]; `faded`: with half-strength print.
    pub fn thumb_with(
        &self,
        fonts: &mut Fonts,
        page: usize,
        (w, h): (u32, u32),
        faded: bool,
    ) -> Option<GrayImage> {
        let p = self.sheet.pages().get(page)?;
        let mut c = match p.kind {
            Kind::Source(s) => {
                let mut i = self.pdf.small(s, w, h).ok()?;
                if faded {
                    ink::fade(&mut i.pixels);
                }
                let mut c = Canvas::new(i.w, i.h);
                c.pixels = i.pixels;
                c
            }
            Kind::Answer { height, .. } => {
                let k = (w as f32 / PAGE_UNITS).min(h as f32 / height);
                Canvas::new((PAGE_UNITS * k) as u32, (height * k) as u32)
            }
        };
        let view = InkView {
            scale: c.width as f32 / PAGE_UNITS,
            x: 0.0,
            y: 0.0,
            clip: Area::of(&c),
        };
        if let Kind::Answer { paper, height, .. } = p.kind {
            let head = self.sheet.heading(page, &self.title);
            worksheet::draw_paper(&mut c, fonts, paper, head.as_deref(), height, &view);
        }
        ink::draw_strokes(&mut c, &p.ink, &view);
        Some(GrayImage {
            w: c.width,
            h: c.height,
            pixels: c.pixels,
        })
    }

    /// Every highlight in page order: its page, and its height on it in page
    /// units.
    pub fn highlights(&self) -> Vec<(usize, f32)> {
        let pages = self.sheet.pages().iter().enumerate();
        pages
            .flat_map(|(i, p)| {
                p.ink
                    .iter()
                    .filter(|s| s.kind() == ink::Kind::Highlight)
                    .map(move |s| (i, s.points()[0].1))
            })
            .collect()
    }

    /// A strip of a page around a highlight, for the list of highlights.
    pub fn strip(
        &mut self,
        fonts: &mut Fonts,
        (page, y): (usize, f32),
        (w, h): (u32, u32),
    ) -> Option<GrayImage> {
        let kind = self.sheet.pages().get(page)?.kind;
        // The middle 1040 units of the page, as wide as the strip.
        let scale = w as f32 / 1040.0;
        let height = match kind {
            Kind::Answer { height, .. } => height,
            Kind::Source(s) => self.pdf.page_units_height(s).ok()?,
        };
        let pane = Pane {
            page,
            at: Placement {
                scale,
                x: -100.0 * scale,
                y: h as f32 / 2.0 - y * scale,
                cx: 0.5,
                cy: 0.5,
            }
            .snapped(),
            area: Rect::new(0, 0, w as i32, h as i32),
            height,
        };
        let mut c = Canvas::new(w, h);
        let (writing, split) = (self.writing, self.split);
        (self.writing, self.split) = (false, false);
        self.draw_part(fonts, &mut c, &pane, pane.area);
        (self.writing, self.split) = (writing, split);
        Some(GrayImage {
            w,
            h,
            pixels: c.pixels,
        })
    }

    // -------------------------------------------------------- between taps

    /// One slice of work while nothing else happens: the margins, then the
    /// views that may come next. `true`: the margins are known now, and the
    /// page has to be drawn again. With a helper nothing is rendered here.
    pub fn work_ahead(&mut self) -> bool {
        self.work_ahead_at(Instant::now())
    }

    fn work_ahead_at(&mut self, now: Instant) -> bool {
        if self.pdf.known_survey().is_none() {
            if !self.pdf.survey_ahead() {
                return false;
            }
            self.keep_survey();
            self.margins_due = true;
        }
        if self.margins_due {
            // A helper looks at the page on the glass first, so that drawing
            // it with its margins does not wait.
            let question = self.is_split().then(|| self.sheet.question_of(self.page));
            if self.unlooked(self.page) || question.is_some_and(|q| self.unlooked(q)) {
                return false;
            }
            // And draws it there, while the page stays as it is.
            if self.draw_with_margins() {
                return false;
            }
            self.margins_due = false;
            self.frames.clear();
            return true;
        }
        if self.pdf.has_helper() {
            self.ask_ahead(now.saturating_duration_since(self.stirred) >= REST);
            return false;
        }
        let size = |r: Rect| (r.w as u32, r.h as u32);
        let win = size(self.window());
        let mut wanted: Vec<(usize, Placement, (u32, u32))> = Vec::new();
        if !self.is_split() {
            let (_, at) = self.view();
            if self.zoom > 1.0 {
                // The surroundings, for a drag.
                wanted.push((self.page, at, (win.0 / 4, win.1 / 4)));
                if let Some(cy) = self.step(true) {
                    let (_, at) = self.place_at(self.page, self.zoom, (self.cx, cy));
                    wanted.push((self.page, at, (0, 0)));
                }
            }
            for (page, cy) in [(Some(self.page + 1), 0.0), (self.page.checked_sub(1), 1.0)] {
                if let Some(page) = page.filter(|p| *p < self.page_count()) {
                    let (_, at) = self.place_at(page, self.zoom, (self.cx, cy));
                    wanted.push((page, at, (0, 0)));
                }
            }
        }
        for (page, at, room) in wanted {
            let Some(Kind::Source(s)) = self.sheet.pages().get(page).map(|p| p.kind) else {
                continue;
            };
            if self.pdf.print_ahead(s, &at, win, room).unwrap_or(false) {
                break;
            }
        }
        false
    }

    /// Asks the helper for the page on the glass as it will lie with its
    /// margins, changing nothing. `true`: it is at work.
    fn draw_with_margins(&mut self) -> bool {
        if !self.pdf.has_helper() {
            return false;
        }
        let was = (self.cx, self.cy, self.question_y, self.old_pos);
        let frames = std::mem::take(&mut self.frames);
        let panes = self.panes();
        let mut busy = false;
        for pane in panes {
            let (at, _, size) = self.print_view(&pane);
            busy = busy || self.ahead(pane.page, &at, size, (0, 0));
        }
        self.frames = frames;
        (self.cx, self.cy, self.question_y, self.old_pos) = was;
        busy
    }

    /// [`PdfReader::work_ahead`] with a helper: it is asked for the first
    /// thing that is missing.
    fn ask_ahead(&mut self, rested: bool) {
        if self.is_split() {
            return;
        }
        // Looking may find that the helper is gone.
        self.pdf.take_in();
        if !self.pdf.has_helper() {
            return;
        }
        let wanted = self.wanted(rested);
        let views: Vec<_> = wanted
            .iter()
            .filter_map(|w| match *w {
                Want::View(page, at, size, room) => Some((self.source(page)?, at, size, room)),
                _ => None,
            })
            .collect();
        // So that what arrives pushes out only what is not on this list.
        self.pdf.hold_on_to(&views);
        for w in wanted {
            let busy = match w {
                Want::Look(page) => self.unlooked(page),
                Want::Map(page) => self.map_ahead(page),
                Want::View(page, at, size, room) => self.ahead(page, &at, size, room),
            };
            if busy {
                return;
            }
        }
    }

    /// What should be ready, the most wanted first. On an enlarged page the
    /// whole of it, of the next one, and the page before wait until the hand
    /// has `rested`.
    fn wanted(&mut self, rested: bool) -> Vec<Want> {
        let mut list = Vec::new();
        if self.unseen(self.page) {
            list.push(Want::Look(self.page));
            return list;
        }
        let win = self.window();
        let win = (win.w as u32, win.h as u32);
        let next = Some(self.page + 1).filter(|p| *p < self.page_count());
        let prev = self.page.checked_sub(1);
        if self.zoom <= 1.0 {
            self.want_view(&mut list, next, 0.0, win);
            self.want_view(&mut list, prev, 1.0, win);
            for (by, now) in [(2, true), (3, rested)] {
                let page = Some(self.page + by).filter(|p| now && *p < self.page_count());
                self.want_view(&mut list, page, 0.0, win);
            }
            return list;
        }
        list.push(Want::Map(self.page));
        let (_, here) = self.view();
        if let Some(cy) = self.step(true) {
            let (_, at) = self.place_at(self.page, self.zoom, (self.cx, cy));
            list.push(Want::View(self.page, at, win, (0, 0)));
        }
        self.want_view(&mut list, next, 0.0, win);
        list.extend(next.map(Want::Map));
        if !rested {
            return list;
        }
        match self.whole_of(self.page) {
            // Every drag and step over the page is then a copy.
            Some((all, size)) => list.push(Want::View(self.page, all, size, (0, 0))),
            // The surroundings, for a drag.
            None => list.push(Want::View(self.page, here, win, (win.0 / 4, win.1 / 4))),
        }
        if let Some(page) = next.filter(|p| !self.unseen(*p)) {
            match self.whole_of(page) {
                Some((all, size)) => list.push(Want::View(page, all, size, (0, 0))),
                // At least the step after the first.
                None => {
                    let (_, top) = self.place_at(page, self.zoom, (self.cx, 0.0));
                    if let Some(cy) = self.step_on(page, (top.cx, top.cy), true) {
                        let (_, at) = self.place_at(page, self.zoom, (top.cx, cy));
                        list.push(Want::View(page, at, win, (0, 0)));
                    }
                }
            }
        }
        self.want_view(&mut list, prev, 1.0, win);
        list
    }

    /// Adds to the list the view of another page that a turn would show, or
    /// first a look at that page.
    fn want_view(&mut self, list: &mut Vec<Want>, page: Option<usize>, cy: f32, win: (u32, u32)) {
        let Some(page) = page else {
            return;
        };
        if self.unseen(page) {
            list.push(Want::Look(page));
            return;
        }
        let (_, at) = self.place_at(page, self.zoom, (self.cx, cy));
        list.push(Want::View(page, at, win, (0, 0)));
    }

    /// Asks the helper for a view of a page. `true`: it is at work.
    fn ahead(&mut self, page: usize, at: &Placement, size: (u32, u32), room: (u32, u32)) -> bool {
        let Some(s) = self.source(page) else {
            return false;
        };
        self.pdf.print_ahead(s, at, size, room).unwrap_or(false)
    }

    /// The page of the file at a place in the list; none for an answer page.
    fn source(&self, page: usize) -> Option<usize> {
        match self.sheet.pages().get(page)?.kind {
            Kind::Source(s) => Some(s),
            Kind::Answer { .. } => None,
        }
    }

    /// The margins of `page` are needed and not found yet.
    fn unseen(&self, page: usize) -> bool {
        self.source(page).is_some_and(|s| {
            self.margins != Margins::Printed && !self.is_picture_book() && !self.pdf.is_seen(s)
        })
    }

    /// The margins of `page` are needed and not found yet; the helper is asked
    /// to find them. Never true without a helper.
    fn unlooked(&mut self, page: usize) -> bool {
        self.unseen(page) && self.source(page).is_some_and(|s| self.pdf.look_ahead(s))
    }

    /// Everything of an enlarged page that a view at this zoom can show, as
    /// one view and its size, if that is small enough to be drawn ahead.
    fn whole_of(&mut self, page: usize) -> Option<(Placement, (u32, u32))> {
        let win = self.window();
        // The place as it is drawn: whole pixels of the glass.
        let mut corner = |c: f32| {
            let (_, mut at) = self.place_at(page, self.zoom, (c, c));
            at.y += win.y as f32;
            at = at.snapped();
            at.y -= win.y as f32;
            at
        };
        let (first, last) = (corner(0.0), corner(1.0));
        let w = win.w as u32 + (first.x - last.x).max(0.0) as u32;
        let h = win.h as u32 + (first.y - last.y).max(0.0) as u32;
        let fits = w <= MAX_DIM && h <= MAX_DIM;
        (fits && u64::from(w) * u64::from(h) <= WHOLE_AHEAD_MAX).then_some((first, (w, h)))
    }

    // -------------------------------------------------------------- writing

    fn changed(&mut self) {
        self.revision += 1;
    }

    /// Puts a finished stroke on a page.
    pub fn add_stroke(&mut self, page: usize, s: Stroke) -> bool {
        self.changed();
        self.sheet.add_stroke(page, s)
    }

    /// The eraser went from `a` to `b`: the box that lost ink, in page units.
    pub fn erase(&mut self, page: usize, a: (f32, f32), b: (f32, f32)) -> Option<[f32; 4]> {
        self.changed();
        self.sheet.erase(page, a, b)
    }

    pub fn erase_done(&mut self) {
        self.sheet.erase_done();
    }

    /// Takes the last step back and shows its page. `marks` are the bookmarks.
    pub fn undo(&mut self, marks: &mut Vec<Mark>) -> bool {
        let Some(page) = self.sheet.undo(marks) else {
            return false;
        };
        self.changed();
        if page != self.page {
            self.goto(page, 0.0);
        }
        true
    }

    fn answer_height(&self) -> f32 {
        let q = self.sheet.question_of(self.page);
        match self.sheet.pages().get(q).map(|p| p.kind) {
            Some(Kind::Source(s)) => self
                .pdf
                .page_size(s)
                .map_or(worksheet::ANSWER_HEIGHT, worksheet::answer_height),
            _ => worksheet::ANSWER_HEIGHT,
        }
    }

    /// Adds answer pages and shows the first, whole.
    pub fn add_answers(
        &mut self,
        paper: worksheet::Paper,
        count: usize,
        place: worksheet::Place,
        marks: &mut [Mark],
    ) -> bool {
        let height = self.answer_height();
        let added = self
            .sheet
            .add_answers(paper, count, place, self.page, height, marks);
        self.show_added(added)
    }

    /// "New": one more of the same paper at the end.
    pub fn add_same(&mut self, marks: &mut [Mark]) -> bool {
        let added = self.sheet.add_same(self.page, marks);
        self.show_added(added)
    }

    fn show_added(&mut self, at: Option<usize>) -> bool {
        let Some(at) = at else {
            return false;
        };
        self.changed();
        self.goto(at, 0.0);
        self.whole();
        true
    }

    /// Takes the answer page on the glass out.
    pub fn remove_answer(&mut self, marks: &mut Vec<Mark>) -> bool {
        let Some(at) = self.sheet.remove_answer(self.page, marks) else {
            return false;
        };
        self.changed();
        self.goto(at, 0.0);
        true
    }

    /// Clear writing.
    pub fn clear(&mut self, marks: &mut Vec<Mark>) {
        self.sheet.clear(marks);
        self.changed();
        self.goto(0, 0.0);
    }

    /// The writing, to be saved by another thread. `None`: nothing changed.
    pub fn to_save(&mut self) -> Option<InkFile> {
        self.sheet.to_save(&self.ink_file)
    }

    /// Whether a file on its way to the disk is this book's.
    pub fn owns(&self, f: &InkFile) -> bool {
        f.path() == self.ink_file
    }

    pub fn not_saved(&mut self, f: &InkFile) {
        self.sheet.not_saved(f);
    }

    pub fn export_job(&self, what: ExportWhat) -> Result<ExportJob, folio_pdf::Error> {
        self.sheet.export_job(&self.pdf, &self.title, what)
    }
}

/// Where a zoom comes to rest.
fn settled(zoom: f32) -> f32 {
    let z = zoom.clamp(1.0, MAX_ZOOM);
    if z < WHOLE_BELOW {
        1.0
    } else {
        z
    }
}

/// "Whole page", "2×", "1.5×", "1.25×".
pub fn zoom_label(zoom: f32) -> String {
    if zoom <= 1.001 {
        return "Whole page".into();
    }
    let s = format!("{zoom:.2}");
    format!("{}×", s.trim_end_matches('0').trim_end_matches('.'))
}

/// A picture in the middle of a white screen, for the page under a finger.
pub fn on_a_page(image: &GrayImage) -> Canvas {
    let mut c = kit::page();
    let x = (W as u32).saturating_sub(image.w) as usize / 2;
    let y = (H as u32).saturating_sub(image.h) as usize / 2;
    let n = image.w.min(W as u32) as usize;
    let rows = image.pixels.chunks_exact(image.w.max(1) as usize);
    for (row, line) in rows.enumerate().take(H as usize - y) {
        let at = (y + row) * W as usize + x;
        c.pixels[at..at + n].copy_from_slice(&line[..n]);
    }
    c
}

/// A Letter PDF whose pages are full of lines, for tests.
#[cfg(test)]
pub(crate) fn full_pdf(pages: usize) -> Vec<u8> {
    full_pdf_with(pages, &[])
}

/// [`full_pdf`] with annotations on its pages.
#[cfg(test)]
pub(crate) fn full_pdf_with(pages: usize, notes: &[String]) -> Vec<u8> {
    let mut objects = vec![
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        format!(
            "<</Type/Pages/Count {pages}/Kids[{}]>>",
            (0..pages)
                .map(|i| format!("{} 0 R ", 3 + 2 * i))
                .collect::<String>()
        ),
    ];
    for i in 0..pages {
        let bars: String = (0..45)
            .map(|k| {
                format!(
                    "72 {} {} 7 re f ",
                    60 + k * 15,
                    300 + (k * 37 + i * 11) % 160
                )
            })
            .collect();
        objects.push(format!(
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {} 0 R/Annots[{}]>>",
            4 + 2 * i,
            notes.get(i).map_or("", |n| n)
        ));
        objects.push(format!(
            "<</Length {}>>stream\n{bars}\nendstream",
            bars.len() + 1
        ));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut at = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let xref = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1);
    for a in &at {
        out += &format!("{a:010} 00000 n \n");
    }
    out += &format!(
        "trailer<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n",
        at.len() + 1
    );
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PHASE_CANCEL as C, PHASE_DOWN as D, PHASE_MOVE as M, PHASE_UP as U};
    use tempfile::{tempdir, TempDir};

    fn open_at(place: &Place) -> (PdfReader, TempDir) {
        let d = tempdir().unwrap();
        fs::write(d.path().join("doc.pdf"), full_pdf(3)).unwrap();
        let book = Book::open_safe(d.path(), "doc.pdf").unwrap();
        (PdfReader::open(book, place, d.path()).unwrap(), d)
    }

    fn open() -> (PdfReader, TempDir) {
        open_at(&Place::default())
    }

    fn picture(r: &mut PdfReader) -> Canvas {
        let mut c = kit::page();
        r.draw(&mut Fonts::new(), &mut c);
        c
    }

    fn shown(e: TouchEffect) -> bool {
        matches!(
            e,
            TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: true
            } | TouchEffect::Turned { clean: false, .. }
        )
    }

    /// Messages `(phase, finger, x, y, ms)`; what the last one did.
    fn touches(r: &mut PdfReader, l: &[(i32, i32, i32, i32, i64)]) -> TouchEffect {
        l.iter().fold(TouchEffect::None, |_, &(p, id, x, y, t)| {
            r.on_touch(p, id, x, y, t, false)
        })
    }

    fn tap(r: &mut PdfReader, x: i32, y: i32, t: i64) -> TouchEffect {
        touches(r, &[(D, 1, x, y, t), (U, 1, x, y, t + 80)])
    }

    fn later() -> Instant {
        Instant::now() + Duration::from_millis(400)
    }

    #[test]
    fn opens_whole_turns_pages_and_names_them() {
        let (mut r, _d) = open();
        assert_eq!((r.page_count(), r.zoom()), (3, 1.0));
        assert_eq!(r.title, "doc");
        assert_eq!(r.place_label(), "page 1 / 3");
        assert_eq!(r.turn(false), TouchEffect::AtEnd(false));
        assert!(shown(r.turn(true)) && shown(r.turn(true)));
        assert_eq!(r.place().label, "page 3 / 3");
        assert_eq!(r.place().read, Some(1000));
        assert_eq!(r.turn(true), TouchEffect::AtEnd(true));
        r.go_to_page(99);
        assert_eq!(r.page(), 2);
    }

    #[test]
    fn a_tapped_link_goes_to_its_page() {
        // On page 1 a link in the middle leads to page 3, one on the left
        // edge to page 2; on page 3 one leads back.
        let link = |rect: &str, to: &str| format!("<</Type/Annot/Subtype/Link/Rect[{rect}]{to}>>");
        let on = [
            link("200 300 412 400", "/Dest[7 0 R/XYZ 0 700 0]")
                + &link("0 300 100 400", "/A<</S/GoTo/D[5 0 R/Fit]>>")
                + &link("200 500 412 600", "/A<</S/URI/URI(http://x.y)>>")
                + &link("200 620 412 700", "/Dest(by name)")
                + &link("120 10 180 50", "/Dest[5 0 R/Fit]")
                + &link("200 750 412 790", "/Dest[5 0 R/Fit]")
                + &link("200 100 412 200", "/A<</S/URI/URI(folio:refresh)>>"),
            String::new(),
            link("200 300 412 400", "/Dest[3 0 R/Fit]"),
        ];
        let d = tempdir().unwrap();
        fs::write(d.path().join("doc.pdf"), full_pdf_with(3, &on)).unwrap();
        let book = Book::open_safe(d.path(), "doc.pdf").unwrap();
        let mut r = PdfReader::open(book, &Place::default(), d.path()).unwrap();
        // A point of the page, in points from the bottom left, on the glass.
        let at = |r: &mut PdfReader, x: f32, y: f32| {
            let k = PAGE_UNITS / 612.0;
            let (x, y) = r.panes()[0].at.to_view((x * k, (792.0 - y) * k));
            (x as i32, y as i32)
        };
        let (x, y) = at(&mut r, 306.0, 350.0);
        let e = tap(&mut r, x, y, 0);
        assert!(matches!(e, TouchEffect::Turned { forward: true, .. }));
        assert_eq!(r.page(), 2, "at once, without the wait for a double tap");
        let (x, y) = at(&mut r, 306.0, 350.0);
        let e = tap(&mut r, x, y, 1000);
        assert!(matches!(e, TouchEffect::Turned { forward: false, .. }));
        assert_eq!(r.page(), 0);
        let (x, y) = at(&mut r, 80.0, 350.0);
        tap(&mut r, x, y, 2000);
        assert_eq!(r.page(), 1);
        r.go_to_page(0);
        // The web and names lead nowhere: the page turns as always.
        for y in [550.0, 660.0] {
            let (x, y) = at(&mut r, 306.0, y);
            assert_eq!(r.link_at(x, y), None);
        }
        let (x, y) = at(&mut r, 306.0, 150.0);
        assert_eq!(tap(&mut r, x, y, 2500), TouchEffect::Refresh);
        assert_eq!(r.page(), 0);
        // In the bands of the tools: a link goes first, at the top too.
        let (x, y) = at(&mut r, 150.0, 30.0);
        assert!((H - 130..H).contains(&y), "{y}");
        assert!(matches!(
            tap(&mut r, x, y, 2600),
            TouchEffect::Turned { .. }
        ));
        assert_eq!(r.page(), 1);
        r.go_to_page(0);
        assert_eq!(tap(&mut r, W / 2, y, 2700), TouchEffect::Tools);
        let (x, y) = at(&mut r, 306.0, 770.0);
        assert!((0..130).contains(&y), "{y}");
        assert!(matches!(
            tap(&mut r, x, y, 2800),
            TouchEffect::Turned { .. }
        ));
        r.go_to_page(0);
        assert_eq!(tap(&mut r, x - 330, y, 2900), TouchEffect::Tools);
        // No link works for a hand on the paper while writing.
        r.set_writing(true);
        let (x, y) = at(&mut r, 306.0, 350.0);
        assert_eq!(tap(&mut r, x, y, 3000), TouchEffect::None);
        assert_eq!(r.page(), 0);
    }

    #[test]
    fn each_size_of_a_newspaper_is_read_as_a_paper_of_its_own() {
        let front =
            "<</Type/Annot/Subtype/Link/Rect[200 300 412 400]/A<</S/URI/URI(folio:refresh)>>>>";
        let on = [front, "", front, "", "", front].map(str::to_string);
        let d = tempdir().unwrap();
        fs::write(d.path().join("doc.pdf"), full_pdf_with(7, &on)).unwrap();
        let book = Book::open_safe(d.path(), "doc.pdf").unwrap();
        let mut r = PdfReader::open(book, &Place::default(), d.path()).unwrap();
        assert_eq!((r.sizes(), r.size(), r.part()), (3, 0, 0..2));
        r.go_to_size(1);
        assert_eq!((r.page(), r.size(), r.part()), (2, 1, 2..5));
        assert_eq!(r.place_label(), "page 1 / 3");
        assert_eq!(r.next_page(false), TouchEffect::AtEnd(false));
        r.go_to_page(4);
        assert_eq!(
            (r.place_label(), r.page_name(4)),
            ("page 3 / 3".into(), "3".into())
        );
        assert_eq!(r.place().read, Some(1000));
        assert_eq!(r.next_page(true), TouchEffect::AtEnd(true));
        // It stays where it is in the size that is read.
        r.go_to_size(1);
        assert_eq!(r.page(), 4);
        r.go_to_size(2);
        assert_eq!((r.page(), r.part()), (5, 5..7));
    }

    #[test]
    fn every_sixth_turn_is_clean() {
        let (mut r, _d) = open();
        let modes: Vec<i32> = (0..6)
            .map(|i| match r.turn(i % 2 == 0) {
                TouchEffect::Turned { clean: true, .. } => MODE_FULL,
                TouchEffect::Turned { .. } => MODE_CONTENT,
                e => panic!("{e:?}"),
            })
            .collect();
        assert_eq!(modes[..5], [MODE_CONTENT; 5]);
        assert_eq!(modes[5], MODE_FULL);
    }

    #[test]
    fn steps_over_an_enlarged_page_and_back_the_same_way() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 0.0));
        let walk = |r: &mut PdfReader, forward| {
            let mut l = vec![(r.page(), (r.cy * 1000.0).round())];
            while !matches!(r.turn(forward), TouchEffect::AtEnd(_)) {
                l.push((r.page(), (r.cy * 1000.0).round()));
            }
            l
        };
        let on = walk(&mut r, true);
        assert!(on.len() >= 6, "{on:?}");
        assert!(on.windows(2).all(|w| w[0].0 < w[1].0 || w[0].1 < w[1].1));
        let mut back = walk(&mut r, false);
        back.reverse();
        assert_eq!(on.len(), back.len(), "{on:?} {back:?}");
        assert_eq!(on.first(), back.first());
        assert_eq!(on.last(), back.last());
    }

    #[test]
    fn a_place_comes_back_and_a_wild_one_is_brought_in() {
        let (mut r, _d) = open();
        r.set_zoom_at(1.8, (900.0, 1200.0));
        r.turn(true);
        let p = r.place();
        assert_eq!((p.pdf_zoom, p.pdf_x, p.pdf_y), (180, 0, 0));
        let (mut r2, _d2) = open_at(&p);
        let (a, b) = (r.panes()[0], r2.panes()[0]);
        assert_eq!((a.page, r2.zoom()), (b.page, 1.8));
        assert!((a.at.x - b.at.x).abs() <= 1.0 && (a.at.y - b.at.y).abs() <= 1.0);

        let (mut r, _d) = open_at(&Place {
            spine: 9999,
            pdf_zoom: 9999,
            pdf_centre: Some((4_000_000, 4_000_000)),
            ..Place::default()
        });
        assert_eq!((r.page(), r.zoom()), (2, MAX_ZOOM));
        r.panes();
        assert!(r.cx < 1.0 && r.cy < 1.0);
    }

    #[test]
    fn a_place_of_an_older_folio_shows_the_same_part() {
        // Saved as pixels of the enlarged page, from the top left corner.
        let old = Place {
            pdf_zoom: 300,
            pdf_x: 1400,
            pdf_y: 1900,
            ..Place::default()
        };
        let (mut r, _d) = open_at(&old);
        let (f, at) = r.view();
        let left = -(at.x + f.shown[0] * at.scale);
        let top = -(at.y + f.shown[1] * at.scale);
        assert!((left - 1400.0).abs() < 2.0, "{left}");
        assert!((top - 1900.0).abs() < 2.0, "{top}");
    }

    #[test]
    fn the_point_under_a_pinch_stays_there() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 900.0));
        let here = (500.0, 700.0);
        let before = r.panes()[0].at.to_page(here);
        // Fingers 200 px apart go to 300 px.
        let e = touches(
            &mut r,
            &[
                (D, 1, 400, 700, 0),
                (D, 2, 600, 700, 10),
                (M, 2, 650, 700, 100),
                (M, 1, 350, 700, 110),
                (U, 2, 650, 700, 200),
            ],
        );
        assert!(shown(e), "{e:?}");
        assert!((r.zoom() - 3.0).abs() < 0.02, "{}", r.zoom());
        let after = r.panes()[0].at.to_page(here);
        assert!((before.0 - after.0).abs() < 1.0 && (before.1 - after.1).abs() < 1.0);
        // Nearly whole is whole, and there is an end to it.
        r.set_zoom_at(1.04, here);
        assert_eq!(r.zoom(), 1.0);
        r.set_zoom_at(40.0, here);
        assert_eq!(r.zoom(), MAX_ZOOM);
    }

    #[test]
    fn a_pinch_names_the_zoom_four_times_a_second() {
        let (mut r, _d) = open();
        touches(&mut r, &[(D, 1, 250, 400, 0), (D, 2, 450, 400, 10)]);
        let named: Vec<i64> = [(60, 500), (160, 550), (300, 600), (420, 650), (700, 700)]
            .into_iter()
            .filter(|&(t, x)| matches!(r.on_touch(M, 2, x, 400, t, false), TouchEffect::Zooming(_)))
            .map(|(t, _)| t)
            .collect();
        assert!((2..=3).contains(&named.len()), "{named:?}");
        assert!(named.windows(2).all(|w| w[1] - w[0] >= NAMED_EVERY_MS));
        assert!(shown(r.on_touch(U, 2, 700, 400, 800, false)));
    }

    #[test]
    fn a_lost_finger_leaves_the_view_as_it_was() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 900.0));
        let before = r.panes();
        let e = touches(
            &mut r,
            &[
                (D, 1, 250, 400, 0),
                (D, 2, 450, 400, 10),
                (M, 2, 550, 400, 100),
                (C, 2, 550, 400, 200),
            ],
        );
        assert_eq!(
            e,
            TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: false
            }
        );
        assert_eq!(r.panes(), before);
        // A drag that the pen ends goes back too.
        touches(&mut r, &[(D, 1, 500, 500, 1000), (M, 1, 300, 400, 1100)]);
        touches(&mut r, &[(C, 1, 300, 400, 1200)]);
        assert_eq!(r.panes(), before);
        assert!(
            shown(tap(&mut r, 1200, 900, 10_000)),
            "and a tap works again"
        );
    }

    #[test]
    fn a_cancel_before_anything_was_shown_redraws_nothing() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 900.0));
        let before = r.panes();
        // A pinch that only began: no move, no zoom bubble, no redraw.
        let e = touches(
            &mut r,
            &[
                (D, 1, 250, 400, 0),
                (D, 2, 450, 400, 10),
                (C, 2, 450, 400, 20),
            ],
        );
        assert_eq!(e, TouchEffect::None);
        assert_eq!(r.panes(), before);
        assert_eq!(r.zoom(), 2.0);
        // One finger down, never dragged: the same.
        let e = touches(&mut r, &[(D, 1, 500, 500, 1000), (C, 1, 500, 500, 1010)]);
        assert_eq!(e, TouchEffect::None);
        // A drag whose preview was shown owes exactly one clean picture,
        // and a second cancel (the other finger) owes none.
        touches(&mut r, &[(D, 1, 500, 500, 2000), (M, 1, 300, 400, 2100)]);
        assert_eq!(
            r.on_touch(C, 1, 300, 400, 2200, false),
            TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: false
            }
        );
        assert_eq!(r.on_touch(C, 1, 300, 400, 2210, false), TouchEffect::None);
        assert_eq!(r.panes(), before);
        // While writing, a pinch begun and cancelled shows nothing either.
        r.set_writing(true);
        r.set_zoom_at(2.0, (700.0, 900.0));
        let e = touches(
            &mut r,
            &[
                (D, 1, 250, 400, 3000),
                (D, 2, 450, 400, 3010),
                (C, 1, 250, 400, 3020),
            ],
        );
        assert_eq!(e, TouchEffect::None);
        assert_eq!(r.zoom(), 2.0);
    }

    #[test]
    fn a_drag_follows_the_finger_and_stops_at_the_edges() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 900.0));
        let at = r.panes()[0].at;
        touches(&mut r, &[(D, 1, 800, 900, 0), (M, 1, 700, 850, 100)]);
        // The place where it lifts counts, however fast it was.
        assert!(shown(r.on_touch(U, 1, 650, 840, 130, false)));
        let to = r.panes()[0].at;
        assert!((to.x - at.x + 150.0).abs() <= 1.0, "{at:?} {to:?}");
        assert!((to.y - at.y + 60.0).abs() <= 1.0);
        touches(&mut r, &[(D, 1, 10, 10, 1000), (M, 1, 700, 700, 1100)]);
        for i in 0..6 {
            let t = 2000 + i * 1000;
            touches(
                &mut r,
                &[
                    (D, 1, 10, 10, t),
                    (M, 1, 700, 900, t + 100),
                    (U, 1, 1400, 1800, t + 500),
                ],
            );
        }
        let (f, at) = r.view();
        assert!((at.x + f.shown[0] * at.scale - 14.0).abs() < 1.0, "{at:?}");
        assert_eq!(r.page(), 0, "an edge does not turn the page");
    }

    #[test]
    fn a_moving_page_is_shown_six_times_a_second() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 900.0));
        r.on_touch(D, 1, 900, 900, 0, false);
        let n = (1..=120i64)
            .filter(|i| {
                let e = r.on_touch(M, 1, 900 - *i as i32 * 4, 900, i * 16, false);
                e == TouchEffect::Moving
            })
            .count() as i64;
        assert!((6..=1 + 1920 / MOVING_EVERY_MS).contains(&n), "{n}");
    }

    /// The print never changes with how it was reached: while a finger moves
    /// the page, when it lifts, and when the page is drawn again later.
    #[test]
    fn a_moved_page_is_the_same_pixel_for_pixel() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (300.0, 1500.0));
        picture(&mut r);
        assert!(!r.work_ahead(), "the surroundings");
        let n = r.cache_len();
        touches(&mut r, &[(D, 1, 700, 900, 0), (M, 1, 671, 877, 400)]);
        let moving = picture(&mut r);
        r.on_touch(U, 1, 671, 877, 900, false);
        let lifted = picture(&mut r);
        assert_eq!(moving.pixels, lifted.pixels);
        assert_eq!(r.cache_len(), n, "cut out of what was there");
        assert_eq!(picture(&mut r).pixels, lifted.pixels);
    }

    #[test]
    fn a_tap_waits_for_a_second_one() {
        let (mut r, _d) = open();
        assert_eq!(tap(&mut r, 900, 900, 0), TouchEffect::None);
        assert_eq!(r.poll(Instant::now()), TouchEffect::None);
        assert!(shown(r.poll(later())));
        assert_eq!(r.page(), 1);
        tap(&mut r, 900, 900, 10_000);
        assert!(shown(tap(&mut r, 910, 905, 10_150)));
        assert_eq!((r.page(), r.zoom()), (1, 2.0));
        tap(&mut r, 600, 700, 20_000);
        assert!(shown(tap(&mut r, 600, 700, 20_150)));
        assert_eq!(r.zoom(), 1.0);
        // The tools, the ribbon and a button do not wait.
        assert_eq!(tap(&mut r, 700, 40, 30_000), TouchEffect::Tools);
        assert_eq!(tap(&mut r, 1360, 40, 31_000), TouchEffect::Mark);
        r.on_touch(D, 1, 700, 900, 32_000, true);
        let e = r.on_touch(U, 1, 700, 900, 32_050, true);
        assert_eq!(e, TouchEffect::Button(700, 900));
    }

    #[test]
    fn an_edge_tap_turns_at_once() {
        let (mut r, _d) = open();
        assert!(shown(tap(&mut r, 1300, 900, 0)));
        assert_eq!(r.page(), 1);
        assert!(shown(tap(&mut r, 100, 900, 1000)));
        assert_eq!(r.page(), 0);
        assert_eq!(r.poll(later()), TouchEffect::None, "nothing pending");
    }

    #[test]
    fn two_quick_edge_taps_turn_two_pages_without_zoom() {
        let (mut r, _d) = open();
        tap(&mut r, 1300, 900, 0);
        tap(&mut r, 1300, 900, 150);
        assert_eq!((r.page(), r.zoom()), (2, 1.0));
    }

    #[test]
    fn a_middle_tap_pending_then_an_edge_tap_loses_neither() {
        let (mut r, _d) = open();
        assert_eq!(tap(&mut r, 900, 900, 0), TouchEffect::None);
        assert!(shown(tap(&mut r, 1300, 900, 150)));
        assert_eq!(r.page(), 2);
    }

    #[test]
    fn zoomed_an_edge_tap_turns_at_once_and_the_middle_zooms_out() {
        let (mut r, _d) = open();
        r.set_zoom_at(2.0, (700.0, 900.0));
        assert!(shown(tap(&mut r, 1300, 900, 0)));
        assert!(shown(tap(&mut r, 1300, 900, 150)));
        assert_eq!(r.zoom(), 2.0, "two quick turns are no double tap");
        assert_eq!(tap(&mut r, 700, 900, 10_000), TouchEffect::None);
        assert!(shown(tap(&mut r, 700, 900, 10_150)));
        assert_eq!(r.zoom(), 1.0);
    }

    #[test]
    fn moves_over_a_whole_page() {
        let (mut r, _d) = open();
        let mut swipe = |a: (i32, i32), b: (i32, i32), t: i64| {
            let half = ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
            touches(
                &mut r,
                &[
                    (D, 1, a.0, a.1, t),
                    (M, 1, half.0, half.1, t + 100),
                    (U, 1, b.0, b.1, t + 900),
                ],
            )
        };
        assert!(shown(swipe((1200, 800), (700, 810), 0)));
        assert_eq!(swipe((700, 600), (710, 1300), 2000), TouchEffect::None);
        assert_eq!(swipe((700, 100), (710, 600), 4000), TouchEffect::GoHome);
        assert_eq!(swipe((700, 1800), (710, 1300), 6000), TouchEffect::Tools);
        assert!(shown(swipe((300, 800), (900, 810), 8000)));
        assert_eq!(
            swipe((300, 800), (900, 810), 9900),
            TouchEffect::AtEnd(false)
        );
    }

    #[test]
    fn the_map_moves_the_view_and_is_not_there_on_a_whole_page() {
        let (mut r, _d) = open();
        picture(&mut r);
        assert_eq!(r.map_area(), None);
        r.set_zoom_at(3.0, (0.0, 0.0));
        picture(&mut r);
        let m = r.map_area().unwrap();
        // Also while writing: it is a button, not the page.
        for writing in [false, true] {
            if writing {
                r.set_writing(true);
                r.set_zoom_at(3.0, (0.0, 200.0));
                picture(&mut r);
            }
            let (x, y) = (m.x + m.w / 2, m.y + m.h / 2);
            let e = touches(
                &mut r,
                &[
                    (D, 1, m.x + 5, m.y + 5, 0),
                    (M, 1, x, y, 200),
                    (U, 1, x, y, 900),
                ],
            );
            assert!(shown(e), "{e:?}");
            let p = r.panes()[0];
            let (cx, cy) = p.area.centre();
            let mid = p.at.to_page((cx as f32, cy as f32));
            assert!((mid.0 - 620.0).abs() < 8.0, "{mid:?}");
            assert!((mid.1 - p.height / 2.0).abs() < 8.0, "{mid:?}");
        }
    }

    #[test]
    fn margins_and_the_glass() {
        let (mut r, _d) = open();
        let mut at = |m| {
            r.set_look(m, false, false);
            let (f, at) = r.view();
            // The side on which the box is the tighter fit.
            let left = at.x + f.shown[0] * at.scale;
            (left.min(at.y + f.shown[1] * at.scale), at.scale)
        };
        let (thin, k) = at(Margins::Thin);
        let (normal, k1) = at(Margins::Normal);
        let (_, k2) = at(Margins::Printed);
        assert!((13.0..=15.0).contains(&thin), "{thin}");
        assert!((55.0..=57.0).contains(&normal), "{normal}");
        assert!(k > k1 && k1 > k2);
    }

    #[test]
    fn a_hand_does_nothing_on_the_paper_while_writing() {
        let (mut r, _d) = open();
        r.set_writing(true);
        assert_eq!(tap(&mut r, 1200, 900, 0), TouchEffect::None);
        assert_eq!(r.poll(later()), TouchEffect::None);
        let e = touches(
            &mut r,
            &[
                (D, 1, 1200, 900, 1000),
                (M, 1, 700, 900, 1100),
                (U, 1, 500, 900, 1200),
            ],
        );
        assert_eq!((e, r.page()), (TouchEffect::None, 0));
        assert!(r.panes()[0].area.y == BAR);
    }

    #[test]
    fn question_and_answer_share_the_glass() {
        let (mut r, _d) = open();
        r.set_writing(true);
        let mut marks = vec![(2, 7)];
        r.go_to_page(1);
        let (p, w) = (worksheet::Paper::Lined, worksheet::Place::AfterThis);
        assert!(r.add_answers(p, 1, w, &mut marks));
        assert_eq!((r.page(), r.page_count()), (2, 4));
        assert_eq!(marks, [(3, 7)], "the bookmark went along");
        assert_eq!(r.page_name(2), "Answer 1");
        r.set_split(true);
        let l = r.panes();
        assert_eq!((l[0].page, l[1].page), (1, 2));
        assert_eq!(l[0].area.bottom() + BETWEEN, l[1].area.y);
        assert_eq!(r.pane_at(700, 300).map(|p| p.page), Some(1));
        assert_eq!(r.pane_at(700, 1500).map(|p| p.page), Some(2));
        assert_eq!(r.pane_at(700, BAR + QUESTION + 20), None);
        r.set_half(1);
        let low = r.panes()[1];
        assert!((low.at.y + low.height * low.at.scale - H as f32).abs() <= 1.0);
        // Up from the top does not move it, down does.
        r.move_question(-1);
        assert_eq!(r.panes()[0], l[0]);
        r.move_question(1);
        assert!(r.panes()[0].at.y < l[0].at.y);
        // Another page: no question any more.
        r.next_page(true);
        assert_eq!(r.panes().len(), 1);
    }

    #[test]
    fn drawing_a_part_again_changes_nothing() {
        let (mut r, _d) = open();
        r.set_writing(true);
        r.set_look(Margins::Thin, false, true);
        for (kind, y) in [(ink::Kind::Pen, 500.0), (ink::Kind::Highlight, 520.0)] {
            let pts = vec![(200.0, y), (500.0, y + 60.0), (900.0, y - 30.0)];
            r.add_stroke(0, Stroke::new(kind, 8.0, pts).unwrap());
        }
        let whole = picture(&mut r);
        let mut c = whole.clone();
        let part = Rect::new(300, 400, 500, 400);
        kit::block(&mut c, part, 90);
        let pane = r.panes()[0];
        r.draw_part(&mut Fonts::new(), &mut c, &pane, part);
        assert_eq!(c.pixels, whole.pixels);
    }

    #[test]
    fn the_margins_are_found_once() {
        let (r, d) = open();
        let f = PdfReader::survey_path(d.path(), "doc.pdf");
        let text = fs::read_to_string(&f).unwrap();
        assert_eq!(Survey::from_text(&text), r.pdf.known_survey().cloned());
        // A file that makes no sense is found again.
        fs::write(&f, "folio-margins 2 9").unwrap();
        let book = Book::open_safe(d.path(), "doc.pdf").unwrap();
        PdfReader::open(book, &Place::default(), d.path()).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), text);
    }

    #[test]
    fn zoom_names() {
        for (z, s) in [
            (1.0, "Whole page"),
            (1.25, "1.25×"),
            (1.5, "1.5×"),
            (2.0, "2×"),
        ] {
            assert_eq!(zoom_label(z), s);
        }
    }

    #[test]
    fn a_strip_shows_the_highlight() {
        let (mut r, _d) = open();
        let line = vec![(200.0, 700.0), (900.0, 700.0)];
        r.add_stroke(
            1,
            Stroke::new(ink::Kind::Highlight, ink::HIGHLIGHT_WIDTH, line).unwrap(),
        );
        assert_eq!(r.highlights(), [(1, 700.0)]);
        let i = r.strip(&mut Fonts::new(), (1, 700.0), (1076, 140)).unwrap();
        assert_eq!((i.w, i.h), (1076, 140));
        assert!(i.pixels[70 * 1076 + 500] <= ink::HIGHLIGHT_GRAY);
    }

    // ---------------------------------------------------- with a helper

    /// A reader of `pages` pages that draws ahead, and one that does not,
    /// on the same file.
    fn helped(pages: usize) -> (PdfReader, PdfReader, TempDir) {
        let d = tempdir().unwrap();
        fs::write(d.path().join("doc.pdf"), full_pdf(pages)).unwrap();
        let book = || Book::open_safe(d.path(), "doc.pdf").unwrap();
        let mut r = PdfReader::open(book(), &Place::default(), d.path()).unwrap();
        let plain = PdfReader::open(book(), &Place::default(), d.path()).unwrap();
        r.start_helper(|| {});
        assert!(r.pdf.has_helper());
        (r, plain, d)
    }

    fn until(mut what: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !what() {
            assert!(Instant::now() < end, "it did not come");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Idle slices until no more work is asked for, with the hand at rest.
    fn settle(r: &mut PdfReader) {
        let rested = r.stirred + REST;
        settle_at(r, rested);
    }

    /// [`settle`] with every slice at the time `now`.
    fn settle_at(r: &mut PdfReader, now: Instant) {
        let mut quiet = 0;
        until(|| {
            let asked = r.pdf.helper_asked();
            if r.work_ahead_at(now) {
                picture(r);
            }
            let still = !r.pdf.helper_busy() && r.pdf.helper_asked() == asked;
            quiet = if still { quiet + 1 } else { 0 };
            quiet == 20
        });
    }

    /// No pixel differs by more than one of the panel's grays.
    fn alike(a: &Canvas, b: &Canvas) -> bool {
        let mut both = a.pixels.iter().zip(&b.pixels);
        both.all(|(a, b)| a.abs_diff(*b) <= 17)
    }

    #[test]
    fn work_with_a_helper_settles_and_is_not_done_by_the_caller() {
        let (mut r, _, _d) = helped(5);
        for zoom in [1.0, 2.0, 4.0] {
            r.set_zoom_at(zoom, (700.0, 900.0));
            r.go_to_page(2);
            picture(&mut r);
            let drawn = r.pdf.inline_renders();
            settle(&mut r);
            assert_eq!(r.pdf.inline_renders(), drawn, "zoom {zoom}");
            let asked = r.pdf.helper_asked();
            for _ in 0..50 {
                assert!(!r.work_ahead_at(r.stirred + REST));
            }
            assert_eq!(r.pdf.helper_asked(), asked, "zoom {zoom}");
            assert!(r.pdf.cache_bytes() <= folio_pdf::DEFAULT_CACHE_BYTES);
        }
    }

    #[test]
    fn the_pages_around_are_there_when_they_are_wanted() {
        let (mut r, mut plain, _d) = helped(5);
        picture(&mut r);
        settle(&mut r);
        let drawn = r.pdf.inline_renders();
        for forward in [true, true, false] {
            r.turn(forward);
            plain.turn(forward);
            assert_eq!(picture(&mut r).pixels, picture(&mut plain).pixels);
            settle(&mut r);
        }
        assert_eq!(r.pdf.inline_renders(), drawn);
    }

    /// Whether the view with `(cx, cy)` in the middle of a page is drawn.
    fn drawn_at(r: &mut PdfReader, page: usize, centre: (f32, f32)) -> bool {
        let (_, at) = r.place_at(page, r.zoom, centre);
        let s = r.source(page).unwrap();
        r.pdf.is_drawn(s, &at, W as u32, H as u32)
    }

    #[test]
    fn the_whole_of_an_enlarged_page_waits_for_the_hand_to_rest() {
        let (mut r, _, _d) = helped(5);
        r.set_zoom_at(2.0, (700.0, 900.0));
        r.go_to_page(1);
        picture(&mut r);
        assert!(matches!(r.next_page(true), TouchEffect::Turned { .. }));
        picture(&mut r);
        let (turned, asked) = (r.stirred, r.pdf.helper_asked());
        settle_at(&mut r, turned + REST - Duration::from_millis(1));
        let cx = r.cx;
        // The next step, the next page and its map, and no more.
        assert_eq!(r.pdf.helper_asked(), asked + 3);
        assert!(drawn_at(&mut r, 3, (cx, 0.0)), "the next page");
        assert!(!drawn_at(&mut r, 3, (1.0, 1.0)), "not the whole of it");
        assert!(!drawn_at(&mut r, 2, (0.0, 1.0)), "not the whole page");
        assert!(!drawn_at(&mut r, 1, (cx, 1.0)), "nor the page before");
        // Later slices with no input come round to them.
        settle_at(&mut r, turned + REST);
        assert_eq!(r.pdf.helper_asked(), asked + 6);
        assert!(drawn_at(&mut r, 2, (0.0, 1.0)), "the whole page");
        assert!(drawn_at(&mut r, 3, (1.0, 1.0)), "the whole next page");
        assert!(drawn_at(&mut r, 1, (cx, 1.0)), "the page before");
        // A drag starts the rest again.
        touches(&mut r, &[(D, 1, 900, 900, 0), (M, 1, 800, 800, 200)]);
        assert!(r.stirred > turned);
    }

    /// Everything that is wanted at rest is there, all at once.
    fn all_drawn(r: &mut PdfReader) {
        for w in r.wanted(true) {
            match w {
                Want::View(page, at, (w, h), room) => {
                    let mut at = at;
                    (at.x, at.y) = (at.x + room.0 as f32, at.y + room.1 as f32);
                    let s = r.source(page).unwrap();
                    let size = (w + 2 * room.0, h + 2 * room.1);
                    assert!(r.pdf.is_drawn(s, &at, size.0, size.1), "page {page}");
                }
                Want::Map(page) => assert!(!r.map_ahead(page), "map {page}"),
                Want::Look(page) => panic!("page {page} not looked at"),
            }
        }
    }

    #[test]
    fn what_is_wanted_never_pushes_out_what_is_wanted() {
        for writing in [false, true] {
            for zoom in [1.0, 2.0, 2.1, MAX_ZOOM] {
                let (mut r, _, _d) = helped(7);
                r.set_writing(writing);
                r.set_zoom_at(zoom, (700.0, 900.0));
                for forward in [true, true, true, true, false, false] {
                    picture(&mut r);
                    settle(&mut r);
                    all_drawn(&mut r);
                    let asked = r.pdf.helper_asked();
                    for _ in 0..20 {
                        assert!(!r.work_ahead_at(r.stirred + REST));
                    }
                    assert_eq!(r.pdf.helper_asked(), asked, "{writing} {zoom}");
                    assert!(r.pdf.cache_bytes() <= folio_pdf::DEFAULT_CACHE_BYTES);
                    r.next_page(forward);
                }
            }
        }
    }

    #[test]
    fn a_page_drawn_whole_ahead_is_not_drawn_again_when_it_comes() {
        for zoom in [2.0, 2.1] {
            let (mut r, _, _d) = helped(5);
            r.set_zoom_at(zoom, (700.0, 900.0));
            picture(&mut r);
            settle(&mut r);
            let drawn = r.pdf.inline_renders();
            r.next_page(true);
            picture(&mut r);
            while r.step(true).is_some() {
                r.turn(true);
                picture(&mut r);
            }
            assert_eq!(r.pdf.inline_renders(), drawn, "zoom {zoom}");
            for centre in [(0.0, 0.0), (1.0, 1.0), (0.3, 0.6)] {
                assert!(drawn_at(&mut r, 1, centre), "{centre:?}");
            }
        }
    }

    /// Holds a helper back before it takes anything on.
    static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

    fn held() {
        let end = Instant::now() + Duration::from_secs(60);
        while HELD.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_drag_starts_no_whole_page_and_waits_only_once() {
        let d = tempdir().unwrap();
        fs::write(d.path().join("doc.pdf"), full_pdf(3)).unwrap();
        let open = |zoom| {
            let book = Book::open_safe(d.path(), "doc.pdf").unwrap();
            let mut r = PdfReader::open(book, &Place::default(), d.path()).unwrap();
            r.start_helper(held);
            r.set_zoom_at(zoom, (700.0, 900.0));
            picture(&mut r);
            r
        };
        let drag = |r: &mut PdfReader, t| {
            touches(r, &[(D, 1, 900, 900, t), (M, 1, 800, 850, t + 200)]);
        };
        let lift = |r: &mut PdfReader, t| {
            r.on_touch(U, 1, 800, 850, t, false);
        };
        let began = Instant::now();
        let late = began + MOVE_WAIT;

        // Nothing on its way: drawn here at once, and nothing is started.
        let mut r = open(2.0);
        let drawn = r.pdf.inline_renders();
        drag(&mut r, 0);
        assert!(r.move_ready_at(began));
        assert_eq!(r.pdf.helper_asked(), 0);
        picture(&mut r);
        assert!(r.pdf.inline_renders() > drawn);
        lift(&mut r, 300);

        // The whole page begun earlier is waited for, once.
        r.go_to_page(1);
        let (all, size) = r.whole_of(1).unwrap();
        assert!(r.ahead(1, &all, size, (0, 0)));
        drag(&mut r, 1000);
        assert!(!r.move_ready_at(began));
        assert!(!r.move_ready_at(late - Duration::from_millis(1)));
        assert!(r.owes_move());
        assert!(r.move_ready_at(late));
        assert!(!r.owes_move());
        r.on_touch(M, 1, 700, 800, 1400, false);
        assert!(r.move_ready_at(late), "no second wait");
        assert_eq!(r.pdf.helper_asked(), 1);
        // The next drag may wait again.
        lift(&mut r, 1500);
        drag(&mut r, 2000);
        assert!(!r.move_ready_at(late));

        // Too large to be whole: the surroundings are asked for, and waited
        // for once too.
        let mut r = open(4.0);
        drag(&mut r, 0);
        assert!(!r.move_ready_at(began));
        assert_eq!(r.pdf.helper_asked(), 1);
        assert!(r.move_ready_at(late));
        r.on_touch(M, 1, 780, 840, 400, false);
        assert!(r.move_ready_at(late), "no second wait");
        assert!(!r.owes_move());
        HELD.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// The pixels of the page map on a picture of `r`.
    fn map_of(r: &mut PdfReader) -> Vec<u8> {
        let c = picture(r);
        let m = r.map_area().expect("a map");
        (m.y..m.bottom())
            .flat_map(|y| {
                let from = (y * W + m.x) as usize;
                c.pixels[from..from + m.w as usize].to_vec()
            })
            .collect()
    }

    #[test]
    fn the_map_is_of_the_page_now_at_a_place() {
        let run = |looked: bool| {
            let (mut r, d) = open();
            r.set_writing(true);
            r.go_to_page(2);
            r.set_zoom_at(2.0, (700.0, 900.0));
            let mut old = Vec::new();
            if looked {
                old = map_of(&mut r);
            }
            r.go_to_page(0);
            let (p, w) = (worksheet::Paper::Lined, worksheet::Place::AfterThis);
            assert!(r.add_answers(p, 1, w, &mut Vec::new()));
            // The page that was second is now where the third was.
            r.go_to_page(2);
            r.set_zoom_at(2.0, (700.0, 900.0));
            (old, map_of(&mut r), d)
        };
        let ((old, now, _d), (_, fresh, _e)) = (run(true), run(false));
        assert_ne!(old, fresh, "another page");
        assert!(now == fresh);
    }

    #[test]
    fn the_map_follows_a_darker_print() {
        let (mut r, _d) = open();
        let (mut fresh, _e) = open();
        for p in [&mut r, &mut fresh] {
            p.set_zoom_at(2.0, (700.0, 900.0));
        }
        let light = map_of(&mut r);
        r.set_look(Margins::Thin, true, false);
        fresh.set_look(Margins::Thin, true, false);
        let want = map_of(&mut fresh);
        assert_ne!(light, want);
        assert!(map_of(&mut r) == want);
    }

    #[test]
    fn a_drag_the_helper_is_in_time_for_draws_nothing_on_the_caller() {
        // Small enough to be drawn whole, and too large for that.
        for zoom in [2.0, 4.0] {
            let (mut r, mut plain, _d) = helped(3);
            for p in [&mut r, &mut plain] {
                p.set_zoom_at(zoom, (700.0, 900.0));
                picture(p);
            }
            let drawn = r.pdf.inline_renders();
            // Where the page can be drawn whole, that was begun before.
            if r.whole_of(0).is_some() {
                until(|| {
                    r.work_ahead_at(r.stirred + REST);
                    let (_, far) = r.place_at(0, zoom, (1.0, 1.0));
                    r.pdf.is_coming(0, &far, W as u32, H as u32)
                });
            }
            r.on_touch(D, 1, 900, 900, 0, false);
            plain.on_touch(D, 1, 900, 900, 0, false);
            for i in 1..=3 {
                let (x, y) = (900 - i * 100, 900 - i * 60);
                let ms = i64::from(i) * 200;
                assert_eq!(r.on_touch(M, 1, x, y, ms, false), TouchEffect::Moving);
                plain.on_touch(M, 1, x, y, ms, false);
                // Asked at one time over and over, the wait never ends:
                // only the drawing does.
                let now = Instant::now();
                if i == 1 && zoom == 4.0 {
                    assert!(!r.move_ready_at(now), "not drawn yet");
                    assert!(r.owes_move());
                }
                until(|| r.move_ready_at(now));
                assert!(!r.owes_move());
                assert!(alike(&picture(&mut r), &picture(&mut plain)), "{zoom} {i}");
                assert_eq!(r.pdf.inline_renders(), drawn, "zoom {zoom}");
            }
            assert!(shown(r.on_touch(U, 1, 600, 720, 900, false)));
            plain.on_touch(U, 1, 600, 720, 900, false);
            assert!(alike(&picture(&mut r), &picture(&mut plain)));
            assert_eq!(r.pdf.inline_renders(), drawn, "zoom {zoom}");
        }
    }

    #[test]
    fn a_move_owed_ends_with_the_finger() {
        let (mut r, _, _d) = helped(3);
        r.set_zoom_at(3.0, (700.0, 900.0));
        picture(&mut r);
        touches(&mut r, &[(D, 1, 900, 900, 0), (M, 1, 500, 600, 200)]);
        assert!(!r.move_ready_at(Instant::now()) && r.owes_move());
        // The lift draws it here if it has to.
        assert!(shown(r.on_touch(U, 1, 500, 600, 300, false)));
        assert!(!r.owes_move());
        touches(&mut r, &[(D, 1, 100, 100, 1000), (M, 1, 900, 1500, 1200)]);
        r.move_ready_at(Instant::now());
        r.reset_gesture();
        assert!(!r.owes_move());
    }

    #[test]
    fn the_page_is_drawn_with_its_margins_before_it_takes_them() {
        let (mut r, mut plain, d) = helped(3);
        r.pdf = Pdf::open(&d.path().join("doc.pdf")).unwrap();
        r.frames.clear();
        r.start_helper(|| {});
        picture(&mut r);
        let before = r.panes();
        until(|| {
            let done = r.work_ahead();
            assert!(done || r.panes() == before, "as it was until then");
            done
        });
        assert_ne!(r.panes(), before);
        let drawn = r.pdf.inline_renders();
        assert!(picture(&mut r).pixels == picture(&mut plain).pixels);
        assert_eq!(r.pdf.inline_renders(), drawn);
    }

    #[test]
    fn margins_are_found_and_pages_looked_at_by_the_helper() {
        let (mut r, mut plain, d) = helped(30);
        // As after an opening that had no time to find the margins.
        r.pdf = Pdf::open(&d.path().join("doc.pdf")).unwrap();
        r.frames.clear();
        r.start_helper(|| {});
        picture(&mut r);
        let drawn = r.pdf.inline_renders();
        until(|| r.work_ahead());
        // The page takes its size: placing it needs no look at it here.
        let pane = r.panes()[0];
        assert_eq!(r.pdf.inline_renders(), drawn);
        assert_eq!(pane, plain.panes()[0]);
        assert_eq!(r.pdf.known_survey(), plain.pdf.known_survey());
        assert!(picture(&mut r).pixels == picture(&mut plain).pixels);
        // A page outside the sample: its margins are found ahead.
        let survey = r.pdf.known_survey().unwrap().clone();
        let fresh = |p: usize| {
            let mut one = Pdf::open(&d.path().join("doc.pdf")).unwrap();
            one.set_survey(survey.clone());
            let before = one.inline_renders();
            one.frame(p, Margins::Thin, (W as u32, H as u32), &[])
                .unwrap();
            one.inline_renders() > before
        };
        let far = (1..29).find(|&p| fresh(p) && fresh(p + 1)).unwrap();
        r.go_to_page(far);
        picture(&mut r);
        settle(&mut r);
        let drawn = r.pdf.inline_renders();
        r.turn(true);
        picture(&mut r);
        assert_eq!(r.pdf.inline_renders(), drawn);
    }

    #[test]
    fn twenty_quick_turns_end_on_the_right_page() {
        let (mut r, mut plain, _d) = helped(8);
        for i in 0..20 {
            let forward = i % 7 < 5;
            r.turn(forward);
            plain.turn(forward);
            if i % 2 == 0 {
                r.work_ahead();
            }
            if i % 3 == 0 {
                picture(&mut r);
            }
        }
        assert_eq!(r.page(), plain.page());
        let want = picture(&mut plain).pixels;
        assert!(picture(&mut r).pixels == want);
        settle(&mut r);
        assert!(picture(&mut r).pixels == want);
    }
}

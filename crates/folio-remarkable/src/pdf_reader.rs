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
//! Touch: [`PdfReader::on_touch`] turns raw TOUCH messages into at most one
//! effect each. A drag shows the page at most six times a second and once
//! cleanly at the end; a pinch names the zoom and draws once. A tap that turns
//! waits [`DOUBLE_TAP_MS`], as a second one means zoom. While writing, a hand
//! can only press buttons, use the page map and zoom with two fingers.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use folio_layout::{Canvas, Fonts, GrayImage};
use folio_pdf::{Frame, Margins, Pdf, Placement, Survey, PAGE_UNITS};

use crate::app::zones::{move_of, zone, Move, Zone};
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
/// A moving page is shown at most this often (message clock).
pub const MOVING_EVERY_MS: i64 = 167;
/// The zoom of a pinch is named at most this often.
pub const NAMED_EVERY_MS: i64 = 250;
/// Longest look for the margins while a file opens. The rest is done between
/// messages.
const SURVEY_ON_OPEN: Duration = Duration::from_millis(1200);
/// White around the question in the split.
const SPLIT_PAD: f32 = 14.0;
/// Print of a question longer than this is not drawn in one piece.
const QUESTION_MAX: u32 = 3000;

/// What one touch wants the app to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TouchEffect {
    None,
    /// The page moves under a finger: show it, quickly.
    Moving,
    /// Show the page. `moved`: at another place, which is to be saved.
    Show { mode: i32, moved: bool },
    /// Two fingers are at this zoom.
    Zooming(f32),
    /// A tap on a button of the app.
    Button(i32, i32),
    /// The tools are called.
    Tools,
    /// The ribbon was tapped.
    Mark,
    /// A finger drawn down from the top.
    GoHome,
    /// There is no page further on (`true`) or back.
    AtEnd(bool),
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

pub struct PdfReader {
    pdf: Pdf,
    pub rel: String,
    pub title: String,
    sheet: Worksheet,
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
    /// The page of the map, small.
    map: Option<(usize, GrayImage)>,
    /// The map as last drawn, for touches.
    map_at: Option<Rect>,

    gesture: GestureRecognizer,
    pending_tap: Option<PendingTap>,
    drag_from: Option<(f32, f32)>,
    pinch: Option<Pinch>,
    last_shown_ms: Option<i64>,
    on_map: bool,
}

impl PdfReader {
    /// Opens the PDF carried by `book` at the saved `place`, with what was
    /// written on it. `root` holds the state.
    pub fn open(book: Book, place: &Place, root: &Path) -> Result<PdfReader, String> {
        let rel = book.rel.clone();
        let title = book.title.clone();
        let mut pdf = book.into_pdf().ok_or("not a PDF book")?;
        let survey_file = Self::survey_path(root, &rel);
        let known = fs::read_to_string(&survey_file)
            .ok()
            .and_then(|t| Survey::from_text(&t))
            .is_some_and(|s| pdf.set_survey(s));
        let ink_file = Worksheet::file_path(root, &rel);
        let sheet = match Worksheet::load(&ink_file, pdf.page_count()) {
            Ok((w, how)) => {
                if how == Loaded::Damaged {
                    eprintln!("folio-remarkable: the writing on {rel} is read as far as it goes");
                }
                w
            }
            Err(e) => {
                eprintln!("folio-remarkable: reading {} failed: {e}", ink_file.display());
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
        let mut r = PdfReader {
            pdf,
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
            map: None,
            map_at: None,
            gesture: GestureRecognizer::new(),
            pending_tap: None,
            drag_from: None,
            pinch: None,
            last_shown_ms: None,
            on_map: false,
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
            eprintln!("folio-remarkable: the margins of {} were not kept", self.rel);
        }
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
        self.sheet.name(page)
    }

    /// A book of pictures drawn to the edges: nothing stands on its pages and
    /// the pen writes nothing on them.
    pub fn is_picture_book(&self) -> bool {
        !self.sheet.has_work() && self.pdf.known_survey().is_some_and(Survey::is_picture_book)
    }

    pub fn on_answer(&self) -> bool {
        self.sheet.answer_number(self.page).is_some()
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
        format!("Page {} of {}", self.page + 1, self.page_count())
    }

    pub fn progress(&self) -> f32 {
        ((self.page + 1) as f32 / self.page_count().max(1) as f32).clamp(0.0, 1.0)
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

    pub fn is_writing(&self) -> bool {
        self.writing
    }

    /// The bar comes or goes; the page is whole again.
    pub fn set_writing(&mut self, on: bool) {
        self.writing = on;
        self.split = false;
        self.whole();
        self.frames.clear();
    }

    fn whole(&mut self) {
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
        self.writing && self.split && self.on_answer()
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
                let known = self.pdf.known_survey().is_some() && !self.is_picture_book();
                let m = if known { self.margins } else { Margins::Printed };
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
        let to = match forward {
            true => Some(self.page + 1).filter(|p| *p < self.page_count()),
            false => self.page.checked_sub(1),
        };
        let Some(to) = to else {
            return TouchEffect::AtEnd(forward);
        };
        self.goto(to, if forward { 0.0 } else { 1.0 });
        TouchEffect::Show {
            mode: self.turn_mode(),
            moved: true,
        }
    }

    /// One step in reading order: over an enlarged page by most of a view,
    /// then to the next page.
    pub fn turn(&mut self, forward: bool) -> TouchEffect {
        match self.step(forward) {
            Some(cy) => {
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
        let (f, at) = self.view();
        let (vh, bh) = (
            self.window().h as f32,
            (f.shown[3] - f.shown[1]) * at.scale,
        );
        if self.zoom <= 1.0 || bh + 68.0 <= vh {
            return None;
        }
        let by = (vh - OVERLAP) / bh * if forward { 1.0 } else { -1.0 };
        let (_, to) = self.place_at(self.page, self.zoom, (self.cx, self.cy + by));
        ((to.cy - self.cy).abs() >= 0.02).then_some(to.cy)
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
        self.on_map = false;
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
        }
        effect
    }

    /// The hand was taken back: the view is as it was before.
    fn cancel(&mut self) -> TouchEffect {
        self.pending_tap = None;
        self.on_map = false;
        let moved = self.drag_from.take();
        let pinched = self.pinch.take().is_some();
        if let Some((cx, cy)) = moved {
            (self.cx, self.cy) = (cx, cy);
        }
        match moved.is_some() || pinched {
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
        match self.zone(x, y) {
            Zone::Tools => TouchEffect::Tools,
            Zone::Mark => TouchEffect::Mark,
            z => self.turn(z == Zone::Next),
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
        self.cx = start.0 - by.0 as f32 / box_w;
        self.cy = start.1 - by.1 as f32 / box_h;
        self.view();
        if phase == PhaseKind::End {
            self.drag_from = None;
            return TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: true,
            };
        }
        match self.due(ms, MOVING_EVERY_MS) {
            true => TouchEffect::Moving,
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
            // A drag that became a pinch is put back first.
            if let Some((cx, cy)) = self.drag_from.take() {
                (self.cx, self.cy) = (cx, cy);
            }
            self.on_map = false;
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
                true => TouchEffect::Zooming(zoom),
                false => TouchEffect::None,
            };
        }
        self.pinch = None;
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
        self.drag_from.get_or_insert((self.cx, self.cy));
        let f = self.frame(self.page);
        let k = PAGE_UNITS / map.w as f32;
        let (px, py) = ((at.0 - map.x) as f32 * k, (at.1 - map.y) as f32 * k);
        self.cx = (px - f.shown[0]) / (f.shown[2] - f.shown[0]);
        self.cy = (py - f.shown[1]) / (f.shown[3] - f.shown[1]);
        self.view();
        if phase == PhaseKind::End {
            self.drag_from = None;
            return TouchEffect::Show {
                mode: MODE_CONTENT,
                moved: true,
            };
        }
        match self.due(ms, MOVING_EVERY_MS) {
            true => TouchEffect::Moving,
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
        // The view the print is taken from: the pane's part of the glass, or
        // for a question the whole of it, so that it moves without waiting.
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
        // What is asked for lies inside the view, but the page may end first.
        let (y0, y1) = (k.y0.max(y), k.y1.min(y + h as i32));
        (w, h) = (w.max(1), h.max(1));
        let faded = self.faded && self.writing;
        match self.pdf.print(page, &at, w, h) {
            Ok(p) => {
                for row in y0..y1 {
                    let from = &p.row((row - y) as u32, w)[(k.x0 - x) as usize..(k.x1 - x) as usize];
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

    /// The page map: the whole page, small, with a frame around the view.
    fn draw_map(&mut self, c: &mut Canvas) {
        self.map_at = None;
        if self.zoom <= 1.01 || self.is_split() {
            return;
        }
        let pane = self.panes()[0];
        let r = minimap::place(pane.height);
        if self.map.as_ref().is_none_or(|(p, _)| *p != pane.page) {
            self.map = self.small(pane.page, r.w as u32).map(|i| (pane.page, i));
        }
        let small = self.map.as_ref().map(|(_, i)| i);
        minimap::draw(c, r, small, minimap::frame(r, &pane.at, pane.area, pane.height));
        self.map_at = Some(r);
    }

    /// The print of a page, `w` pixels wide; white for an answer page.
    fn small(&self, page: usize, w: u32) -> Option<GrayImage> {
        match self.sheet.pages().get(page)?.kind {
            Kind::Source(s) => self.pdf.small(s, w, w * 8).ok(),
            Kind::Answer { .. } => None,
        }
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
    /// page has to be drawn again.
    pub fn work_ahead(&mut self) -> bool {
        if self.pdf.known_survey().is_none() {
            if !self.pdf.survey_step() {
                return false;
            }
            self.keep_survey();
            self.frames.clear();
            return true;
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

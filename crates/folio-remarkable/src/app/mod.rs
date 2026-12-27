//! The app: one screen, perhaps a sheet over it, and the open book.
//!
//! This file holds only what every area needs: the state, drawing in
//! layers, presenting, saving, the library, touch and pen, and sending each
//! [`Act`] to its area. What an area shows and does is in its own module:
//!
//! | module      | area                                                  |
//! |-------------|-------------------------------------------------------|
//! | `home`      | Home                                                  |
//! | `books`     | All books, and the sheets about one book              |
//! | `add`       | Add books                                             |
//! | `rest`      | Rest, "Folio is closed", The End                      |
//! | `play`      | the Games page and the games                          |
//! | `read`      | a book: pages, highlights, the ribbon                 |
//! | `turns`     | quick page turns and the Sweep, in any book           |
//! | `submenu`   | the tools and the submenus                            |
//! | `papers`    | the pages of a PDF in the submenus                    |
//! | `pdf`       | a PDF: pages, zoom                                    |
//! | `write`     | writing on a PDF                                      |
//! | `export`    | Export                                                |
//!
//! Drawing. Everything is drawn for a page of 1404 x 1872; only
//! [`App::present`] knows the real panel. The page (`base`) and the sheet
//! over it are kept apart, so a change in a sheet does not lay out the page
//! again:
//!
//! - [`App::show`]: draw all, present the whole page (a new screen);
//! - [`App::update`]: draw all, present what changed;
//! - [`App::update_sheet`]: draw only the sheet and what floats over it.
//!
//! No caller names the part it changed: the new picture is compared with
//! the one on the panel, so nothing drawn can be left off it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use folio_layout::{Canvas, Fonts};

use crate::highlights::PenTracker;
use crate::kit::{self, H, W};
use crate::link::{rect_union, Link, PendingScreen, Presenter};
use crate::pdf_reader::PdfReader;
use crate::proto::{Msg, MODE_CONTENT, MODE_FULL, MODE_UI, TOUCH_RECTS_MAX};
use crate::reader::Reader;
use crate::screens::submenu::Kind;
use crate::screens::{self, Act, Drawn, Hits, Screen, Tab};
use crate::state::{Place, Settings, State};

mod add;
mod books;
mod export;
mod home;
mod library;
mod motion;
mod paper;
mod papers;
mod pdf;
mod play;
mod read;
mod rest;
mod run;
mod submenu;
mod touch;
mod turns;
mod walk;
mod write;
pub mod zones;

#[cfg(test)]
mod tests;

pub use run::{run_real, run_with_clock, run_with_link};
pub use walk::{run_check, run_screens};

const SAVE_INTERVAL: Duration = Duration::from_secs(5);

/// How long the panel must be given between steps, all tuned on the
/// tablet (verify): `STEP` between two steps of a movement or of the
/// Sweep — PRESENTED only says the shell copied a step, not that the
/// panel has shown it; `SCRUB_REST` a finger on the scrub line must
/// be still before its small page is drawn; `FLOAT_EVERY` the least
/// time between two small pages.
pub(super) const STEP: Duration = Duration::from_millis(160);
pub(super) const SCRUB_REST: Duration = Duration::from_millis(120);
pub(super) const FLOAT_EVERY: Duration = Duration::from_millis(180);
/// Pages are not counted until this long after the last finger or pen.
pub(super) const COUNT_AFTER_INPUT: Duration = Duration::from_secs(1);

/// The clock the app measures its own time with. Tests give their own.
pub type Clock = Box<dyn Fn() -> Instant>;

/// The open book. It stays open while other screens are shown.
enum OpenBook {
    Text(Box<Reader>),
    Pdf(Box<PdfReader>),
}

impl OpenBook {
    fn rel(&self) -> &str {
        match self {
            OpenBook::Text(r) => &r.rel,
            OpenBook::Pdf(r) => &r.rel,
        }
    }
    fn place(&self) -> Place {
        match self {
            OpenBook::Text(r) => r.place(),
            OpenBook::Pdf(r) => r.place(),
        }
    }
}

/// What lies over a screen. One at a time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Sheet {
    // Over a page, by `submenu`.
    Tools,
    Menu(Tab),
    /// One highlight, by its index in the store.
    Highlight(usize),
    // Over Home and All books, by `books`; each names a book.
    Book(String),
    Move(String),
    Remove(String),
    Clear(String),
    Trouble {
        title: String,
        body: String,
    },
    // While writing, by `write`.
    AddPages,
    Done,
}

/// A message near the top, for a moment.
struct Bubble {
    text: String,
    until: Instant,
}

pub struct App<L: Link> {
    presenter: Presenter<L>,
    root: PathBuf,
    state: State,
    fonts: Fonts,
    clock: Clock,
    /// Size of the real panel.
    panel: (u32, u32),

    screen: Screen,
    sheet: Option<Sheet>,
    open: Option<OpenBook>,

    /// The screen without a sheet, and its touch areas.
    base: Canvas,
    base_hits: Hits,
    sheet_hits: Hits,
    /// Top of the sheet; a tap above it shuts it.
    sheet_top: i32,
    /// Floats over all: a small page under a finger, as a whole picture.
    float: Option<Float>,
    bubble: Option<Bubble>,
    /// What the panel shows, once every PRESENT is done.
    shown: Option<Canvas>,
    /// Box of the live ink of the stroke under way.
    ink_box: Option<Box4>,
    /// Touch areas (buttons inside an INK area) as last sent to the shell.
    touch_sent: Vec<Box4>,
    /// Numbers, titles or covers landed that the screen does not show.
    stale: bool,

    touch: touch::Touch,
    motion: motion::Motion,
    pen: PenTracker,
    pen_since: Option<u64>,
    /// When a finger or the pen was last heard of.
    last_input: Option<Instant>,

    lib: library::Library,
    dirty: bool,
    last_save: Instant,
    /// Set by Close Folio; the run loop then saves and quits.
    closing: Option<Instant>,

    // One per area, each owned by its module.
    books: books::Books,
    add: add::Add,
    /// When the shell was last told of work without a touch.
    told_active: Option<Instant>,
    rest: rest::Rest,
    /// `state/battery.log`.
    battery: crate::battery::Log,
    play: play::Play,
    read: read::Read,
    turns: turns::Turns,
    menu: submenu::Menu,
    /// The newspaper.
    paper: paper::Paper,
    papers: papers::Papers,
    pdf: pdf::PdfArea,
    /// A PDF opened from now on is drawn ahead on a thread of its own. Off
    /// unless [`run_real`] sets it, so tests do all work where it is asked for.
    draw_ahead: bool,
    write: write::Write,
    export: export::Export,
    /// The book server for Add books.
    receiver: Box<dyn crate::receiver::Receiver>,
    /// Absent unless [`run_real`] gives the tablet's.
    wifi: crate::wifi::Wifi,
}

/// Where the pen leaves live ink: the places, the style, and the width in
/// screen pixels (0: the style's own).
type LiveInk = (Vec<kit::Rect>, i32, i32);

/// `(x, y, w, h)` on the page.
type Box4 = (i32, i32, i32, i32);

/// A small page over the screen.
struct Float {
    page: Canvas,
    title: String,
    number: String,
}

impl<L: Link> App<L> {
    pub fn new(link: L, root: &Path, w: u32, h: u32, state: State) -> Self {
        App::with_clock(link, root, w, h, state, Box::new(Instant::now))
    }

    pub fn with_clock(link: L, root: &Path, w: u32, h: u32, state: State, clock: Clock) -> Self {
        let now = clock();
        App {
            presenter: Presenter::new(link),
            root: root.to_path_buf(),
            state,
            fonts: Fonts::new(),
            clock,
            panel: (w, h),
            screen: Screen::Home,
            sheet: None,
            open: None,
            base: kit::page(),
            base_hits: Hits::new(),
            sheet_hits: Hits::new(),
            sheet_top: 0,
            float: None,
            bubble: None,
            shown: None,
            ink_box: None,
            touch_sent: Vec::new(),
            stale: false,
            touch: touch::Touch::default(),
            motion: motion::Motion::default(),
            pen: PenTracker::new(),
            pen_since: None,
            last_input: None,
            lib: library::Library::load(root, now),
            dirty: false,
            last_save: now.checked_sub(SAVE_INTERVAL).unwrap_or(now),
            closing: None,
            books: books::Books::default(),
            add: add::Add::new(now),
            told_active: None,
            rest: rest::Rest::default(),
            battery: crate::battery::Log::new(root),
            play: play::Play::new(root, now),
            read: read::Read::new(now),
            turns: turns::Turns::default(),
            menu: submenu::Menu::default(),
            paper: paper::Paper::default(),
            papers: papers::Papers::default(),
            pdf: pdf::PdfArea::default(),
            draw_ahead: false,
            write: write::Write::default(),
            export: export::Export::default(),
            receiver: crate::receiver::server(),
            wifi: crate::wifi::Wifi::absent(),
        }
    }

    fn now(&self) -> Instant {
        (self.clock)()
    }

    // ------------------------------------------------------------ open book

    fn text(&self) -> Option<&Reader> {
        match &self.open {
            Some(OpenBook::Text(r)) => Some(r),
            _ => None,
        }
    }

    fn pdf(&self) -> Option<&PdfReader> {
        match &self.open {
            Some(OpenBook::Pdf(r)) => Some(r),
            _ => None,
        }
    }

    /// The text reader with the fonts and the settings it needs, borrowed
    /// together.
    fn text_parts(&mut self) -> Option<(&mut Reader, &mut Fonts, Settings)> {
        let set = self.state.set;
        match &mut self.open {
            Some(OpenBook::Text(r)) => Some((r, &mut self.fonts, set)),
            _ => None,
        }
    }

    fn pdf_parts(&mut self) -> Option<(&mut PdfReader, &mut Fonts)> {
        match &mut self.open {
            Some(OpenBook::Pdf(r)) => Some((r, &mut self.fonts)),
            _ => None,
        }
    }

    fn kind(&self) -> Kind {
        match &self.open {
            Some(OpenBook::Pdf(r)) if r.is_picture_book() => Kind::Picture,
            Some(OpenBook::Pdf(_)) => Kind::Pdf,
            _ => Kind::Text,
        }
    }

    fn rel(&self) -> Option<String> {
        self.open.as_ref().map(|b| b.rel().to_string())
    }

    // --------------------------------------------------------------- saving

    fn save_now(&mut self) {
        if let Err(e) = self.state.save(&self.root) {
            eprintln!("folio-remarkable: saving state failed: {e}");
        } else {
            self.dirty = false;
            self.last_save = self.now();
        }
        self.lib.save(&self.root);
    }

    /// Notes the place of the open book. It is written now and then.
    fn note_place(&mut self) {
        if let Some(b) = &self.open {
            self.state.set_place(b.rel(), b.place());
            self.dirty = true;
        }
        self.note_paper_size();
    }

    fn save_sometimes(&mut self) {
        let since = self.now().saturating_duration_since(self.last_save);
        if self.dirty && since >= SAVE_INTERVAL {
            self.save_now();
        }
    }

    /// Writes the place and the highlights before slow work (a chapter, a
    /// new text size, a look at the folder), so a crash loses nothing.
    fn save_before_slow(&mut self) {
        self.note_place();
        self.save_marks();
        self.save_ink(true);
        self.save_games();
        if self.dirty {
            self.save_now();
        }
    }

    // -------------------------------------------------------------- drawing

    /// Draws the screen into `base`.
    fn draw_base(&mut self) {
        self.turns.drawn();
        let d: Drawn = match self.screen {
            Screen::Home => self.draw_home(),
            Screen::Books => self.draw_books(),
            Screen::Add => self.draw_add(),
            Screen::Games => self.draw_games(),
            Screen::Play => self.draw_play(),
            Screen::Export => self.draw_export(),
            Screen::End => self.draw_end(),
            Screen::Rest => self.draw_rest(),
            Screen::Closed => self.draw_closed(),
            Screen::Read if self.pdf().is_some() => self.draw_pdf(),
            Screen::Read => self.draw_read(),
        };
        self.base = d.canvas;
        self.base_hits = d.hits;
    }

    /// Draws the sheet, if any, and what floats, over the base.
    fn compose(&mut self) -> Canvas {
        if self.turns.behind() {
            self.draw_base();
        }
        let mut c = self.base.clone();
        self.sheet_hits = match self.sheet.clone() {
            None => Hits::new(),
            Some(s) => match s {
                Sheet::Tools | Sheet::Menu(_) | Sheet::Highlight(_) => self.draw_menu(&mut c, &s),
                Sheet::AddPages | Sheet::Done => self.draw_write_sheet(&mut c, &s),
                _ => self.draw_book_sheet(&mut c, &s),
            },
        };
        if self.sheet.is_some() {
            self.sheet_top = diff_rect(&self.base, &c).map_or(0, |r| r.1);
        }
        if let Some(f) = &self.float {
            screens::read::preview(&mut self.fonts, &mut c, &f.page, &f.title, &f.number);
        }
        if let Some(b) = &self.bubble {
            screens::read::message(&mut self.fonts, &mut c, &b.text);
        }
        c
    }

    /// Draws everything and presents the whole page.
    fn show(&mut self, mode: i32) -> io::Result<()> {
        self.stale = false;
        self.draw_base();
        let c = self.compose();
        let r = self.present(c, None, mode);
        self.sync_ink();
        r
    }

    /// Draws everything and presents what changed.
    fn update(&mut self) -> io::Result<()> {
        self.stale = false;
        self.draw_base();
        let c = self.compose();
        let r = self.present_changes(c, MODE_CONTENT);
        self.sync_ink();
        r
    }

    /// Draws the sheet and what floats again, over the same page, fast.
    fn update_sheet(&mut self) -> io::Result<()> {
        let c = self.compose();
        let r = self.present_changes(c, MODE_UI);
        self.sync_ink();
        r
    }

    /// Lays a sheet over the page, in place of the one there.
    fn open_sheet(&mut self, s: Sheet) -> io::Result<()> {
        self.sheet = Some(s);
        self.pen.reset();
        self.update_sheet()
    }

    /// Takes the sheet away. The page under it is as it was.
    fn shut(&mut self) -> io::Result<()> {
        if self.sheet.take().is_none() {
            return Ok(());
        }
        let c = self.compose();
        let r = self.present_changes(c, MODE_CONTENT);
        self.sync_ink();
        r
    }

    /// Shows a message for `ms`; the idle work takes it away.
    fn say(&mut self, text: impl Into<String>, ms: u64) -> io::Result<()> {
        self.bubble = Some(Bubble {
            text: text.into(),
            until: self.now() + Duration::from_millis(ms),
        });
        self.update_sheet()
    }

    /// Presents `canvas`, or its part `rect`, on the real panel.
    fn present(&mut self, canvas: Canvas, rect: Option<Box4>, mode: i32) -> io::Result<()> {
        self.view_presented();
        if rect.is_none() {
            self.ink_box = None;
        }
        // Whatever comes on the panel ends a sweep.
        self.turns.end_sweep();
        self.shown = Some(canvas.clone());
        self.pressed_is_gone();
        let (w, h) = self.panel;
        let same = (w as i32, h as i32) == (W, H);
        let canvas = if same { canvas } else { fit(&canvas, w, h) };
        let rect = rect.map(|r| if same { r } else { to_panel(r, w, h) });
        self.presenter.present(match rect {
            None => PendingScreen::full(canvas, mode),
            Some(r) => {
                let mut p = PendingScreen::partial(canvas, r);
                p.mode = mode;
                p
            }
        })
    }

    /// The panel has a picture.
    fn on_presented(&mut self, seq: i32) -> io::Result<()> {
        let before = self.presenter.waits_for();
        self.presenter.on_presented(seq)?;
        if self.presenter.waits_for() != before {
            self.view_seen();
        }
        // A scrub move noted while a step was outstanding gets its
        // knob now, for the newest share, not at the next rest.
        self.knob_catchup()
    }

    /// When the next timed piece of work is due: a sweep step, a
    /// movement step or a resting finger's small page. `None` when
    /// nothing is moving, so the run loop sleeps undisturbed then.
    fn next_due(&self) -> Option<Instant> {
        let now = self.now();
        [
            self.turns.sweep_due(),
            self.motion.due_at(now),
            self.scrub_due(),
            self.play_due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Presents `rect` of the picture already shown, in place: the
    /// caller changed that canvas step by step, so there is nothing to
    /// clone or compose. Ends no sweep and forgets no pressed button;
    /// callers that must do either say so themselves. The frame rule
    /// still holds: [`Presenter::present_ref`] queues a copy while a
    /// PRESENT is outstanding.
    fn present_shown(&mut self, rect: kit::Rect, mode: i32) -> io::Result<()> {
        self.view_presented();
        let Some(c) = &self.shown else {
            return Ok(());
        };
        // As in `present`: a panel of another size (only tests have
        // one) gets the scaled picture and rectangle. On the tablet
        // the panel is the page, and the canvas goes by reference.
        let (w, h) = self.panel;
        if (w as i32, h as i32) == (W, H) {
            self.presenter
                .present_ref(c, Some((rect.x, rect.y, rect.w, rect.h)), mode)
        } else {
            let fitted = fit(c, w, h);
            let r = to_panel((rect.x, rect.y, rect.w, rect.h), w, h);
            self.presenter.present_ref(&fitted, Some(r), mode)
        }
    }

    /// Presents everything that differs from what is shown, as one
    /// rectangle, and the live ink with it.
    fn present_changes(&mut self, canvas: Canvas, mode: i32) -> io::Result<()> {
        let changed = match &self.shown {
            Some(old) => diff_rect(old, &canvas),
            None => return self.present(canvas, None, MODE_CONTENT),
        };
        let rect = match (changed, self.ink_box.take()) {
            (Some(a), Some(b)) => rect_union(a, b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => return Ok(()),
        };
        self.present(canvas, Some(rect), mode)
    }

    /// Takes the ink of a stroke that marked nothing off the panel.
    fn clear_ink(&mut self) -> io::Result<()> {
        match (self.ink_box, self.shown.clone()) {
            (Some(_), Some(canvas)) => self.present_changes(canvas, MODE_CONTENT),
            _ => Ok(()),
        }
    }

    /// Tells the shell where the pen leaves ink now, and how it looks. Only
    /// a page with nothing over it takes any; its area says where and how.
    fn sync_ink(&mut self) {
        let msg = match self.reading() {
            true if self.pdf().is_some() => self.write_ink(),
            true => self.read_ink(),
            false => None,
        };
        let (w, h) = self.panel;
        let (rects, style, width) = msg.unwrap_or_default();
        self.sync_touch(&rects);
        let rects: Vec<Box4> = rects
            .iter()
            .map(|r| to_panel((r.x, r.y, r.w, r.h), w, h))
            .collect();
        for m in Msg::ink_tool(&rects, style, width * w as i32 / W) {
            let _ = self.presenter.link.send_msg(&m);
        }
    }

    /// Buttons standing inside an INK area (Undo and Writing tools after
    /// writing outside Write mode, Show question in Write mode, the page
    /// map): the base hits that meet an ink rectangle, plus the map.
    /// Outside every INK area they need no naming; with no ink (a sheet
    /// open, another screen) there is nothing to name.
    fn touch_rects(&self, ink: &[kit::Rect]) -> Vec<kit::Rect> {
        if ink.is_empty() || !self.reading() {
            return Vec::new();
        }
        let meets = |r: &kit::Rect| {
            r.w > 0
                && r.h > 0
                && ink.iter().any(|a| {
                    r.x < a.right() && a.x < r.right() && r.y < a.bottom() && a.y < r.bottom()
                })
        };
        let mut out: Vec<kit::Rect> = self
            .base_hits
            .0
            .iter()
            .map(|h| h.rect)
            .filter(|r| meets(r))
            .take(TOUCH_RECTS_MAX)
            .collect();
        if out.len() < TOUCH_RECTS_MAX {
            if let Some(m) = self.pdf().and_then(|r| r.map_area()) {
                if meets(&m) {
                    out.push(m);
                }
            }
        }
        out
    }

    /// Tells the shell the touch areas, only when they changed: its palm
    /// filter judges a touch by where it begins (pen/palm.h).
    fn sync_touch(&mut self, ink: &[kit::Rect]) {
        let (w, h) = self.panel;
        let want: Vec<Box4> = self
            .touch_rects(ink)
            .iter()
            .map(|r| to_panel((r.x, r.y, r.w, r.h), w, h))
            .collect();
        if want == self.touch_sent {
            return;
        }
        self.touch_sent = want.clone();
        for m in Msg::touch_areas(&want) {
            let _ = self.presenter.link.send_msg(&m);
        }
    }

    // -------------------------------------------------------------- screens

    /// A page is on screen with nothing over it.
    fn reading(&self) -> bool {
        self.screen == Screen::Read
            && self.open.is_some()
            && self.sheet.is_none()
            && !self.read.tip
            && self.float.is_none()
    }

    /// Goes to a screen. Every change of screen comes through here.
    pub(crate) fn go(&mut self, to: Screen) -> io::Result<()> {
        self.save_before_slow();
        let from = self.screen;
        if from == Screen::Add {
            self.leave_add();
        }
        if from == Screen::Export {
            self.leave_export();
        }
        if from == Screen::Read {
            self.leave_read();
        }
        if from == Screen::Play {
            self.leave_play();
        }
        self.sheet = None;
        self.float = None;
        self.bubble = None;
        self.pen.reset();
        self.pen_since = None;
        self.touch.reset();
        self.drop_motion();
        // Read needs a book, and Play a game.
        self.screen = match to {
            Screen::Read if self.open.is_none() => Screen::Home,
            Screen::Play if self.play.cur.is_none() => Screen::Games,
            s => s,
        };
        match self.screen {
            Screen::Home => self.enter_home(),
            Screen::Books => self.enter_books(from),
            Screen::Add => self.enter_add(),
            Screen::Export => self.enter_export(),
            Screen::End => self.enter_end(),
            Screen::Rest => self.enter_rest(from),
            Screen::Read => self.enter_read(),
            Screen::Games | Screen::Play | Screen::Closed => {}
        }
        self.show(MODE_FULL)
    }

    /// Does what a touch area says.
    pub(crate) fn act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Go(s) => self.go(s),
            Act::Open(rel) => self.open_book(&rel, false),
            Act::Restart(rel) => self.open_book(&rel, true),
            Act::Rest => self.go(Screen::Rest),
            Act::CloseFolio => self.close_folio(),
            Act::Shut => self.shut(),
            Act::Menu(tab) => self.open_menu(tab),
            Act::Mark => self.toggle_mark(),
            Act::Books(a) => self.books_act(a),
            Act::Add(a) => self.add_act(a),
            Act::Read(a) => self.read_act(a),
            Act::Menus(a) => self.menu_act(a),
            Act::Pdf(a) => self.pdf_act(a),
            Act::Write(a) => self.write_act(a),
            Act::Export(a) => self.export_act(a),
            Act::Games(a) => self.games_act(a),
        }
    }

    /// Start: Home, with the sky. The last book leads it.
    pub fn start(&mut self) -> io::Result<()> {
        self.start_sky();
        self.go(Screen::Home)
    }

    /// One slice of work between messages. `quiet`: nothing waits on the
    /// socket. Presents what changed, never while the pen or a finger is
    /// down.
    pub(crate) fn idle(&mut self, quiet: bool) -> io::Result<()> {
        self.poll_hold()?;
        self.motion_idle()?;
        self.play_flush()?;
        self.save_games_sometimes();
        // A finger resting on the scrub line, and a sweep between its
        // steps, are work that waits for a pause between messages.
        self.scrub_idle()?;
        self.sweep_on()?;
        if quiet {
            self.settle()?;
            self.turns.calm();
        }
        self.wifi.poll();
        self.note_wifi();
        // Before those that have Wi-Fi for themselves.
        self.paper_idle()?;
        self.add_idle()?;
        self.export_idle(quiet)?;
        self.tell_active()?;
        self.write_idle()?;
        if self.may_count() {
            self.count_idle();
        }
        if quiet {
            self.pdf_idle()?;
            self.thumbs_idle()?;
        }
        self.library_idle();
        let moves = self.is_moving() || self.turns.sweeping() || self.write_pen_busy();
        if self.pen.is_active() || self.touch.is_active() || moves {
            return Ok(());
        }
        if self.bubble.as_ref().is_some_and(|b| self.now() >= b.until) {
            self.bubble = None;
            let c = self.compose();
            self.present_changes(c, MODE_CONTENT)?;
        }
        if self.stale {
            // A page of a PDF shows no numbers that land later; the covers
            // in the Home menu over it do.
            if self.screen == Screen::Read && self.pdf().is_some() {
                self.stale = false;
                return self.update_sheet();
            }
            return self.update();
        }
        Ok(())
    }
}

// ----------------------------------------------------------------- panel

/// The page scaled to another panel (only tests have one).
fn fit(c: &Canvas, w: u32, h: u32) -> Canvas {
    let mut out = Canvas::new(w, h);
    let all = kit::Rect::new(0, 0, w as i32, h as i32);
    screens::read::shrink(&mut out, all, c);
    out
}

fn to_panel(r: Box4, w: u32, h: u32) -> Box4 {
    let (w, h) = (w as i32, h as i32);
    let (x0, y0) = (r.0 * w / W, r.1 * h / H);
    let x1 = ((r.0 + r.2) * w + W - 1) / W;
    let y1 = ((r.1 + r.3) * h + H - 1) / H;
    (x0, y0, x1.min(w) - x0, y1.min(h) - y0)
}

/// `a == b`, eight bytes at a time. The static build's `memcmp` goes byte by
/// byte: 16 million steps for one screen, a quarter of opening the tools.
fn same_row(a: &[u8], b: &[u8]) -> bool {
    let ((wa, ra), (wb, rb)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let word = |w: &[u8; 8]| u64::from_ne_bytes(*w);
    a.len() == b.len() && ra == rb && wa.iter().zip(wb).all(|(a, b)| word(a) == word(b))
}

/// Smallest `(x, y, w, h)` holding every pixel that differs between two
/// pictures of the same size.
fn diff_rect(a: &Canvas, b: &Canvas) -> Option<Box4> {
    let w = a.width.max(1) as usize;
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0, None, 0);
    for (y, (ra, rb)) in a.pixels.chunks(w).zip(b.pixels.chunks(w)).enumerate() {
        if same_row(ra, rb) {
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

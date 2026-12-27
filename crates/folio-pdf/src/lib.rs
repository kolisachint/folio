//! PDF pages as 8-bit gray images for a 1404x1872, 226 ppi, 16-level
//! e-ink screen (reMarkable 2).
//!
//! Thin wrapper over `folio_parse::pdf::PdfDoc` (hayro rasterization) with
//! what the tablet needs: finding the margins ([`margins`]), a page placed
//! in a view ([`Pdf::frame`], [`Pdf::print`]), an e-ink tone curve, a
//! byte-bounded cache of renderings, and writing a new PDF ([`export`]).
//!
//! Coordinates: a page is [`PAGE_UNITS`] wide, origin at the top left of the
//! (rotated) page, y down. [`Placement`] converts between page units and
//! screen pixels, so a pen stroke is kept in page units and never in pixels.
//!
//! Safety: files are capped in size and pages in count before parsing,
//! every raster is capped in pixels before rendering, and every call
//! that touches the parser/rasterizer is wrapped in `catch_unwind` at
//! this API edge, so a hostile or damaged file yields [`Error`], never
//! a panic. Nothing outside the path given to [`Pdf::open`] is opened.
//! There is no wall-clock timeout: hayro renders synchronously, and
//! the pixel caps are what bound the work one call can do.
//!
//! [`Pdf::start_helper`] adds a thread that looks at pages and draws them
//! before they are needed. What it makes is, pixel for pixel, what the
//! caller would have made.

pub mod export;
mod helper;
pub mod margins;
mod tone;

pub use margins::{Frame, Margins, Placement, Survey, PAGE_UNITS, ZOOMS};

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use folio_layout::GrayImage;
use folio_parse::pdf::hayro_syntax::content::ops::TypedInstruction;
use folio_parse::pdf::hayro_syntax::object::dict::keys::{SUBTYPE, WIDTH};
use folio_parse::pdf::hayro_syntax::object::{Array, Dict, Name, Object, Rect};
use folio_parse::pdf::hayro_syntax::page::Rotation;
use folio_parse::pdf::{PdfDoc, PdfError};
use helper::{Done, Helper, Task};
use margins::PageInk;

/// Screen width in pixels (reMarkable 2).
pub const SCREEN_W: u32 = 1404;
/// Screen height in pixels (reMarkable 2).
pub const SCREEN_H: u32 = 1872;
/// Screen resolution in pixels per inch (reMarkable 2).
pub const SCREEN_PPI: u32 = 226;

/// Default raster-cache budget in bytes. A full-screen fit is at most
/// 1404*1872 = 2.6 MB, so this holds either many fits or a few zoomed
/// regions, and stays a small share of the tablet's ~750 MB free RAM.
pub const DEFAULT_CACHE_BYTES: usize = 48 * 1024 * 1024;
/// Largest PDF file opened, in bytes. The bytes stay in memory while
/// the document is open, so this caps RAM as well as parse time.
pub const MAX_PDF_BYTES: u64 = 128 * 1024 * 1024;
/// Most pages in one document. Past this the file is refused whole.
pub const MAX_PAGES: usize = 100_000;
/// Most pixels in one raster (a region or a fit canvas). A full screen
/// is 2.6 MP; 16 MP leaves room for a zoom-4 region of the screen.
pub const MAX_RASTER_PIXELS: u64 = 16_000_000;
/// Largest side of one raster, in pixels.
pub const MAX_DIM: u32 = 8192;
/// Most pixels per point a page may claim: a page side past this is
/// not a page anyone prints, and scaling arithmetic on it is hostile.
pub const MAX_PAGE_POINTS: f32 = 1_000_000.0;
/// Most renderings remembered as failed by the helper.
const MAX_FAILED: usize = 32;
/// Most notes of a page looked at for a link.
const MAX_LINKS: usize = 5000;
/// Most small pictures kept for [`Pdf::small_kept`].
const MAX_SMALLS: usize = 4;
#[derive(Debug)]
pub enum Error {
    /// The file could not be read (missing, a directory, permissions).
    Io(io::Error),
    /// Zero bytes: nothing to read.
    Empty,
    /// Not a readable PDF (truncated, broken, implausible geometry),
    /// or the rasterizer panicked and was caught at the API edge.
    Damaged(String),
    /// Encrypted; there is no password UI.
    Password,
    /// Past [`MAX_PDF_BYTES`] or [`MAX_PAGES`]; refused before parsing.
    TooLarge(String),
    /// Page out of range, a zero/oversized canvas, a bad zoom.
    InvalidArgument(String),
    /// An export was stopped by its caller.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "can't read the file: {e}"),
            Error::Empty => write!(f, "the file is empty"),
            Error::Damaged(d) => write!(f, "the file is damaged ({d})"),
            Error::Password => write!(f, "the file needs a password"),
            Error::TooLarge(d) => write!(f, "the file is too large ({d})"),
            Error::InvalidArgument(d) => write!(f, "bad request: {d}"),
            Error::Cancelled => write!(f, "stopped"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

fn damaged(detail: &str) -> Error {
    Error::Damaged(detail.to_string())
}

fn invalid(detail: &str) -> Error {
    Error::InvalidArgument(detail.to_string())
}

/// Runs `f` and turns a panic into [`Error::Damaged`]. The default
/// panic hook still prints the panic message; the payload is dropped.
fn guard<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => Err(damaged("renderer panicked")),
    }
}

/// Which part of which page a rendering holds, and how large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Key {
    page: usize,
    /// Pixels per point.
    scale_bits: u32,
    /// The rendering's top left corner, in pixels from the page's.
    x: i64,
    y: i64,
    w: u32,
    h: u32,
}

impl Key {
    /// Bytes its rendering takes.
    fn bytes(&self) -> usize {
        self.w as usize * self.h as usize
    }

    /// Where `o` lies inside this rendering, if all of it does.
    fn holds(&self, o: &Key) -> Option<(u32, u32)> {
        let (dx, dy) = (o.x - self.x, o.y - self.y);
        (self.page == o.page
            && self.scale_bits == o.scale_bits
            && dx >= 0
            && dy >= 0
            && dx + i64::from(o.w) <= i64::from(self.w)
            && dy + i64::from(o.h) <= i64::from(self.h))
        .then_some((dx as u32, dy as u32))
    }
}

/// A view of a page: the page, where it lies, its size, and how many pixels
/// more on every side.
pub type View = (usize, Placement, (u32, u32), (u32, u32));

/// A rendering that holds the view asked for: the view's top left corner is
/// pixel `(x, y)` of `image`. 0 black, 255 white, the panel's 16 levels.
pub struct Print<'a> {
    pub image: &'a GrayImage,
    pub x: u32,
    pub y: u32,
}

impl Print<'_> {
    /// `n` pixels of row `row` of the view.
    pub fn row(&self, row: u32, n: u32) -> &[u8] {
        let at = ((self.y + row) * self.image.w + self.x) as usize;
        &self.image.pixels[at..at + n as usize]
    }
}

/// Where a link in a PDF leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTo {
    Page(usize),
    /// A `folio:` address, without that: something for the app to do.
    Folio(String),
}

/// An open PDF. Owns the file bytes (inside `PdfDoc`) and the raster
/// cache. Not `Sync`: rendering borrows the hayro document mutably
/// through the cache, like the Kindle reader's `Book`.
pub struct Pdf {
    doc: PdfDoc,
    title: Option<String>,
    author: Option<String>,
    /// Ink of pages looked at for the margins, and what it adds up to.
    page_ink: HashMap<usize, PageInk>,
    survey: Option<Survey>,
    /// Newest first; the front entry is what's on screen.
    cache: Vec<(Key, GrayImage)>,
    cache_cap: usize,
    /// Print is drawn a little bolder.
    darker: bool,
    /// Draws ahead on a thread of its own, once started.
    helper: Option<Helper>,
    /// Renderings the helper could not make, each with its `darker`: not
    /// asked for again. Newest last.
    failed: Vec<(Key, bool)>,
    /// Small pictures, each with its `darker`; the latest used first.
    smalls: Vec<(Key, bool, GrayImage)>,
    /// Pages looked at or drawn on the caller's thread.
    inline: Cell<u64>,
}

impl Pdf {
    /// Opens the PDF at `path` with the default cache budget
    /// ([`DEFAULT_CACHE_BYTES`]). Only `path` itself is opened.
    pub fn open(path: &Path) -> Result<Pdf, Error> {
        Pdf::open_with_cache_bytes(path, DEFAULT_CACHE_BYTES)
    }

    /// As [`Pdf::open`] with a custom cache budget in bytes. The
    /// budget is soft in one direction only: the newest entry is
    /// always kept, even if it alone exceeds the budget, so a single
    /// screen-sized fit works with a tiny budget; older entries are
    /// evicted LRU-first until the rest fits.
    pub fn open_with_cache_bytes(path: &Path, cache_bytes: usize) -> Result<Pdf, Error> {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        if len == 0 {
            return Err(Error::Empty);
        }
        if len > MAX_PDF_BYTES {
            return Err(Error::TooLarge(format!(
                "{len} bytes over the {MAX_PDF_BYTES}"
            )));
        }
        // Re-check while reading: the file may grow between the
        // metadata call and the read.
        let mut data = Vec::with_capacity(len.min(MAX_PDF_BYTES) as usize);
        file.by_ref()
            .take(MAX_PDF_BYTES + 1)
            .read_to_end(&mut data)?;
        if data.is_empty() {
            return Err(Error::Empty);
        }
        if data.len() as u64 > MAX_PDF_BYTES {
            return Err(Error::TooLarge(format!(
                "{MAX_PDF_BYTES} bytes passed while reading"
            )));
        }
        let (doc, title, author, pages) = guard(|| {
            let doc = PdfDoc::open(data).map_err(|e| match e {
                PdfError::Encrypted => Error::Password,
                PdfError::Invalid => damaged("not a readable PDF"),
            })?;
            let pages = doc.page_count();
            let (title, author) = doc.meta();
            Ok((doc, title, author, pages))
        })?;
        if pages > MAX_PAGES {
            return Err(Error::TooLarge(format!(
                "{pages} pages over the {MAX_PAGES}"
            )));
        }
        Ok(Pdf {
            doc,
            title,
            author,
            page_ink: HashMap::new(),
            survey: None,
            cache: Vec::new(),
            cache_cap: cache_bytes,
            darker: false,
            helper: None,
            failed: Vec::new(),
            smalls: Vec::new(),
            inline: Cell::new(0),
        })
    }

    /// The same file opened again with its own caches, sharing the file
    /// bytes. For work on another thread: an export, or finding the margins.
    pub fn reopen(&self) -> Result<Pdf, Error> {
        let doc = guard(|| self.doc.reopen().map_err(|_| damaged("not a readable PDF")))?;
        Ok(Pdf {
            doc,
            title: self.title.clone(),
            author: self.author.clone(),
            page_ink: HashMap::new(),
            survey: self.survey.clone(),
            cache: Vec::new(),
            cache_cap: self.cache_cap,
            darker: self.darker,
            helper: None,
            failed: Vec::new(),
            smalls: Vec::new(),
            inline: Cell::new(0),
        })
    }

    /// Starts a thread that looks at pages and draws them ahead. It runs
    /// `prepare` first (to lower its priority, say) and opens the file for
    /// itself. If it cannot, everything goes on on the caller's thread.
    pub fn start_helper(&mut self, prepare: fn()) {
        if self.helper.is_none() {
            let data = self.doc.syntax().data().clone();
            self.helper = Helper::start(data, prepare);
        }
    }

    /// Whether there is a thread to draw ahead.
    pub fn has_helper(&self) -> bool {
        self.helper.is_some()
    }

    /// Whether the helper has something to do still.
    pub fn helper_busy(&self) -> bool {
        self.helper.as_ref().is_some_and(Helper::busy)
    }

    /// Tasks given to the helper so far.
    pub fn helper_asked(&self) -> u64 {
        self.helper.as_ref().map_or(0, Helper::asked)
    }

    /// Pages looked at or drawn on the caller's thread so far.
    pub fn inline_renders(&self) -> u64 {
        self.inline.get()
    }

    /// Whether the helper is at something, or has finished something that is
    /// not taken in yet ([`Pdf::take_in`]).
    pub fn helper_pending(&self) -> bool {
        self.helper.as_ref().is_some_and(Helper::pending)
    }

    /// Takes in what the helper has finished. Never renders.
    pub fn take_in(&mut self) {
        self.collect();
    }

    fn collect(&mut self) {
        let Some(h) = &self.helper else {
            return;
        };
        let (done, dead) = h.take();
        for d in done {
            match d {
                Done::Look(page, ink) => self.note_ink(page, ink),
                Done::Draw(key, darker, None) | Done::Small(key, darker, None) => {
                    if self.failed.len() >= MAX_FAILED {
                        self.failed.remove(0);
                    }
                    self.failed.push((key, darker));
                }
                Done::Small(key, darker, Some(image)) => self.keep_small(key, darker, image),
                Done::Draw(key, darker, Some(image)) => {
                    let front = self.cache.first().map_or(0, |e| e.1.pixels.len());
                    let held = self.cache.iter().any(|e| e.0.holds(&key).is_some());
                    if darker == self.darker && !held && key.bytes() + front <= self.cache_cap {
                        // Behind the one on the screen.
                        self.keep(1, key, image);
                    }
                }
            }
        }
        if dead {
            self.helper = None;
        }
    }

    /// Size of the file in bytes.
    pub fn file_bytes(&self) -> u64 {
        self.doc.syntax().data().as_ref().len() as u64
    }

    /// Number of pages.
    pub fn page_count(&self) -> usize {
        self.doc.page_count()
    }

    /// Document title from the Info dict, if the file carries one.
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// Document author from the Info dict, if the file carries one.
    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    /// Size of `page` in points (crop box, rotation applied).
    pub fn page_size(&self, page: usize) -> Result<(f32, f32), Error> {
        self.doc_page_size(page)
    }

    fn doc_page_size(&self, page: usize) -> Result<(f32, f32), Error> {
        page_size_of(&self.doc, page)
    }

    /// Where a link at `(x, y)` on `page` leads, in page units
    /// ([`PAGE_UNITS`] wide, y down); `slack` widens every link, for fingers.
    /// The smallest link there wins. Only links to a page of this file that
    /// say so directly are followed, and `folio:` ones: not the web, not a
    /// destination by name, and none on a turned page.
    pub fn link_at(&self, page: usize, (x, y): (f32, f32), slack: f32) -> Option<LinkTo> {
        guard(|| Ok(link_at(&self.doc, page, (x, y), slack)))
            .ok()
            .flatten()
    }

    /// The pages with a link to `folio:word`; none unless the first page has
    /// one, so that other files are not searched.
    pub fn pages_with(&self, word: &str) -> Vec<usize> {
        let has = |page: usize| {
            let pages = self.doc.syntax().pages();
            let notes = pages.get(page).and_then(|p| p.raw().get::<Array>("Annots"));
            notes.is_some_and(|n| {
                n.iter::<Dict>()
                    .take(MAX_LINKS)
                    .any(|a| folio_word(&a).as_deref() == Some(word))
            })
        };
        guard(|| {
            Ok(match has(0) {
                true => (0..self.doc.page_count()).filter(|p| has(*p)).collect(),
                false => Vec::new(),
            })
        })
        .unwrap_or_default()
    }

    /// Looks at one more page to find the margins, and returns whether that
    /// was the last one. At most [`margins::SURVEY_PAGES`] calls render
    /// anything, so an idle moment can carry the work. A page that does not
    /// render counts as blank.
    pub fn survey_step(&mut self) -> bool {
        self.collect();
        if self.survey.is_some() {
            return true;
        }
        if let Some(next) = self.unseen_sample() {
            self.look_at(next);
        }
        self.assemble_survey()
    }

    /// [`Pdf::survey_step`] with the helper looking at the pages: nothing is
    /// rendered here, and `false` may only mean "not yet". Without a helper
    /// it is [`Pdf::survey_step`].
    pub fn survey_ahead(&mut self) -> bool {
        self.collect();
        if self.helper.is_none() {
            return self.survey_step();
        }
        if self.survey.is_some() || self.assemble_survey() {
            return true;
        }
        if let Some(next) = self.unseen_sample() {
            self.look_ahead(next);
        }
        false
    }

    /// The next page to look at for the survey.
    fn unseen_sample(&self) -> Option<usize> {
        margins::sample(self.doc.page_count())
            .into_iter()
            .find(|p| !self.page_ink.contains_key(p))
    }

    /// Makes the survey if every page it needs has been looked at.
    fn assemble_survey(&mut self) -> bool {
        if self.unseen_sample().is_some() {
            return false;
        }
        let pages = self.doc.page_count();
        let seen = margins::sample(pages)
            .iter()
            .map(|p| (*p, self.page_ink[p].clone()))
            .collect();
        self.survey = Some(Survey::new(pages, self.file_bytes(), seen));
        true
    }

    /// Whether the margins of `page` were looked for.
    pub fn is_seen(&self, page: usize) -> bool {
        self.page_ink.contains_key(&page)
            || self.survey.as_ref().is_some_and(|s| s.seen(page).is_some())
    }

    /// Has the helper look at `page`, so that [`Pdf::frame`] need not. `true`:
    /// that is asked for or under way. `false`: the page is known already, or
    /// there is no helper.
    pub fn look_ahead(&mut self, page: usize) -> bool {
        self.collect();
        if self.is_seen(page) {
            return false;
        }
        let Some(h) = &self.helper else {
            return false;
        };
        h.offer(Task::Look(page));
        true
    }

    /// The margins of this file; finishes [`Pdf::survey_step`] if needed.
    pub fn survey(&mut self) -> &Survey {
        while !self.survey_step() {}
        self.survey.as_ref().expect("survey_step finished")
    }

    /// The margins if they are known already.
    pub fn known_survey(&self) -> Option<&Survey> {
        self.survey.as_ref()
    }

    /// Hands over a stored survey. Refused (`false`) when it was made from
    /// another file.
    pub fn set_survey(&mut self, survey: Survey) -> bool {
        let fits = survey.fits(self.doc.page_count(), self.file_bytes());
        if fits {
            self.survey = Some(survey);
        }
        fits
    }

    fn look_at(&mut self, page: usize) {
        self.inline.set(self.inline.get() + 1);
        let found = look(&self.doc, page);
        self.note_ink(page, found);
    }

    fn note_ink(&mut self, page: usize, found: PageInk) {
        // Bounded: only the sample plus recent pages are kept.
        if self.page_ink.len() > 256 {
            self.page_ink.clear();
        }
        self.page_ink.insert(page, found);
    }

    /// Height of `page` in page units ([`PAGE_UNITS`] wide).
    pub fn page_units_height(&self, page: usize) -> Result<f32, Error> {
        let (w, h) = self.doc_page_size(page)?;
        Ok(h * PAGE_UNITS / w)
    }

    /// What of `page` a `vw` x `vh` view shows at zoom 1, and how large.
    /// `ink` holds, for every page written on, its index and the box of the
    /// ink in page units: ink outside a box makes the box larger, and all
    /// pages share the smaller scale. Finishes the survey if it is not done.
    pub fn frame(
        &mut self,
        page: usize,
        margins: Margins,
        (vw, vh): (u32, u32),
        ink: &[(usize, [f32; 4])],
    ) -> Result<Frame, Error> {
        validate_dims(vw, vh)?;
        let page_h = self.page_units_height(page)?;
        let (vw, vh) = (vw as f32, vh as f32);
        if margins == Margins::Printed || vw < 200.0 || vh < 200.0 {
            return Ok(Frame::whole(page_h, vw, vh));
        }
        self.survey();
        if !self.is_seen(page) {
            if let Some(h) = &self.helper {
                let it = |t: &Task| *t == Task::Look(page);
                h.claim(it, it);
                self.collect();
            }
            if !self.page_ink.contains_key(&page) {
                self.look_at(page);
            }
        }
        let survey = self.survey.as_ref().expect("made above");
        let own = survey.seen(page).unwrap_or_else(|| &self.page_ink[&page]);
        let f = survey.frame(page, own, margins, (vw, vh), ink);
        if !(f.scale.is_finite() && f.scale > 0.0 && f.shown.iter().all(|v| v.is_finite())) {
            return Ok(Frame::whole(page_h, vw, vh));
        }
        Ok(f)
    }

    /// The print of the `w` x `h` view that `at` places `page` in, white
    /// outside the page. The page's place is rounded to whole pixels; use
    /// [`Placement::snapped`] for the ink.
    ///
    /// A view inside a rendering that is there already is cut out of it: the
    /// same letters drawn from another corner can differ by one of the 16
    /// grays at their edges, and a page must not shimmer when it moves.
    pub fn print(
        &mut self,
        page: usize,
        at: &Placement,
        w: u32,
        h: u32,
    ) -> Result<Print<'_>, Error> {
        self.collect();
        let key = self.key(page, at, (w, h), (0, 0))?;
        if !self.holds(&key) {
            if let Some(h) = &self.helper {
                let darker = self.darker;
                // Worth waiting for: not much more than what is asked for.
                h.claim(
                    |t| {
                        matches!(t, Task::Draw(k, d) if *d == darker
                        && k.holds(&key).is_some()
                        && k.bytes() * 4 <= key.bytes() * 5)
                    },
                    |t| matches!(t, Task::Draw(k, _) if k.holds(&key).is_some()),
                );
                self.collect();
            }
        }
        let i = match self.cache.iter().position(|e| e.0.holds(&key).is_some()) {
            Some(i) => i,
            None => {
                let image = self.draw(&key)?;
                self.keep(0, key, image);
                0
            }
        };
        let e = self.cache.remove(i);
        self.cache.insert(0, e);
        let (k, image) = &self.cache[0];
        let (x, y) = k.holds(&key).unwrap_or_default();
        Ok(Print { image, x, y })
    }

    /// Whether a view can be printed without drawing anything.
    pub fn is_drawn(&mut self, page: usize, at: &Placement, w: u32, h: u32) -> bool {
        self.collect();
        self.key(page, at, (w, h), (0, 0))
            .is_ok_and(|key| self.holds(&key))
    }

    /// Draws a view, with `room` pixels more on every side, before it is
    /// needed. `false`: it was there, or it would push out what is on the
    /// screen, or it cannot be drawn.
    ///
    /// With a helper nothing is rendered here: `true` means that the helper
    /// is at work, on this view or on one asked for before (then ask again
    /// later).
    pub fn print_ahead(
        &mut self,
        page: usize,
        at: &Placement,
        (w, h): (u32, u32),
        room: (u32, u32),
    ) -> Result<bool, Error> {
        self.collect();
        let key = self.key(page, at, (w, h), room)?;
        if !self.worth_drawing(&key) {
            return Ok(false);
        }
        if let Some(h) = &self.helper {
            h.offer(Task::Draw(key, self.darker));
            return Ok(true);
        }
        let image = self.draw(&key)?;
        // Behind the one on the screen, which stays the first choice.
        self.keep(1, key, image);
        Ok(true)
    }

    /// Whether the helper has on its way a rendering that holds this view.
    pub fn is_coming(&mut self, page: usize, at: &Placement, w: u32, h: u32) -> bool {
        self.collect();
        let Ok(key) = self.key(page, at, (w, h), (0, 0)) else {
            return false;
        };
        let darker = self.darker;
        self.helper
            .as_ref()
            .is_some_and(|h| h.coming(|k, d| d == darker && k.holds(&key).is_some()))
    }

    /// Says which views are still wanted, the most wanted first: what holds
    /// them is the last to go when room is needed. Nothing is rendered.
    pub fn hold_on_to(&mut self, views: &[View]) {
        // Behind the one on the screen, which stays where it is.
        let mut next = 1;
        for (page, at, size, room) in views {
            let Ok(key) = self.key(*page, at, *size, *room) else {
                continue;
            };
            match self.cache.iter().position(|e| e.0.holds(&key).is_some()) {
                Some(i) if i >= next => {
                    let e = self.cache.remove(i);
                    self.cache.insert(next, e);
                    next += 1;
                }
                _ => {}
            }
        }
    }

    fn holds(&self, key: &Key) -> bool {
        self.cache.iter().any(|e| e.0.holds(key).is_some())
    }

    /// Not there, not known to fail, and room for it beside what is on the
    /// screen.
    fn worth_drawing(&self, key: &Key) -> bool {
        let front = self.cache.first().map_or(0, |e| e.1.pixels.len());
        !self.holds(key)
            && key.bytes() + front <= self.cache_cap
            && !self.failed.contains(&(*key, self.darker))
    }

    /// [`Pdf::print`] as a picture of its own.
    pub fn render_placed(
        &mut self,
        page: usize,
        at: &Placement,
        w: u32,
        h: u32,
    ) -> Result<GrayImage, Error> {
        let p = self.print(page, at, w, h)?;
        let mut pixels = Vec::with_capacity(w as usize * h as usize);
        for row in 0..h {
            pixels.extend_from_slice(p.row(row, w));
        }
        Ok(GrayImage { w, h, pixels })
    }

    /// The whole of `page` as a small picture, at most `w` x `h`, with
    /// nothing around it. Not kept.
    pub fn small(&self, page: usize, w: u32, h: u32) -> Result<GrayImage, Error> {
        self.draw(&self.small_key(page, w, h)?)
    }

    /// [`Pdf::small`] from the few that are kept, else drawn now and kept.
    pub fn small_kept(&mut self, page: usize, w: u32, h: u32) -> Result<GrayImage, Error> {
        self.collect();
        let key = self.small_key(page, w, h)?;
        if let Some(i) = self.small_at(&key) {
            let e = self.smalls.remove(i);
            let image = e.2.clone();
            self.smalls.insert(0, e);
            return Ok(image);
        }
        if let Some(h) = &self.helper {
            // Drawn here now; one that only waits is given up.
            h.claim(|_| false, |t| matches!(t, Task::Small(k, _) if *k == key));
        }
        let image = self.draw(&key)?;
        self.keep_small(key, self.darker, image.clone());
        Ok(image)
    }

    /// Has the helper make [`Pdf::small_kept`]'s picture ahead. `true`: it is
    /// at work. Nothing is rendered here.
    pub fn small_ahead(&mut self, page: usize, w: u32, h: u32) -> bool {
        self.collect();
        let Ok(key) = self.small_key(page, w, h) else {
            return false;
        };
        let known = self.small_at(&key).is_some() || self.failed.contains(&(key, self.darker));
        let Some(h) = self.helper.as_ref().filter(|_| !known) else {
            return false;
        };
        h.offer(Task::Small(key, self.darker));
        true
    }

    fn small_at(&self, key: &Key) -> Option<usize> {
        let darker = self.darker;
        self.smalls
            .iter()
            .position(|e| e.0 == *key && e.1 == darker)
    }

    fn keep_small(&mut self, key: Key, darker: bool, image: GrayImage) {
        self.smalls.retain(|e| (e.0, e.1) != (key, darker));
        self.smalls.insert(0, (key, darker, image));
        self.smalls.truncate(MAX_SMALLS);
    }

    fn small_key(&self, page: usize, w: u32, h: u32) -> Result<Key, Error> {
        validate_dims(w, h)?;
        let (pw, ph) = self.doc_page_size(page)?;
        let scale = (w as f32 / pw).min(h as f32 / ph);
        if !(scale.is_finite() && scale > 0.0) {
            return Err(invalid("bad scale"));
        }
        let side = |v: f32, most: u32| ((v * scale).round() as u32).clamp(1, most);
        Ok(Key {
            page,
            scale_bits: scale.to_bits(),
            x: 0,
            y: 0,
            w: side(pw, w),
            h: side(ph, h),
        })
    }

    /// Draws print bolder from now on, or not.
    pub fn set_darker(&mut self, darker: bool) {
        if self.darker != darker {
            self.darker = darker;
            self.cache.clear();
            self.smalls.clear();
        }
    }

    fn key(
        &self,
        page: usize,
        at: &Placement,
        (w, h): (u32, u32),
        room: (u32, u32),
    ) -> Result<Key, Error> {
        let (w, h) = (
            w.saturating_add(room.0.saturating_mul(2)),
            h.saturating_add(room.1.saturating_mul(2)),
        );
        validate_dims(w, h)?;
        let (pw, ph) = self.doc_page_size(page)?;
        let scale = at.scale * PAGE_UNITS / pw;
        if !(scale.is_finite() && scale > 0.0 && scale * pw.max(ph) < 1.0e6) {
            return Err(invalid("bad scale"));
        }
        let at = at.snapped();
        let (x, y) = (whole_pixels(-at.x)?, whole_pixels(-at.y)?);
        Ok(Key {
            page,
            scale_bits: scale.to_bits(),
            x: x - i64::from(room.0),
            y: y - i64::from(room.1),
            w,
            h,
        })
    }

    fn draw(&self, key: &Key) -> Result<GrayImage, Error> {
        self.inline.set(self.inline.get() + 1);
        draw_key(&self.doc, key, self.darker)
    }

    /// Puts a rendering at place `at` in the cache. The oldest go until the
    /// budget holds; the newest stays even if it alone is over it.
    fn keep(&mut self, at: usize, key: Key, image: GrayImage) {
        self.cache.insert(at.min(self.cache.len()), (key, image));
        while self.cache.len() > 1 && self.cache_bytes() > self.cache_cap {
            self.cache.pop();
        }
    }

    /// Bytes held by the cache.
    pub fn cache_bytes(&self) -> usize {
        self.cache.iter().map(|e| e.1.pixels.len()).sum()
    }

    /// Renderings in the cache.
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }
}

/// Size of `page` in points, if it is one a page can have.
fn link_at(doc: &PdfDoc, page: usize, (x, y): (f32, f32), slack: f32) -> Option<LinkTo> {
    let pages = doc.syntax().pages();
    let p = pages.get(page)?;
    if !matches!(p.rotation(), Rotation::None) {
        return None;
    }
    let shown = export::shown_box(p);
    let k = shown.width() / f64::from(PAGE_UNITS);
    let (x, y) = (shown.x0 + f64::from(x) * k, shown.y1 - f64::from(y) * k);
    let slack = f64::from(slack) * k;
    let mut best: Option<(f64, LinkTo)> = None;
    let notes = p.raw().get::<Array>("Annots")?;
    for a in notes.iter::<Dict>().take(MAX_LINKS) {
        if a.get::<Name>("Subtype")
            .is_none_or(|n| n.as_ref() != b"Link")
        {
            continue;
        }
        let Some(r) = a.get::<Rect>("Rect") else {
            continue;
        };
        let (dx, dy) = (
            (r.x0 - x).max(x - r.x1).max(0.0),
            (r.y0 - y).max(y - r.y1).max(0.0),
        );
        let size = r.width() * r.height();
        if dx > slack || dy > slack || best.as_ref().is_some_and(|(b, _)| *b <= size) {
            continue;
        }
        if let Some(word) = folio_word(&a) {
            best = Some((size, LinkTo::Folio(word)));
            continue;
        }
        let to = a.get::<Array>("Dest").or_else(|| {
            let go = a.get::<Dict>("A")?;
            let kind = go.get::<Name>("S")?;
            (kind.as_ref() == b"GoTo").then(|| go.get::<Array>("D"))?
        });
        let id = to.and_then(|d| d.flex_iter().next::<Dict>()?.obj_id());
        let Some(id) = id else {
            continue;
        };
        if let Some(n) = pages.iter().position(|p| p.raw().obj_id() == Some(id)) {
            best = Some((size, LinkTo::Page(n)));
        }
    }
    best.map(|(_, n)| n)
}

/// `word` of a link to `folio:word`.
fn folio_word(a: &Dict) -> Option<String> {
    match a.get::<Dict>("A")?.get::<Object>("URI")? {
        Object::String(s) => std::str::from_utf8(s.as_bytes())
            .ok()?
            .strip_prefix("folio:")
            .map(str::to_string),
        _ => None,
    }
}

fn page_size_of(doc: &PdfDoc, page: usize) -> Result<(f32, f32), Error> {
    if page >= doc.page_count() {
        return Err(invalid("page out of range"));
    }
    guard(|| {
        let (pw, ph) = doc
            .page_size(page)
            .map_err(|_| damaged("page has no usable size"))?;
        if !(pw.is_finite() && ph.is_finite())
            || pw <= 0.0
            || ph <= 0.0
            || pw > MAX_PAGE_POINTS
            || ph > MAX_PAGE_POINTS
        {
            return Err(damaged("implausible page size"));
        }
        Ok((pw, ph))
    })
}

/// What a small rendering of `page` says about its margins. A page that does
/// not render counts as blank.
fn look(doc: &PdfDoc, page: usize) -> PageInk {
    let size = page_size_of(doc, page).unwrap_or((595.0, 842.0));
    guard(|| {
        let p = doc
            .render_page(page, margins::SURVEY_SIDE)
            .map_err(|_| damaged("page did not render"))?;
        let scan = is_picture(doc, page);
        let mut ink = margins::read_page(&p.gray, p.w, p.h, size, scan);
        ink.few_words = has_few_words(doc, page);
        Ok(ink)
    })
    .unwrap_or_else(|_| margins::read_page(&[], 0, 0, size, false))
}

/// Whether `page` holds no more text than a page of a picture book. Text
/// inside a form counts as much.
fn has_few_words(doc: &PdfDoc, page: usize) -> bool {
    let Some(p) = doc.syntax().pages().get(page) else {
        return false;
    };
    let mut bytes = 0;
    let mut ops = p.typed_operations();
    for _ in 0..100_000 {
        let Some(op) = ops.next() else {
            return true;
        };
        bytes += match op {
            TypedInstruction::ShowText(t) => t.0.len(),
            TypedInstruction::NextLineAndShowText(t) => t.0.len(),
            TypedInstruction::ShowTextWithParameters(t) => t.2.len(),
            TypedInstruction::ShowTexts(t) => {
                t.0.iter::<Object>()
                    .map(|o| match o {
                        Object::String(s) => s.len(),
                        _ => 0,
                    })
                    .sum()
            }
            TypedInstruction::XObject(x)
                if p.resources().get_x_object(x.0).is_some_and(|s| {
                    s.dict()
                        .get::<Name>(SUBTYPE)
                        .is_some_and(|n| n.as_ref() == b"Form")
                }) =>
            {
                return false
            }
            _ => 0,
        };
        // One letter takes one or two bytes.
        if bytes > 800 {
            return false;
        }
    }
    false
}

/// Whether `page` is one picture, as a scanned page is.
fn is_picture(doc: &PdfDoc, page: usize) -> bool {
    let pages = doc.syntax().pages();
    let Some(p) = pages.get(page) else {
        return false;
    };
    let mul = |a: [f64; 6], b: [f64; 6]| {
        [
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ]
    };
    let whole = p.intersected_crop_box();
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut stack = Vec::new();
    let mut ops = p.typed_operations();
    // A scan's page is a handful of operators; one with more is not one.
    for _ in 0..4000 {
        let Some(op) = ops.next() else {
            return false;
        };
        match op {
            TypedInstruction::SaveState(_) if stack.len() < 64 => stack.push(m),
            TypedInstruction::RestoreState(_) => m = stack.pop().unwrap_or(m),
            TypedInstruction::Transform(t) => {
                let t = [t.0, t.1, t.2, t.3, t.4, t.5].map(|v| v.as_f64());
                m = mul(t, m);
            }
            TypedInstruction::XObject(x) => {
                let image = p.resources().get_x_object(x.0).is_some_and(|s| {
                    s.dict().contains_key(WIDTH)
                        && s.dict()
                            .get::<Name>(SUBTYPE)
                            .is_some_and(|n| n.as_ref() == b"Image")
                });
                let (w, h) = (m[0].abs() + m[2].abs(), m[1].abs() + m[3].abs());
                if image && w >= whole.width() * 0.9 && h >= whole.height() * 0.9 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// One rendering, as it goes into the cache.
fn draw_key(doc: &PdfDoc, key: &Key, darker: bool) -> Result<GrayImage, Error> {
    let (pw, ph) = page_size_of(doc, key.page)?;
    let scale = f32::from_bits(key.scale_bits);
    let gray = guard(|| {
        doc.render_region(
            key.page,
            scale,
            (key.x as f32, key.y as f32),
            (key.w, key.h),
        )
        .map_err(|_| damaged("page did not render"))
    })?;
    let mut pixels = gray.gray;
    if darker {
        tone::bolder(&mut pixels, key.w as usize, scale * pw / PAGE_UNITS);
    }
    tone::tone_map(&mut pixels);
    // Nothing outside the page belongs to it.
    let (x0, x1) = (-key.x, (-key.x + (pw * scale).ceil() as i64));
    let (y0, y1) = (-key.y, (-key.y + (ph * scale).ceil() as i64));
    for (row, line) in pixels.chunks_exact_mut(key.w as usize).enumerate() {
        let row = row as i64;
        if row < y0 || row >= y1 {
            line.fill(255);
            continue;
        }
        let a = x0.clamp(0, i64::from(key.w)) as usize;
        let z = x1.clamp(a as i64, i64::from(key.w)) as usize;
        line[..a].fill(255);
        line[z..].fill(255);
    }
    Ok(GrayImage {
        w: key.w,
        h: key.h,
        pixels,
    })
}

fn validate_dims(w: u32, h: u32) -> Result<(), Error> {
    if w == 0 || h == 0 {
        return Err(invalid("canvas has a zero side"));
    }
    if w > MAX_DIM || h > MAX_DIM {
        return Err(invalid("canvas side over the limit"));
    }
    if u64::from(w) * u64::from(h) > MAX_RASTER_PIXELS {
        return Err(invalid("canvas over the pixel limit"));
    }
    Ok(())
}

/// A place in whole pixels; refuses what no view could reach.
fn whole_pixels(v: f32) -> Result<i64, Error> {
    if !v.is_finite() || v.abs() > 1_000_000.0 {
        return Err(invalid("place out of range"));
    }
    Ok(v as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_rejects_bad_requests() {
        assert!(validate_dims(0, 10).is_err());
        assert!(validate_dims(10, 0).is_err());
        assert!(validate_dims(MAX_DIM + 1, 10).is_err());
        assert!(validate_dims(8192, 8192).is_err(), "over the pixel cap");
        assert!(validate_dims(1404, 1872).is_ok());
        assert_eq!(whole_pixels(-4.0).unwrap(), -4);
        assert!(whole_pixels(f32::INFINITY).is_err());
        assert!(whole_pixels(2_000_000.0).is_err());
    }

    #[test]
    fn error_messages_name_the_kind() {
        assert!(Error::Empty.to_string().contains("empty"));
        assert!(Error::Password.to_string().contains("password"));
        assert!(damaged("x").to_string().contains("damaged"));
        assert!(Error::TooLarge("x".into())
            .to_string()
            .contains("too large"));
    }
}

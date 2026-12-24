//! PDF pages as 8-bit gray images for a 1404x1872, 226 ppi, 16-level
//! e-ink screen (reMarkable 2).
//!
//! Thin wrapper over `folio_parse::pdf::PdfDoc` (hayro rasterization)
//! with the reading view the tablet needs: a page fitted into a white
//! screen-sized canvas, a zoomed region of it, margin trimming with a
//! box shared by neighbouring pages (so the scale does not jump
//! between turns), an e-ink tone curve, and a byte-bounded LRU raster
//! cache. The geometry ideas and constants come from the Kindle reader
//! (`crates/folio-app/src/book.rs`, `pdf_geom.rs`); the Kindle output
//! itself is untouched.
//!
//! Coordinates: page coordinates are PDF points (1/72 inch) with the
//! origin at the top-left of the (rotation-applied) page, x to the
//! right, y down — the same space the rasterizer renders in. Screen
//! coordinates are pixels, origin top-left. [`Transform`] converts
//! between the two in both directions, which is what later pen-note
//! code needs to store a stroke as page points.
//!
//! Safety: files are capped in size and pages in count before parsing,
//! every raster is capped in pixels before rendering, and every call
//! that touches the parser/rasterizer is wrapped in `catch_unwind` at
//! this API edge, so a hostile or damaged file yields [`Error`], never
//! a panic. Nothing outside the path given to [`Pdf::open`] is opened.
//! There is no wall-clock timeout: hayro renders synchronously, and
//! the pixel caps are what bound the work one call can do.

pub mod export;
pub mod margins;
mod trim;

pub use margins::{Frame, Margins, Placement, Survey, PAGE_UNITS, ZOOMS};

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use folio_layout::GrayImage;
use folio_parse::pdf::hayro_syntax::content::ops::TypedInstruction;
use folio_parse::pdf::hayro_syntax::object::dict::keys::{SUBTYPE, WIDTH};
use folio_parse::pdf::hayro_syntax::object::Name;
use folio_parse::pdf::{PdfDoc, PdfError};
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
/// Highest zoom [`Pdf::render_region`] accepts.
pub const MAX_ZOOM: f32 = 4.0;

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

/// A point, in whichever space the method's docs say: page points or
/// screen/region pixels, x right, y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Point { x, y }
    }
}

/// Affine map between page points and image pixels for one render:
/// `screen = page * scale + offset`. For a fit the image is the whole
/// `w` x `h` canvas; for a region it is the region raster, whose
/// pixels are the "screen" here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    /// Image pixels per point.
    pub scale: f32,
    /// Image pixel of the page origin (page point 0,0). Negative when
    /// the page origin is off-image, as in a zoomed region.
    pub offset_x: f32,
    pub offset_y: f32,
    /// Page size in points.
    pub page_width: f32,
    pub page_height: f32,
}

impl Transform {
    /// Page point -> image pixel. Always defined; the result may lie
    /// outside the image.
    pub fn page_to_screen(&self, p: Point) -> Point {
        Point::new(
            p.x * self.scale + self.offset_x,
            p.y * self.scale + self.offset_y,
        )
    }

    /// Image pixel -> page point, `None` when the pixel is outside the
    /// page rectangle (letterbox margin, or off the page in a region).
    pub fn screen_to_page(&self, s: Point) -> Option<Point> {
        if !(self.scale.is_finite() && self.scale > 0.0) {
            return None;
        }
        let p = Point::new(
            (s.x - self.offset_x) / self.scale,
            (s.y - self.offset_y) / self.scale,
        );
        (p.x.is_finite()
            && p.y.is_finite()
            && (0.0..=self.page_width).contains(&p.x)
            && (0.0..=self.page_height).contains(&p.y))
        .then_some(p)
    }

    /// Image pixel -> page point, clamped into the page rectangle.
    /// For a pen stroke that starts in a margin: the point lands on
    /// the page edge instead of being dropped.
    pub fn screen_to_page_clamped(&self, s: Point) -> Point {
        let p = Point::new(
            (s.x - self.offset_x) / self.scale,
            (s.y - self.offset_y) / self.scale,
        );
        Point::new(
            p.x.clamp(0.0, self.page_width),
            p.y.clamp(0.0, self.page_height),
        )
    }
}

/// The box of a page that is shown, as fractions of the page:
/// `[x0, y0, x1, y1]` of the page size. With trimming this is the
/// stable box (the page's content box unioned with its neighbours');
/// without, the whole page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl PageBox {
    pub const WHOLE: PageBox = PageBox {
        x0: 0.0,
        y0: 0.0,
        x1: 1.0,
        y1: 1.0,
    };

    /// Box size in points for a page of `pw` x `ph` points.
    pub fn size_pt(&self, pw: f32, ph: f32) -> (f32, f32) {
        ((self.x1 - self.x0) * pw, (self.y1 - self.y0) * ph)
    }
}

/// One rendered page or region: the gray image plus the transform
/// that places it. `image` is 8-bit gray, 0 black, 255 white,
/// tone-mapped to the panel's 16 levels.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub image: GrayImage,
    pub transform: Transform,
}

/// Geometry of a fit render, computed before any rastering so that
/// prefetch can price the candidate without rendering it.
#[derive(Clone, Copy)]
struct FitGeom {
    scale: f32,
    box_pt: [f32; 4],
    page_pt: (f32, f32),
    raster: (u32, u32),
    dest: (u32, u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum CacheKey {
    Fit {
        page: usize,
        w: u32,
        h: u32,
        trim: bool,
    },
    Region {
        page: usize,
        zoom_bits: u32,
        x: i64,
        y: i64,
        w: u32,
        h: u32,
        trim: bool,
    },
    Placed {
        page: usize,
        scale_bits: u32,
        x: i64,
        y: i64,
        w: u32,
        h: u32,
    },
}

struct CacheEntry {
    key: CacheKey,
    bytes: usize,
    view: View,
}

/// An open PDF. Owns the file bytes (inside `PdfDoc`) and the raster
/// cache. Not `Sync`: rendering borrows the hayro document mutably
/// through the cache, like the Kindle reader's `Book`.
pub struct Pdf {
    doc: PdfDoc,
    title: Option<String>,
    author: Option<String>,
    /// Content boxes by page, found once each (low-res renders).
    boxes: HashMap<usize, Option<[f32; 4]>>,
    /// Ink of pages looked at for the margins, and what it adds up to.
    page_ink: HashMap<usize, PageInk>,
    survey: Option<Survey>,
    /// Newest first; the front entry is what's on screen.
    cache: Vec<CacheEntry>,
    cache_cap: usize,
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
            boxes: HashMap::new(),
            page_ink: HashMap::new(),
            survey: None,
            cache: Vec::new(),
            cache_cap: cache_bytes,
        })
    }

    /// The same file opened again with its own caches, sharing the file
    /// bytes. For work on another thread: an export, or finding the margins.
    pub fn reopen(&self) -> Result<Pdf, Error> {
        let doc = guard(|| {
            self.doc
                .reopen()
                .map_err(|_| damaged("not a readable PDF"))
        })?;
        Ok(Pdf {
            doc,
            title: self.title.clone(),
            author: self.author.clone(),
            boxes: HashMap::new(),
            page_ink: HashMap::new(),
            survey: self.survey.clone(),
            cache: Vec::new(),
            cache_cap: self.cache_cap,
        })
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
        if page >= self.doc.page_count() {
            return Err(invalid("page out of range"));
        }
        guard(|| {
            let (pw, ph) = self
                .doc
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

    /// The box of `page` that renders show: fractions of the page.
    /// With `trim`, the stable box (see [`Pdf::render_fit`]); a blank
    /// page's box is the whole page either way.
    pub fn trim_box(&mut self, page: usize, trim: bool) -> Result<PageBox, Error> {
        if page >= self.doc.page_count() {
            return Err(invalid("page out of range"));
        }
        // Validate the geometry too: a page with an implausible size
        // must not come back as a usable box.
        self.doc_page_size(page)?;
        Ok(if trim {
            self.stable_box(page)
        } else {
            PageBox::WHOLE
        })
    }

    /// Looks at one more page to find the margins, and returns whether that
    /// was the last one. At most [`margins::SURVEY_PAGES`] calls render
    /// anything, so an idle moment can carry the work. A page that does not
    /// render counts as blank.
    pub fn survey_step(&mut self) -> bool {
        if self.survey.is_some() {
            return true;
        }
        let pages = self.doc.page_count();
        let wanted = margins::sample(pages);
        if let Some(&next) = wanted.iter().find(|p| !self.page_ink.contains_key(p)) {
            self.look_at(next);
        }
        if wanted.iter().any(|p| !self.page_ink.contains_key(p)) {
            return false;
        }
        let seen = wanted
            .iter()
            .map(|p| (*p, self.page_ink[p].clone()))
            .collect();
        self.survey = Some(Survey::new(pages, self.file_bytes(), seen));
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
        let size = self.doc_page_size(page).unwrap_or((595.0, 842.0));
        let found = guard(|| {
            let p = self
                .doc
                .render_page(page, margins::SURVEY_SIDE)
                .map_err(|_| damaged("page did not render"))?;
            let scan = self.is_picture(page);
            Ok(margins::read_page(&p.gray, p.w, p.h, size, scan))
        })
        .unwrap_or_else(|_| margins::read_page(&[], 0, 0, size, false));
        // Bounded: only the sample plus recent pages are kept.
        if self.page_ink.len() > 256 {
            self.page_ink.clear();
        }
        self.page_ink.insert(page, found);
    }

    /// Whether `page` is one picture, as a scanned page is.
    fn is_picture(&self, page: usize) -> bool {
        let pages = self.doc.syntax().pages();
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
        let known = self.survey.as_ref().is_some_and(|s| s.seen(page).is_some());
        if !known && !self.page_ink.contains_key(&page) {
            self.look_at(page);
        }
        let survey = self.survey.as_ref().expect("made above");
        let own = survey.seen(page).unwrap_or_else(|| &self.page_ink[&page]);
        let f = survey.frame(page, own, margins, (vw, vh), ink);
        if !(f.scale.is_finite() && f.scale > 0.0 && f.shown.iter().all(|v| v.is_finite())) {
            return Ok(Frame::whole(page_h, vw, vh));
        }
        Ok(f)
    }

    /// Renders the `w` x `h` view that `at` places `page` in: white outside
    /// the page, 16 grays, cached like [`Pdf::render_fit`]. The page's place
    /// is rounded to whole pixels; use [`Placement::snapped`] for the ink.
    pub fn render_placed(
        &mut self,
        page: usize,
        at: &Placement,
        w: u32,
        h: u32,
    ) -> Result<&View, Error> {
        validate_dims(w, h)?;
        let (pw, ph) = self.doc_page_size(page)?;
        let scale = at.scale * PAGE_UNITS / pw;
        if !(scale.is_finite() && scale > 0.0 && scale * pw.max(ph) < 1.0e6) {
            return Err(invalid("bad scale"));
        }
        let (x, y) = validate_offset(-at.x, -at.y)?;
        let key = CacheKey::Placed {
            page,
            scale_bits: scale.to_bits(),
            x,
            y,
            w,
            h,
        };
        if let Some(i) = self.cache_touch(key) {
            return Ok(&self.cache[i].view);
        }
        let gray = guard(|| {
            self.doc
                .render_region(page, scale, (x as f32, y as f32), (w, h))
                .map_err(|_| damaged("page did not render"))
        })?;
        let mut pixels = gray.gray;
        trim::tone_map(&mut pixels);
        // Nothing outside the page belongs to it.
        let (x0, x1) = (-x, (-x + (pw * scale).ceil() as i64));
        let (y0, y1) = (-y, (-y + (ph * scale).ceil() as i64));
        for (row, line) in pixels.chunks_exact_mut(w as usize).enumerate() {
            let row = row as i64;
            if row < y0 || row >= y1 {
                line.fill(255);
                continue;
            }
            let a = x0.clamp(0, i64::from(w)) as usize;
            let z = x1.clamp(a as i64, i64::from(w)) as usize;
            line[..a].fill(255);
            line[z..].fill(255);
        }
        let view = View {
            image: GrayImage { w, h, pixels },
            transform: Transform {
                scale,
                offset_x: -x as f32,
                offset_y: -y as f32,
                page_width: pw,
                page_height: ph,
            },
        };
        let i = self.cache_insert(key, view);
        Ok(&self.cache[i].view)
    }

    /// Total bytes held by the raster cache. Test/parent diagnostics.
    pub fn cache_bytes(&self) -> usize {
        self.cache.iter().map(|e| e.bytes).sum()
    }

    /// Number of cached rasters. Test/parent diagnostics.
    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    /// Page `page` fitted into a white `w` x `h` canvas, centred,
    /// tone-mapped to 16 grays. With `trim`, the shown box is the
    /// stable trim box: the page's content box (found once from a
    /// 400 px render, speck-tolerant, padded, never cropping
    /// supported ink) unioned with its two neighbours' content
    /// boxes, so neighbouring pages render at the same scale and
    /// the scale does not depend on reading order. A blank page is
    /// shown whole. The returned [`View::transform`] maps between
    /// canvas pixels and page points in both directions.
    ///
    /// The result is the cache's newest entry; the borrow ends at
    /// the next `&mut self` call. Repeat calls are cache hits.
    pub fn render_fit(&mut self, page: usize, w: u32, h: u32, trim: bool) -> Result<&View, Error> {
        validate_dims(w, h)?;
        let key = CacheKey::Fit { page, w, h, trim };
        if let Some(at) = self.cache_touch(key) {
            return Ok(&self.cache[at].view);
        }
        let view = self.compute_fit(page, w, h, trim)?;
        let at = self.cache_insert(key, view);
        Ok(&self.cache[at].view)
    }

    /// A `w` x `h` region of `page` at `zoom` times the fit scale.
    ///
    /// Zoom 1 is the scale that fits the shown box (trimmed if
    /// `trim`) onto the [`SCREEN_W`] x [`SCREEN_H`] screen; `zoom` is
    /// capped at [`MAX_ZOOM`]. `(x, y)` is the region's top-left in
    /// pixels of the zoomed canvas, measured from the shown box's
    /// top-left corner (so at zoom 1, `(0, 0)` is the box corner and
    /// the region matches the same part of a same-size
    /// [`Pdf::render_fit`], offset by that fit's letterboxing — the
    /// returned transform says exactly where). Fractional `(x, y)`
    /// rounds to whole pixels. Negative values render the white
    /// margin before the box. The result is cached like a fit.
    #[allow(clippy::too_many_arguments)]
    pub fn render_region(
        &mut self,
        page: usize,
        zoom: f32,
        x: f32,
        y: f32,
        w: u32,
        h: u32,
        trim: bool,
    ) -> Result<&View, Error> {
        validate_dims(w, h)?;
        validate_zoom(zoom)?;
        let (x, y) = validate_offset(x, y)?;
        let key = CacheKey::Region {
            page,
            zoom_bits: zoom.to_bits(),
            x,
            y,
            w,
            h,
            trim,
        };
        if let Some(at) = self.cache_touch(key) {
            return Ok(&self.cache[at].view);
        }
        let view = self.compute_region(page, zoom, x, y, w, h, trim)?;
        let at = self.cache_insert(key, view);
        Ok(&self.cache[at].view)
    }

    /// Warms the cache with the fit `render_fit` would make, for the
    /// idle moment before a likely turn. Returns `false` (rendering
    /// nothing) when the candidate plus the newest entry — the page
    /// on screen — would exceed the cache budget together, so a
    /// prefetch can never evict what is being read.
    pub fn prefetch_fit(&mut self, page: usize, w: u32, h: u32, trim: bool) -> Result<bool, Error> {
        validate_dims(w, h)?;
        let key = CacheKey::Fit { page, w, h, trim };
        if self.cache_touch(key).is_some() {
            return Ok(true);
        }
        let geom = self.fit_geom(page, w, h, trim)?;
        let cand = geom.raster.0 as usize * geom.raster.1 as usize;
        if self.prefetch_would_evict(cand) {
            return Ok(false);
        }
        let view = self.compute_fit(page, w, h, trim)?;
        self.cache_insert(key, view);
        Ok(true)
    }

    /// Prefetch form of [`Pdf::render_region`]; see
    /// [`Pdf::prefetch_fit`] for the eviction guard.
    #[allow(clippy::too_many_arguments)]
    pub fn prefetch_region(
        &mut self,
        page: usize,
        zoom: f32,
        x: f32,
        y: f32,
        w: u32,
        h: u32,
        trim: bool,
    ) -> Result<bool, Error> {
        validate_dims(w, h)?;
        validate_zoom(zoom)?;
        let (x, y) = validate_offset(x, y)?;
        let key = CacheKey::Region {
            page,
            zoom_bits: zoom.to_bits(),
            x,
            y,
            w,
            h,
            trim,
        };
        if self.cache_touch(key).is_some() {
            return Ok(true);
        }
        if self.prefetch_would_evict(w as usize * h as usize) {
            return Ok(false);
        }
        let view = self.compute_region(page, zoom, x, y, w, h, trim)?;
        self.cache_insert(key, view);
        Ok(true)
    }

    fn prefetch_would_evict(&self, cand: usize) -> bool {
        self.cache
            .first()
            .is_some_and(|e| cand.saturating_add(e.bytes) > self.cache_cap)
    }

    /// Moves a hit to the front (newest) and returns its index, which
    /// is 0 on a hit.
    fn cache_touch(&mut self, key: CacheKey) -> Option<usize> {
        let at = self.cache.iter().position(|e| e.key == key)?;
        let entry = self.cache.remove(at);
        self.cache.insert(0, entry);
        Some(0)
    }

    /// Inserts `view` as the newest entry (replacing any entry with
    /// the same key), evicts oldest-first until within budget, and
    /// returns the new entry's index (0 unless eviction of older
    /// entries somehow moved it, which it cannot: eviction pops the
    /// back). The newest entry is kept even if it alone is over
    /// budget.
    fn cache_insert(&mut self, key: CacheKey, view: View) -> usize {
        let bytes = view.image.pixels.len();
        self.cache.retain(|e| e.key != key);
        self.cache.insert(0, CacheEntry { key, bytes, view });
        while self.cache.len() > 1 && self.cache_bytes() > self.cache_cap {
            self.cache.pop();
        }
        0
    }

    /// Shown box of `page` with trimming: its content box unioned
    /// with the neighbours'. A blank page (no content box) is shown
    /// whole, matching the Kindle reader.
    fn stable_box(&mut self, page: usize) -> PageBox {
        let pages = self.doc.page_count();
        let Some(mut u) = self.content_box(page) else {
            return PageBox::WHOLE;
        };
        for n in [page.wrapping_sub(1), page + 1] {
            if n < pages {
                if let Some(b) = self.content_box(n) {
                    u = [
                        u[0].min(b[0]),
                        u[1].min(b[1]),
                        u[2].max(b[2]),
                        u[3].max(b[3]),
                    ];
                }
            }
        }
        PageBox {
            x0: u[0],
            y0: u[1],
            x1: u[2],
            y1: u[3],
        }
    }

    /// Content box of `page` from a low-res render, cached. `None`
    /// when blank (or when the page does not render: it is then
    /// shown whole).
    fn content_box(&mut self, page: usize) -> Option<[f32; 4]> {
        if let Some(b) = self.boxes.get(&page) {
            return *b;
        }
        let found = guard(|| match self.doc.render_page(page, trim::TRIM_SIDE) {
            Ok(p) => {
                let mut px = p.gray;
                trim::tone_map(&mut px);
                Ok(trim::ink_box(&px, p.w, p.h))
            }
            Err(_) => Ok(None),
        })
        .unwrap_or(None);
        self.boxes.insert(page, found);
        found
    }

    fn shown_box(&mut self, page: usize, trim: bool) -> Result<(PageBox, (f32, f32)), Error> {
        let size = self.doc_page_size(page)?;
        let b = if trim {
            self.stable_box(page)
        } else {
            PageBox::WHOLE
        };
        let (bw, bh) = b.size_pt(size.0, size.1);
        if !(bw.is_finite() && bh.is_finite()) || bw <= 0.0 || bh <= 0.0 {
            return Err(damaged("page box has no size"));
        }
        Ok((b, size))
    }

    fn fit_geom(&mut self, page: usize, w: u32, h: u32, trim: bool) -> Result<FitGeom, Error> {
        let (b, (pw, ph)) = self.shown_box(page, trim)?;
        let (bw, bh) = b.size_pt(pw, ph);
        let scale = (f64::from(w) / f64::from(bw)).min(f64::from(h) / f64::from(bh)) as f32;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(damaged("fit scale is not usable"));
        }
        let raster = (
            ((bw * scale).floor() as i64).clamp(1, i64::from(w)) as u32,
            ((bh * scale).floor() as i64).clamp(1, i64::from(h)) as u32,
        );
        Ok(FitGeom {
            scale,
            box_pt: [b.x0 * pw, b.y0 * ph, b.x1 * pw, b.y1 * ph],
            page_pt: (pw, ph),
            raster,
            dest: ((w - raster.0) / 2, (h - raster.1) / 2),
        })
    }

    fn compute_fit(&mut self, page: usize, w: u32, h: u32, trim: bool) -> Result<View, Error> {
        let geom = self.fit_geom(page, w, h, trim)?;
        let raster = self.rasterize_fit(page, &geom)?;
        // Paste the raster into the white canvas at the centred dest.
        let (rw, rh) = geom.raster;
        let mut canvas = vec![255u8; w as usize * h as usize];
        for row in 0..rh as usize {
            let from = row * rw as usize;
            let to = (geom.dest.1 as usize + row) * w as usize + geom.dest.0 as usize;
            canvas[to..to + rw as usize]
                .copy_from_slice(&raster.image.pixels[from..from + rw as usize]);
        }
        Ok(View {
            image: GrayImage {
                w,
                h,
                pixels: canvas,
            },
            transform: Transform {
                scale: geom.scale,
                offset_x: geom.dest.0 as f32 - geom.box_pt[0] * geom.scale,
                offset_y: geom.dest.1 as f32 - geom.box_pt[1] * geom.scale,
                page_width: geom.page_pt.0,
                page_height: geom.page_pt.1,
            },
        })
    }

    /// Rasterizes the fit's box at the fit scale (image at raster
    /// size, unpasted); `compute_fit` pastes it into the canvas.
    fn rasterize_fit(&mut self, page: usize, geom: &FitGeom) -> Result<View, Error> {
        let gray = guard(|| {
            self.doc
                .render_region(
                    page,
                    geom.scale,
                    (geom.box_pt[0] * geom.scale, geom.box_pt[1] * geom.scale),
                    geom.raster,
                )
                .map_err(|_| damaged("page did not render"))
        })?;
        let mut pixels = gray.gray;
        trim::tone_map(&mut pixels);
        Ok(View {
            image: GrayImage {
                w: gray.w,
                h: gray.h,
                pixels,
            },
            // Raster-space transform; compute_fit pastes this into
            // the canvas and sets the final canvas transform.
            transform: Transform {
                scale: geom.scale,
                offset_x: -geom.box_pt[0] * geom.scale,
                offset_y: -geom.box_pt[1] * geom.scale,
                page_width: geom.page_pt.0,
                page_height: geom.page_pt.1,
            },
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_region(
        &mut self,
        page: usize,
        zoom: f32,
        x: i64,
        y: i64,
        w: u32,
        h: u32,
        trim: bool,
    ) -> Result<View, Error> {
        let (b, (pw, ph)) = self.shown_box(page, trim)?;
        let (bw, bh) = b.size_pt(pw, ph);
        let fit_scale =
            (f64::from(SCREEN_W) / f64::from(bw)).min(f64::from(SCREEN_H) / f64::from(bh));
        let scale = (fit_scale * f64::from(zoom)) as f32;
        if !(scale.is_finite() && scale > 0.0) {
            return Err(damaged("region scale is not usable"));
        }
        // (x, y) are whole zoomed pixels from the box's top-left, so
        // the region's page offset rides on the same raster grid as
        // a zoom-1 fit: page pixels = box origin pixels + (x, y).
        let origin_px = (b.x0 * pw * scale + x as f32, b.y0 * ph * scale + y as f32);
        let gray = guard(|| {
            self.doc
                .render_region(page, scale, origin_px, (w, h))
                .map_err(|_| damaged("page did not render"))
        })?;
        let mut pixels = gray.gray;
        trim::tone_map(&mut pixels);
        Ok(View {
            image: GrayImage {
                w: gray.w,
                h: gray.h,
                pixels,
            },
            transform: Transform {
                scale,
                offset_x: -origin_px.0,
                offset_y: -origin_px.1,
                page_width: pw,
                page_height: ph,
            },
        })
    }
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

fn validate_zoom(zoom: f32) -> Result<(), Error> {
    if !zoom.is_finite() || zoom <= 0.0 || zoom > MAX_ZOOM {
        return Err(invalid("zoom must be in (0, 4]"));
    }
    Ok(())
}

/// Rounds a region offset to whole pixels and rejects offsets no
/// screen-space pan could reach.
fn validate_offset(x: f32, y: f32) -> Result<(i64, i64), Error> {
    let limit = 1_000_000.0f32;
    if !x.is_finite() || !y.is_finite() || x.abs() > limit || y.abs() > limit {
        return Err(invalid("region offset out of range"));
    }
    Ok((x.round() as i64, y.round() as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_round_trips_and_rejects_outside() {
        let t = Transform {
            scale: 2.5,
            offset_x: -10.0,
            offset_y: 20.0,
            page_width: 612.0,
            page_height: 792.0,
        };
        for p in [
            Point::new(0.0, 0.0),
            Point::new(612.0, 792.0),
            Point::new(100.25, 300.5),
            Point::new(306.0, 396.0),
        ] {
            let back = t.screen_to_page(t.page_to_screen(p)).unwrap();
            assert!((back.x - p.x).abs() < 1e-3, "{p:?} -> {back:?}");
            assert!((back.y - p.y).abs() < 1e-3);
        }
        // Letterbox / off-page pixels map outside the page.
        assert_eq!(t.screen_to_page(Point::new(-11.0, 20.0)), None);
        assert_eq!(t.screen_to_page(Point::new(1521.0, 20.0)), None);
        assert_eq!(t.screen_to_page(Point::new(0.0, 19.0)), None);
        // Clamped form lands on the edge instead.
        assert_eq!(
            t.screen_to_page_clamped(Point::new(-1000.0, 99999.0)),
            Point::new(0.0, 792.0)
        );
    }

    #[test]
    fn validation_rejects_bad_requests() {
        assert!(validate_dims(0, 10).is_err());
        assert!(validate_dims(10, 0).is_err());
        assert!(validate_dims(MAX_DIM + 1, 10).is_err());
        assert!(validate_dims(8192, 8192).is_err(), "over the pixel cap");
        assert!(validate_dims(1404, 1872).is_ok());
        assert!(validate_zoom(0.0).is_err());
        assert!(validate_zoom(-1.0).is_err());
        assert!(validate_zoom(f32::NAN).is_err());
        assert!(validate_zoom(MAX_ZOOM + 0.01).is_err());
        assert!(validate_zoom(MAX_ZOOM).is_ok());
        assert!(validate_zoom(1.0).is_ok());
        assert_eq!(validate_offset(10.4, -3.6).unwrap(), (10, -4));
        assert!(validate_offset(f32::INFINITY, 0.0).is_err());
        assert!(validate_offset(2_000_000.0, 0.0).is_err());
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

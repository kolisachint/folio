//! Pen strokes on a PDF page (SPEC, version 6, "Worksheets").
//!
//! A stroke is kept in page units: the page is [`PAGE_UNITS`] wide and y
//! runs down, so writing grows with the page. Nothing here touches the PDF.
//!
//! Drawing goes straight into a gray `Canvas`. Pen ink is laid on with "the
//! darker one wins", so the same line drawn twice, or piece by piece while
//! the hand moves, gives the same pixels as the whole line drawn once: joints
//! never get darker and no scratch buffer is needed. The highlighter
//! multiplies, so print under it stays as dark as it was; all highlights of
//! a page share one mask, so overlaps never multiply twice.
//!
//! Points arrive sub-pixel and are smoothed with [`Smooth`] (a one-euro
//! filter) on the glass, before they are kept. The shell runs the same
//! filter with the same numbers for its live line, so the line being drawn
//! and the line stored are the same points.

use std::sync::Arc;

use folio_layout::Canvas;
use folio_pdf::export::{smooth_quads, Shape};
use folio_pdf::{Placement, PAGE_UNITS};

/// Page units in a millimetre on a page of [`PAGE_UNITS`] units: pens are
/// sized in millimetres as on an A4 page (210 mm wide), whatever the page
/// under the pen happens to be.
pub const UNITS_PER_MM: f32 = PAGE_UNITS / 210.0;
/// The three nibs, thin to thick, in millimetres, each for its own use: the
/// everyday pen, a bolder one for headings and single words, and a marker
/// for diagrams. The owner found 0.3 mm too thin to see.
pub const NIB_MM: [f32; 3] = [0.5, 0.6, 0.8];
/// The three pens, thin to thick: name and width in page units.
pub const PENS: [(&str, f32); 3] = [
    ("Everyday", NIB_MM[0] * UNITS_PER_MM),
    ("Bold", NIB_MM[1] * UNITS_PER_MM),
    ("Marker", NIB_MM[2] * UNITS_PER_MM),
];
/// The pen chosen at first: the everyday one.
pub const PEN_DEFAULT: usize = 0;
/// Width of the highlighter in page units when `pen.conf` says nothing:
/// 36 units, about 6.1 mm on an A4 page, what it has always been.
pub const HIGHLIGHT_WIDTH: f32 = 36.0;
/// What the highlighter makes of white paper.
pub const HIGHLIGHT_GRAY: u8 = 187;

/// Points closer than this to the last one are not kept while writing.
/// A page unit on the glass at the usual zoom (the page about as wide as
/// the screen, a scale near 1) is about a screen pixel, so 1 unit keeps
/// small handwriting: its corners and the dots of i's survive a line only
/// a couple of units wide. The old 2.5 assumed a line thick enough to
/// cover the steps between points.
const MIN_STEP: f32 = 1.0;
/// The eraser takes a pen stroke whose edge comes within this of its tip:
/// about two millimetres past the line, close to the 15 units from its
/// middle it always was, so a thin line is as easy to rub out as a thick
/// one. The stroke's own width counts too (see [`Stroke::touched`]).
const ERASER: f32 = 12.0;
/// Most points in one stroke, and strokes on one page. Far past any hand.
pub const MAX_POINTS: usize = 20_000;
pub const MAX_STROKES: usize = 50_000;
/// Points lie within this of the page, so a line can leave it a little.
const FAR: f32 = 400.0;
const MAX_Y: f32 = 40_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pen,
    Highlight,
}

/// One finished stroke.
#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    kind: Kind,
    width: f32,
    points: Vec<(f32, f32)>,
    /// Box of the points, without the width.
    bounds: [f32; 4],
    /// Kernel times (ms) of the first and last point, when known. Only
    /// strokes written by a Folio that sends PEN times with sub-pixel
    /// places have them; they let a highlighter broken by a dropped
    /// contact be joined back into one stroke (see `joined_highlight`).
    span: Option<(i64, i64)>,
}

/// The strokes of one page, oldest first. Shared, so a step back in the
/// history costs a list of pointers and not the points.
pub type Strokes = Vec<Arc<Stroke>>;

/// Pixels `[x0, x1) x [y0, y1)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Area {
        Area { x0, y0, x1, y1 }
    }

    pub fn of(c: &Canvas) -> Area {
        Area::new(0, 0, c.width as i32, c.height as i32)
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn cut(&self, o: Area) -> Area {
        Area::new(
            self.x0.max(o.x0),
            self.y0.max(o.y0),
            self.x1.min(o.x1),
            self.y1.min(o.y1),
        )
    }

    pub fn join(&self, o: Area) -> Area {
        if self.is_empty() {
            return o;
        }
        if o.is_empty() {
            return *self;
        }
        Area::new(
            self.x0.min(o.x0),
            self.y0.min(o.y0),
            self.x1.max(o.x1),
            self.y1.max(o.y1),
        )
    }
}

/// Where a page lies on a canvas and which part of the canvas may change:
/// `pixel = unit * scale + (x, y)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InkView {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
    pub clip: Area,
}

impl InkView {
    /// The page as `at` places it, in a view whose top left corner is the
    /// canvas pixel `origin`.
    pub fn placed(at: &Placement, origin: (i32, i32), clip: Area) -> InkView {
        let at = at.snapped();
        InkView {
            scale: at.scale,
            x: at.x + origin.0 as f32,
            y: at.y + origin.1 as f32,
            clip,
        }
    }

    fn px(&self, p: (f32, f32)) -> (f32, f32) {
        (p.0 * self.scale + self.x, p.1 * self.scale + self.y)
    }

    pub fn to_page(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }

    /// The pixels a box in page units, grown by `room` units, can touch.
    pub fn area(&self, b: [f32; 4], room: f32) -> Area {
        let (x0, y0) = self.px((b[0] - room, b[1] - room));
        let (x1, y1) = self.px((b[2] + room, b[3] + room));
        // Float to int casts saturate, so odd values cannot wrap.
        Area::new(
            x0.floor() as i32 - 1,
            y0.floor() as i32 - 1,
            (x1.ceil() as i32).saturating_add(1),
            (y1.ceil() as i32).saturating_add(1),
        )
        .cut(self.clip)
    }

    fn usable(&self, c: &Canvas) -> Option<Area> {
        let clip = self.clip.cut(Area::of(c));
        let ok = self.scale.is_finite()
            && self.scale > 0.0
            && self.scale < 1000.0
            && self.x.is_finite()
            && self.y.is_finite();
        (ok && !clip.is_empty()).then_some(clip)
    }
}

/// How wide a line of `units` page units is on the glass at `scale`, in
/// whole screen pixels: the shell can only draw whole pixels, so this is
/// the width of the live line, and the stroke is stored this wide divided
/// by the scale, so the core draws it no wider or narrower when the pen
/// lifts. Always at least one pixel, so the finest nib stays visible at
/// small zooms, and never more than the shell accepts.
pub fn on_glass(units: f32, scale: f32) -> i32 {
    ((units * scale).round() as i32).clamp(1, 200)
}

/// The three nibs on the glass at `scale`. Each nib is at least a pixel
/// wider than the one before it, so the three stay told apart at a small
/// zoom too, where rounding alone would draw the fine and the middle nib
/// the same. At the usual zooms the defaults need no such help: at a scale
/// of 1 they are 3, 4 and 5 pixels.
pub fn pen_glass(units: [f32; 3], scale: f32) -> [i32; 3] {
    let mut px = [0; 3];
    for i in 0..3 {
        let w = on_glass(units[i], scale);
        px[i] = match i {
            0 => w,
            _ => w.max(px[i - 1] + 1).min(200),
        };
    }
    px
}

fn box_of(points: &[(f32, f32)]) -> [f32; 4] {
    points
        .iter()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| {
            [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]
        })
}

/// The box of all points of `strokes`, for [`folio_pdf::Pdf::frame`].
pub fn ink_bounds(strokes: &[Arc<Stroke>]) -> Option<[f32; 4]> {
    strokes.iter().map(|s| s.bounds).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    })
}

impl Stroke {
    /// Points that are not numbers are dropped and far ones pulled in.
    /// `None` when no point is left or the width makes no sense.
    pub fn new(kind: Kind, width: f32, points: Vec<(f32, f32)>) -> Option<Stroke> {
        if !(width.is_finite() && width > 0.0 && width <= 200.0) {
            return None;
        }
        let mut points: Vec<(f32, f32)> = points
            .into_iter()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            .map(|p| (p.0.clamp(-FAR, PAGE_UNITS + FAR), p.1.clamp(-FAR, MAX_Y)))
            .collect();
        points.truncate(MAX_POINTS);
        if points.is_empty() {
            return None;
        }
        let bounds = box_of(&points);
        Some(Stroke {
            kind,
            width,
            points,
            bounds,
            span: None,
        })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn points(&self) -> &[(f32, f32)] {
        &self.points
    }

    /// Box of the points, in page units.
    pub fn bounds(&self) -> [f32; 4] {
        self.bounds
    }

    /// Kernel times of the first and last point, when the stroke carries
    /// them (see the field). `None` for strokes from older files.
    pub fn span(&self) -> Option<(i64, i64)> {
        self.span
    }

    fn with_span(mut self, span: Option<(i64, i64)>) -> Stroke {
        self.span = span;
        self
    }

    /// The pixels this stroke can touch.
    pub fn area(&self, view: &InkView) -> Area {
        view.area(self.bounds, self.width / 2.0)
    }

    /// Whether the eraser moving from `a` to `b` touches the stroke.
    pub fn touched(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        let r = match self.kind {
            Kind::Pen => self.width / 2.0 + ERASER,
            Kind::Highlight => self.width / 2.0,
        };
        let s = box_of(&[a, b]);
        let t = self.bounds;
        if s[0] > t[2] + r || s[2] < t[0] - r || s[1] > t[3] + r || s[3] < t[1] - r {
            return false;
        }
        if let [p] = self.points[..] {
            return segments_near(a, b, p, p, r);
        }
        self.points
            .windows(2)
            .any(|w| segments_near(a, b, w[0], w[1], r))
    }

    /// The same stroke for the exported PDF.
    pub fn shape(&self) -> Shape {
        Shape::Stroke {
            points: self.points.clone(),
            width: self.width,
            gray: match self.kind {
                Kind::Pen => 0,
                Kind::Highlight => HIGHLIGHT_GRAY,
            },
            round: self.kind == Kind::Pen,
            multiply: self.kind == Kind::Highlight,
        }
    }

    pub fn draw(&self, c: &mut Canvas, view: &InkView) {
        let Some(clip) = view.usable(c) else {
            return;
        };
        if self.area(view).cut(clip).is_empty() {
            return;
        }
        match self.kind {
            Kind::Pen => {
                let mut at = self.points[0];
                pen_dot(c, view, clip, at, self.width);
                for (q, e) in smooth_quads(&self.points) {
                    pen_piece(c, view, clip, at, q, e, self.width);
                    at = e;
                }
            }
            Kind::Highlight => self.draw_highlight(c, view, clip),
        }
    }

    fn draw_highlight(&self, c: &mut Canvas, view: &InkView, clip: Area) {
        let area = self.area(view).cut(clip);
        if area.is_empty() {
            return;
        }
        let w = (area.x1 - area.x0) as usize;
        let mut mask = vec![0u8; w * (area.y1 - area.y0) as usize];
        self.highlight_mask(view, clip, &mut mask, area);
        apply_highlight(c, area, &mask);
    }

    /// Covers this stroke into `mask`, laid over `area` (`mask` is
    /// `(area.x1-area.x0) x (area.y1-area.y0)`): the shapes of all the
    /// page's highlights share one mask, so where they overlap the paper
    /// is multiplied once, not once per stroke.
    fn highlight_mask(&self, view: &InkView, clip: Area, mask: &mut [u8], area: Area) {
        let mine = self.area(view).cut(clip).cut(area);
        if mine.is_empty() {
            return;
        }
        let half = self.width * view.scale / 2.0;
        let mut line = vec![view.px(self.points[0])];
        let mut at = self.points[0];
        for (q, e) in smooth_quads(&self.points) {
            flatten(view, at, q, e, |_, b| line.push(b));
            at = e;
        }
        line.dedup();
        // Cut ends: near an end nothing lies beyond the line across it. Round
        // joints further in may reach that far, so every piece within reach
        // of the end is cut, and a loop that comes back later is not.
        let dir = |a: (f32, f32), b: (f32, f32)| {
            let len = dist(a, b).max(1.0e-6);
            ((b.0 - a.0) / len, (b.1 - a.1) / len)
        };
        let n = line.len();
        let (start, end) = match line[..] {
            [a, b, ..] => ((a, dir(a, b)), (line[n - 1], dir(line[n - 1], line[n - 2]))),
            _ => return,
        };
        let mw = (area.x1 - area.x0) as usize;
        let long: f32 = line.windows(2).map(|s| dist(s[0], s[1])).sum();
        let mut way = 0.0;
        for s in line.windows(2) {
            let next = way + dist(s[0], s[1]);
            let cuts = [
                (way <= half + 1.0).then_some(start),
                (long - next <= half + 1.0).then_some(end),
            ];
            way = next;
            capsule(mine, s[0], s[1], half, |x, y, a| {
                let a = cuts.iter().flatten().fold(a, |a, (p, d)| {
                    let t = (x as f32 + 0.5 - p.0) * d.0 + (y as f32 + 0.5 - p.1) * d.1;
                    a.min((t + 0.5).clamp(0.0, 1.0))
                });
                let m = &mut mask[(y - area.y0) as usize * mw + (x - area.x0) as usize];
                *m = (*m).max((a * 255.0) as u8);
            });
        }
    }
}

/// Multiplies the paper in `area` by the highlight `mask` over it, once.
fn apply_highlight(c: &mut Canvas, area: Area, mask: &[u8]) {
    let w = (area.x1 - area.x0) as usize;
    let ink = 255 - u32::from(HIGHLIGHT_GRAY);
    for y in area.y0..area.y1 {
        let row = (y as u32 * c.width) as usize;
        let line = &mut c.pixels[row + area.x0 as usize..row + area.x1 as usize];
        let m = &mask[(y - area.y0) as usize * w..][..w];
        for (p, &a) in line.iter_mut().zip(m) {
            if a > 0 {
                let keep = 255 - (u32::from(a) * ink + 127) / 255;
                *p = ((u32::from(*p) * keep + 127) / 255) as u8;
            }
        }
    }
}

/// Draws a page's strokes: highlighter first, writing over it. The
/// highlights share one mask over their joined box and multiply the paper
/// once together, so a line gone over twice, or two pieces that overlap,
/// is no darker than one pass.
pub fn draw_strokes(c: &mut Canvas, strokes: &[Arc<Stroke>], view: &InkView) {
    let Some(clip) = view.usable(c) else {
        return;
    };
    let mut area = Area::new(0, 0, 0, 0);
    for s in strokes.iter().filter(|s| s.kind == Kind::Highlight) {
        area = area.join(s.area(view).cut(clip));
    }
    if !area.is_empty() {
        let w = (area.x1 - area.x0) as usize;
        let mut mask = vec![0u8; w * (area.y1 - area.y0) as usize];
        for s in strokes.iter().filter(|s| s.kind == Kind::Highlight) {
            s.highlight_mask(view, clip, &mut mask, area);
        }
        apply_highlight(c, area, &mask);
    }
    for s in strokes.iter().filter(|s| s.kind == Kind::Pen) {
        s.draw(c, view);
    }
}

/// The page's strokes for an export, in drawing order.
pub fn shapes(strokes: &[Arc<Stroke>]) -> impl Iterator<Item = Shape> + '_ {
    [Kind::Highlight, Kind::Pen]
        .into_iter()
        .flat_map(|k| strokes.iter().filter(move |s| s.kind == k))
        .map(|s| s.shape())
}

/// Brings print to half strength, so that the writing stands out from it.
/// For the page's own pixels, before the ink goes on.
pub fn fade(pixels: &mut [u8]) {
    for p in pixels {
        *p = 255 - (255 - *p) / 2;
    }
}

// ------------------------------------------------------- while writing

/// One-euro smoothing of the pen's place, in screen pixels (the shell's
/// fixed-point places, scaled by the panel ratio in `app::touch`). The
/// shell runs the identical filter for its live line, with the identical
/// numbers, so what is drawn live and what is kept are the same points.
///
/// Measured on the owner's recording (`pen-132136.bin`, 540 samples/s,
/// median writing speed 322 px/s): the digitiser's own noise is about
/// 0.09 px, but whole-pixel places stair-step by 0.41 px RMS, which is
/// the visible jank. With these numbers the smoothed place finishes
/// 0.65 px (median) to 0.92 px (90th percentile) behind the pen at
/// writing speeds, and slow-speed wander (second-difference std) drops
/// from 0.123 px to 0.024 px. A 90-degree corner at 300 px/s is cut by
/// about half a pixel and stays a corner. Faster hands get a higher
/// cutoff and less lag; slow hands get more smoothing.
pub struct Smooth {
    x: SmoothAxis,
    y: SmoothAxis,
    raw: (f32, f32),
}

#[derive(Clone, Copy)]
struct SmoothAxis {
    hat: f64,
    dhat: f64,
    prev_raw: f64,
    last_ms: i64,
    started: bool,
}

/// Cutoff at rest (Hz): more smoothing the slower the pen.
pub const SMOOTH_MIN_CUTOFF: f64 = 12.0;
/// Cutoff grows by this many Hz per pixel/second of pen speed.
pub const SMOOTH_BETA: f64 = 0.25;
/// Low-pass for the speed estimate (Hz).
pub const SMOOTH_D_CUTOFF: f64 = 20.0;

fn smooth_alpha(cutoff_hz: f64, dt: f64) -> f64 {
    let tau = 1.0 / (2.0 * std::f64::consts::PI * cutoff_hz);
    1.0 / (1.0 + tau / dt)
}

impl SmoothAxis {
    fn push(&mut self, v: f64, t_ms: i64) -> f64 {
        if !self.started {
            *self = SmoothAxis {
                hat: v,
                dhat: 0.0,
                prev_raw: v,
                last_ms: t_ms,
                started: true,
            };
            return v;
        }
        let span = t_ms - self.last_ms;
        if span > 60_000 {
            // A long pause (or a clock that restarted): start over rather
            // than trust a derivative across it.
            self.hat = v;
            self.dhat = 0.0;
        } else {
            let dt = (span as f64 / 1000.0).clamp(0.0005, 0.05);
            let dv = (v - self.prev_raw) / dt;
            let ad = smooth_alpha(SMOOTH_D_CUTOFF, dt);
            self.dhat = ad * dv + (1.0 - ad) * self.dhat;
            let cutoff = SMOOTH_MIN_CUTOFF + SMOOTH_BETA * self.dhat.abs();
            let a = smooth_alpha(cutoff, dt);
            self.hat = a * v + (1.0 - a) * self.hat;
        }
        self.prev_raw = v;
        self.last_ms = t_ms;
        self.hat
    }
}

impl Smooth {
    pub fn new() -> Smooth {
        Smooth {
            x: SmoothAxis {
                hat: 0.0,
                dhat: 0.0,
                prev_raw: 0.0,
                last_ms: 0,
                started: false,
            },
            y: SmoothAxis {
                hat: 0.0,
                dhat: 0.0,
                prev_raw: 0.0,
                last_ms: 0,
                started: false,
            },
            raw: (0.0, 0.0),
        }
    }

    /// The smoothed place for a raw pen place at `t_ms` (kernel time).
    /// The first point comes back as it came.
    pub fn push(&mut self, p: (f32, f32), t_ms: i64) -> (f32, f32) {
        self.raw = p;
        (
            self.x.push(f64::from(p.0), t_ms) as f32,
            self.y.push(f64::from(p.1), t_ms) as f32,
        )
    }

    /// The last raw place, unfiltered: where the pen really lifted. The
    /// end of a stroke is put there, so a line (and a highlight's ends)
    /// reach as far as the pen went, not as far as the filter had caught up.
    pub fn last_raw(&self) -> (f32, f32) {
        self.raw
    }
}

impl Default for Smooth {
    fn default() -> Smooth {
        Smooth::new()
    }
}

/// A stroke under the pen. [`LiveStroke::draw_new`] draws what became final
/// since the last call; the lines it leaves are exactly those of the finished
/// stroke.
#[derive(Debug, Clone)]
pub struct LiveStroke {
    kind: Kind,
    width: f32,
    points: Vec<(f32, f32)>,
    /// How many curve pieces are on the canvas.
    drawn: usize,
    /// Kernel times of the first and last kept point, when the caller
    /// stamps them (`add_t`).
    first_ms: Option<i64>,
    last_ms: Option<i64>,
}

impl LiveStroke {
    /// `width` is the line's width in page units, as it is kept on disk:
    /// for the pen, the nib's width on the glass divided by the scale; for
    /// the highlighter, its own. A highlighter with no usable width gets
    /// [`HIGHLIGHT_WIDTH`].
    pub fn new(kind: Kind, width: f32, at: (f32, f32)) -> LiveStroke {
        LiveStroke {
            kind,
            width: match kind {
                Kind::Pen => width,
                Kind::Highlight => {
                    if width.is_finite() && width > 0.0 {
                        width
                    } else {
                        HIGHLIGHT_WIDTH
                    }
                }
            },
            points: vec![at],
            drawn: 0,
            first_ms: None,
            last_ms: None,
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Takes the pen's next place. `false` when it hardly moved.
    pub fn add(&mut self, p: (f32, f32)) -> bool {
        self.add_t(p, None)
    }

    /// [`LiveStroke::add`] with the place's kernel time (ms), kept for
    /// the finished stroke's span. The time is taken even when the place
    /// is closer than a step: the span ends where the pen lifted.
    pub fn add_t(&mut self, p: (f32, f32), t_ms: Option<i64>) -> bool {
        if let Some(t) = t_ms {
            if self.first_ms.is_none() {
                self.first_ms = Some(t);
            }
            self.last_ms = Some(t);
        }
        if !(p.0.is_finite() && p.1.is_finite()) {
            return false;
        }
        let last = self.points[self.points.len() - 1];
        if dist(p, last) < MIN_STEP || self.points.len() >= MAX_POINTS {
            return false;
        }
        self.points.push(p);
        true
    }

    /// Stamps the stroke's span with a time (the first point's, until
    /// points follow). A stroke begun by `pen_down` gets its down time
    /// here; `add_t` moves the end.
    pub fn stamp(&mut self, t_ms: i64) {
        if self.first_ms.is_none() {
            self.first_ms = Some(t_ms);
        }
        self.last_ms = Some(t_ms);
    }

    /// Keeps the pen's true end place (the unfiltered one) even when it
    /// is closer than a step to the last kept point, so strokes and
    /// highlight ends reach where the pen went. `false` when it is the
    /// last point already, or not a number.
    pub fn add_end(&mut self, p: (f32, f32), t_ms: Option<i64>) -> bool {
        if let Some(t) = t_ms {
            if self.first_ms.is_none() {
                self.first_ms = Some(t);
            }
            self.last_ms = Some(t);
        }
        if !(p.0.is_finite() && p.1.is_finite()) || self.points.len() >= MAX_POINTS {
            return false;
        }
        let last = self.points[self.points.len() - 1];
        if dist(p, last) < 0.05 {
            return false;
        }
        self.points.push(p);
        true
    }

    /// Whether the pen only touched the page and never moved.
    pub fn is_dot(&self) -> bool {
        self.points.len() == 1
    }

    /// Draws the pieces that further points can no longer change. The line
    /// stays half a step behind the pen until [`LiveStroke::finish`]. Returns
    /// the changed pixels. The highlighter is drawn here as "never lighter
    /// than its gray"; draw its area again once it is finished.
    pub fn draw_new(&mut self, c: &mut Canvas, view: &InkView) -> Option<Area> {
        let clip = view.usable(c)?;
        let n = self.points.len();
        let mut changed = Area::new(0, 0, 0, 0);
        let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        // Piece i runs around point i + 1 and needs point i + 2.
        while self.drawn + 2 < n {
            let i = self.drawn;
            let from = if i == 0 {
                self.points[0]
            } else {
                mid(self.points[i], self.points[i + 1])
            };
            let (q, to) = (
                self.points[i + 1],
                mid(self.points[i + 1], self.points[i + 2]),
            );
            match self.kind {
                Kind::Pen => {
                    if i == 0 {
                        pen_dot(c, view, clip, from, self.width);
                    }
                    pen_piece(c, view, clip, from, q, to, self.width);
                }
                Kind::Highlight => {
                    let half = self.width * view.scale / 2.0;
                    flatten(view, from, q, to, |a, b| {
                        darken(c, clip, a, b, half, HIGHLIGHT_GRAY);
                    });
                }
            }
            changed = changed.join(
                view.area(box_of(&[from, q, to]), self.width / 2.0)
                    .cut(clip),
            );
            self.drawn += 1;
        }
        (!changed.is_empty()).then_some(changed)
    }

    /// The finished stroke. A highlighter line that is level becomes straight;
    /// a touch becomes a dot.
    pub fn finish(mut self) -> Stroke {
        if self.points.len() == 1 {
            let p = self.points[0];
            self.points.push((p.0 + 1.0, p.1 + 1.0));
        }
        if self.kind == Kind::Highlight {
            self.points = level_highlight(&self.points, self.width);
        }
        let span = match (self.first_ms, self.last_ms) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        };
        Stroke::new(self.kind, self.width, self.points)
            .or_else(|| Stroke::new(self.kind, PENS[PEN_DEFAULT].1, vec![(0.0, 0.0)]))
            .expect("a point that is a number")
            .with_span(span)
    }
}

/// A level highlight becomes one straight line at its mean height,
/// from its first to its last x: what a sweep along a text line is meant
/// to do, hand wobble and all. Anything taller keeps its points. The
/// ends stay in the sweep's own order (right to left when the tablet
/// is turned), so a following piece can still tell which end of this
/// one it continues from.
fn level_highlight(points: &[(f32, f32)], width: f32) -> Vec<(f32, f32)> {
    let b = box_of(points);
    if points.len() < 2 || b[3] - b[1] >= width {
        return points.to_vec();
    }
    let y = points.iter().map(|p| p.1).sum::<f32>() / points.len() as f32;
    match (points.first(), points.last()) {
        (Some(a), Some(z)) if z.0 < a.0 => vec![(b[2], y), (b[0], y)],
        _ => vec![(b[0], y), (b[2], y)],
    }
}

/// How soon after one highlight piece the next may pick the same line up
/// (ms). Contact dropouts that outlast the shell's bridge are usually
/// back under a few hundred ms; a deliberate new sweep is slower.
pub const HIGHLIGHT_JOIN_MS: i64 = 350;

/// Direction of a stroke at its start (`head`) or end, taken over the
/// last stretch of at least `reach` units so single points do not steer.
fn end_direction(points: &[(f32, f32)], head: bool, reach: f32) -> Option<(f32, f32)> {
    if points.len() < 2 {
        return None;
    }
    let (edge, mut other) = if head {
        (points[0], points[1])
    } else {
        (points[points.len() - 1], points[points.len() - 2])
    };
    let seq: &[(f32, f32)] = if head {
        points
    } else {
        &points.iter().rev().copied().collect::<Vec<_>>()
    };
    for &p in &seq[1..] {
        other = p;
        if dist(edge, p) >= reach {
            break;
        }
    }
    let d = if head {
        (other.0 - edge.0, other.1 - edge.1)
    } else {
        (edge.0 - other.0, edge.1 - other.1)
    };
    let len = d.0.hypot(d.1);
    (len > 1.0e-6).then_some((d.0 / len, d.1 / len))
}

/// `next` continuing `prev`: one highlight the contact detector cut in
/// two. Joined when `next` starts soon after `prev` ended (see
/// [`HIGHLIGHT_JOIN_MS`]), within a width of where `prev` stopped, and
/// heading on the way `prev` was heading and `next` goes on. The joined
/// stroke spans both, bridge included, and is straightened as a whole,
/// so the pieces line up instead of stepping. `None` unless all hold;
/// strokes without times (older files) never join here.
pub fn joined_highlight(prev: &Stroke, next: &Stroke) -> Option<Stroke> {
    if prev.kind != Kind::Highlight || next.kind != Kind::Highlight {
        return None;
    }
    if (prev.width - next.width).abs() > 2.0 {
        return None;
    }
    let (start, end) = (prev.span?, next.span?);
    let gap_ms = end.0 - start.1;
    if !(0..=HIGHLIGHT_JOIN_MS).contains(&gap_ms) {
        return None;
    }
    let (a, b) = (prev.points[prev.points.len() - 1], next.points[0]);
    let bridge = dist(a, b);
    if bridge > prev.width * 0.75 {
        return None;
    }
    let reach = (prev.width * 0.5).max(8.0);
    let (d_prev, d_next) = (
        end_direction(&prev.points, false, reach)?,
        end_direction(&next.points, true, reach)?,
    );
    let dot = |u: (f32, f32), v: (f32, f32)| u.0 * v.0 + u.1 * v.1;
    // On the same heading (within about 45 degrees) at every joint, and
    // the new piece starts on the line the old one was travelling. A
    // bridge that is all but nothing has no heading to test: the two
    // pieces' own headings must agree instead.
    let heading_ok = bridge < 1.0 && dot(d_prev, d_next) >= 0.7
        || bridge >= 1.0 && {
            let d_bridge = ((b.0 - a.0) / bridge, (b.1 - a.1) / bridge);
            dot(d_prev, d_bridge) >= 0.7 && dot(d_bridge, d_next) >= 0.7
        };
    if !heading_ok {
        return None;
    }
    let lateral = ((b.0 - a.0) * d_prev.1 - (b.1 - a.1) * d_prev.0).abs();
    if lateral > prev.width / 2.0 {
        return None;
    }
    let mut points = prev.points.clone();
    for p in &next.points {
        if points.last().is_some_and(|q| dist(*q, *p) < 0.05) {
            continue;
        }
        points.push(*p);
    }
    let points = level_highlight(&points, prev.width);
    Stroke::new(Kind::Highlight, prev.width, points).map(|s| s.with_span(Some((start.0, end.1))))
}

// ------------------------------------------------------------- raster

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Hands the straight pieces of a curve, in pixels, to `f`.
fn flatten(
    view: &InkView,
    a: (f32, f32),
    q: (f32, f32),
    e: (f32, f32),
    mut f: impl FnMut((f32, f32), (f32, f32)),
) {
    if q == e {
        return f(view.px(a), view.px(e));
    }
    let (a, q, e) = (view.px(a), view.px(q), view.px(e));
    // A chord of 1/n of the curve strays |a - 2q + e| / 4n² from it.
    let bend = (a.0 - 2.0 * q.0 + e.0).hypot(a.1 - 2.0 * q.1 + e.1);
    let n = ((bend / 0.6).sqrt().ceil() as usize).clamp(1, 64);
    let mut from = a;
    for i in 1..=n {
        let to = if i == n {
            e
        } else {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let at = |a: f32, q: f32, e: f32| u * u * a + 2.0 * u * t * q + t * t * e;
            (at(a.0, q.0, e.0), at(a.1, q.1, e.1))
        };
        f(from, to);
        from = to;
    }
}

fn pen_dot(c: &mut Canvas, view: &InkView, clip: Area, p: (f32, f32), width: f32) {
    let p = view.px(p);
    darken(c, clip, p, p, width * view.scale / 2.0, 0);
}

fn pen_piece(
    c: &mut Canvas,
    view: &InkView,
    clip: Area,
    a: (f32, f32),
    q: (f32, f32),
    e: (f32, f32),
    width: f32,
) {
    let half = width * view.scale / 2.0;
    flatten(view, a, q, e, |a, b| darken(c, clip, a, b, half, 0));
}

/// Lays a round-ended line on the canvas: no pixel gets lighter, and none
/// darker than its share of `ink`.
fn darken(c: &mut Canvas, clip: Area, a: (f32, f32), b: (f32, f32), half: f32, ink: u8) {
    let width = c.width as usize;
    let depth = f32::from(255 - ink);
    let px = &mut c.pixels;
    capsule(clip, a, b, half, |x, y, cover| {
        let p = &mut px[y as usize * width + x as usize];
        *p = (*p).min((255.0 - cover * depth) as u8);
    });
}

/// Calls `f(x, y, coverage)` for each pixel of `clip` that a round-ended line
/// from `a` to `b` with radius `half` touches. The shape is convex, so each
/// row is one run, and only the pixels near its ends need a distance.
fn capsule(clip: Area, a: (f32, f32), b: (f32, f32), half: f32, mut f: impl FnMut(i32, i32, f32)) {
    let ok = |p: (f32, f32)| p.0.abs() < 1.0e7 && p.1.abs() < 1.0e7;
    if !(ok(a) && ok(b) && half.is_finite() && half > 0.0) {
        return;
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let len = len2.sqrt();
    let outer = half + 0.5;
    let inner = half - 0.5;
    let y0 = ((a.1.min(b.1) - outer).floor() as i32).max(clip.y0);
    let y1 = ((a.1.max(b.1) + outer).ceil() as i32).min(clip.y1);
    // The run of a row at height y inside the line widened to radius r.
    let run = |y: f32, r: f32| -> Option<(f32, f32)> {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in [a, b] {
            let h = y - p.1;
            if h.abs() <= r {
                let w = (r * r - h * h).sqrt();
                lo = lo.min(p.0 - w);
                hi = hi.max(p.0 + w);
            }
        }
        if len > 1.0e-3 && dy != 0.0 {
            let (nx, ny) = (-dy / len * r, dx / len * r);
            for s in [1.0f32, -1.0] {
                let t = (y - (a.1 + s * ny)) / dy;
                if (0.0..=1.0).contains(&t) {
                    let x = a.0 + s * nx + dx * t;
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
            }
        }
        (lo <= hi).then_some((lo, hi))
    };
    for y in y0..y1 {
        let cy = y as f32 + 0.5;
        let Some((lo, hi)) = run(cy, outer) else {
            continue;
        };
        let x0 = ((lo - 0.5).floor() as i32).max(clip.x0);
        let x1 = ((hi + 0.5).ceil() as i32).min(clip.x1);
        // Pixel centres surely inside at full strength.
        let (f0, f1) = match (inner > 0.0).then(|| run(cy, inner)).flatten() {
            Some((lo, hi)) => ((lo - 0.5).ceil() as i32, (hi - 0.5).floor() as i32 + 1),
            None => (i32::MAX, i32::MIN),
        };
        let mut x = x0;
        while x < x1 {
            if x >= f0 && x < f1 {
                while x < f1.min(x1) {
                    f(x, y, 1.0);
                    x += 1;
                }
                continue;
            }
            let p = (x as f32 + 0.5 - a.0, cy - a.1);
            let t = if len2 > 0.0 {
                ((p.0 * dx + p.1 * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let d = (p.0 - dx * t).hypot(p.1 - dy * t);
            let cover = (outer - d).clamp(0.0, 1.0);
            if cover > 0.0 {
                f(x, y, cover);
            }
            x += 1;
        }
    }
}

/// Whether two straight pieces come within `r` of each other.
fn segments_near(a: (f32, f32), b: (f32, f32), p: (f32, f32), q: (f32, f32), r: f32) -> bool {
    let near = |v: (f32, f32), s: (f32, f32), e: (f32, f32)| {
        let (dx, dy) = (e.0 - s.0, e.1 - s.1);
        let l = dx * dx + dy * dy;
        let t = if l > 0.0 {
            (((v.0 - s.0) * dx + (v.1 - s.1) * dy) / l).clamp(0.0, 1.0)
        } else {
            0.0
        };
        dist(v, (s.0 + dx * t, s.1 + dy * t)) < r
    };
    let side = |s: (f32, f32), e: (f32, f32), v: (f32, f32)| {
        (e.0 - s.0) * (v.1 - s.1) - (e.1 - s.1) * (v.0 - s.0)
    };
    near(a, p, q)
        || near(b, p, q)
        || near(p, a, b)
        || near(q, a, b)
        || (side(a, b, p) * side(a, b, q) < 0.0 && side(p, q, a) * side(p, q, b) < 0.0)
}

// ------------------------------------------------------------ storage

/// Steps per page unit on disk, in the current file version: 32 steps
/// is a 1/32-unit grid (about 0.04 px on the glass), fine enough that
/// the bytes never show; version 1 files used 8.
pub(crate) const GRID: f32 = 32.0;
pub(crate) const GRID_OLD: f32 = 8.0;

/// Writes `v` seven bits at a time, low ones first.
pub(crate) fn put_var(o: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        o.push(v as u8 | 0x80);
        v >>= 7;
    }
    o.push(v as u8);
}

pub(crate) fn get_var(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let (&x, rest) = b.split_first()?;
        *b = rest;
        v |= u64::from(x & 0x7F) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

fn put_signed(o: &mut Vec<u8>, v: i64) {
    put_var(o, ((v << 1) ^ (v >> 63)) as u64);
}

fn get_signed(b: &mut &[u8]) -> Option<i64> {
    let v = get_var(b)?;
    Some((v >> 1) as i64 ^ -((v & 1) as i64))
}

/// Strokes as bytes: about two bytes a point. `grid` steps per page
/// unit; `times` also writes each stroke's span (both halves of it,
/// zigzag), which only the current version does.
pub(crate) fn encode(o: &mut Vec<u8>, strokes: &[Arc<Stroke>], grid: f32, times: bool) {
    put_var(o, strokes.len() as u64);
    for s in strokes {
        o.push(match s.kind {
            Kind::Pen => 0,
            Kind::Highlight => 1,
        });
        put_var(o, (s.width * grid).round() as u64);
        put_var(o, s.points.len() as u64);
        let mut last = (0i64, 0i64);
        for p in &s.points {
            let at = ((p.0 * grid).round() as i64, (p.1 * grid).round() as i64);
            put_signed(o, at.0 - last.0);
            put_signed(o, at.1 - last.1);
            last = at;
        }
        if times {
            let (a, z) = s.span.unwrap_or((0, 0));
            put_signed(o, a);
            put_signed(o, z);
        }
    }
}

/// Reads [`encode`] at `grid` steps per unit, spans when `times`.
/// Whatever is whole is returned; `false` says that something was not.
pub(crate) fn decode(b: &mut &[u8], grid: f32, times: bool) -> (Strokes, bool) {
    let mut out = Strokes::new();
    let Some(n) = get_var(b) else {
        return (out, false);
    };
    for _ in 0..n {
        if out.len() >= MAX_STROKES {
            return (out, false);
        }
        let Some(s) = decode_one(b, grid, times) else {
            return (out, false);
        };
        out.push(Arc::new(s));
    }
    (out, true)
}

fn decode_one(b: &mut &[u8], grid: f32, times: bool) -> Option<Stroke> {
    let (&kind, rest) = b.split_first()?;
    *b = rest;
    let kind = match kind {
        0 => Kind::Pen,
        1 => Kind::Highlight,
        _ => return None,
    };
    let width = get_var(b)? as f32 / grid;
    let n = get_var(b)?;
    // Two bytes a point at least: a count past the data is damage.
    if n == 0 || n > MAX_POINTS as u64 || n * 2 > b.len() as u64 {
        return None;
    }
    let mut points = Vec::with_capacity(n as usize);
    let mut at = (0i64, 0i64);
    for _ in 0..n {
        at.0 = at.0.checked_add(get_signed(b)?)?;
        at.1 = at.1.checked_add(get_signed(b)?)?;
        points.push((at.0 as f32 / grid, at.1 as f32 / grid));
    }
    let mut s = Stroke::new(kind, width, points)?;
    if times {
        let a = get_signed(b)?;
        let z = get_signed(b)?;
        // (0, 0) is how an unstamped stroke is written.
        s.span = (a != 0 || z != 0).then_some((a, z));
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(scale: f32, x: f32, y: f32, c: &Canvas) -> InkView {
        InkView {
            scale,
            x,
            y,
            clip: Area::of(c),
        }
    }

    /// A line that turns, crosses itself and has sharp corners.
    fn scribble(n: usize) -> Vec<(f32, f32)> {
        (0..n)
            .map(|i| {
                let t = i as f32 * 0.21;
                (
                    150.0 + t * 9.0 + 70.0 * (t * 1.7).sin(),
                    140.0 + 60.0 * (t * 2.3).cos() + (i % 7) as f32 * 3.0,
                )
            })
            .collect()
    }

    fn write(kind: Kind, width: f32, points: &[(f32, f32)]) -> LiveStroke {
        let mut l = LiveStroke::new(kind, width, points[0]);
        points[1..].iter().for_each(|p| {
            l.add(*p);
        });
        l
    }

    /// Coverage by brute force: 8 x 8 samples a pixel over the flattened line.
    fn sampled(points: &[(f32, f32)], half: f32, w: u32, h: u32, v: &InkView) -> Vec<f32> {
        let mut segs = Vec::new();
        let mut at = points[0];
        for (q, e) in smooth_quads(points) {
            for i in 0..16 {
                let p = |t: f32| {
                    let u = 1.0 - t;
                    v.px((
                        u * u * at.0 + 2.0 * u * t * q.0 + t * t * e.0,
                        u * u * at.1 + 2.0 * u * t * q.1 + t * t * e.1,
                    ))
                };
                segs.push((p(i as f32 / 16.0), p((i + 1) as f32 / 16.0)));
            }
            at = e;
        }
        let mut out = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let mut hit = 0;
                for s in 0..64 {
                    let p = (
                        x as f32 + ((s % 8) as f32 + 0.5) / 8.0,
                        y as f32 + ((s / 8) as f32 + 0.5) / 8.0,
                    );
                    hit += i32::from(segs.iter().any(|g| segments_near(p, p, g.0, g.1, half)));
                }
                out.push(hit as f32 / 64.0);
            }
        }
        out
    }

    #[test]
    fn a_line_covers_what_its_shape_covers() {
        let pts = [(12.0, 14.0), (40.0, 18.0), (44.0, 40.0), (15.0, 44.0)];
        let mut c = Canvas::new(60, 60);
        let v = view(1.0, 0.0, 0.0, &c);
        let s = Stroke::new(Kind::Pen, 8.0, pts.to_vec()).unwrap();
        s.draw(&mut c, &v);
        let want = sampled(&pts, 4.0, 60, 60, &v);
        for (i, (p, w)) in c.pixels.iter().zip(&want).enumerate() {
            let got = 1.0 - f32::from(*p) / 255.0;
            assert!(
                (got - w).abs() < 0.25,
                "pixel {},{}: {got} against {w}",
                i % 60,
                i / 60
            );
        }
        let (got, want): (f32, f32) = (
            c.pixels.iter().map(|p| 1.0 - f32::from(*p) / 255.0).sum(),
            want.iter().sum(),
        );
        assert!((got / want - 1.0).abs() < 0.02, "area {got} against {want}");
    }

    #[test]
    fn drawing_as_the_pen_moves_gives_the_finished_line() {
        let pts = scribble(160);
        for scale in [0.8f32, 1.13, 3.0] {
            let mut live = Canvas::new(600, 500);
            let v = view(scale, -30.0, 10.0, &live);
            let mut l = LiveStroke::new(Kind::Pen, 8.0, pts[0]);
            let mut areas = Area::new(0, 0, 0, 0);
            let mut before = live.pixels.clone();
            for p in &pts[1..] {
                l.add(*p);
                if let Some(a) = l.draw_new(&mut live, &v) {
                    // Nothing changes outside the area it names.
                    for (i, (x, y)) in before.iter().zip(&live.pixels).enumerate() {
                        let at = ((i % 600) as i32, (i / 600) as i32);
                        let inside = at.0 >= a.x0 && at.0 < a.x1 && at.1 >= a.y0 && at.1 < a.y1;
                        assert!(inside || x == y);
                    }
                    before = live.pixels.clone();
                    areas = areas.join(a);
                }
            }
            let done = l.finish();
            let mut whole = Canvas::new(600, 500);
            done.draw(&mut whole, &v);
            assert!(whole.pixels.contains(&0));
            // Only the last half step was missing; drawing the finished line
            // over it completes the picture exactly.
            done.draw(&mut live, &v);
            assert_eq!(live.pixels, whole.pixels, "scale {scale}");
            assert_eq!(done.area(&v).join(areas), done.area(&v));
        }
    }

    #[test]
    fn a_piece_of_the_view_is_drawn_as_part_of_the_whole() {
        let strokes: Strokes = vec![
            Arc::new(Stroke::new(Kind::Pen, 13.0, scribble(100)).unwrap()),
            Arc::new(write(Kind::Highlight, 0.0, &[(100.0, 100.0), (300.0, 210.0)]).finish()),
        ];
        let mut whole = Canvas::new(500, 400);
        let v = view(1.3, 0.0, 0.0, &whole);
        draw_strokes(&mut whole, &strokes, &v);
        let mut part = Canvas::new(500, 400);
        let clip = Area::new(170, 90, 320, 250);
        draw_strokes(&mut part, &strokes, &InkView { clip, ..v });
        for y in 0..400 {
            for x in 0..500 {
                let i = y * 500 + x;
                let inside = (170..320).contains(&x) && (90..250).contains(&y);
                let want = if inside { whole.pixels[i] } else { 255 };
                assert_eq!(part.pixels[i], want, "{x},{y}");
            }
        }
    }

    #[test]
    fn the_highlighter_only_darkens_and_not_twice() {
        let mut c = Canvas::new(400, 200);
        for (i, p) in c.pixels.iter_mut().enumerate() {
            *p = (i % 256) as u8;
        }
        let before = c.pixels.clone();
        // It crosses itself.
        let pts: Vec<(f32, f32)> = [(60.0, 60.0), (300.0, 150.0), (300.0, 50.0), (60.0, 140.0)]
            .windows(2)
            .flat_map(|w| {
                (0..20).map(move |i| {
                    let t = i as f32 / 20.0;
                    (
                        w[0].0 + (w[1].0 - w[0].0) * t,
                        w[0].1 + (w[1].1 - w[0].1) * t,
                    )
                })
            })
            .collect();
        let s = write(Kind::Highlight, 0.0, &pts).finish();
        assert!(s.points().len() > 2, "not level, so not straightened");
        let v = view(1.0, 0.0, 0.0, &c);
        s.draw(&mut c, &v);
        assert_ne!(before, c.pixels);
        for (a, b) in before.iter().zip(&c.pixels) {
            assert!(b <= a);
            assert!(u32::from(*b) >= u32::from(*a) * 186 / 255, "{a} to {b}");
        }
    }

    #[test]
    fn a_level_highlight_is_straight_with_cut_ends() {
        let s = write(
            Kind::Highlight,
            HIGHLIGHT_WIDTH,
            &[(100.0, 98.0), (160.0, 104.0), (240.0, 95.0), (300.0, 103.0)],
        )
        .finish();
        assert_eq!(s.width(), HIGHLIGHT_WIDTH);
        assert_eq!(s.points().len(), 2);
        assert_eq!(s.points()[0].1, s.points()[1].1);
        let mut c = Canvas::new(400, 200);
        s.draw(
            &mut c,
            &InkView {
                scale: 1.0,
                x: 0.0,
                y: 0.0,
                clip: Area::new(0, 0, 400, 200),
            },
        );
        let at = |x: u32, y: u32| c.pixels[(y * 400 + x) as usize];
        assert_eq!(at(101, 100), HIGHLIGHT_GRAY);
        assert_eq!(at(298, 100), HIGHLIGHT_GRAY);
        assert_eq!(at(96, 100), 255, "no round end");
        assert_eq!(at(304, 100), 255);
        assert_eq!(at(200, 75), 255);
    }

    #[test]
    fn a_touch_leaves_a_dot() {
        let l = LiveStroke::new(Kind::Pen, 8.0, (50.0, 50.0));
        assert!(l.is_dot());
        let s = l.finish();
        let mut c = Canvas::new(100, 100);
        let v = view(1.0, 0.0, 0.0, &c);
        s.draw(&mut c, &v);
        assert_eq!(c.pixels[50 * 100 + 50], 0);
        assert_eq!(c.pixels[50 * 100 + 60], 255);
        assert_eq!(c.pixels[40 * 100 + 50], 255);
    }

    #[test]
    fn the_eraser_finds_whole_strokes_near_its_way() {
        // A pen stroke is reached to its edge plus ERASER past it: a line
        // 5 units wide, 2.5 + 12 units from its centre.
        let line = Stroke::new(Kind::Pen, 5.0, vec![(100.0, 100.0), (300.0, 100.0)]).unwrap();
        assert!(line.touched((200.0, 110.0), (200.0, 110.0)));
        assert!(!line.touched((200.0, 116.0), (200.0, 116.0)));
        // A fast move from one side to the other.
        assert!(line.touched((200.0, 20.0), (210.0, 180.0)));
        assert!(!line.touched((320.0, 20.0), (320.0, 180.0)));
        // The reach follows the width: a thin line is not taken from as
        // far off as a thick old one, so its neighbours survive.
        let thin = Stroke::new(Kind::Pen, PENS[0].1, vec![(100.0, 100.0), (300.0, 100.0)]).unwrap();
        assert!(!thin.touched((200.0, 114.0), (200.0, 114.0)));
        let thick = Stroke::new(Kind::Pen, 13.0, vec![(100.0, 100.0), (300.0, 100.0)]).unwrap();
        assert!(thick.touched((200.0, 117.0), (200.0, 117.0)));
        let hi = Stroke::new(Kind::Highlight, 36.0, vec![(100.0, 100.0), (300.0, 100.0)]).unwrap();
        assert!(hi.touched((200.0, 117.0), (200.0, 117.0)));
        assert!(!hi.touched((200.0, 119.0), (200.0, 119.0)));
        let dot = Stroke::new(Kind::Pen, 5.0, vec![(10.0, 10.0)]).unwrap();
        assert!(dot.touched((12.0, 12.0), (12.0, 12.0)));
    }

    #[test]
    fn the_default_nibs_are_pen_wide_and_told_apart_on_the_glass() {
        for (mm, pen) in NIB_MM.into_iter().zip(PENS) {
            assert!((pen.1 / UNITS_PER_MM - mm).abs() < 0.001, "{}", pen.0);
        }
        let units = [PENS[0].1, PENS[1].1, PENS[2].1];
        // The page about as wide as the screen: 1404 pixels over 1240 units.
        assert_eq!(pen_glass(units, 1404.0 / PAGE_UNITS), [3, 4, 5]);
        assert_eq!(pen_glass(units, 1.0), [3, 4, 5]);
        assert_eq!(pen_glass(units, 2.0), [6, 7, 9]);
        // Half that zoom still tells them apart, and the finest is there.
        let small = pen_glass(units, 0.5);
        assert_eq!(small, [1, 2, 3]);
        assert!(small.iter().all(|px| *px >= 1));
    }

    #[test]
    fn the_live_width_is_the_width_the_core_draws() {
        // As `pen_down` keeps a stroke: the glass width over the scale.
        // Drawn at that scale it rounds back to the same whole pixels, so
        // the line does not jump when the pen lifts.
        let units = [PENS[0].1, PENS[1].1, PENS[2].1];
        for scale in [0.5f32, 1.0, 1404.0 / PAGE_UNITS, 2.0] {
            for (i, px) in pen_glass(units, scale).into_iter().enumerate() {
                let kept = px as f32 / scale;
                let s = write(Kind::Pen, kept, &[(10.0, 10.0), (60.0, 12.0)]).finish();
                assert_eq!(on_glass(s.width(), scale), px, "nib {i} at scale {scale}");
                // And through the bytes: the grid holds the width to
                // within half a step, which at these zooms is no pixel.
                let strokes: Strokes = vec![Arc::new(s)];
                let mut b = Vec::new();
                encode(&mut b, &strokes, GRID, true);
                let (back, whole) = decode(&mut &b[..], GRID, true);
                assert!(whole);
                assert_eq!(
                    on_glass(back[0].width(), scale),
                    px,
                    "nib {i} at scale {scale} after the bytes"
                );
            }
        }
    }

    #[test]
    fn strokes_written_with_the_old_pens_keep_their_width() {
        // The widths the old pens wrote (5, 8, 13 units) are in files on
        // the tablet; the bytes say the width itself, so they come back
        // as they were and are not redrawn at a nib's width.
        for width in [5.0f32, 8.0, 13.0, HIGHLIGHT_WIDTH] {
            let kind = if width == HIGHLIGHT_WIDTH {
                Kind::Highlight
            } else {
                Kind::Pen
            };
            let strokes: Strokes = vec![Arc::new(
                Stroke::new(kind, width, vec![(10.0, 10.0), (110.0, 14.0)]).unwrap(),
            )];
            let mut b = Vec::new();
            encode(&mut b, &strokes, GRID, true);
            let (back, whole) = decode(&mut &b[..], GRID, true);
            assert!(whole);
            assert_eq!(back[0].width(), width);
        }
    }

    #[test]
    fn small_writing_keeps_its_shape_on_a_thin_line() {
        // Points a unit apart are kept now, so a corner the width of the
        // finest nib is not smoothed away.
        let mut l = LiveStroke::new(Kind::Pen, PENS[0].1, (50.0, 50.0));
        assert!(!l.add((50.8, 50.0)), "closer than a step");
        assert!(l.add((51.6, 50.0)));
        assert!(l.add((53.0, 48.6)));
        assert!(l.add((54.4, 48.6)));
        let s = l.finish();
        assert_eq!(s.points().len(), 4);
        // A dot of the finest nib still shows.
        let dot = LiveStroke::new(Kind::Pen, PENS[0].1, (50.0, 50.0)).finish();
        let mut c = Canvas::new(100, 100);
        let v = view(1.0, 0.0, 0.0, &c);
        dot.draw(&mut c, &v);
        assert_eq!(c.pixels[50 * 100 + 50], 0);
        assert!(
            c.pixels[49 * 100 + 50] < 255,
            "the dot is more than a point"
        );
    }

    #[test]
    fn bytes_give_the_strokes_back_and_damage_never_panics() {
        let strokes: Strokes = vec![
            Arc::new(Stroke::new(Kind::Pen, 5.0, scribble(300)).unwrap()),
            Arc::new(Stroke::new(Kind::Highlight, 36.0, vec![(-3.0, 9.5), (1200.0, 9.5)]).unwrap()),
            Arc::new(Stroke::new(Kind::Pen, 13.0, vec![(1239.9, 1700.1)]).unwrap()),
        ];
        let mut b = Vec::new();
        encode(&mut b, &strokes, GRID, true);
        assert!(b.len() < 303 * 5, "{} bytes for 303 points", b.len());
        let (back, whole) = decode(&mut &b[..], GRID, true);
        assert!(whole);
        assert_eq!(back.len(), 3);
        for (a, z) in strokes.iter().zip(&back) {
            assert_eq!(
                (a.kind, a.width, a.points.len()),
                (z.kind, z.width, z.points.len())
            );
            for (p, q) in a.points.iter().zip(&z.points) {
                assert!(dist(*p, *q) < 0.1);
            }
        }
        // Coming back once more changes nothing.
        let mut again = Vec::new();
        encode(&mut again, &back, GRID, true);
        assert_eq!(b, again);
        // Cut anywhere, or with any byte changed.
        let mut seed = 7u32;
        for i in 0..b.len() {
            let (s, whole) = decode(&mut &b[..i], GRID, true);
            assert!(!whole && s.len() <= 3);
            let mut c = b.clone();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            c[i] ^= (seed >> 24) as u8 | 1;
            let (s, _) = decode(&mut &c[..], GRID, true);
            assert!(s.iter().all(|s| s.points.iter().all(|p| p.0.is_finite())));
        }
        let (s, whole) = decode(&mut &[0xFF; 64][..], GRID, true);
        assert!(s.is_empty() && !whole);
    }

    /// Deterministic noise in [-1, 1).
    fn noise(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((*seed >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }

    fn hi_piece(pts: &[(f32, f32)], t0: i64, dt: i64) -> Stroke {
        let mut l = LiveStroke::new(Kind::Highlight, HIGHLIGHT_WIDTH, pts[0]);
        l.stamp(t0);
        for (i, pt) in pts.iter().enumerate().skip(1) {
            l.add_t(*pt, Some(t0 + i as i64 * dt));
        }
        l.finish()
    }

    #[test]
    fn smoothing_keeps_up_at_writing_speed_and_cleans_slow_wander() {
        let mut seed = 11u64;
        // A steady hand at 300 px/s, 2 ms samples, digitiser noise on top.
        let mut sm = Smooth::new();
        let mut lags = Vec::new();
        for i in 0..500 {
            let raw = (i as f32 * 0.6, 50.0);
            let seen = sm.push(
                (
                    raw.0 + noise(&mut seed) * 0.09,
                    raw.1 + noise(&mut seed) * 0.09,
                ),
                i * 2,
            );
            if i > 50 {
                lags.push(raw.0 - seen.0);
            }
        }
        lags.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let median = lags[lags.len() / 2];
        let p90 = lags[lags.len() * 9 / 10];
        assert!(median.abs() < 1.0 && median > -0.2, "median lag {median}px");
        assert!(p90 < 1.5, "p90 lag {p90}px");
        // Slow: 20 px/s. The wander left must fall well below the raw noise.
        let mut sm = Smooth::new();
        let (mut raw2, mut out2) = (Vec::new(), Vec::new());
        for i in 0..500 {
            let raw = (
                i as f32 * 0.04 + noise(&mut seed) * 0.09,
                noise(&mut seed) * 0.09,
            );
            raw2.push(raw.1);
            out2.push(sm.push(raw, i * 2).1);
        }
        let wander = |v: &[f32]| {
            let d2: Vec<f32> = v.windows(3).map(|w| w[2] - 2.0 * w[1] + w[0]).collect();
            let mean = d2.iter().sum::<f32>() / d2.len() as f32;
            (d2.iter().map(|d| (d - mean).powi(2)).sum::<f32>() / d2.len() as f32).sqrt()
        };
        assert!(
            wander(&out2[100..]) < wander(&raw2[100..]) / 2.0,
            "slow wander {} against raw {}",
            wander(&out2[100..]),
            wander(&raw2[100..])
        );
        // The first point is itself, and after a long pause the filter starts over.
        let mut sm = Smooth::new();
        assert_eq!(sm.push((3.25, 4.5), 100), (3.25, 4.5));
        sm.push((9.0, 4.5), 110);
        assert_eq!(sm.push((100.0, 4.5), 90_000).0, 100.0);
    }

    #[test]
    fn smoothing_keeps_a_corner_a_corner() {
        let mut seed = 7u64;
        let mut sm = Smooth::new();
        let mut worst = 0.0f32;
        let mut nearest_corner = f32::MAX;
        for i in 0..500 {
            let raw = if i < 250 {
                (i as f32 * 0.6, 0.0)
            } else {
                (150.0, (i - 250) as f32 * 0.6)
            };
            let seen = sm.push(
                (
                    raw.0 + noise(&mut seed) * 0.09,
                    raw.1 + noise(&mut seed) * 0.09,
                ),
                i * 2,
            );
            nearest_corner = nearest_corner.min((seen.0 - 150.0).hypot(seen.1));
            if i > 10 {
                // Distance to the nearer of the two rays.
                let dev = if raw.0 < 150.0 {
                    (seen.1).abs()
                } else {
                    (seen.0 - 150.0).abs()
                };
                worst = worst.max(dev);
            }
        }
        assert!(worst < 1.0, "off the rays by {worst}px");
        assert!(nearest_corner < 1.5, "corner cut by {nearest_corner}px");
    }

    #[test]
    fn a_finished_stroke_keeps_its_span_and_true_end() {
        let mut l = LiveStroke::new(Kind::Pen, 3.0, (10.0, 10.0));
        l.stamp(1000);
        assert!(l.add_t((20.0, 10.0), Some(1010)));
        // The unfiltered end, closer than a step: kept, and the span ends there.
        assert!(l.add_end((20.4, 10.0), Some(1016)));
        assert!(!l.add_end((20.41, 10.0), Some(1017)));
        let s = l.finish();
        assert_eq!(s.span(), Some((1000, 1017)));
        assert_eq!(s.points()[s.points().len() - 1], (20.4, 10.0));
    }

    #[test]
    fn highlight_pieces_that_follow_one_line_join() {
        let prev = hi_piece(&[(100.0, 100.0), (200.0, 106.0), (300.0, 100.0)], 1000, 100);
        let next = hi_piece(&[(318.0, 103.0), (420.0, 98.0), (520.0, 104.0)], 1450, 100);
        let whole = joined_highlight(&prev, &next).expect("one sweep, cut in two");
        assert_eq!(whole.points().len(), 2, "straightened as a whole");
        assert_eq!(whole.points()[0].0, 100.0);
        assert_eq!(whole.points()[1].0, 520.0);
        assert_eq!(whole.span(), Some((1000, 1650)));
        // Too late, off the line, backwards, or a deliberate second pass
        // starting far away: each stays its own stroke.
        let late = hi_piece(&[(318.0, 103.0), (520.0, 104.0)], 1601, 100);
        assert!(joined_highlight(&prev, &late).is_none(), "400 ms later");
        let off = hi_piece(&[(318.0, 160.0), (520.0, 160.0)], 1450, 100);
        assert!(joined_highlight(&prev, &off).is_none(), "off the line");
        let back = hi_piece(&[(318.0, 102.0), (200.0, 100.0)], 1450, 100);
        assert!(joined_highlight(&prev, &back).is_none(), "heading back");
        let again = hi_piece(&[(150.0, 102.0), (400.0, 102.0)], 1450, 100);
        assert!(joined_highlight(&prev, &again).is_none(), "a fresh pass");
        // No times (an older file's stroke): never joined.
        let old = Stroke::new(
            Kind::Highlight,
            HIGHLIGHT_WIDTH,
            vec![(318.0, 102.0), (520.0, 102.0)],
        )
        .unwrap();
        assert!(joined_highlight(&prev, &old).is_none());
        // A pen stroke never joins a highlight.
        let pen = {
            let mut l = LiveStroke::new(Kind::Pen, 3.0, (318.0, 102.0));
            l.stamp(1450);
            l.add_t((520.0, 102.0), Some(1550));
            l.finish()
        };
        assert!(joined_highlight(&prev, &pen).is_none());
    }

    #[test]
    fn highlight_pieces_join_right_to_left_and_when_they_touch() {
        // A sweep from right to left (the tablet turned 180 degrees):
        // levelling keeps the heading, so the pieces still join, and
        // the whole stays right to left.
        let prev = hi_piece(
            &[(520.0, 100.0), (420.0, 106.0), (300.0, 100.0)],
            1000,
            100,
        );
        let next = hi_piece(
            &[(282.0, 103.0), (180.0, 98.0), (80.0, 104.0)],
            1450,
            100,
        );
        let whole = joined_highlight(&prev, &next).expect("one right-to-left sweep, cut in two");
        assert_eq!(whole.points().len(), 2, "straightened as a whole");
        assert_eq!(whole.points()[0].0, 520.0);
        assert_eq!(whole.points()[1].0, 80.0);
        assert_eq!(whole.span(), Some((1000, 1650)));
        // Pieces that touch exactly: the bridge is nothing, so it has
        // no heading; the pieces' own headings decide.
        let a = hi_piece(&[(100.0, 100.0), (200.0, 100.0), (300.0, 100.0)], 2000, 100);
        let b = hi_piece(&[(300.0, 100.0), (420.0, 100.0), (520.0, 100.0)], 2450, 100);
        let whole = joined_highlight(&a, &b).expect("touching pieces join");
        assert_eq!(whole.points(), [(100.0, 100.0), (520.0, 100.0)]);
        let back = hi_piece(
            &[(300.0, 100.0), (200.0, 100.0), (100.0, 100.0)],
            2450,
            100,
        );
        assert!(
            joined_highlight(&a, &back).is_none(),
            "touching but heading back"
        );
    }

    #[test]
    fn overlapping_highlights_multiply_the_paper_once() {
        let mut c = Canvas::new(300, 120);
        c.fill(128);
        let strokes: Strokes = vec![
            Arc::new(hi_piece(&[(20.0, 50.0), (180.0, 50.0)], 0, 10)),
            Arc::new(hi_piece(&[(100.0, 50.0), (280.0, 50.0)], 100, 10)),
        ];
        let v = view(1.0, 0.0, 0.0, &c);
        draw_strokes(&mut c, &strokes, &v);
        let at = |x: u32, y: u32| c.pixels[(y * 300 + x) as usize];
        // 128 multiplied once by 187/255 is 94, in the overlap as elsewhere.
        assert_eq!(at(60, 60), 94, "single pass");
        assert_eq!(at(150, 60), 94, "overlap: not twice (would be 69)");
        assert_eq!(at(240, 60), 94, "single pass again");
    }

    #[test]
    fn the_bytes_keep_sub_pixel_places_and_spans() {
        let s = Stroke::new(Kind::Pen, 3.0, vec![(10.37, 20.73), (60.11, 25.97)])
            .unwrap()
            .with_span(Some((1234, 1290)));
        let strokes: Strokes = vec![Arc::new(s)];
        let mut b = Vec::new();
        encode(&mut b, &strokes, GRID, true);
        let (back, whole) = decode(&mut &b[..], GRID, true);
        assert!(whole);
        assert_eq!(back[0].span(), Some((1234, 1290)));
        for (p, q) in strokes[0].points().iter().zip(back[0].points()) {
            assert!(dist(*p, *q) < 0.02, "{p:?} against {q:?}");
        }
        // The old grid and no spans (version 1 files) still read.
        let mut b = Vec::new();
        encode(&mut b, &strokes, GRID_OLD, false);
        let (back, whole) = decode(&mut &b[..], GRID_OLD, false);
        assert!(whole);
        assert_eq!(back[0].span(), None);
        for (p, q) in strokes[0].points().iter().zip(back[0].points()) {
            assert!(dist(*p, *q) < 0.07, "{p:?} against {q:?}");
        }
    }

    #[test]
    fn odd_numbers_draw_nothing_and_never_panic() {
        assert!(Stroke::new(Kind::Pen, f32::NAN, vec![(0.0, 0.0)]).is_none());
        assert!(Stroke::new(Kind::Pen, 5.0, vec![(f32::NAN, 0.0)]).is_none());
        let s = Stroke::new(Kind::Pen, 5.0, vec![(1.0e30, 5.0), (5.0, -1.0e30)]).unwrap();
        let mut c = Canvas::new(50, 50);
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY, 1.0e-6, 999.0] {
            for at in [0.0, f32::NAN, 1.0e20, -1.0e9] {
                let v = InkView {
                    scale,
                    x: at,
                    y: 0.0,
                    clip: Area::new(-9, -9, 900, 900),
                };
                s.draw(&mut c, &v);
                write(Kind::Highlight, 5.0, &scribble(30))
                    .finish()
                    .draw(&mut c, &v);
                write(Kind::Pen, 5.0, &scribble(30)).draw_new(&mut c, &v);
            }
        }
    }
}

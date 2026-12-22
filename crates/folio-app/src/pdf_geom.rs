//! PDF page geometry for the v6 reader: zoom, pan, where the page sits on
//! the screen, and the small map of the whole page.
//!
//! This is a port of the prototype's functions in `docs/design/prototype/
//! folio-v6.html` (`area`, `base`, `lo`, `zs`, `off`, `lim`, `sync`, `zoomTo`,
//! `step`, `mapAt`, `mapTo`). It keeps no App state: the caller says the page
//! size ([`PdfGeom::set_page`]), the screen and the panel ([`PdfGeom::set_screen`]),
//! and then asks for zoom, pan and page turns.
//!
//! Units: the page is 600 units wide and `tall` units high, after its white
//! edges are cut off. Its screen size is `600 * zoom * base` by
//! `tall * zoom * base`, in device pixels. A page turn keeps the zoom.

use folio_hal::Rect;
use folio_layout::{Canvas, GrayImage};

/// Zoom steps of the + and - buttons (prototype `ZOOMS`).
pub const ZOOMS: [f32; 6] = [1.0, 1.25, 1.5, 2.0, 2.5, 3.0];
/// Largest zoom (the prototype clamps every zoom to 3).
pub const MAX_ZOOM: f32 = 3.0;

/// Width of a page in units. Every page is scaled to this width first.
const PAGE_W: f32 = 600.0;
/// Height of the portrait and landscape screens, in device pixels.
const PORTRAIT_H: f32 = 800.0;
const LANDSCAPE_H: f32 = 600.0;
/// Height of a portrait page when the page is not one of the user's files
/// (the built-in samples are always 600 by 800).
const DEFAULT_TALL: f32 = 800.0;
/// Pan steps: a finger tap moves the page by this share of the view.
const STEP_X: f32 = 0.88;
const STEP_Y: f32 = 0.85;
/// Within this many pixels of the edge, a step counts as being at the edge.
const EDGE: f32 = 4.0;

/// What is drawn beside or above the page. The panel takes space from the
/// view, so the page is fitted into what is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// No panel: the whole screen.
    None,
    /// The menu: the bars at the top, and the left column in landscape.
    Menu,
    /// A sheet (contents, item, new folder...): as wide as the landscape side panel.
    Sheet,
    /// The letters sheet. The prototype gives it the same landscape width as
    /// [`Panel::Sheet`].
    Letters,
}

/// The part of the screen free for the page, in device pixels.
///
/// Portrait with a panel keeps the strip between the bars (y 60, 584 high).
/// Landscape keeps the full height and gives up a side column: 267 px for the
/// menu, 430 px for a sheet or the letters sheet.
pub fn area(land: bool, p: Panel) -> Rect {
    if land {
        let side = match p {
            Panel::None => 0,
            Panel::Menu => 267,
            Panel::Sheet | Panel::Letters => 430,
        };
        Rect {
            x: 0,
            y: 0,
            w: 800 - side,
            h: 600,
        }
    } else if p == Panel::None {
        Rect {
            x: 0,
            y: 0,
            w: 600,
            h: 800,
        }
    } else {
        Rect {
            x: 0,
            y: 60,
            w: 600,
            h: 584,
        }
    }
}

/// Clamp like the prototype: `max(a, min(b, v))`.
fn clamp(v: f32, a: f32, b: f32) -> f32 {
    v.min(b).max(a)
}

/// Zoom and pan of one PDF page on one screen.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfGeom {
    /// Zoom: 1 is the fitted page; the smallest is [`PdfGeom::lo`].
    pub zoom: f32,
    /// Pan: how far the page's top-left corner is moved left and up, in
    /// device pixels at the current zoom. Kept within [`PdfGeom::lim`].
    pub px: f32,
    pub py: f32,
    /// Set when the zoom was left at the smallest size (the whole page
    /// shown). A screen change then keeps the whole page in view.
    all: bool,
    /// The scale of the last [`PdfGeom::sync`], or 0 before the first one.
    /// A change of scale moves the pan by the same ratio.
    scale_seen: f32,
    /// Page height in units for a width of 600.
    tall: f32,
    land: bool,
    panel: Panel,
}

impl Default for PdfGeom {
    fn default() -> Self {
        Self::new()
    }
}

impl PdfGeom {
    /// A portrait page with no panel, shown whole, at zoom 1 and no pan.
    /// Call [`PdfGeom::set_page`] before use.
    pub fn new() -> PdfGeom {
        PdfGeom {
            zoom: 1.0,
            px: 0.0,
            py: 0.0,
            all: false,
            scale_seen: 0.0,
            tall: DEFAULT_TALL,
            land: false,
            panel: Panel::None,
        }
    }

    /// The view for the page on screen: [`area`] for the current orientation and panel.
    pub fn view(&self) -> Rect {
        area(self.land, self.panel)
    }

    /// Page height in units for a width of 600. The page's trimmed size, in
    /// any unit: only the ratio matters. A page with no usable size is
    /// shown as the built-in 600 by 800.
    pub fn set_page(&mut self, w: f32, h: f32) {
        self.tall = if w > 0.0 && h > 0.0 {
            PAGE_W * h / w
        } else {
            DEFAULT_TALL
        };
    }

    /// The screen changes: the device turns (`land`), or the panel opens or
    /// closes, and with it the view. Keeps the same part of the page in view
    /// (see [`PdfGeom::sync`]). Called on every redraw.
    pub fn set_screen(&mut self, land: bool, panel: Panel) {
        self.land = land;
        self.panel = panel;
        self.sync();
    }

    /// Scale of the page on screen at zoom `z`: device pixels per unit.
    fn scale(&self, z: f32) -> f32 {
        self.base() * z
    }

    /// Scale at zoom 1: the page fits the screen width in landscape, and in
    /// portrait it is shrunk only when it is taller than the screen.
    fn base(&self) -> f32 {
        if self.land {
            self.view().w as f32 / PAGE_W
        } else {
            (PORTRAIT_H / self.tall).min(1.0)
        }
    }

    /// The smallest zoom: the whole page on screen. Portrait never goes
    /// below 1; landscape shrinks a page that is too tall for the height.
    pub fn lo(&self) -> f32 {
        if self.land {
            (LANDSCAPE_H / (self.tall * self.base())).min(1.0)
        } else {
            1.0
        }
    }

    /// Top-left of the page at scale `s` when it is not panned: centred
    /// across the view, and in the view's height when it fits.
    fn off(&self, s: f32) -> (f32, f32) {
        let v = self.view();
        let (vw, vy, vh) = (v.w as f32, v.y as f32, v.h as f32);
        (
            ((vw - PAGE_W * s) / 2.0).max(0.0),
            vy + ((vh - self.tall * s) / 2.0).max(0.0),
        )
    }

    /// The largest pan, in whole device pixels: how far the page is wider
    /// and taller than the view at the current zoom.
    pub fn lim(&self) -> (f32, f32) {
        let s = self.scale(self.zoom);
        let v = self.view();
        (
            (PAGE_W * s - v.w as f32).round().max(0.0),
            (self.tall * s - v.h as f32).round().max(0.0),
        )
    }

    /// Keeps the pan within [`PdfGeom::lim`].
    fn fix(&mut self) {
        let (mx, my) = self.lim();
        self.px = clamp(self.px, 0.0, mx);
        self.py = clamp(self.py, 0.0, my);
    }

    /// Applies a change of the screen: the zoom is kept within its range
    /// (or follows the smallest size when the whole page was shown), and
    /// when the scale changes the pan moves by the same ratio, so the same
    /// part of the page stays in view. Call it on every redraw.
    pub fn sync(&mut self) {
        let lo = self.lo();
        self.zoom = if self.all {
            lo
        } else {
            clamp(self.zoom, lo, MAX_ZOOM)
        };
        let s = self.scale(self.zoom);
        if self.scale_seen > 0.0 && self.scale_seen != s {
            self.px *= s / self.scale_seen;
            self.py *= s / self.scale_seen;
        }
        self.scale_seen = s;
        self.fix();
    }

    /// Zooms to `z` (clamped to `[lo, 3]`), keeping the page point under
    /// the screen point `(cx, cy)` where it is. The coordinates are device
    /// pixels on the screen.
    pub fn zoom_to(&mut self, z: f32, cx: f32, cy: f32) {
        let lo = self.lo();
        let z = clamp(z, lo, MAX_ZOOM);
        self.all = z < 1.0 && z <= lo + 0.001;
        let a = self.scale(self.zoom);
        let (ox, oy) = self.off(a);
        let u = (self.px + cx - ox) / a;
        let v = (self.py + cy - oy) / a;
        self.zoom = z;
        let c = self.scale(z);
        let (nx, ny) = self.off(c);
        self.px = u * c - cx + nx;
        self.py = v * c - cy + ny;
        self.scale_seen = c;
        self.fix();
    }

    /// Zooms to `z` about the centre of the view.
    fn zoom_centre(&mut self, z: f32) {
        let v = self.view();
        let cx = v.w as f32 / 2.0;
        let cy = v.y as f32 + v.h as f32 / 2.0;
        self.zoom_to(z, cx, cy);
    }

    /// The + and - buttons: the next or previous step of [`ZOOMS`] from the
    /// current zoom, about the centre. Below the first step, - goes to the
    /// smallest zoom; above the last, + stays at 3.
    pub fn zoom_step(&mut self, up: bool) {
        let z = if up {
            ZOOMS
                .iter()
                .copied()
                .find(|&z| z > self.zoom + 0.01)
                .unwrap_or(MAX_ZOOM)
        } else {
            ZOOMS
                .iter()
                .rev()
                .copied()
                .find(|&z| z < self.zoom - 0.01)
                .unwrap_or_else(|| self.lo())
        };
        self.zoom_centre(z);
    }

    /// Whether + is enabled: not at the largest zoom.
    pub fn can_zoom_in(&self) -> bool {
        self.zoom < MAX_ZOOM
    }

    /// Whether - is enabled: not at the smallest zoom.
    pub fn can_zoom_out(&self) -> bool {
        self.zoom > self.lo() + 0.001
    }

    /// The fit button toggles between the fitted page (zoom 1) and the
    /// smallest zoom. It is off in portrait at zoom 1, where it does nothing.
    pub fn can_fit(&self) -> bool {
        self.land || (self.zoom - 1.0).abs() > 1e-6
    }

    /// The fit button: from zoom 1 it goes to the smallest zoom, from any
    /// other zoom back to 1. About the centre.
    pub fn fit(&mut self) {
        let z = if (self.zoom - 1.0).abs() <= 1e-6 {
            self.lo()
        } else {
            1.0
        };
        self.zoom_centre(z);
    }

    /// Moves the pan by a finger movement `(dx, dy)`, clamped to the page.
    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        self.px -= dx;
        self.py -= dy;
        self.fix();
    }

    /// A tap or swipe to the next part of the page. Forward: across the
    /// page to the right, then to the start of the next row. Back: across to
    /// the left, then to the end of the row above. Returns `true` when the
    /// pan moved inside the page, and `false` when the page should turn
    /// (the caller then calls [`PdfGeom::enter_page`] after its page change).
    pub fn step(&mut self, forward: bool) -> bool {
        let (mx, my) = self.lim();
        let v = self.view();
        let (vw, vh) = (v.w as f32, v.h as f32);
        if forward {
            if self.px < mx - EDGE {
                self.px = (self.px + vw * STEP_X).min(mx);
                return true;
            }
            if self.py < my - EDGE {
                self.px = 0.0;
                self.py = (self.py + vh * STEP_Y).min(my);
                return true;
            }
        } else {
            if self.px > EDGE {
                self.px = (self.px - vw * STEP_X).max(0.0);
                return true;
            }
            if self.py > EDGE {
                self.px = mx;
                self.py = (self.py - vh * STEP_Y).max(0.0);
                return true;
            }
        }
        false
    }

    /// Sets the pan for a new page: the top-left corner when `from_end` is
    /// false (a page forward or a jump), the bottom-right when it is true (a
    /// page back). Call after the page changes, and [`PdfGeom::sync`] at the
    /// next redraw. The zoom is kept.
    pub fn enter_page(&mut self, from_end: bool) {
        if from_end {
            let (mx, my) = self.lim();
            self.px = mx;
            self.py = my;
        } else {
            self.px = 0.0;
            self.py = 0.0;
        }
    }

    /// The zoom a pinch gives: the zoom at the start of the gesture times
    /// `ratio_permille / 1000` (the distance between the fingers now over
    /// then), rounded to 0.05 and kept in `[lo, 3]`. The zoom does not change
    /// during the gesture, so this is the value to show while it goes on.
    pub fn pinch_zoom(&self, ratio_permille: u32) -> f32 {
        let r = ratio_permille as f32 / 1000.0;
        let z = (self.zoom * r * 20.0).round() / 20.0;
        clamp(z, self.lo(), MAX_ZOOM)
    }

    /// The pinch ends: zoom to [`PdfGeom::pinch_zoom`] about the midpoint of
    /// the two fingers `(cx, cy)`.
    pub fn pinch(&mut self, ratio_permille: u32, cx: f32, cy: f32) {
        let z = self.pinch_zoom(ratio_permille);
        self.zoom_to(z, cx, cy);
    }

    /// Whether the page is zoomed past the whole-page view. The small map
    /// of the page shows then.
    pub fn zoomed(&self) -> bool {
        self.zoom > 1.0
    }

    /// Where the whole page is drawn on the screen, `(x, y, w, h)` in device
    /// pixels. `x` and `y` may be negative: the view clips them.
    pub fn dest(&self) -> (f32, f32, f32, f32) {
        let s = self.scale(self.zoom);
        let (x, y) = self.off(s);
        (x - self.px, y - self.py, PAGE_W * s, self.tall * s)
    }

    /// The small map's view box, as fractions of the whole page:
    /// `(x, y, w, h)`, each in `[0, 1]`. This is the part of the page on
    /// screen. Each value is the prototype's percentage divided by 100.
    pub fn map_view(&self) -> (f32, f32, f32, f32) {
        let s = self.scale(self.zoom);
        let v = self.view();
        let page_w = PAGE_W * s;
        let page_h = self.tall * s;
        (
            (self.px / page_w).min(1.0),
            (self.py / page_h).min(1.0),
            (v.w as f32 / page_w).min(1.0),
            (v.h as f32 / page_h).min(1.0),
        )
    }

    /// A tap or drag on the small map at the fraction `(fx, fy)` of the
    /// whole page: the view moves so that point is at the centre of the view.
    pub fn map_to(&mut self, fx: f32, fy: f32) {
        let s = self.scale(self.zoom);
        let v = self.view();
        self.px = fx * PAGE_W * s - v.w as f32 / 2.0;
        self.py = fy * self.tall * s - v.h as f32 / 2.0;
        self.fix();
    }
}

/// Draws the page into `c`, clipped to `clip`, at `dest` (see
/// [`PdfGeom::dest`]). Where the page is not, the clip is white. Pixels
/// outside `clip` are left as they are, so the bars and the panel drawn
/// before stay.
///
/// A raster the size of `dest` is copied one pixel to one pixel. Any other
/// size is resampled: shrinking averages the source pixels each screen
/// pixel covers, which keeps text grey rather than broken; enlarging is
/// bilinear.
pub fn draw(img: &GrayImage, dest: (f32, f32, f32, f32), clip: Rect, c: &mut Canvas) {
    let (dx, dy, dw, dh) = dest;
    let x0 = clip.x.max(0) as i64;
    let y0 = clip.y.max(0) as i64;
    let x1 = (clip.x as i64 + clip.w as i64).clamp(0, c.width as i64);
    let y1 = (clip.y as i64 + clip.h as i64).clamp(0, c.height as i64);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (x0, x1) = (x0 as u32, x1 as u32);
    let (y0, y1) = (y0 as u32, y1 as u32);
    if img.w == 0 || img.h == 0 || img.pixels.len() < (img.w * img.h) as usize {
        fill_clip(c, (x0, x1), (y0, y1));
        return;
    }
    if !(dx.is_finite() && dy.is_finite() && dw.is_finite() && dh.is_finite())
        || dw < 0.5
        || dh < 0.5
    {
        fill_clip(c, (x0, x1), (y0, y1));
        return;
    }
    // Copy only when the dest is exactly the raster's size. A merely
    // rounded match must resample: the copy would snap to the integer
    // grid while a whole-page draw of a near-matching dest resamples,
    // and region vs whole draws would then sample glyph edges on
    // different grids (white in one, gray in the other).
    let one_to_one = dw == img.w as f32 && dh == img.h as f32;
    if one_to_one {
        copy(
            (img, dx.round() as i64, dy.round() as i64),
            (x0, x1),
            (y0, y1),
            c,
        );
    } else {
        resample(img, dest, (x0, x1), (y0, y1), c);
    }
}

fn fill_clip(c: &mut Canvas, (x0, x1): (u32, u32), (y0, y1): (u32, u32)) {
    for y in y0..y1 {
        let start = (y * c.width + x0) as usize;
        c.pixels[start..start + (x1 - x0) as usize].fill(255);
    }
}

/// Copies a raster placed at `(ox, oy)`, one pixel per pixel. White outside it.
fn copy(
    (img, ox, oy): (&GrayImage, i64, i64),
    (x0, x1): (u32, u32),
    (y0, y1): (u32, u32),
    c: &mut Canvas,
) {
    let iw = img.w as i64;
    let ih = img.h as i64;
    for y in y0..y1 {
        let start = (y * c.width + x0) as usize;
        let row = &mut c.pixels[start..start + (x1 - x0) as usize];
        row.fill(255);
        let sy = y as i64 - oy;
        if sy < 0 || sy >= ih {
            continue;
        }
        // View columns a..b show source columns a-ox..b-ox.
        let a = (x0 as i64).max(ox);
        let b = (x1 as i64).min(ox + iw);
        if a >= b {
            continue;
        }
        let src = (sy * iw) as usize;
        let s0 = src + (a - ox) as usize;
        let n = (b - a) as usize;
        let from = &img.pixels[s0..s0 + n];
        row[(a - x0 as i64) as usize..][..n].copy_from_slice(from);
    }
}

/// Resamples a raster of any size into `dest`. Each screen pixel samples the
/// source at its centre: a box average when shrinking, bilinear when enlarging.
///
/// The per-column (and per-row) sampling maths is done once, not per pixel:
/// the same `f32` expressions as a direct per-pixel loop, cached, so the
/// results are pixel-identical. Box averages sum integer runs (edge pixels
/// clamped into the raster keep their repeat counts, as before); bilinear
/// keeps the same float lerp on pre-clamped indices.
fn resample(
    img: &GrayImage,
    (dx, dy, dw, dh): (f32, f32, f32, f32),
    (x0, x1): (u32, u32),
    (y0, y1): (u32, u32),
    c: &mut Canvas,
) {
    // Source pixels per screen pixel.
    let kx = img.w as f32 / dw;
    let ky = img.h as f32 / dh;
    if kx > 1.0 || ky > 1.0 {
        resample_shrink(img, (dx, dy, kx, ky), (x0, x1), (y0, y1), c);
    } else {
        resample_bilinear(img, (dx, dy, kx, ky), (x0, x1), (y0, y1), c);
    }
}

/// One dest column's box: clamped source columns with repeat counts, how
/// many samples they make, and whether the column is inside the raster.
struct BoxSpan {
    runs: Vec<(usize, u32)>,
    n: u32,
    inside: bool,
}

/// The box one dest coordinate covers: source indices from
/// `floor(u - k/2)` to `ceil(u + k/2)` (at least one), clamped to the
/// raster with duplicates merged into runs.
fn box_span(u: f32, k: f32, limit: i64) -> BoxSpan {
    let r = k / 2.0;
    let b0 = (u - r).floor() as i64;
    let b1 = (u + r).ceil() as i64;
    let mut runs: Vec<(usize, u32)> = Vec::new();
    let mut n = 0u32;
    for i in b0..b1.max(b0 + 1) {
        let clamped = i.clamp(0, limit - 1) as usize;
        n += 1;
        match runs.last_mut() {
            Some((last, count)) if *last == clamped => *count += 1,
            _ => runs.push((clamped, 1)),
        }
    }
    BoxSpan {
        runs,
        n,
        inside: u >= 0.0 && u < limit as f32,
    }
}

/// Box-average resample (shrinking). See [`resample`].
#[allow(clippy::too_many_arguments)]
fn resample_shrink(
    img: &GrayImage,
    (dx, dy, kx, ky): (f32, f32, f32, f32),
    (x0, x1): (u32, u32),
    (y0, y1): (u32, u32),
    c: &mut Canvas,
) {
    let iw = img.w as usize;
    let cols: Vec<BoxSpan> = (x0..x1)
        .map(|x| box_span((x as f32 + 0.5 - dx) * kx, kx, img.w as i64))
        .collect();
    for y in y0..y1 {
        let row_span = box_span((y as f32 + 0.5 - dy) * ky, ky, img.h as i64);
        let out = (y * c.width + x0) as usize;
        for (i, col) in cols.iter().enumerate() {
            let value = if !col.inside || !row_span.inside {
                255
            } else {
                let mut sum = 0u32;
                for &(sy, rn) in &row_span.runs {
                    let base = sy * iw;
                    for &(sx, cn) in &col.runs {
                        sum += img.pixels[base + sx] as u32 * (rn * cn);
                    }
                }
                (sum / (col.n * row_span.n).max(1)) as u8
            };
            c.pixels[out + i] = value;
        }
    }
}

/// One bilinear coordinate: the two clamped source indices, the fraction
/// between them, and whether it is inside the raster.
struct BilinSpan {
    lo: usize,
    hi: usize,
    frac: f32,
    inside: bool,
}

fn bilin_span(u: f32, limit: i64) -> BilinSpan {
    let f = u - 0.5;
    let lo = f.floor() as i64;
    BilinSpan {
        lo: lo.clamp(0, limit - 1) as usize,
        hi: (lo + 1).clamp(0, limit - 1) as usize,
        frac: f - lo as f32,
        inside: u >= 0.0 && u < limit as f32,
    }
}

/// Bilinear resample (enlarging). See [`resample`].
#[allow(clippy::too_many_arguments)]
fn resample_bilinear(
    img: &GrayImage,
    (dx, dy, kx, ky): (f32, f32, f32, f32),
    (x0, x1): (u32, u32),
    (y0, y1): (u32, u32),
    c: &mut Canvas,
) {
    let iw = img.w as usize;
    let cols: Vec<BilinSpan> = (x0..x1)
        .map(|x| bilin_span((x as f32 + 0.5 - dx) * kx, img.w as i64))
        .collect();
    for y in y0..y1 {
        let row = bilin_span((y as f32 + 0.5 - dy) * ky, img.h as i64);
        let out = (y * c.width + x0) as usize;
        let (base0, base1) = (row.lo * iw, row.hi * iw);
        for (i, col) in cols.iter().enumerate() {
            let value = if !col.inside || !row.inside {
                255
            } else {
                let p00 = img.pixels[base0 + col.lo] as f32;
                let p10 = img.pixels[base0 + col.hi] as f32;
                let p01 = img.pixels[base1 + col.lo] as f32;
                let p11 = img.pixels[base1 + col.hi] as f32;
                let top = p00 + (p10 - p00) * col.frac;
                let bottom = p01 + (p11 - p01) * col.frac;
                (top + (bottom - top) * row.frac).round().clamp(0.0, 255.0) as u8
            };
            c.pixels[out + i] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prototype values are checked to this many device pixels (or ratio units).
    const TOL: f32 = 0.02;

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() <= TOL, "got {a}, want {b}");
    }

    fn near4(got: (f32, f32, f32, f32), want: [f32; 4]) {
        near(got.0, want[0]);
        near(got.1, want[1]);
        near(got.2, want[2]);
        near(got.3, want[3]);
    }

    /// A page of the given trimmed size, at zoom 1 and no pan, on the screen.
    fn geom(w: f32, h: f32, land: bool, panel: Panel) -> PdfGeom {
        let mut g = PdfGeom::new();
        g.set_page(w, h);
        g.set_screen(land, panel);
        g
    }

    /// The geometry after `zoomTo(f, z)` about the centre, then `sync`.
    fn at_zoom(w: f32, h: f32, land: bool, panel: Panel, z: f32) -> PdfGeom {
        let mut g = geom(w, h, land, panel);
        g.zoom_centre(z);
        g.sync();
        g
    }

    #[test]
    fn panels_take_the_space_the_prototype_takes() {
        assert_eq!(
            area(false, Panel::None),
            Rect {
                x: 0,
                y: 0,
                w: 600,
                h: 800
            }
        );
        assert_eq!(
            area(false, Panel::Menu),
            Rect {
                x: 0,
                y: 60,
                w: 600,
                h: 584
            }
        );
        assert_eq!(
            area(false, Panel::Sheet),
            Rect {
                x: 0,
                y: 60,
                w: 600,
                h: 584
            }
        );
        assert_eq!(
            area(false, Panel::Letters),
            Rect {
                x: 0,
                y: 60,
                w: 600,
                h: 584
            }
        );
        assert_eq!(
            area(true, Panel::None),
            Rect {
                x: 0,
                y: 0,
                w: 800,
                h: 600
            }
        );
        assert_eq!(
            area(true, Panel::Menu),
            Rect {
                x: 0,
                y: 0,
                w: 533,
                h: 600
            }
        );
        assert_eq!(
            area(true, Panel::Sheet),
            Rect {
                x: 0,
                y: 0,
                w: 370,
                h: 600
            }
        );
        assert_eq!(
            area(true, Panel::Letters),
            Rect {
                x: 0,
                y: 0,
                w: 370,
                h: 600
            }
        );
    }

    #[test]
    fn built_in_page_at_zoom_one_fills_the_screen() {
        let g = geom(600.0, 800.0, false, Panel::None);
        assert_eq!(g.lo(), 1.0);
        near4(g.dest(), [0.0, 0.0, 600.0, 800.0]);
        assert_eq!(g.lim(), (0.0, 0.0));
        assert_eq!(g.map_view(), (0.0, 0.0, 1.0, 1.0));
    }

    #[test]
    fn page_size_is_only_its_ratio() {
        let mut a = PdfGeom::new();
        a.set_page(1000.0, 1500.0);
        let mut b = PdfGeom::new();
        b.set_page(2.0, 3.0);
        assert_eq!(a.tall, b.tall);
        assert!((a.tall - 900.0).abs() < 1e-3);
    }

    #[test]
    fn zero_page_size_is_the_built_in_one() {
        let mut g = PdfGeom::new();
        g.set_page(0.0, 0.0);
        assert_eq!(g.tall, 800.0);
    }

    /// Prototype rows: `zoomTo(f, zoom)` then `sync`, run in headless Chromium
    /// on folio-v6.html with the page size set through its GEO table. Columns:
    /// page w, page h, landscape, panel, zoom, dest (x, y, w, h), lim (x, y),
    /// lo, map (x, y, w, h). Shapes: built-in 600x800, wide 1000x600,
    /// tall 600x1131, very tall 600x1800.
    #[allow(clippy::type_complexity)]
    #[rustfmt::skip]
    const PROTOTYPE_GRID: &[(
        f32,
        f32,
        bool,
        Panel,
        f32,
        [f32; 4],
        [f32; 2],
        f32,
        [f32; 4],
    )] = &[
        (600.0, 800.0, false, Panel::None, 1.0, [0.0, 0.0, 600.0, 800.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (600.0, 800.0, false, Panel::None, 2.5, [-450.0, -600.0, 1500.0, 2000.0], [900.0, 1200.0], 1.0, [0.3, 0.3, 0.4, 0.4]),
        (600.0, 800.0, false, Panel::Menu, 1.0, [0.0, 60.0, 600.0, 800.0], [0.0, 216.0], 1.0, [0.0, 0.0, 1.0, 0.73]),
        (600.0, 800.0, false, Panel::Menu, 2.5, [-450.0, -378.0, 1500.0, 2000.0], [900.0, 1416.0], 1.0, [0.3, 0.219, 0.4, 0.292]),
        (600.0, 800.0, false, Panel::Letters, 1.0, [0.0, 60.0, 600.0, 800.0], [0.0, 216.0], 1.0, [0.0, 0.0, 1.0, 0.73]),
        (600.0, 800.0, false, Panel::Letters, 2.5, [-450.0, -378.0, 1500.0, 2000.0], [900.0, 1416.0], 1.0, [0.3, 0.219, 0.4, 0.292]),
        (600.0, 800.0, true, Panel::None, 1.0, [0.0, 0.0, 800.0, 1066.667], [0.0, 467.0], 0.562, [0.0, 0.0, 1.0, 0.562]),
        (600.0, 800.0, true, Panel::None, 2.5, [-600.0, -450.0, 2000.0, 2666.667], [1200.0, 2067.0], 0.562, [0.3, 0.169, 0.4, 0.225]),
        (600.0, 800.0, true, Panel::Menu, 1.0, [0.0, 0.0, 533.0, 710.667], [0.0, 111.0], 0.844, [0.0, 0.0, 1.0, 0.844]),
        (600.0, 800.0, true, Panel::Menu, 2.5, [-399.75, -450.0, 1332.5, 1776.667], [800.0, 1177.0], 0.844, [0.3, 0.253, 0.4, 0.338]),
        (600.0, 800.0, true, Panel::Letters, 1.0, [0.0, 53.333, 370.0, 493.333], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (600.0, 800.0, true, Panel::Letters, 2.5, [-277.5, -316.667, 925.0, 1233.333], [555.0, 633.0], 1.0, [0.3, 0.257, 0.4, 0.486]),
        (1000.0, 600.0, false, Panel::None, 1.0, [0.0, 220.0, 600.0, 360.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (1000.0, 600.0, false, Panel::None, 2.5, [-450.0, -50.0, 1500.0, 900.0], [900.0, 100.0], 1.0, [0.3, 0.056, 0.4, 0.889]),
        (1000.0, 600.0, false, Panel::Menu, 1.0, [0.0, 172.0, 600.0, 360.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (1000.0, 600.0, false, Panel::Menu, 2.5, [-450.0, -98.0, 1500.0, 900.0], [900.0, 316.0], 1.0, [0.3, 0.176, 0.4, 0.649]),
        (1000.0, 600.0, false, Panel::Letters, 1.0, [0.0, 172.0, 600.0, 360.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (1000.0, 600.0, false, Panel::Letters, 2.5, [-450.0, -98.0, 1500.0, 900.0], [900.0, 316.0], 1.0, [0.3, 0.176, 0.4, 0.649]),
        (1000.0, 600.0, true, Panel::None, 1.0, [0.0, 60.0, 800.0, 480.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (1000.0, 600.0, true, Panel::None, 2.5, [-600.0, -300.0, 2000.0, 1200.0], [1200.0, 600.0], 1.0, [0.3, 0.25, 0.4, 0.5]),
        (1000.0, 600.0, true, Panel::Menu, 1.0, [0.0, 140.1, 533.0, 319.8], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (1000.0, 600.0, true, Panel::Menu, 2.5, [-399.75, -99.75, 1332.5, 799.5], [800.0, 200.0], 1.0, [0.3, 0.125, 0.4, 0.75]),
        (1000.0, 600.0, true, Panel::Letters, 1.0, [0.0, 189.0, 370.0, 222.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (1000.0, 600.0, true, Panel::Letters, 2.5, [-277.5, 22.5, 925.0, 555.0], [555.0, 0.0], 1.0, [0.3, 0.0, 0.4, 1.0]),
        (600.0, 1131.0, false, Panel::None, 1.0, [87.798, 0.0, 424.403, 800.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (600.0, 1131.0, false, Panel::None, 2.5, [-230.504, -600.0, 1061.008, 2000.0], [461.0, 1200.0], 1.0, [0.217, 0.3, 0.566, 0.4]),
        (600.0, 1131.0, false, Panel::Menu, 1.0, [87.798, 60.0, 424.403, 800.0], [0.0, 216.0], 1.0, [0.0, 0.0, 1.0, 0.73]),
        (600.0, 1131.0, false, Panel::Menu, 2.5, [-230.504, -378.0, 1061.008, 2000.0], [461.0, 1416.0], 1.0, [0.217, 0.219, 0.566, 0.292]),
        (600.0, 1131.0, false, Panel::Letters, 1.0, [87.798, 60.0, 424.403, 800.0], [0.0, 216.0], 1.0, [0.0, 0.0, 1.0, 0.73]),
        (600.0, 1131.0, false, Panel::Letters, 2.5, [-230.504, -378.0, 1061.008, 2000.0], [461.0, 1416.0], 1.0, [0.217, 0.219, 0.566, 0.292]),
        (600.0, 1131.0, true, Panel::None, 1.0, [0.0, 0.0, 800.0, 1508.0], [0.0, 908.0], 0.398, [0.0, 0.0, 1.0, 0.398]),
        (600.0, 1131.0, true, Panel::None, 2.5, [-600.0, -450.0, 2000.0, 3770.0], [1200.0, 3170.0], 0.398, [0.3, 0.119, 0.4, 0.159]),
        (600.0, 1131.0, true, Panel::Menu, 1.0, [0.0, 0.0, 533.0, 1004.705], [0.0, 405.0], 0.597, [0.0, 0.0, 1.0, 0.597]),
        (600.0, 1131.0, true, Panel::Menu, 2.5, [-399.75, -450.0, 1332.5, 2511.762], [800.0, 1912.0], 0.597, [0.3, 0.179, 0.4, 0.239]),
        (600.0, 1131.0, true, Panel::Letters, 1.0, [0.0, 0.0, 370.0, 697.45], [0.0, 97.0], 0.86, [0.0, 0.0, 1.0, 0.86]),
        (600.0, 1131.0, true, Panel::Letters, 2.5, [-277.5, -450.0, 925.0, 1743.625], [555.0, 1144.0], 0.86, [0.3, 0.258, 0.4, 0.344]),
        (600.0, 1800.0, false, Panel::None, 1.0, [166.667, 0.0, 266.667, 800.0], [0.0, 0.0], 1.0, [0.0, 0.0, 1.0, 1.0]),
        (600.0, 1800.0, false, Panel::None, 2.5, [-33.333, -600.0, 666.667, 2000.0], [67.0, 1200.0], 1.0, [0.05, 0.3, 0.9, 0.4]),
        (600.0, 1800.0, false, Panel::Menu, 1.0, [166.667, 60.0, 266.667, 800.0], [0.0, 216.0], 1.0, [0.0, 0.0, 1.0, 0.73]),
        (600.0, 1800.0, false, Panel::Menu, 2.5, [-33.333, -378.0, 666.667, 2000.0], [67.0, 1416.0], 1.0, [0.05, 0.219, 0.9, 0.292]),
        (600.0, 1800.0, false, Panel::Letters, 1.0, [166.667, 60.0, 266.667, 800.0], [0.0, 216.0], 1.0, [0.0, 0.0, 1.0, 0.73]),
        (600.0, 1800.0, false, Panel::Letters, 2.5, [-33.333, -378.0, 666.667, 2000.0], [67.0, 1416.0], 1.0, [0.05, 0.219, 0.9, 0.292]),
        (600.0, 1800.0, true, Panel::None, 1.0, [0.0, 0.0, 800.0, 2400.0], [0.0, 1800.0], 0.25, [0.0, 0.0, 1.0, 0.25]),
        (600.0, 1800.0, true, Panel::None, 2.5, [-600.0, -450.0, 2000.0, 6000.0], [1200.0, 5400.0], 0.25, [0.3, 0.075, 0.4, 0.1]),
        (600.0, 1800.0, true, Panel::Menu, 1.0, [0.0, 0.0, 533.0, 1599.0], [0.0, 999.0], 0.375, [0.0, 0.0, 1.0, 0.375]),
        (600.0, 1800.0, true, Panel::Menu, 2.5, [-399.75, -450.0, 1332.5, 3997.5], [800.0, 3398.0], 0.375, [0.3, 0.113, 0.4, 0.15]),
        (600.0, 1800.0, true, Panel::Letters, 1.0, [0.0, 0.0, 370.0, 1110.0], [0.0, 510.0], 0.541, [0.0, 0.0, 1.0, 0.541]),
        (600.0, 1800.0, true, Panel::Letters, 2.5, [-277.5, -450.0, 925.0, 2775.0], [555.0, 2175.0], 0.541, [0.3, 0.162, 0.4, 0.216]),
    ];

    #[test]
    fn matches_prototype_grid() {
        for &(w, h, land, panel, z, dest, lim, lo, map) in PROTOTYPE_GRID {
            let g = at_zoom(w, h, land, panel, z);
            let ctx = format!("page {w}x{h} land {land} {panel:?} zoom {z}");
            near4(g.dest(), dest);
            assert!((g.lim().0 - lim[0]).abs() <= 0.5, "lim x {ctx}");
            assert!((g.lim().1 - lim[1]).abs() <= 0.5, "lim y {ctx}");
            near(g.lo(), lo);
            near4(g.map_view(), map);
        }
    }

    #[test]
    fn portrait_never_zooms_out_past_the_page() {
        let portrait = geom(600.0, 800.0, false, Panel::None);
        assert_eq!(portrait.lo(), 1.0);
        let land = geom(600.0, 800.0, true, Panel::None);
        assert!((land.lo() - 0.5625).abs() < 1e-4, "tall page, wide screen");
    }

    #[test]
    fn zoom_buttons_walk_the_prototype_list() {
        let mut g = geom(600.0, 800.0, false, Panel::None);
        let mut seen = vec![g.zoom];
        for _ in 0..5 {
            g.zoom_step(true);
            seen.push(g.zoom);
        }
        assert_eq!(seen, vec![1.0, 1.25, 1.5, 2.0, 2.5, 3.0]);
        assert!(!g.can_zoom_in());
        assert!(g.can_zoom_out());
        for _ in 0..6 {
            g.zoom_step(false);
            seen.push(g.zoom);
        }
        assert_eq!(&seen[6..], &[2.5, 2.0, 1.5, 1.25, 1.0, 1.0]);
        assert!(!g.can_zoom_out());
    }

    #[test]
    fn fit_toggles_between_one_and_the_smallest_zoom() {
        let mut g = geom(1000.0, 600.0, true, Panel::None);
        assert!(g.can_fit());
        g.fit();
        assert!((g.zoom - 1.0).abs() < 1e-6, "landscape at lo 1: stays 1");
        let mut p = geom(600.0, 800.0, false, Panel::None);
        assert!(!p.can_fit(), "portrait at zoom 1: nothing to fit to");
        p.zoom_step(true);
        assert!(p.can_fit());
        p.fit();
        assert_eq!(p.zoom, 1.0);
    }

    #[test]
    fn pan_is_clamped_to_the_page_edges() {
        let mut g = at_zoom(600.0, 800.0, false, Panel::None, 2.0);
        g.pan_by(-10_000.0, -10_000.0);
        assert_eq!((g.px, g.py), g.lim(), "far edge stays on screen");
        g.pan_by(10_000.0, 10_000.0);
        assert_eq!((g.px, g.py), (0.0, 0.0));
    }

    #[test]
    fn pan_by_moves_the_page_against_the_finger() {
        let mut g = at_zoom(600.0, 800.0, false, Panel::None, 2.0);
        g.px = 100.0;
        g.pan_by(-30.0, 0.0);
        assert_eq!(g.px, 130.0, "finger moved left: page moves right");
    }

    #[test]
    fn pinch_rounds_to_a_twentieth_and_clamps() {
        let g = at_zoom(600.0, 800.0, false, Panel::None, 2.0);
        assert_eq!(g.pinch_zoom(1000), 2.0);
        assert_eq!(g.pinch_zoom(1070), 2.15, "2.14 on the 0.05 grid");
        assert_eq!(g.pinch_zoom(2400), 3.0, "clamped at 3");
        assert_eq!(g.pinch_zoom(100), 1.0, "clamped at the smallest zoom");
    }

    /// Prototype pinch rows: `z = clamp(round(z0 * r * 20) / 20, lo, 3)`, then
    /// `zoomTo(f, z, cx, cy)` and `sync`. Columns: page w, page h, landscape,
    /// zoom before, ratio (per mille), cx, cy, zoom after, pan x, pan y.
    #[allow(clippy::type_complexity)]
    #[rustfmt::skip]
    const PROTOTYPE_PINCH: &[(f32, f32, bool, f32, u32, f32, f32, f32, f32, f32)] = &[
        (600.0, 800.0, false, 1.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 800.0, false, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 800.0, false, 2.0, 1070, 200.0, 300.0, 2.15, 337.5, 452.5),
        (600.0, 800.0, false, 2.0, 2400, 200.0, 300.0, 3.0, 550.0, 750.0),
        (600.0, 800.0, true, 1.0, 500, 200.0, 300.0, 0.562, 0.0, 0.0),
        (600.0, 800.0, true, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 800.0, true, 2.0, 1070, 200.0, 300.0, 2.15, 445.0, 345.0),
        (600.0, 800.0, true, 2.0, 2400, 200.0, 300.0, 3.0, 700.0, 600.0),
        (1000.0, 600.0, false, 1.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (1000.0, 600.0, false, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (1000.0, 600.0, false, 2.0, 1070, 200.0, 300.0, 2.15, 337.5, 0.0),
        (1000.0, 600.0, false, 2.0, 2400, 200.0, 300.0, 3.0, 550.0, 90.0),
        (1000.0, 600.0, true, 1.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (1000.0, 600.0, true, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (1000.0, 600.0, true, 2.0, 1070, 200.0, 300.0, 2.15, 445.0, 216.0),
        (1000.0, 600.0, true, 2.0, 2400, 200.0, 300.0, 3.0, 700.0, 420.0),
        (600.0, 1131.0, false, 1.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 1131.0, false, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 1131.0, false, 2.0, 1070, 200.0, 300.0, 2.15, 148.733, 452.5),
        (600.0, 1131.0, false, 2.0, 2400, 200.0, 300.0, 3.0, 286.605, 750.0),
        (600.0, 1131.0, true, 1.0, 500, 200.0, 300.0, 0.5, 0.0, 0.0),
        (600.0, 1131.0, true, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 1131.0, true, 2.0, 1070, 200.0, 300.0, 2.15, 445.0, 345.0),
        (600.0, 1131.0, true, 2.0, 2400, 200.0, 300.0, 3.0, 700.0, 600.0),
        (600.0, 1800.0, false, 1.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 1800.0, false, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 1800.0, false, 2.0, 1070, 200.0, 300.0, 2.15, 0.0, 452.5),
        (600.0, 1800.0, false, 2.0, 2400, 200.0, 300.0, 3.0, 50.0, 750.0),
        (600.0, 1800.0, true, 1.0, 500, 200.0, 300.0, 0.5, 0.0, 0.0),
        (600.0, 1800.0, true, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (600.0, 1800.0, true, 2.0, 1070, 200.0, 300.0, 2.15, 445.0, 345.0),
        (600.0, 1800.0, true, 2.0, 2400, 200.0, 300.0, 3.0, 700.0, 600.0),
        (500.0, 500.0, false, 1.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (500.0, 500.0, false, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (500.0, 500.0, false, 2.0, 1070, 200.0, 300.0, 2.15, 337.5, 237.5),
        (500.0, 500.0, false, 2.0, 2400, 200.0, 300.0, 3.0, 550.0, 450.0),
        (500.0, 500.0, true, 1.0, 500, 200.0, 300.0, 0.75, 0.0, 0.0),
        (500.0, 500.0, true, 2.0, 500, 200.0, 300.0, 1.0, 0.0, 0.0),
        (500.0, 500.0, true, 2.0, 1070, 200.0, 300.0, 2.15, 445.0, 345.0),
        (500.0, 500.0, true, 2.0, 2400, 200.0, 300.0, 3.0, 700.0, 600.0),
    ];

    #[test]
    fn matches_prototype_pinch() {
        for &(w, h, land, z0, ratio, cx, cy, z, px, py) in PROTOTYPE_PINCH {
            let mut g = at_zoom(w, h, land, Panel::None, z0);
            g.pinch(ratio, cx, cy);
            g.sync();
            near(g.zoom, z);
            near(g.px, px);
            near(g.py, py);
        }
    }

    /// Prototype map taps, with the menu open: the tap at the fraction
    /// `(fx, fy)` of `#mapb` runs `mapTo`. Columns: page w, page h, landscape,
    /// zoom, fx, fy, pan x, pan y.
    #[allow(clippy::type_complexity)]
    #[rustfmt::skip]
    const PROTOTYPE_MAPTO: &[(f32, f32, bool, f32, f32, f32, f32, f32)] = &[
        (600.0, 800.0, false, 1.5, 0.2, 0.7, 0.0, 548.0),
        (600.0, 800.0, false, 1.5, 0.9, 0.1, 300.0, 0.0),
        (600.0, 800.0, false, 3.0, 0.2, 0.7, 60.0, 1388.0),
        (600.0, 800.0, false, 3.0, 0.9, 0.1, 1200.0, 0.0),
        (600.0, 800.0, true, 1.5, 0.2, 0.7, 0.0, 446.2),
        (600.0, 800.0, true, 1.5, 0.9, 0.1, 267.0, 0.0),
        (600.0, 800.0, true, 3.0, 0.2, 0.7, 53.3, 1192.4),
        (600.0, 800.0, true, 3.0, 0.9, 0.1, 1066.0, 0.0),
        (1000.0, 600.0, false, 1.5, 0.2, 0.7, 0.0, 0.0),
        (1000.0, 600.0, false, 1.5, 0.9, 0.1, 300.0, 0.0),
        (1000.0, 600.0, false, 3.0, 0.2, 0.7, 60.0, 464.0),
        (1000.0, 600.0, false, 3.0, 0.9, 0.1, 1200.0, 0.0),
        (1000.0, 600.0, true, 1.5, 0.2, 0.7, 0.0, 0.0),
        (1000.0, 600.0, true, 1.5, 0.9, 0.1, 267.0, 0.0),
        (1000.0, 600.0, true, 3.0, 0.2, 0.7, 53.3, 359.0),
        (1000.0, 600.0, true, 3.0, 0.9, 0.1, 1066.0, 0.0),
        (600.0, 1131.0, false, 1.5, 0.2, 0.7, 0.0, 548.0),
        (600.0, 1131.0, false, 1.5, 0.9, 0.1, 37.0, 0.0),
        (600.0, 1131.0, false, 3.0, 0.2, 0.7, 0.0, 1388.0),
        (600.0, 1131.0, false, 3.0, 0.9, 0.1, 673.0, 0.0),
        (600.0, 1131.0, true, 1.5, 0.2, 0.7, 0.0, 754.94),
        (600.0, 1131.0, true, 1.5, 0.9, 0.1, 267.0, 0.0),
        (600.0, 1131.0, true, 3.0, 0.2, 0.7, 53.3, 1809.88),
        (600.0, 1131.0, true, 3.0, 0.9, 0.1, 1066.0, 1.411),
        (600.0, 1800.0, false, 1.5, 0.2, 0.7, 0.0, 548.0),
        (600.0, 1800.0, false, 1.5, 0.9, 0.1, 0.0, 0.0),
        (600.0, 1800.0, false, 3.0, 0.2, 0.7, 0.0, 1388.0),
        (600.0, 1800.0, false, 3.0, 0.9, 0.1, 200.0, 0.0),
        (600.0, 1800.0, true, 1.5, 0.2, 0.7, 0.0, 1378.95),
        (600.0, 1800.0, true, 1.5, 0.9, 0.1, 267.0, 0.0),
        (600.0, 1800.0, true, 3.0, 0.2, 0.7, 53.3, 3057.9),
        (600.0, 1800.0, true, 3.0, 0.9, 0.1, 1066.0, 179.7),
    ];

    #[test]
    fn matches_prototype_map_taps() {
        for &(w, h, land, z, fx, fy, px, py) in PROTOTYPE_MAPTO {
            let mut g = at_zoom(w, h, land, Panel::Menu, z);
            g.map_to(fx, fy);
            near(g.px, px);
            near(g.py, py);
        }
    }

    #[test]
    fn map_view_is_the_visible_part_of_the_page() {
        let mut g = at_zoom(600.0, 800.0, false, Panel::None, 2.0);
        g.map_to(0.5, 0.5);
        let (x, y, w, h) = g.map_view();
        near(w, 0.5);
        near(h, 0.5);
        near(x, 0.25);
        near(y, 0.25);
        assert!(g.zoomed());
    }

    /// Prototype steps on a book whose pages are `[1131, 900, 1400, 700, 1000,
    /// 800]` tall for a width of 600, with the zoom given, forward and back.
    /// A row is `(forward, moved within the page, page after, pan x, pan y)`.
    /// A `moved` row is a pan inside the page; otherwise the page turned.
    #[allow(clippy::type_complexity)]
    #[rustfmt::skip]
    const PROTOTYPE_STEPS: &[(bool, f32, &[(bool, bool, usize, f32, f32)])] = &[
        (false, 1.5, &[(true, true, 0, 37.0, 200.0), (true, true, 0, 0.0, 400.0), (true, true, 0, 37.0, 400.0), (true, false, 1, 0.0, 0.0), (true, true, 1, 200.0, 0.0), (true, true, 1, 0.0, 400.0), (true, true, 1, 200.0, 400.0), (true, false, 2, 0.0, 0.0), (true, true, 2, 0.0, 400.0), (true, false, 3, 0.0, 0.0), (true, true, 3, 300.0, 0.0), (true, true, 3, 0.0, 250.0), (true, true, 3, 300.0, 250.0), (true, false, 4, 0.0, 0.0), (false, false, 3, 300.0, 250.0), (false, true, 3, 0.0, 250.0), (false, true, 3, 300.0, 0.0), (false, true, 3, 0.0, 0.0), (false, false, 2, 0.0, 228.571), (false, true, 2, 0.0, 0.0), (false, false, 1, 200.0, 400.0), (false, true, 1, 0.0, 400.0), (false, true, 1, 200.0, 0.0), (false, true, 1, 0.0, 0.0), (false, false, 0, 29.443, 318.302)]),
        (true, 3.0, &[(true, true, 0, 1504.0, 600.0), (true, true, 0, 1600.0, 600.0), (true, true, 0, 0.0, 1110.0), (true, true, 0, 704.0, 1110.0), (true, true, 0, 1408.0, 1110.0), (true, true, 0, 1600.0, 1110.0), (true, true, 0, 0.0, 1620.0), (true, true, 0, 704.0, 1620.0), (true, true, 0, 1408.0, 1620.0), (true, true, 0, 1600.0, 1620.0), (true, true, 0, 0.0, 2130.0), (true, true, 0, 704.0, 2130.0), (true, true, 0, 1408.0, 2130.0), (true, true, 0, 1600.0, 2130.0), (true, true, 0, 0.0, 2640.0), (true, true, 0, 704.0, 2640.0), (true, true, 0, 1408.0, 2640.0), (true, true, 0, 1600.0, 2640.0), (true, true, 0, 0.0, 3150.0), (true, true, 0, 704.0, 3150.0), (true, true, 0, 1408.0, 3150.0), (true, true, 0, 1600.0, 3150.0), (true, true, 0, 0.0, 3660.0), (true, true, 0, 704.0, 3660.0), (true, true, 0, 1408.0, 3660.0), (true, true, 0, 1600.0, 3660.0), (true, true, 0, 0.0, 3924.0), (true, true, 0, 704.0, 3924.0), (true, true, 0, 1408.0, 3924.0), (true, true, 0, 1600.0, 3924.0), (true, false, 1, 0.0, 0.0), (true, true, 1, 704.0, 0.0), (true, true, 1, 1408.0, 0.0), (true, true, 1, 1600.0, 0.0), (true, true, 1, 0.0, 510.0), (true, true, 1, 704.0, 510.0), (true, true, 1, 1408.0, 510.0), (true, true, 1, 1600.0, 510.0), (true, true, 1, 0.0, 1020.0), (true, true, 1, 704.0, 1020.0), (false, true, 1, 0.0, 1020.0), (false, true, 1, 1600.0, 510.0), (false, true, 1, 896.0, 510.0), (false, true, 1, 192.0, 510.0), (false, true, 1, 0.0, 510.0), (false, true, 1, 1600.0, 0.0), (false, true, 1, 896.0, 0.0), (false, true, 1, 192.0, 0.0), (false, true, 1, 0.0, 0.0), (false, false, 0, 1600.0, 3924.0)]),
    ];

    /// Page heights of the prototype's test book, as in `PROTOTYPE_STEPS`.
    const STEP_TALL: [f32; 6] = [1131.0, 900.0, 1400.0, 700.0, 1000.0, 800.0];

    #[test]
    fn matches_prototype_steps() {
        for &(land, z, rows) in PROTOTYPE_STEPS {
            let mut g = PdfGeom::new();
            let mut pos = 0usize;
            g.set_page(600.0, STEP_TALL[0]);
            g.set_screen(land, Panel::None);
            g.zoom_centre(z);
            g.sync();
            for (i, &(forward, moved, page, px, py)) in rows.iter().enumerate() {
                let stayed = g.step(forward);
                assert_eq!(stayed, moved, "step {i}: moved within the page");
                if !stayed {
                    pos = if forward { pos + 1 } else { pos - 1 };
                    g.set_page(600.0, STEP_TALL[pos]);
                    g.enter_page(!forward);
                    g.sync();
                }
                assert_eq!(pos, page, "step {i}: page");
                assert!((g.px - px).abs() <= 0.5, "step {i}: px {} want {px}", g.px);
                assert!((g.py - py).abs() <= 0.5, "step {i}: py {} want {py}", g.py);
            }
        }
    }

    #[test]
    fn page_turn_keeps_the_zoom() {
        let mut g = at_zoom(600.0, 1131.0, false, Panel::None, 2.0);
        g.set_page(600.0, 800.0);
        g.enter_page(false);
        g.sync();
        assert_eq!(g.zoom, 2.0);
        assert_eq!((g.px, g.py), (0.0, 0.0));
    }

    #[test]
    fn portrait_scale_does_not_change_when_the_menu_opens() {
        let mut g = at_zoom(600.0, 800.0, false, Panel::None, 2.0);
        g.px = 100.0;
        g.py = 200.0;
        g.sync();
        g.set_screen(false, Panel::Menu);
        assert_eq!(
            (g.px, g.py),
            (100.0, 200.0),
            "scale is the same, so the pan is too"
        );
    }

    #[test]
    fn whole_page_view_follows_the_screen() {
        // A landscape page shown whole, then turned to portrait: it stays whole.
        let mut g = geom(600.0, 800.0, true, Panel::None);
        g.zoom_to(g.lo(), 400.0, 300.0);
        assert!(g.all);
        g.set_screen(false, Panel::None);
        assert_eq!(g.zoom, 1.0, "portrait lo is 1");
    }

    /// Prototype zoom buttons (`size(+1)` five times, then `size(-1)` seven
    /// times) on a landscape wide page from the fitted view. The zoom after
    /// each press.
    #[test]
    fn zoom_steps_match_prototype_sequence() {
        let mut g = geom(1000.0, 600.0, true, Panel::None);
        let mut got = Vec::new();
        for _ in 0..5 {
            g.zoom_step(true);
            got.push(g.zoom);
        }
        for _ in 0..7 {
            g.zoom_step(false);
            got.push(g.zoom);
        }
        let want = [1.25, 1.5, 2.0, 2.5, 3.0, 2.5, 2.0, 1.5, 1.25, 1.0, 1.0, 1.0];
        assert_eq!(got, want);
    }

    fn grey(w: u32, h: u32, v: u8) -> GrayImage {
        GrayImage {
            w,
            h,
            pixels: vec![v; (w * h) as usize],
        }
    }

    #[test]
    fn same_size_raster_is_copied_one_to_one() {
        let mut img = grey(4, 3, 0);
        for (i, p) in img.pixels.iter_mut().enumerate() {
            *p = (i * 10) as u8;
        }
        let mut c = Canvas::new(10, 10);
        c.fill(7);
        draw(&img, (2.0, 1.0, 4.0, 3.0), Rect::full(10, 10), &mut c);
        assert_eq!(c.pixels[10 + 2], 0);
        assert_eq!(c.pixels[10 + 5], 30);
        assert_eq!(c.pixels[3 * 10 + 5], 110);
        assert_eq!(c.pixels[2], 255, "above the page");
        assert_eq!(c.pixels[4 * 10 + 2], 255, "below the page");
        assert_eq!(c.pixels[10 + 6], 255, "right of the page");
    }

    #[test]
    fn draw_leaves_pixels_outside_the_clip() {
        let img = grey(4, 4, 0);
        let mut c = Canvas::new(10, 10);
        c.fill(7);
        // The page is at y 5..9, so the clip (y 5..10) shows it; row 4 is outside the clip.
        let clip = Rect {
            x: 0,
            y: 5,
            w: 10,
            h: 5,
        };
        draw(&img, (0.0, 5.0, 4.0, 4.0), clip, &mut c);
        assert_eq!(c.pixels[0], 7, "above the clip");
        assert_eq!(c.pixels[5 * 10], 0, "inside the clip, on the page");
        assert_eq!(c.pixels[5 * 10 + 9], 255, "inside the clip, off the page");
    }

    #[test]
    fn shrunk_page_averages_source_pixels() {
        // A checkerboard of 0 and 200 averages to about 100 when shrunk.
        let mut img = grey(40, 40, 0);
        for y in 0..40 {
            for x in 0..40 {
                img.pixels[(y * 40 + x) as usize] = if (x + y) % 2 == 0 { 0 } else { 200 };
            }
        }
        let mut c = Canvas::new(20, 20);
        draw(&img, (0.0, 0.0, 20.0, 20.0), Rect::full(20, 20), &mut c);
        let v = c.pixels[10 * 20 + 10] as i32;
        assert!((v - 100).abs() <= 20, "got {v}");
    }

    #[test]
    fn enlarged_page_is_smooth() {
        let mut img = grey(2, 1, 0);
        img.pixels[1] = 200;
        let mut c = Canvas::new(8, 1);
        draw(&img, (0.0, 0.0, 8.0, 1.0), Rect::full(8, 1), &mut c);
        assert!(c.pixels[0] < c.pixels[4] && c.pixels[4] < c.pixels[7]);
    }

    #[test]
    fn resample_matches_the_direct_formulas_at_edges() {
        // Shrink 4x4 -> 2x2: exact 2x2 block averages.
        let mut img = grey(4, 4, 0);
        for (i, p) in img.pixels.iter_mut().enumerate() {
            *p = ((i + 1) * 10) as u8;
        }
        // values 10..160 row-major by tens
        let mut c = Canvas::new(2, 2);
        draw(&img, (0.0, 0.0, 2.0, 2.0), Rect::full(2, 2), &mut c);
        assert_eq!(c.pixels, vec![35, 55, 115, 135]);
        // Shrink with the box hanging off the left edge: the clamped edge
        // pixel counts three times, exactly as the direct loop did.
        // img 8x8, value = column*10; dest x=0 has u=0, box -2..2.
        let mut img = grey(8, 8, 0);
        for y in 0..8 {
            for x in 0..8 {
                img.pixels[y * 8 + x] = (x * 10) as u8;
            }
        }
        let mut c = Canvas::new(2, 8);
        draw(&img, (0.5, 0.0, 2.0, 8.0), Rect::full(2, 8), &mut c);
        assert_eq!(c.pixels[0], 2, "(0*3 + 10) / 4");
        assert_eq!(c.pixels[1], 35, "u=4: (20+30+40+50)/4");
        // Enlarge 2x1 -> 8x1 bilinear, hand-computed points.
        let mut img = grey(2, 1, 0);
        img.pixels[1] = 200;
        let mut c = Canvas::new(8, 1);
        draw(&img, (0.0, 0.0, 8.0, 1.0), Rect::full(8, 1), &mut c);
        assert_eq!(c.pixels[0], 0);
        assert_eq!(c.pixels[2], 25);
        assert_eq!(c.pixels[4], 125);
        assert_eq!(c.pixels[7], 200);
    }

    #[test]
    fn odd_input_gives_white_not_a_panic() {
        let short = GrayImage {
            w: 4,
            h: 4,
            pixels: vec![0; 3],
        };
        let mut c = Canvas::new(6, 6);
        c.fill(7);
        draw(&short, (0.0, 0.0, 4.0, 4.0), Rect::full(6, 6), &mut c);
        assert!(c.pixels.iter().all(|&p| p == 255));
        let img = grey(4, 4, 0);
        c.fill(7);
        draw(&img, (f32::NAN, 0.0, 4.0, 4.0), Rect::full(6, 6), &mut c);
        assert!(c.pixels.iter().all(|&p| p == 255));
    }
}

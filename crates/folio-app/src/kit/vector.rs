//! SVG-style path drawing into a gray [`Canvas`].
//!
//! Paths are SVG `d` strings in their own units. An [`Xf`] places them on the
//! canvas: a uniform scale, then a translation. The prototype's `translate` and
//! `scale` groups map onto it one to one. Coverage comes from zeno, which parses
//! the full SVG path syntax (relative commands, arcs with packed flags, implicit
//! repeats such as `20-12` or `.8`). Every shape is anti-aliased, blended toward
//! `ink` (0 black, 255 white) and clipped to the canvas.

use folio_hal::Rect;
use folio_layout::Canvas;
use zeno::{Cap, Fill, Join, Mask, Stroke, Style, Transform};

/// Where a path goes: its origin lands at (`x`, `y`) pixels and its units are `s` pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf {
    pub x: f32,
    pub y: f32,
    pub s: f32,
}

impl Xf {
    /// Path units map one to one onto canvas pixels, origin at the top left.
    pub const IDENTITY: Xf = Xf {
        x: 0.0,
        y: 0.0,
        s: 1.0,
    };

    /// Origin at (`x`, `y`) pixels, one path unit is `s` pixels.
    pub const fn new(x: f32, y: f32, s: f32) -> Self {
        Xf { x, y, s }
    }

    /// The transform that applies `inner` first and then `self`. It is how
    /// nested SVG groups combine: `outer.compose(inner)` draws `inner`'s units
    /// inside `outer`'s space.
    pub fn compose(self, inner: Xf) -> Xf {
        Xf {
            x: self.x + self.s * inner.x,
            y: self.y + self.s * inner.y,
            s: self.s * inner.s,
        }
    }

    /// Moves the path by (`dx`, `dy`) in its own units, like an SVG
    /// `transform="translate(dx dy)"` on one element.
    pub fn shift(self, dx: f32, dy: f32) -> Xf {
        self.compose(Xf::new(dx, dy, 1.0))
    }

    fn zeno(self) -> Transform {
        Transform::new(self.s, 0.0, 0.0, self.s, self.x, self.y)
    }
}

/// Fill the path `d` with `ink`, nonzero winding (the SVG default).
pub fn fill_path(c: &mut Canvas, d: &str, t: Xf, ink: u8) {
    paint(c, d, Style::Fill(Fill::NonZero), t, ink);
}

/// Stroke the path `d` with `width` path units, round caps and joins (the
/// prototype's `stroke-linecap` and `stroke-linejoin`). The width is scaled
/// by `t`, as in SVG.
pub fn stroke_path(c: &mut Canvas, d: &str, width: f32, t: Xf, ink: u8) {
    if width.is_nan() || width <= 0.0 {
        return;
    }
    let mut stroke = Stroke::new(width);
    stroke.join(Join::Round).cap(Cap::Round);
    paint(c, d, Style::Stroke(stroke), t, ink);
}

/// Fill a rectangle with rounded corners of radius `r` pixels. The radius is
/// limited to half the short side.
pub fn fill_round(c: &mut Canvas, rect: Rect, r: f32, ink: u8) {
    let d = rect_path(
        rect.x as f32,
        rect.y as f32,
        rect.w as f32,
        rect.h as f32,
        r,
    );
    fill_path(c, &d, Xf::IDENTITY, ink);
}

/// Stroke a rounded rectangle with a CSS-like border: the stroke lies inside
/// `rect`, its outer edge is the rect and its inner corner radius is `r - width`.
/// If the border is wider than half the short side, the whole rect is filled.
pub fn stroke_round(c: &mut Canvas, rect: Rect, r: f32, width: f32, ink: u8) {
    if width.is_nan() || width <= 0.0 || rect.w == 0 || rect.h == 0 {
        return;
    }
    let (w, h) = (rect.w as f32, rect.h as f32);
    if 2.0 * width >= w.min(h) {
        fill_round(c, rect, r, ink);
        return;
    }
    let half = width / 2.0;
    let d = rect_path(
        rect.x as f32 + half,
        rect.y as f32 + half,
        w - width,
        h - width,
        (r - half).max(0.0),
    );
    stroke_path(c, &d, width, Xf::IDENTITY, ink);
}

/// Fill an ellipse centred on (`cx`, `cy`) with radii `rx` and `ry` pixels.
/// A circle is an ellipse with equal radii.
pub fn fill_ellipse(c: &mut Canvas, cx: f32, cy: f32, rx: f32, ry: f32, ink: u8) {
    fill_path(c, &ellipse_path(cx, cy, rx, ry), Xf::IDENTITY, ink);
}

/// Stroke an ellipse outline of `width` pixels, centred on the outline.
pub fn stroke_ellipse(c: &mut Canvas, cx: f32, cy: f32, rx: f32, ry: f32, width: f32, ink: u8) {
    stroke_path(c, &ellipse_path(cx, cy, rx, ry), width, Xf::IDENTITY, ink);
}

/// SVG path data for a rectangle at (`x`, `y`), size `w` by `h`, with corner
/// radius `r` (clamped to half the short side; 0 gives square corners).
pub fn rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> String {
    let r = r.max(0.0).min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        return format!("M{x} {y}H{} V{}H{x}Z", x + w, y + h);
    }
    format!(
        "M{} {y}H{}A{r} {r} 0 0 1 {} {}V{}A{r} {r} 0 0 1 {} {}H{}A{r} {r} 0 0 1 {x} {}V{}A{r} {r} 0 0 1 {} {y}Z",
        x + r,
        x + w - r,
        x + w,
        y + r,
        y + h - r,
        x + w - r,
        y + h,
        x + r,
        y + h - r,
        y + r,
        x + r,
    )
}

/// SVG path data for an ellipse centred on (`cx`, `cy`). Two half arcs, so
/// zeno never sees a degenerate arc. Empty if a radius is not positive.
pub fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> String {
    if !(rx > 0.0 && ry > 0.0) {
        return String::new();
    }
    format!(
        "M{} {cy}A{rx} {ry} 0 1 0 {} {cy}A{rx} {ry} 0 1 0 {} {cy}Z",
        cx - rx,
        cx + rx,
        cx - rx,
    )
}

/// Draws with `draw` into a scratch canvas that holds `rect` (clipped to `c`),
/// then blends the coverage into `c` at `ink`. Whatever `draw` puts outside
/// `rect` is dropped, as an inline SVG viewport or CSS `overflow: hidden` would.
///
/// `draw` paints in black (ink 0) and gets the scratch canvas plus the offset
/// to add to its absolute coordinates. Its scratch is only as big as the
/// visible part of `rect`, so a huge rect costs no more than the screen.
pub fn within(c: &mut Canvas, rect: Rect, ink: u8, draw: impl FnOnce(&mut Canvas, i32, i32)) {
    let x0 = (rect.x as i64).max(0);
    let y0 = (rect.y as i64).max(0);
    let x1 = (rect.x as i64 + rect.w as i64).min(c.width as i64);
    let y1 = (rect.y as i64 + rect.h as i64).min(c.height as i64);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let mut scratch = Canvas::new(w, h);
    draw(&mut scratch, -(x0 as i32), -(y0 as i32));
    let mask: Vec<u8> = scratch.pixels.iter().map(|&p| 255 - p).collect();
    c.blend_ink(x0 as i32, y0 as i32, w, h, &mask, ink);
}

/// Paths reaching farther than this from the origin, in pixels, are not drawn.
/// zeno multiplies edge lengths by 256 in 32-bit integers and overflows beyond
/// about 32 768 px. No screen is this big, so only a bad size or rect can hit
/// the limit.
const MAX_DEVICE_PX: f32 = (1 << 14) as f32;

/// Rasterise `d` with `style` and blend it into `c`. The mask is sized to the
/// part of the path that lies on the canvas, so a huge path costs no more than
/// the screen.
fn paint(c: &mut Canvas, d: &str, style: Style, t: Xf, ink: u8) {
    if !(t.s.is_finite() && t.x.is_finite() && t.y.is_finite()) || t.s == 0.0 {
        return;
    }
    let tr = Some(t.zeno());
    let b = zeno::bounds(d, style, tr);
    let reach = [b.min.x, b.min.y, b.max.x, b.max.y];
    if reach
        .iter()
        .any(|v| !v.is_finite() || v.abs() > MAX_DEVICE_PX)
    {
        return;
    }
    let x0 = b.min.x.floor().max(0.0);
    let y0 = b.min.y.floor().max(0.0);
    let x1 = b.max.x.ceil().min(c.width as f32);
    let y1 = b.max.y.ceil().min(c.height as f32);
    if !(x1 > x0 && y1 > y0) {
        return;
    }
    let (w, h) = ((x1 - x0) as u32, (y1 - y0) as u32);
    let (mask, _) = Mask::new(d)
        .style(style)
        .transform(tr)
        .size(w, h)
        .offset((-x0, -y0))
        .render();
    c.blend_ink(x0 as i32, y0 as i32, w, h, &mask, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    /// Pixels at or below `v` (dark ink coverage).
    fn dark(c: &Canvas) -> usize {
        c.pixels.iter().filter(|&&p| p < 128).count()
    }

    #[test]
    fn fill_square_covers_exactly_its_area() {
        let mut c = Canvas::new(20, 20);
        fill_path(&mut c, "M2 2H10V8H2Z", Xf::IDENTITY, 0);
        assert_eq!(dark(&c), 8 * 6);
        assert_eq!(c.pixels[2 * 20 + 2], 0);
        assert_eq!(c.pixels[8 * 20 + 2], 255, "bottom edge is exclusive");
    }

    #[test]
    fn transform_scales_and_moves() {
        let mut c = Canvas::new(40, 40);
        fill_path(&mut c, "M0 0H4V4H0Z", Xf::new(10.0, 20.0, 2.0), 0);
        assert_eq!(dark(&c), 8 * 8);
        assert_eq!(c.pixels[20 * 40 + 10], 0);
        assert_eq!(c.pixels[19 * 40 + 10], 255);
    }

    #[test]
    fn compose_and_shift_match_nested_svg_groups() {
        // translate(10 20) scale(2), then translate(1 1) inside it.
        let outer = Xf::new(10.0, 20.0, 2.0);
        let inner = outer.shift(1.0, 1.0);
        assert_eq!(inner, Xf::new(12.0, 22.0, 2.0));
        let c = Xf::new(5.0, 5.0, 3.0).compose(Xf::new(1.0, 2.0, 0.5));
        assert_eq!(c, Xf::new(8.0, 11.0, 1.5));
    }

    #[test]
    fn stroke_width_scales_with_transform() {
        let mut thin = Canvas::new(60, 60);
        stroke_path(&mut thin, "M5 30H55", 2.0, Xf::IDENTITY, 0);
        // The same line at twice the scale (path units doubled too): twice the width.
        let mut thick = Canvas::new(60, 60);
        stroke_path(&mut thick, "M2.5 15H27.5", 2.0, Xf::new(0.0, 0.0, 2.0), 0);
        let (a, b) = (dark(&thin), dark(&thick));
        assert!(
            a > 0 && (b as f32 / a as f32 - 2.0).abs() < 0.3,
            "{a} vs {b}"
        );
    }

    #[test]
    fn anti_aliasing_gives_partial_coverage() {
        let mut c = Canvas::new(20, 20);
        fill_path(&mut c, "M2.5 2H10V8H2.5Z", Xf::IDENTITY, 0);
        let half = c.pixels[5 * 20 + 2];
        assert!(half > 0 && half < 255, "edge pixel is grey: {half}");
    }

    #[test]
    fn ink_is_the_target_grey() {
        let mut c = Canvas::new(10, 10);
        fill_path(&mut c, "M0 0H10V10H0Z", Xf::IDENTITY, 136);
        assert_eq!(c.pixels[55], 136);
        let mut w = Canvas::new(10, 10);
        fill_path(&mut w, "M0 0H10V10H0Z", Xf::IDENTITY, 255);
        assert!(w.pixels.iter().all(|&p| p == 255));
    }

    #[test]
    fn round_rect_is_clipped_to_the_rect_and_round() {
        let mut c = Canvas::new(30, 30);
        fill_round(&mut c, r(5, 5, 20, 20), 8.0, 0);
        assert_eq!(c.pixels[5 * 30 + 5], 255, "corner is cut off");
        assert_eq!(c.pixels[15 * 30 + 15], 0);
        assert_eq!(c.pixels[25 * 30 + 15], 255, "nothing below the rect");
    }

    #[test]
    fn stroke_round_lies_inside_the_rect() {
        let mut c = Canvas::new(40, 40);
        stroke_round(&mut c, r(5, 5, 30, 30), 10.0, 2.0, 0);
        // Left border covers x 5..7 and nothing outside the rect.
        assert_eq!(c.pixels[20 * 40 + 5], 0);
        assert_eq!(c.pixels[20 * 40 + 6], 0);
        assert_eq!(c.pixels[20 * 40 + 7], 255);
        assert_eq!(c.pixels[20 * 40 + 4], 255);
        assert_eq!(c.pixels[20 * 40 + 35], 255);
        assert_eq!(c.pixels[4 * 40 + 20], 255);
    }

    #[test]
    fn ellipse_and_circle_fill() {
        let mut c = Canvas::new(40, 40);
        fill_ellipse(&mut c, 20.0, 20.0, 10.0, 10.0, 0);
        assert_eq!(c.pixels[20 * 40 + 20], 0);
        assert_eq!(c.pixels[20 * 40 + 31], 255);
        let area = dark(&c) as f32;
        assert!((area - std::f32::consts::PI * 100.0).abs() < 12.0, "{area}");
    }

    #[test]
    fn stroke_ellipse_draws_a_ring() {
        let mut c = Canvas::new(40, 40);
        stroke_ellipse(&mut c, 20.0, 20.0, 10.0, 10.0, 2.0, 0);
        assert_eq!(c.pixels[20 * 40 + 20], 255, "centre stays empty");
        assert!(c.pixels[20 * 40 + 10] < 128 || c.pixels[20 * 40 + 11] < 128);
    }

    #[test]
    fn zero_and_tiny_shapes_do_not_panic() {
        let mut c = Canvas::new(4, 4);
        fill_round(&mut c, r(0, 0, 0, 0), 5.0, 0);
        fill_round(&mut c, r(1, 1, 1, 1), 50.0, 0);
        stroke_round(&mut c, r(0, 0, 0, 3), 5.0, 2.0, 0);
        stroke_round(&mut c, r(0, 0, 1, 1), 0.0, 9.0, 0);
        stroke_path(&mut c, "M0 0", 0.0, Xf::IDENTITY, 0);
        fill_ellipse(&mut c, 2.0, 2.0, 0.0, 0.0, 0);
        fill_path(&mut c, "", Xf::IDENTITY, 0);
        fill_path(&mut c, "M0 0", Xf::new(0.0, 0.0, 0.0), 0);
        fill_path(&mut c, "M0 0H9e30V9e30H0Z", Xf::IDENTITY, 0);
        fill_path(&mut c, "garbage M ?", Xf::new(f32::NAN, 0.0, 1.0), 0);
    }

    #[test]
    fn huge_path_on_small_canvas_is_clipped() {
        let mut c = Canvas::new(8, 8);
        fill_path(&mut c, "M-1000 -1000H1000V1000H-1000Z", Xf::IDENTITY, 0);
        assert_eq!(dark(&c), 64);
    }

    #[test]
    fn within_drops_what_is_outside_the_rect() {
        let mut c = Canvas::new(20, 20);
        within(&mut c, r(5, 5, 4, 4), 0, |m, ox, oy| {
            fill_path(
                m,
                "M0 0H20V20H0Z",
                Xf::new((ox) as f32, (oy) as f32, 1.0),
                0,
            );
        });
        assert_eq!(c.pixels.iter().filter(|&&p| p == 0).count(), 16);
        assert_eq!(c.pixels[5 * 20 + 5], 0);
        assert_eq!(c.pixels[9 * 20 + 5], 255);
    }

    #[test]
    fn within_handles_empty_and_huge_rects() {
        let mut c = Canvas::new(6, 6);
        within(&mut c, r(0, 0, 0, 6), 0, |_, _, _| {
            panic!("empty rect draws nothing")
        });
        within(&mut c, r(-3, -3, u32::MAX, u32::MAX), 0, |m, ox, oy| {
            assert_eq!((ox, oy), (0, 0));
            assert_eq!((m.width, m.height), (6, 6));
        });
        within(
            &mut c,
            r(i32::MAX, i32::MAX, u32::MAX, u32::MAX),
            0,
            |_, _, _| panic!("off the canvas draws nothing"),
        );
    }

    #[test]
    fn path_syntax_the_prototype_uses_parses_fully() {
        // Implicit repeats and no-space separators as the prototype writes them,
        // packed arc flags, leading-dot numbers and smooth quadratics.
        for d in [
            "M10-5.5.8a2 2 0 1120 0z",
            "M0 0a10 10 0 1120 0",
            "M20-12 4-3 5-6",
            "M0 100Q40 40 70 100M50 100Q90 30 120 90v10z",
            "M0 0q25 -16 50 0t50 0q25 -16 50 0t50 0",
            "M1.500 2.500C5 3 8 2 11 2",
        ] {
            assert!(zeno::validate_svg(d).is_ok(), "does not parse: {d}");
        }
    }

    #[test]
    fn rect_path_radius_is_clamped() {
        let d = rect_path(0.0, 0.0, 10.0, 4.0, 100.0);
        assert!(zeno::validate_svg(&d).is_ok(), "{d}");
        assert!(zeno::validate_svg(&rect_path(0.0, 0.0, 0.0, 0.0, 3.0)).is_ok());
        assert!(zeno::validate_svg(&ellipse_path(1.0, 1.0, 2.0, 3.0)).is_ok());
    }
}

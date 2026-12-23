//! Anti-aliased vector drawing onto a gray `Canvas` (0 black, 255 white).
//!
//! Every shape is painted only inside its own bounding box, clipped to
//! the canvas, so a shape costs its own area and never a full-page pass.
//! Strokes take coverage from the distance to the nearest segment, circles
//! from their radius, and polygons from scanline spans sampled four times
//! per row. Coordinates are pixels with the origin at the top left; a
//! pixel is sampled at its centre. Non-finite input draws nothing.

use folio_layout::Canvas;

/// A point in pixels.
pub type P = (f32, f32);

/// Samples per cubic when flattening (fixed: the curves are short).
const CUBIC_STEPS: usize = 48;
/// Sub-scanlines per pixel row for polygon coverage.
const SUB: usize = 4;

fn finite(p: P) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

fn dist(a: P, b: P) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

/// Integer box `[x0, x1) x [y0, y1)` covering the float box, clipped to
/// the canvas. `None` when nothing is left or a coordinate is not finite.
fn clip(c: &Canvas, x0: f32, y0: f32, x1: f32, y1: f32) -> Option<(i32, i32, i32, i32)> {
    if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
        return None;
    }
    let lim = 1.0e8;
    let bx0 = (x0.floor().clamp(-lim, lim) as i64).max(0);
    let by0 = (y0.floor().clamp(-lim, lim) as i64).max(0);
    let bx1 = (x1.ceil().clamp(-lim, lim) as i64).min(c.width as i64);
    let by1 = (y1.ceil().clamp(-lim, lim) as i64).min(c.height as i64);
    if bx1 <= bx0 || by1 <= by0 {
        return None;
    }
    Some((bx0 as i32, by0 as i32, bx1 as i32, by1 as i32))
}

/// Blend `ink` into one pixel by coverage `a` (0..=1). The caller keeps
/// `(x, y)` inside the canvas.
fn blend(c: &mut Canvas, x: i32, y: i32, a: f32, ink: u8) {
    if a <= 0.0 {
        return;
    }
    let i = (y as u32 * c.width + x as u32) as usize;
    let p = c.pixels[i] as f32;
    c.pixels[i] = (p + (ink as f32 - p) * a.min(1.0)).round() as u8;
}

/// Distance from `p` to the segment `a`-`b`.
fn seg_dist(p: P, a: P, b: P) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (qx, qy) = (a.0 + dx * t - p.0, a.1 + dy * t - p.1);
    (qx * qx + qy * qy).sqrt()
}

/// Stroke a union of segments with a round-ended band of `width` px.
pub fn stroke_segments(c: &mut Canvas, segs: &[(P, P)], width: f32, ink: u8) {
    if segs.is_empty() || !(width.is_finite() && width > 0.0) {
        return;
    }
    let pad = width / 2.0 + 1.0;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(a, b) in segs {
        if !finite(a) || !finite(b) {
            return;
        }
        x0 = x0.min(a.0.min(b.0));
        y0 = y0.min(a.1.min(b.1));
        x1 = x1.max(a.0.max(b.0));
        y1 = y1.max(a.1.max(b.1));
    }
    let Some((bx0, by0, bx1, by1)) = clip(c, x0 - pad, y0 - pad, x1 + pad, y1 + pad) else {
        return;
    };
    let bw = (bx1 - bx0) as usize;
    let bh = (by1 - by0) as usize;
    let mut dist_buf = vec![f32::MAX; bw * bh];
    for &(a, b) in segs {
        let sx0 = ((a.0.min(b.0) - pad).floor() as i32).max(bx0);
        let sx1 = ((a.0.max(b.0) + pad).ceil() as i32).min(bx1);
        let sy0 = ((a.1.min(b.1) - pad).floor() as i32).max(by0);
        let sy1 = ((a.1.max(b.1) + pad).ceil() as i32).min(by1);
        for py in sy0..sy1 {
            for px in sx0..sx1 {
                let d = seg_dist((px as f32 + 0.5, py as f32 + 0.5), a, b);
                let k = (py - by0) as usize * bw + (px - bx0) as usize;
                if d < dist_buf[k] {
                    dist_buf[k] = d;
                }
            }
        }
    }
    let half = width / 2.0;
    for py in 0..bh {
        for px in 0..bw {
            let d = dist_buf[py * bw + px];
            let a = (half + 0.5 - d).clamp(0.0, 1.0);
            blend(c, bx0 + px as i32, by0 + py as i32, a, ink);
        }
    }
}

/// A straight line from `a` to `b`.
pub fn line(c: &mut Canvas, a: P, b: P, width: f32, ink: u8) {
    stroke_segments(c, &[(a, b)], width, ink);
}

/// A solid polyline (joints are not mitred; the band is round enough at
/// these sizes).
pub fn polyline(c: &mut Canvas, pts: &[P], width: f32, ink: u8) {
    let segs: Vec<(P, P)> = pts.windows(2).map(|w| (w[0], w[1])).collect();
    stroke_segments(c, &segs, width, ink);
}

/// A polyline drawn as dashes of `on` px and gaps of `off` px, measured
/// along the arc length. Dashes start at the first point.
pub fn dashed(c: &mut Canvas, pts: &[P], width: f32, ink: u8, on: f32, off: f32) {
    let mut segs = Vec::new();
    for piece in dash_pieces(pts, on, off) {
        segs.extend(piece.windows(2).map(|w| (w[0], w[1])));
    }
    stroke_segments(c, &segs, width, ink);
}

/// Split a polyline into dashes by arc length. Each dash is a polyline.
/// `off` of 0 gives back the whole line; a non-positive or non-finite
/// `on` gives nothing.
pub fn dash_pieces(pts: &[P], on: f32, off: f32) -> Vec<Vec<P>> {
    if pts.len() < 2 || !pts.iter().all(|&p| finite(p)) {
        return Vec::new();
    }
    if !(on.is_finite() && on > 0.0) {
        return Vec::new();
    }
    if !(off.is_finite() && off > 0.0) {
        return vec![pts.to_vec()];
    }
    let mut pieces = Vec::new();
    let mut cur = vec![pts[0]];
    let mut drawing = true;
    let mut left = on;
    for w in pts.windows(2) {
        let mut a = w[0];
        let b = w[1];
        let mut rem = dist(a, b);
        while rem > left {
            let f = left / rem;
            let m = (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f);
            if drawing {
                cur.push(m);
                pieces.push(std::mem::replace(&mut cur, vec![m]));
            } else {
                cur = vec![m];
            }
            drawing = !drawing;
            left = if drawing { on } else { off };
            a = m;
            rem = dist(a, b);
        }
        left -= rem;
        if drawing {
            cur.push(b);
        }
    }
    if drawing && cur.len() >= 2 {
        pieces.push(cur);
    }
    pieces
}

/// Point on a cubic Bezier at parameter `t` (0 at `p[0]`, 1 at `p[3]`).
pub fn cubic_at(p: [P; 4], t: f32) -> P {
    let u = 1.0 - t;
    let a = u * u * u;
    let b = 3.0 * u * u * t;
    let c = 3.0 * u * t * t;
    let d = t * t * t;
    (
        a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0,
        a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1,
    )
}

/// Derivative of the cubic at `t` (not normalised).
pub fn cubic_tangent(p: [P; 4], t: f32) -> P {
    let u = 1.0 - t;
    let a = 3.0 * u * u;
    let b = 6.0 * u * t;
    let c = 3.0 * t * t;
    (
        a * (p[1].0 - p[0].0) + b * (p[2].0 - p[1].0) + c * (p[3].0 - p[2].0),
        a * (p[1].1 - p[0].1) + b * (p[2].1 - p[1].1) + c * (p[3].1 - p[2].1),
    )
}

/// The curve between parameters `t0` and `t1`, as a polyline.
pub fn cubic_part(p: [P; 4], t0: f32, t1: f32) -> Vec<P> {
    let mut out = vec![cubic_at(p, t0)];
    for i in 0..=CUBIC_STEPS {
        let t = i as f32 / CUBIC_STEPS as f32;
        if t > t0 && t < t1 {
            out.push(cubic_at(p, t));
        }
    }
    out.push(cubic_at(p, t1));
    out
}

/// A whole cubic as a solid curve.
pub fn cubic(c: &mut Canvas, p: [P; 4], width: f32, ink: u8) {
    polyline(c, &cubic_part(p, 0.0, 1.0), width, ink);
}

/// Filled disc.
pub fn circle_fill(c: &mut Canvas, cx: f32, cy: f32, r: f32, ink: u8) {
    if !(r.is_finite() && r > 0.0) {
        return;
    }
    let Some((x0, y0, x1, y1)) = clip(c, cx - r - 1.0, cy - r - 1.0, cx + r + 1.0, cy + r + 1.0)
    else {
        return;
    };
    if !finite((cx, cy)) {
        return;
    }
    for py in y0..y1 {
        for px in x0..x1 {
            let d = dist((px as f32 + 0.5, py as f32 + 0.5), (cx, cy));
            blend(c, px, py, (r + 0.5 - d).clamp(0.0, 1.0), ink);
        }
    }
}

/// Circle outline of `width` px centred on radius `r`.
pub fn circle_outline(c: &mut Canvas, cx: f32, cy: f32, r: f32, width: f32, ink: u8) {
    if !(r.is_finite() && r > 0.0 && width.is_finite() && width > 0.0) || !finite((cx, cy)) {
        return;
    }
    let pad = r + width / 2.0 + 1.0;
    let Some((x0, y0, x1, y1)) = clip(c, cx - pad, cy - pad, cx + pad, cy + pad) else {
        return;
    };
    for py in y0..y1 {
        for px in x0..x1 {
            let d = dist((px as f32 + 0.5, py as f32 + 0.5), (cx, cy));
            let a = (width / 2.0 + 0.5 - (d - r).abs()).clamp(0.0, 1.0);
            blend(c, px, py, a, ink);
        }
    }
}

/// Filled polygon, even-odd rule, anti-aliased.
pub fn polygon_fill(c: &mut Canvas, pts: &[P], ink: u8) {
    if pts.len() < 3 || !pts.iter().all(|&p| finite(p)) {
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let Some((bx0, by0, bx1, by1)) = clip(c, x0, y0, x1, y1) else {
        return;
    };
    let n = pts.len();
    let mut acc = vec![0.0f32; (bx1 - bx0) as usize];
    let mut xs: Vec<f32> = Vec::new();
    for row in by0..by1 {
        acc.iter_mut().for_each(|v| *v = 0.0);
        for s in 0..SUB {
            let yy = row as f32 + (s as f32 + 0.5) / SUB as f32;
            xs.clear();
            for i in 0..n {
                let (ax, ay) = pts[i];
                let (bx, by) = pts[(i + 1) % n];
                if (ay <= yy && by > yy) || (by <= yy && ay > yy) {
                    xs.push(ax + (yy - ay) * (bx - ax) / (by - ay));
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for k in 0..xs.len() / 2 {
                let a = xs[2 * k].max(bx0 as f32);
                let b = xs[2 * k + 1].min(bx1 as f32);
                if b <= a {
                    continue;
                }
                for x in (a.floor() as i32)..=(b.floor() as i32) {
                    if x < bx0 || x >= bx1 {
                        continue;
                    }
                    let l = (x as f32).max(a);
                    let r = ((x + 1) as f32).min(b);
                    if r > l {
                        acc[(x - bx0) as usize] += (r - l) / SUB as f32;
                    }
                }
            }
        }
        for (i, &a) in acc.iter().enumerate() {
            blend(c, bx0 + i as i32, row, a.min(1.0), ink);
        }
    }
}

/// Outline of the rectangle `x,y,w,h`, `width` px thick, centred on its edges.
pub fn rect_outline(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, width: f32, ink: u8) {
    let (x1, y1) = (x + w, y + h);
    let pts = [(x, y), (x1, y), (x1, y1), (x, y1), (x, y)];
    polyline(c, &pts, width, ink);
}

/// Solid rectangle with whole-pixel edges (rounded outwards).
pub fn rect_fill(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, ink: u8) {
    let Some((x0, y0, x1, y1)) = clip(c, x, y, x + w, y + h) else {
        return;
    };
    for py in y0..y1 {
        for px in x0..x1 {
            blend(c, px, py, 1.0, ink);
        }
    }
}

/// Signed distance to a rounded rectangle centred at `(cx, cy)` with
/// half sizes `(hx, hy)` and corner radius `r` (negative inside).
fn rounded_sdf(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Pixel box to visit for a rounded rectangle, or `None` if empty.
fn rounded_clip(
    c: &Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    pad: f32,
) -> Option<(i32, i32, i32, i32)> {
    clip(c, x - pad, y - pad, x + w + pad, y + h + pad)
}

/// Filled rounded rectangle (anti-aliased edges).
pub fn rounded_fill(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, ink: u8) {
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return;
    }
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
    let Some((x0, y0, x1, y1)) = rounded_clip(c, x, y, w, h, 1.0) else {
        return;
    };
    for py in y0..y1 {
        for px in x0..x1 {
            let d = rounded_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hx, hy, r);
            blend(c, px, py, (0.5 - d).clamp(0.0, 1.0), ink);
        }
    }
}

/// Rounded rectangle outline, `width` px thick, centred on the
/// rectangle's edge, so the outline reaches `width / 2` inside and out.
#[allow(clippy::too_many_arguments)]
pub fn rounded_outline(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    ink: u8,
) {
    if !(w > 0.0 && h > 0.0 && width > 0.0 && w.is_finite() && h.is_finite()) {
        return;
    }
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
    let pad = width / 2.0 + 1.0;
    let Some((x0, y0, x1, y1)) = rounded_clip(c, x, y, w, h, pad) else {
        return;
    };
    for py in y0..y1 {
        for px in x0..x1 {
            let d = rounded_sdf(px as f32 + 0.5, py as f32 + 0.5, cx, cy, hx, hy, r);
            let a = (width / 2.0 + 0.5 - d.abs()).clamp(0.0, 1.0);
            blend(c, px, py, a, ink);
        }
    }
}

/// Points around a rounded rectangle's edge, roughly every 6 px.
fn rounded_perimeter(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<P> {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    let mut pts = Vec::new();
    let mut push = |p: P| pts.push(p);
    // Straight runs and corner arcs, clockwise from the top-left corner.
    let corners = [
        (x + w - r, y + r, -90.0f32), // top right, from up to right
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 90.0),
        (x + r, y + r, 180.0),
    ];
    let mut cur = (x + r, y);
    push(cur);
    for (cx, cy, start) in corners {
        let end_pt = (
            cx + start.to_radians().cos() * r,
            cy + start.to_radians().sin() * r,
        );
        let _ = end_pt;
        let steps = 8;
        for i in 1..=steps {
            let a = (start + 90.0 * i as f32 / steps as f32).to_radians();
            cur = (cx + a.cos() * r, cy + a.sin() * r);
            push(cur);
        }
        // Straight run to the next corner's arc start is implicit in the
        // polyline between successive arc points.
        let _ = cur;
    }
    pts.push(pts[0]);
    pts
}

/// Dashed rounded rectangle outline, centred on the rectangle's edge.
#[allow(clippy::too_many_arguments)]
pub fn rounded_dashed_outline(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    ink: u8,
) {
    if !(w > 0.0 && h > 0.0 && width > 0.0) {
        return;
    }
    let pts = rounded_perimeter(x, y, w, h, r);
    let dash = (width * 3.0).max(6.0);
    dashed(c, &pts, width, ink, dash, dash * 0.7);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(c: &Canvas, x: u32, y: u32) -> u8 {
        c.pixels[(y * c.width + x) as usize]
    }

    #[test]
    fn cubic_endpoints_and_midpoint() {
        let p = [(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 0.0)];
        assert_eq!(cubic_at(p, 0.0), (0.0, 0.0));
        assert_eq!(cubic_at(p, 1.0), (10.0, 0.0));
        let m = cubic_at(p, 0.5);
        assert!((m.0 - 5.0).abs() < 1e-4 && (m.1 - 7.5).abs() < 1e-4);
    }

    #[test]
    fn cubic_tangent_points_along_the_curve() {
        let p = [(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (30.0, 0.0)];
        let t = cubic_tangent(p, 0.3);
        assert!(t.0 > 0.0 && t.1.abs() < 1e-5);
    }

    #[test]
    fn cubic_part_keeps_both_ends() {
        let p = [(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 0.0)];
        let part = cubic_part(p, 0.25, 0.75);
        assert_eq!(part[0], cubic_at(p, 0.25));
        assert_eq!(*part.last().unwrap(), cubic_at(p, 0.75));
    }

    #[test]
    fn dashes_follow_arc_length() {
        let pts = [(0.0, 0.0), (100.0, 0.0)];
        let d = dash_pieces(&pts, 5.0, 5.0);
        assert_eq!(d.len(), 10);
        let drawn: f32 = d.iter().map(|p| dist(p[0], p[1])).sum();
        assert!((drawn - 50.0).abs() < 1e-3);
        assert_eq!(d[0][0], (0.0, 0.0));
        assert!((d[1][0].0 - 10.0).abs() < 1e-3);
    }

    #[test]
    fn dashes_bend_with_the_polyline() {
        // An L of 6 px down then 6 px right: the 8 px dash covers the corner
        // and ends 2 px along the second leg; the 4 px gap ends the line.
        let d = dash_pieces(&[(0.0, 0.0), (0.0, 6.0), (6.0, 6.0)], 8.0, 4.0);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].len(), 3);
        assert_eq!(d[0][1], (0.0, 6.0));
        assert!((d[0][2].0 - 2.0).abs() < 1e-4);
    }

    #[test]
    fn dash_degenerate_inputs() {
        let pts = [(0.0, 0.0), (10.0, 0.0)];
        assert!(dash_pieces(&pts, 0.0, 3.0).is_empty());
        assert!(dash_pieces(&pts, f32::NAN, 3.0).is_empty());
        assert_eq!(dash_pieces(&pts, 4.0, 0.0), vec![pts.to_vec()]);
        assert!(dash_pieces(&[(0.0, 0.0)], 4.0, 4.0).is_empty());
    }

    #[test]
    fn filled_circle_centre_is_ink() {
        let mut c = Canvas::new(40, 40);
        circle_fill(&mut c, 20.0, 20.0, 8.0, 0);
        assert_eq!(px(&c, 20, 20), 0);
        assert_eq!(px(&c, 2, 2), 255);
        assert_eq!(px(&c, 20, 32), 255);
    }

    #[test]
    fn line_is_anti_aliased() {
        let mut c = Canvas::new(20, 20);
        line(&mut c, (2.0, 10.0), (18.0, 10.0), 2.0, 0);
        assert_eq!(px(&c, 10, 10), 0);
        // Half-covered edge row: 1 px line centred on y = 5.5 blends grey.
        let mut c2 = Canvas::new(20, 20);
        line(&mut c2, (2.0, 5.25), (18.0, 5.25), 1.0, 0);
        let v = px(&c2, 10, 5);
        assert!(v > 0 && v < 255, "expected grey edge, got {v}");
    }

    #[test]
    fn polygon_square_fills_inside_only() {
        let mut c = Canvas::new(20, 20);
        polygon_fill(
            &mut c,
            &[(4.0, 4.0), (12.0, 4.0), (12.0, 12.0), (4.0, 12.0)],
            85,
        );
        assert_eq!(px(&c, 8, 8), 85);
        assert_eq!(px(&c, 2, 2), 255);
        assert_eq!(px(&c, 14, 8), 255);
    }

    #[test]
    fn rounded_rect_fill_and_outline_stay_in_their_box() {
        let mut c = Canvas::new(200, 160);
        rounded_fill(&mut c, 20.0, 20.0, 160.0, 100.0, 28.0, 0);
        assert_eq!(px(&c, 100, 60), 0, "centre filled");
        assert_eq!(px(&c, 21, 21), 255, "corner cut off");
        assert_eq!(px(&c, 20, 70), 0, "edge filled");
        let mut c = Canvas::new(200, 160);
        rounded_outline(&mut c, 20.0, 20.0, 160.0, 100.0, 28.0, 5.0, 0);
        assert_eq!(px(&c, 100, 60), 255, "centre empty");
        assert_eq!(px(&c, 100, 20), 0, "top edge ink");
        assert_eq!(px(&c, 100, 30), 255, "inside the band empty");
        let mut c = Canvas::new(200, 160);
        rounded_dashed_outline(&mut c, 20.0, 20.0, 160.0, 100.0, 28.0, 5.0, 0);
        let top: Vec<u8> = (20..180).map(|x| px(&c, x, 20)).collect();
        assert!(top.contains(&0), "some dash on the top edge");
        assert!(top.contains(&255), "some gap on the top edge");
        // Degenerate sizes draw nothing and do not panic.
        let mut c = Canvas::new(20, 20);
        rounded_fill(&mut c, 0.0, 0.0, -5.0, 10.0, 4.0, 0);
        rounded_outline(&mut c, 0.0, 0.0, 10.0, 0.0, 4.0, 5.0, 0);
        rounded_dashed_outline(&mut c, 0.0, 0.0, 0.0, 10.0, 4.0, 5.0, 0);
        rounded_fill(&mut c, f32::NAN, 0.0, 10.0, 10.0, 4.0, 0);
    }

    #[test]
    fn off_canvas_and_non_finite_do_not_panic() {
        let mut c = Canvas::new(10, 10);
        line(&mut c, (-500.0, -500.0), (900.0, 900.0), 3.0, 0);
        line(&mut c, (f32::NAN, 0.0), (5.0, 5.0), 3.0, 0);
        circle_fill(&mut c, f32::INFINITY, 0.0, 3.0, 0);
        polygon_fill(&mut c, &[(0.0, 0.0), (f32::NAN, 1.0), (3.0, 3.0)], 0);
        dashed(&mut c, &[(-5.0, 5.0), (50.0, 5.0)], 2.0, 0, 3.0, 3.0);
        circle_outline(&mut c, 5.0, 5.0, 1.0e9, 2.0, 0);
    }
}

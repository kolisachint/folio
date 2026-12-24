//! A small anti-aliased vector rasteriser for the pictures in `art`.
//!
//! Paths are written in SVG path language, so a drawing here is the same
//! text as in the prototype. Shapes are filled with the nonzero rule from
//! [`SUB`] scanlines per pixel row with exact coverage along x. A shape
//! costs its own area, clipped to the pen's box. Non-finite or empty input
//! draws nothing and never panics.

use folio_layout::Canvas;

use super::Rect;

/// A point.
pub type P = (f32, f32);

/// Scanlines per pixel row.
const SUB: i32 = 8;
/// Largest distance between a curve and its chords, in pixels.
const FLAT: f32 = 0.08;

/// An affine transform: `x' = a x + c y + e`, `y' = b x + d y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Mat {
    pub const ID: Mat = Mat {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub fn place(x: f32, y: f32, sx: f32, sy: f32) -> Mat {
        Mat {
            a: sx,
            d: sy,
            e: x,
            f: y,
            ..Mat::ID
        }
    }

    pub fn rotate(deg: f32) -> Mat {
        let (s, c) = deg.to_radians().sin_cos();
        Mat {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        }
    }

    /// `inner` applied first, then `self`.
    pub fn of(self, inner: Mat) -> Mat {
        let (o, i) = (self, inner);
        Mat {
            a: o.a * i.a + o.c * i.b,
            b: o.b * i.a + o.d * i.b,
            c: o.a * i.c + o.c * i.d,
            d: o.b * i.c + o.d * i.d,
            e: o.a * i.e + o.c * i.f + o.e,
            f: o.b * i.e + o.d * i.f + o.f,
        }
    }

    pub fn map(&self, p: P) -> P {
        (
            self.a * p.0 + self.c * p.1 + self.e,
            self.b * p.0 + self.d * p.1 + self.f,
        )
    }

    /// Size of one unit in pixels (the larger direction).
    fn scale(&self) -> f32 {
        (self.a.hypot(self.b)).max(self.c.hypot(self.d))
    }
}

#[derive(Debug, Clone, Copy)]
enum Cmd {
    Move(P),
    Line(P),
    Cubic(P, P, P),
    Close,
}

/// A path in user units.
#[derive(Debug, Clone, Default)]
pub struct Path {
    cmds: Vec<Cmd>,
}

/// Reads the numbers of an SVG path. Commas and spaces both separate.
struct Reader<'a> {
    s: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self
            .s
            .get(self.at)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b',')
        {
            self.at += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let b = *self.s.get(self.at)?;
        if b.is_ascii_alphabetic() {
            self.at += 1;
            Some(b)
        } else {
            None
        }
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.at;
        let mut dot = false;
        while let Some(&b) = self.s.get(self.at) {
            let ok = b.is_ascii_digit()
                || (b == b'-' && self.at == start)
                || (b == b'.' && !std::mem::replace(&mut dot, true));
            if !ok {
                break;
            }
            self.at += 1;
        }
        std::str::from_utf8(&self.s[start..self.at])
            .ok()?
            .parse()
            .ok()
    }

    fn point(&mut self) -> Option<P> {
        Some((self.number()?, self.number()?))
    }
}

impl Path {
    pub fn new() -> Path {
        Path::default()
    }

    /// Reads SVG path data (M L H V C Q T A Z, both cases). Reading stops
    /// at the first thing it does not know.
    pub fn svg(d: &str) -> Path {
        let mut p = Path::new();
        let mut r = Reader {
            s: d.as_bytes(),
            at: 0,
        };
        let (mut cur, mut start): (P, P) = ((0.0, 0.0), (0.0, 0.0));
        let mut ctrl: P = cur;
        let mut cmd = 0u8;
        loop {
            let first = match r.command() {
                Some(c) => {
                    cmd = c;
                    true
                }
                None => false,
            };
            let from = r.at;
            let rel = cmd.is_ascii_lowercase();
            let o = if rel { cur } else { (0.0, 0.0) };
            let add = |q: P| (q.0 + o.0, q.1 + o.1);
            let mut next_ctrl = None;
            match cmd.to_ascii_uppercase() {
                b'Z' => {
                    if !first {
                        break;
                    }
                    p.close();
                    cur = start;
                }
                b'M' => {
                    let Some(q) = r.point() else { break };
                    cur = add(q);
                    start = cur;
                    p.move_to(cur);
                    // More pairs after a move are lines.
                    cmd = if rel { b'l' } else { b'L' };
                }
                b'L' => {
                    let Some(q) = r.point() else { break };
                    cur = add(q);
                    p.line_to(cur);
                }
                b'H' => {
                    let Some(x) = r.number() else { break };
                    cur.0 = x + o.0;
                    p.line_to(cur);
                }
                b'V' => {
                    let Some(y) = r.number() else { break };
                    cur.1 = y + o.1;
                    p.line_to(cur);
                }
                b'C' => {
                    let (Some(a), Some(b), Some(q)) = (r.point(), r.point(), r.point()) else {
                        break;
                    };
                    p.cmds.push(Cmd::Cubic(add(a), add(b), add(q)));
                    cur = add(q);
                }
                b'Q' => {
                    let (Some(a), Some(q)) = (r.point(), r.point()) else {
                        break;
                    };
                    let (a, q) = (add(a), add(q));
                    p.quad(cur, a, q);
                    cur = q;
                    next_ctrl = Some(a);
                }
                b'T' => {
                    let Some(q) = r.point() else { break };
                    let (a, q) = ((2.0 * cur.0 - ctrl.0, 2.0 * cur.1 - ctrl.1), add(q));
                    p.quad(cur, a, q);
                    cur = q;
                    next_ctrl = Some(a);
                }
                b'A' => {
                    let (Some(rad), Some(_), Some(large), Some(sweep), Some(q)) =
                        (r.point(), r.number(), r.number(), r.number(), r.point())
                    else {
                        break;
                    };
                    let q = add(q);
                    p.arc(cur, rad, large != 0.0, sweep != 0.0, q);
                    cur = q;
                }
                _ => break,
            }
            ctrl = next_ctrl.unwrap_or(cur);
            if !first && r.at == from {
                break;
            }
        }
        p
    }

    pub fn move_to(&mut self, p: P) {
        self.cmds.push(Cmd::Move(p));
    }

    pub fn line_to(&mut self, p: P) {
        self.cmds.push(Cmd::Line(p));
    }

    pub fn close(&mut self) {
        self.cmds.push(Cmd::Close);
    }

    fn quad(&mut self, a: P, c: P, b: P) {
        let mid = |p: P| {
            (
                p.0 + (c.0 - p.0) * 2.0 / 3.0,
                p.1 + (c.1 - p.1) * 2.0 / 3.0,
            )
        };
        self.cmds.push(Cmd::Cubic(mid(a), mid(b), b));
    }

    /// An upright elliptic arc from `a` to `b`, as in SVG (rotation is not
    /// used by any drawing here).
    fn arc(&mut self, a: P, rad: P, large: bool, sweep: bool, b: P) {
        let (mut rx, mut ry) = (rad.0.abs(), rad.1.abs());
        if rx < 1e-6 || ry < 1e-6 || a == b {
            self.line_to(b);
            return;
        }
        let (mx, my) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
        let l = (mx / rx).powi(2) + (my / ry).powi(2);
        if l > 1.0 {
            rx *= l.sqrt();
            ry *= l.sqrt();
        }
        let num = (rx * ry).powi(2) - (rx * my).powi(2) - (ry * mx).powi(2);
        let den = (rx * my).powi(2) + (ry * mx).powi(2);
        let k = (num / den).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
        let (cx, cy) = (k * rx * my / ry, -k * ry * mx / rx);
        let t0 = ((my - cy) / ry).atan2((mx - cx) / rx);
        let mut dt = ((-my - cy) / ry).atan2((-mx - cx) / rx) - t0;
        let turn = std::f32::consts::TAU;
        if sweep && dt < 0.0 {
            dt += turn;
        } else if !sweep && dt > 0.0 {
            dt -= turn;
        }
        let centre = (cx + (a.0 + b.0) / 2.0, cy + (a.1 + b.1) / 2.0);
        self.arc_part(centre, (rx, ry), t0, dt);
    }

    /// Cubics along an ellipse from angle `t0` over `dt` radians.
    fn arc_part(&mut self, c: P, r: P, t0: f32, dt: f32) {
        let n = (dt.abs() / std::f32::consts::FRAC_PI_2 - 1e-3)
            .ceil()
            .max(1.0) as usize;
        let step = dt / n as f32;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        for i in 0..n {
            let (s0, c0) = (t0 + step * i as f32).sin_cos();
            let (s1, c1) = (t0 + step * (i + 1) as f32).sin_cos();
            let at = |x: f32, y: f32| (c.0 + r.0 * x, c.1 + r.1 * y);
            self.cmds.push(Cmd::Cubic(
                at(c0 - k * s0, s0 + k * c0),
                at(c1 + k * s1, s1 - k * c1),
                at(c1, s1),
            ));
        }
    }

    /// An ellipse, clockwise from three o'clock.
    pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Path {
        let mut p = Path::new();
        p.move_to((cx + rx, cy));
        p.arc_part((cx, cy), (rx, ry), 0.0, std::f32::consts::TAU);
        p.close();
        p
    }

    pub fn circle(cx: f32, cy: f32, r: f32) -> Path {
        Path::ellipse(cx, cy, r, r)
    }

    pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Path {
        Path::poly(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
    }

    /// A rectangle with round corners.
    pub fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
        use std::f32::consts::{FRAC_PI_2 as Q, PI};
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let mut p = Path::new();
        p.move_to((x + r, y));
        for (cx, cy, t) in [
            (x + w - r, y + r, -Q),
            (x + w - r, y + h - r, 0.0),
            (x + r, y + h - r, Q),
            (x + r, y + r, PI),
        ] {
            let (s, c) = t.sin_cos();
            p.line_to((cx + r * c, cy + r * s));
            p.arc_part((cx, cy), (r, r), t, Q);
        }
        p.close();
        p
    }

    /// A closed polygon.
    pub fn poly(pts: &[P]) -> Path {
        let mut p = Path::new();
        for (i, &q) in pts.iter().enumerate() {
            if i == 0 {
                p.move_to(q)
            } else {
                p.line_to(q)
            }
        }
        p.close();
        p
    }

    /// Polylines of the path, each with whether it is closed. `tol` is the
    /// allowed error in user units.
    fn flatten(&self, tol: f32) -> Vec<(Vec<P>, bool)> {
        let mut out: Vec<(Vec<P>, bool)> = Vec::new();
        let mut cur: Vec<P> = Vec::new();
        let mut done = |cur: &mut Vec<P>, closed: bool| {
            if cur.len() > 1 {
                out.push((std::mem::take(cur), closed));
            }
        };
        for cmd in &self.cmds {
            match *cmd {
                Cmd::Move(p) => {
                    done(&mut cur, false);
                    cur = vec![p];
                }
                Cmd::Line(p) => cur.push(p),
                Cmd::Cubic(a, b, q) => {
                    let Some(&p) = cur.last() else { continue };
                    let bend = |p: P, a: P, b: P| {
                        (p.0 - 2.0 * a.0 + b.0).hypot(p.1 - 2.0 * a.1 + b.1)
                    };
                    let dd = bend(p, a, b).max(bend(a, b, q));
                    let n = (0.75 * dd / tol.max(1e-6)).sqrt().ceil().clamp(1.0, 96.0) as usize;
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        let (k0, k1, k2, k3) =
                            (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        cur.push((
                            k0 * p.0 + k1 * a.0 + k2 * b.0 + k3 * q.0,
                            k0 * p.1 + k1 * a.1 + k2 * b.1 + k3 * q.1,
                        ));
                    }
                }
                Cmd::Close => {
                    let first = cur.first().copied();
                    done(&mut cur, true);
                    cur = first.into_iter().collect();
                }
            }
        }
        done(&mut cur, false);
        out
    }
}

/// How a stroke ends and turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ends {
    /// Flat ends, sharp corners (what SVG does when nothing is said).
    #[default]
    Sharp,
    /// Flat ends, round corners.
    RoundJoin,
    /// Round ends, sharp corners.
    RoundCap,
    /// Round ends and corners.
    Round,
}

struct Edge {
    /// First and one past the last scanline, counted in 1/SUB pixels.
    s0: i32,
    s1: i32,
    /// x on the first scanline, and the step to the next one.
    x: f32,
    dx: f32,
    wind: i32,
}

/// Draws in user units onto a canvas, inside a box of whole pixels.
pub struct Pen<'a> {
    pub canvas: &'a mut Canvas,
    pub mat: Mat,
    clip: (i32, i32, i32, i32),
    edges: Vec<Edge>,
    /// Change of coverage at each pixel of the row being painted, and a bit
    /// for each pixel where there is one.
    acc: Vec<f32>,
    marks: Vec<u64>,
    /// Draws every ink as its opposite.
    pub invert: bool,
}

impl<'a> Pen<'a> {
    /// A pen that can only touch `r`, with pixels as units and the origin
    /// at the canvas corner.
    pub fn new(canvas: &'a mut Canvas, r: Rect) -> Pen<'a> {
        let (w, h) = (canvas.width as i32, canvas.height as i32);
        let clip = (
            r.x.clamp(0, w),
            r.y.clamp(0, h),
            r.x.saturating_add(r.w.max(0)).clamp(0, w),
            r.y.saturating_add(r.h.max(0)).clamp(0, h),
        );
        Pen {
            canvas,
            mat: Mat::ID,
            clip,
            edges: Vec::new(),
            acc: Vec::new(),
            marks: Vec::new(),
            invert: false,
        }
    }

    /// The pen's unit box `uw` x `uh` stretched over `r`.
    pub fn fitted(canvas: &'a mut Canvas, r: Rect, uw: f32, uh: f32) -> Pen<'a> {
        let mut p = Pen::new(canvas, r);
        p.mat = Mat::place(r.x as f32, r.y as f32, r.w as f32 / uw, r.h as f32 / uh);
        p
    }

    /// Runs `f` with `m` inside the present transform.
    pub fn with(&mut self, m: Mat, f: impl FnOnce(&mut Self)) {
        let old = self.mat;
        self.mat = old.of(m);
        f(self);
        self.mat = old;
    }

    /// Fills SVG path data.
    pub fn d(&mut self, d: &str, ink: u8) {
        self.fill(&Path::svg(d), ink);
    }

    /// Strokes SVG path data.
    pub fn s(&mut self, d: &str, width: f32, ink: u8, ends: Ends) {
        self.stroke(&Path::svg(d), width, ink, ends, &[]);
    }

    pub fn fill(&mut self, path: &Path, ink: u8) {
        let m = self.mat;
        for (mut pts, _) in path.flatten(FLAT / m.scale().max(1e-6)) {
            pts.iter_mut().for_each(|p| *p = m.map(*p));
            self.add(&pts);
        }
        self.paint(ink);
    }

    /// Strokes a path. `dash` alternates drawn and empty lengths.
    pub fn stroke(&mut self, path: &Path, width: f32, ink: u8, ends: Ends, dash: &[f32]) {
        let hw = width / 2.0;
        if !(hw.is_finite() && hw > 0.0) {
            return;
        }
        let scale = self.mat.scale().max(1e-6);
        for (mut pts, closed) in path.flatten(FLAT / scale) {
            pts.dedup_by(|a, b| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-4);
            if closed && pts.len() > 1 && pts.first() != pts.last() {
                let (a, b) = (pts[0], pts[pts.len() - 1]);
                if (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-3 {
                    pts.pop();
                }
                pts.push(a);
            }
            if dash.is_empty() {
                self.band(&pts, closed, hw, ends, scale);
            } else {
                for piece in dashes(&pts, dash) {
                    self.band(&piece, false, hw, ends, scale);
                }
            }
        }
        self.paint(ink);
    }

    /// One band along a polyline (a closed one ends on its first point).
    fn band(&mut self, pts: &[P], closed: bool, hw: f32, ends: Ends, scale: f32) {
        // Each part: start, end, direction, length.
        let segs: Vec<(P, P, P, f32)> = pts
            .windows(2)
            .map(|w| {
                let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                let l = dx.hypot(dy).max(1e-9);
                (w[0], w[1], (dx / l, dy / l), l)
            })
            .collect();
        let round = matches!(ends, Ends::Round | Ends::RoundJoin);
        let n = segs.len();
        // The two edges of a run of parts that turn gently: one shape.
        let (mut left, mut right): (Vec<P>, Vec<P>) = (Vec::new(), Vec::new());
        for i in 0..n {
            let (a, p, d0, l0) = segs[i];
            if left.is_empty() {
                left.push((a.0 - d0.1 * hw, a.1 + d0.0 * hw));
                right.push((a.0 + d0.1 * hw, a.1 - d0.0 * hw));
            }
            let next = segs.get(i + 1).or(segs.first().filter(|_| closed));
            let turn = next.map(|&(_, _, d1, l1)| {
                let cross = d0.0 * d1.1 - d0.1 * d1.0;
                let dot = d0.0 * d1.0 + d0.1 * d1.1;
                // How far the inner edge is shortened by the turn.
                let trim = hw * cross.abs() / (1.0 + dot).max(1e-6);
                (d1, cross, dot, trim < 0.45 * l0.min(l1))
            });
            if let Some((d1, _, dot, true)) = turn {
                if dot > 0.97 && i + 1 < n {
                    let k = hw / (1.0 + dot);
                    let m = ((d0.1 + d1.1) * k, (d0.0 + d1.0) * k);
                    left.push((p.0 - m.0, p.1 + m.1));
                    right.push((p.0 + m.0, p.1 - m.1));
                    continue;
                }
            }
            left.push((p.0 - d0.1 * hw, p.1 + d0.0 * hw));
            right.push((p.0 + d0.1 * hw, p.1 - d0.0 * hw));
            left.extend(right.drain(..).rev());
            self.piece(&left);
            left.clear();
            let Some((d1, cross, dot, _)) = turn else {
                break;
            };
            if cross.abs() < 1e-5 && dot > 0.0 {
                continue;
            }
            if round && dot < 0.97 {
                self.dot(p, hw, scale);
                continue;
            }
            // The outer side of the turn.
            let k = if cross > 0.0 { hw } else { -hw };
            let a = (p.0 + d0.1 * k, p.1 - d0.0 * k);
            let b = (p.0 + d1.1 * k, p.1 - d1.0 * k);
            // Sharp up to SVG's limit of 4, else cut off.
            let half = ((1.0 + dot) / 2.0).max(0.0).sqrt();
            if half > 0.25 {
                let (mx, my) = (d0.1 + d1.1, -(d0.0 + d1.0));
                let l = mx.hypot(my).max(1e-9);
                let t = k / half / l;
                self.piece(&[p, a, (p.0 + mx * t, p.1 + my * t), b]);
            } else {
                self.piece(&[p, a, b]);
            }
        }
        if !closed && matches!(ends, Ends::Round | Ends::RoundCap) {
            if let (Some(&a), Some(&b)) = (pts.first(), pts.last()) {
                self.dot(a, hw, scale);
                self.dot(b, hw, scale);
            }
        }
    }

    /// A full circle as a polygon, part of a stroke.
    fn dot(&mut self, p: P, r: f32, scale: f32) {
        let n = ((r * scale).sqrt() * 8.0).ceil().clamp(8.0, 96.0) as usize;
        let pts: Vec<P> = (0..n)
            .map(|i| {
                let (s, c) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
                (p.0 + r * c, p.1 + r * s)
            })
            .collect();
        self.piece(&pts);
    }

    /// One piece of a stroke, turned the same way round as all
    /// others so that overlaps add up.
    fn piece(&mut self, pts: &[P]) {
        let mut q: Vec<P> = pts.iter().map(|p| self.mat.map(*p)).collect();
        let area: f32 = (0..q.len())
            .map(|i| {
                let (a, b) = (q[i], q[(i + 1) % q.len()]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum();
        if area < 0.0 {
            q.reverse();
        }
        self.add(&q);
    }

    /// Adds a closed polygon in pixels to the shape being built.
    fn add(&mut self, pts: &[P]) {
        if !pts.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
            return;
        }
        let (top, bottom) = (self.clip.1 * SUB, self.clip.3 * SUB);
        let row = |y: f32| (y * SUB as f32 - 0.5).ceil().clamp(-1e8, 1e8) as i32;
        for i in 0..pts.len() {
            let (p, q) = (pts[i], pts[(i + 1) % pts.len()]);
            let (a, b, wind) = if p.1 < q.1 { (p, q, 1) } else { (q, p, -1) };
            let (s0, s1) = (row(a.1).max(top), row(b.1).min(bottom));
            if s0 >= s1 {
                continue;
            }
            let k = (b.0 - a.0) / (b.1 - a.1);
            self.edges.push(Edge {
                s0,
                s1,
                x: a.0 + ((s0 as f32 + 0.5) / SUB as f32 - a.1) * k,
                dx: k / SUB as f32,
                wind,
            });
        }
    }

    /// Paints the shape built so far and forgets it.
    fn paint(&mut self, ink: u8) {
        let ink = if self.invert { 255 - ink } else { ink };
        let (cx0, _, cx1, _) = self.clip;
        let mut edges = std::mem::take(&mut self.edges);
        if edges.is_empty() || cx1 <= cx0 {
            edges.clear();
            self.edges = edges;
            return;
        }
        edges.sort_unstable_by_key(|e| e.s0);
        let last = edges.iter().map(|e| e.s1).max().unwrap_or(0);
        let width = (cx1 - cx0) as usize;
        self.acc.clear();
        self.acc.resize(width + 2, 0.0);
        self.marks.clear();
        self.marks.resize(width / 64 + 1, 0);
        let (lo, hi) = (cx0 as f32, cx1 as f32);
        let mut live: Vec<(f32, usize)> = Vec::new();
        let mut next = 0;
        let mut s = edges[0].s0;
        let part = 1.0 / SUB as f32;
        while s < last {
            let row = s.div_euclid(SUB);
            let row_end = (row + 1) * SUB;
            while s < row_end {
                live.retain(|&(_, e)| edges[e].s1 > s);
                while next < edges.len() && edges[next].s0 <= s {
                    if edges[next].s1 > s {
                        live.push((0.0, next));
                    }
                    next += 1;
                }
                for l in &mut live {
                    let e = &edges[l.1];
                    l.0 = e.x + (s - e.s0) as f32 * e.dx;
                }
                // Nearly sorted already: insertion sort.
                for i in 1..live.len() {
                    let mut j = i;
                    while j > 0 && live[j - 1].0 > live[j].0 {
                        live.swap(j - 1, j);
                        j -= 1;
                    }
                }
                let mut wind = 0;
                let mut start = 0.0;
                for &(x, e) in &live {
                    let was = wind;
                    wind += edges[e].wind;
                    if was == 0 && wind != 0 {
                        start = x;
                    } else if was != 0 && wind == 0 {
                        let (a, b) = (start.clamp(lo, hi) - lo, x.clamp(lo, hi) - lo);
                        if b > a {
                            let (ia, ib) = (a as usize, b as usize);
                            let (fa, fb) = (a - ia as f32, b - ib as f32);
                            self.acc[ia] += (1.0 - fa) * part;
                            self.acc[ia + 1] += fa * part;
                            self.acc[ib] -= (1.0 - fb) * part;
                            self.acc[ib + 1] -= fb * part;
                            for i in [ia, ia + 1, ib, ib + 1] {
                                if i < width {
                                    self.marks[i / 64] |= 1 << (i % 64);
                                }
                            }
                        }
                    }
                }
                s += 1;
            }
            let base = row as usize * self.canvas.width as usize + cx0 as usize;
            let line = &mut self.canvas.pixels[base..base + width];
            let (mut cov, mut at) = (0.0f32, 0usize);
            for (word, bits) in self.marks.iter_mut().enumerate() {
                let mut bits = std::mem::take(bits);
                while bits != 0 {
                    let i = word * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    // Between two marks the coverage does not change.
                    blend(&mut line[at..i], cov, ink);
                    cov += std::mem::take(&mut self.acc[i]);
                    at = i;
                }
            }
            blend(&mut line[at..], cov, ink);
            self.acc[width] = 0.0;
            self.acc[width + 1] = 0.0;
            if live.is_empty() && next < edges.len() {
                s = s.max(edges[next].s0);
            }
        }
        edges.clear();
        self.edges = edges;
    }
}

/// Lays `ink` over a run of pixels with one coverage.
fn blend(run: &mut [u8], cov: f32, ink: u8) {
    if cov > 0.998 {
        run.fill(ink);
    } else if cov > 0.002 {
        for p in run {
            let v = *p as f32;
            *p = (v + (ink as f32 - v) * cov + 0.5) as u8;
        }
    }
}

/// Cuts a polyline into the drawn parts of a dash pattern.
fn dashes(pts: &[P], pattern: &[f32]) -> Vec<Vec<P>> {
    let sum: f32 = pattern.iter().sum();
    if !(sum.is_finite() && sum > 0.01) || pattern.iter().any(|v| *v < 0.0) {
        return vec![pts.to_vec()];
    }
    let mut out = Vec::new();
    let (mut k, mut left) = (0usize, pattern[0]);
    let mut cur: Vec<P> = pts.first().copied().into_iter().collect();
    for w in pts.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        let mut rem = (b.0 - a.0).hypot(b.1 - a.1);
        while rem > left {
            let t = left / rem;
            a = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            rem -= left;
            if k % 2 == 0 {
                cur.push(a);
                out.push(std::mem::take(&mut cur));
            }
            k += 1;
            left = pattern[k % pattern.len()];
            if k % 2 == 0 {
                cur = vec![a];
            }
        }
        left -= rem;
        if k % 2 == 0 {
            cur.push(b);
        }
    }
    if k % 2 == 0 && cur.len() > 1 {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(w: u32, h: u32) -> (Canvas, Rect) {
        (Canvas::new(w, h), Rect::new(0, 0, w as i32, h as i32))
    }

    fn ink(c: &Canvas) -> f32 {
        c.pixels
            .iter()
            .map(|&p| (255 - p) as f32 / 255.0)
            .sum::<f32>()
    }

    #[test]
    fn areas_are_right() {
        let (mut c, r) = page(100, 100);
        let mut p = Pen::new(&mut c, r);
        p.fill(&Path::circle(50.0, 50.0, 30.0), 0);
        let want = std::f32::consts::PI * 900.0;
        assert!((ink(&c) - want).abs() < 8.0, "{} {want}", ink(&c));

        let (mut c, r) = page(100, 100);
        Pen::new(&mut c, r).fill(&Path::rect(10.25, 10.0, 20.5, 10.5), 0);
        assert!((ink(&c) - 20.5 * 10.5).abs() < 1.0);
    }

    #[test]
    fn a_stroke_is_one_shape_without_holes_or_doubling() {
        // A ring, a sharp corner and a crossing: ink is the union.
        let (mut c, r) = page(120, 120);
        Pen::new(&mut c, r).stroke(
            &Path::circle(60.0, 60.0, 40.0),
            10.0,
            0,
            Ends::Sharp,
            &[],
        );
        let want = std::f32::consts::PI * (45.0f32.powi(2) - 35.0f32.powi(2));
        assert!((ink(&c) - want).abs() < 12.0, "{} {want}", ink(&c));

        let (mut c, r) = page(60, 60);
        Pen::new(&mut c, r).s("M10 10H50V50H10Z", 4.0, 0, Ends::Sharp);
        assert!((ink(&c) - (44.0 * 44.0 - 36.0 * 36.0)).abs() < 1.0);
        assert_eq!(c.pixels[8 * 60 + 8], 0, "the corner is square");

        let (mut c, r) = page(60, 60);
        Pen::new(&mut c, r).s("M10 30H50M30 10V50", 4.0, 0, Ends::Sharp);
        assert!((ink(&c) - (160.0 * 2.0 - 16.0)).abs() < 1.0);
    }

    #[test]
    fn svg_paths_read_like_a_browser() {
        // Relative moves, repeated commands, smooth curves and arcs.
        let (mut c, r) = page(80, 80);
        Pen::new(&mut c, r).d("M10 10h20v20h-20zm30 0 20 0 0 20-20 0z", 0);
        assert!((ink(&c) - 800.0).abs() < 1.0);
        let (mut c, r) = page(80, 80);
        Pen::new(&mut c, r).d("M10 40A30 30 0 0 1 70 40Z", 0);
        let want = std::f32::consts::PI * 450.0;
        assert!((ink(&c) - want).abs() < 6.0, "{}", ink(&c));
        assert!(c.pixels[60 * 80 + 40] == 255, "the upper half only");
        // Junk ends the path, never a panic or a loop.
        for s in ["", "M", "M1", "Q1 2", "M1 1 L", "M1 1zz9", "X 4", "M1 1Lé"] {
            Path::svg(s);
        }
    }

    #[test]
    fn dashes_and_clipping() {
        let (mut c, r) = page(100, 10);
        Pen::new(&mut c, r).stroke(
            &Path::svg("M0 5H100"),
            2.0,
            0,
            Ends::Sharp,
            &[10.0, 10.0],
        );
        assert!((ink(&c) - 100.0).abs() < 1.0);
        // Only inside the pen's box, whatever the shape does.
        let (mut c, _) = page(100, 100);
        let mut p = Pen::new(&mut c, Rect::new(20, 20, 10, 10));
        p.fill(&Path::rect(-1e6, -1e6, 2e6, 2e6), 0);
        p.fill(&Path::circle(f32::NAN, 5.0, 3.0), 0);
        assert_eq!(ink(&c), 100.0);
        let mut p = Pen::new(&mut c, Rect::new(-50, 90, 400, 400));
        p.fill(&Path::rect(0.0, 95.0, 500.0, 500.0), 0);
        assert_eq!(ink(&c), 600.0);
    }
}

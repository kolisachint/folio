//! Outlines from SVG path data, filled or stroked with anti-aliasing.
//!
//! The prototype defines every icon and drawing as SVG paths, so the kit
//! takes the same strings: `Path::parse(d, At::scale(44.0 / 24.0).then(x, y))`
//! flattens the curves at the size they are drawn at, and [`fill`] and
//! [`stroke`] put them on a canvas. Filling is non-zero winding, as in SVG.

use folio_layout::Canvas;

pub type Pt = (f32, f32);

/// Where path units land on the canvas: `x * sx + dx`, `y * sy + dy`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct At {
    pub sx: f32,
    pub sy: f32,
    pub dx: f32,
    pub dy: f32,
}

impl At {
    pub const ONE: At = At {
        sx: 1.0,
        sy: 1.0,
        dx: 0.0,
        dy: 0.0,
    };
    /// Scaled by `s`, then moved to `(dx, dy)`.
    pub fn new(s: f32, dx: f32, dy: f32) -> At {
        At {
            sx: s,
            sy: s,
            dx,
            dy,
        }
    }
    fn map(&self, p: Pt) -> Pt {
        (p.0 * self.sx + self.dx, p.1 * self.sy + self.dy)
    }
}

/// Flattened outlines in canvas pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Path {
    /// Points of each part, and whether it ends where it began.
    parts: Vec<(Vec<Pt>, bool)>,
}

/// How an outline is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    /// Canvas pixels.
    pub width: f32,
    /// Round ends and corners; else square ends and sharp corners.
    pub round: bool,
    /// Pixels on and off.
    pub dash: Option<(f32, f32)>,
}

impl Stroke {
    pub fn round(width: f32) -> Stroke {
        Stroke {
            width,
            round: true,
            dash: None,
        }
    }
    pub fn sharp(width: f32) -> Stroke {
        Stroke {
            width,
            round: false,
            dash: None,
        }
    }
    pub fn dashed(width: f32, on: f32, off: f32) -> Stroke {
        Stroke {
            width,
            round: false,
            dash: Some((on, off)),
        }
    }
}

// --------------------------------------------------------------- parsing

struct Scan<'a> {
    s: &'a [u8],
    i: usize,
}

impl Scan<'_> {
    fn skip(&mut self) {
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        c.is_ascii_alphabetic().then(|| {
            self.i += 1;
            c
        })
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let (from, s) = (self.i, self.s);
        let digits = |mut i: usize| {
            while s.get(i).is_some_and(|c| c.is_ascii_digit()) {
                i += 1;
            }
            i
        };
        let mut i = from + usize::from(matches!(s.get(from), Some(b'-' | b'+')));
        i = digits(i);
        if s.get(i) == Some(&b'.') {
            i = digits(i + 1);
        }
        if matches!(s.get(i), Some(b'e' | b'E')) {
            let j = i + 1 + usize::from(matches!(s.get(i + 1), Some(b'-' | b'+')));
            if s.get(j).is_some_and(|c| c.is_ascii_digit()) {
                i = digits(j);
            }
        }
        let v = std::str::from_utf8(&s[from..i]).ok()?.parse().ok()?;
        self.i = i;
        Some(v)
    }
    /// An arc flag: one digit, which may touch the next number.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.s.get(self.i)?;
        self.i += 1;
        Some(c == b'1')
    }
}

impl Path {
    pub fn new() -> Path {
        Path::default()
    }

    /// Reads SVG path data (M L H V C S Q T A Z, absolute and relative).
    /// Reading stops quietly at anything else.
    pub fn parse(d: &str, at: At) -> Path {
        let mut out = Path::new();
        out.add(d, at);
        out
    }

    /// Adds more path data to this path.
    pub fn add(&mut self, d: &str, at: At) {
        let mut s = Scan {
            s: d.as_bytes(),
            i: 0,
        };
        let mut pts: Vec<Pt> = Vec::new();
        let (mut cur, mut start): (Pt, Pt) = ((0.0, 0.0), (0.0, 0.0));
        let mut cmd = b'M';
        // The last control point, for S (cubic) and T (quadratic).
        let (mut ctrl3, mut ctrl2): (Option<Pt>, Option<Pt>) = (None, None);
        loop {
            match s.command() {
                Some(c) => cmd = c,
                // Numbers without a letter repeat the command.
                None if s.i >= s.s.len() || matches!(cmd, b'Z' | b'z') => break,
                None if cmd == b'M' => cmd = b'L',
                None if cmd == b'm' => cmd = b'l',
                None => {}
            }
            let base = if cmd.is_ascii_lowercase() {
                cur
            } else {
                (0.0, 0.0)
            };
            let up = cmd.to_ascii_uppercase();
            if up == b'Z' {
                self.end_part(&mut pts, true);
                cur = start;
                (ctrl3, ctrl2) = (None, None);
                continue;
            }
            let mut pt = |s: &mut Scan| Some((base.0 + s.number()?, base.1 + s.number()?));
            if up == b'M' {
                let Some(p) = pt(&mut s) else { break };
                self.end_part(&mut pts, false);
                pts.push(at.map(p));
                (cur, start) = (p, p);
                (ctrl3, ctrl2) = (None, None);
                continue;
            }
            if pts.is_empty() {
                pts.push(at.map(cur));
            }
            let (mut c3, mut c2) = (None, None);
            let to = match up {
                b'L' => pt(&mut s),
                b'H' => s.number().map(|x| (base.0 + x, cur.1)),
                b'V' => s.number().map(|y| (cur.0, base.1 + y)),
                b'C' | b'S' => (|| {
                    let a = if up == b'C' {
                        pt(&mut s)?
                    } else {
                        ctrl3.map_or(cur, |c: Pt| (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1))
                    };
                    let (b, p) = (pt(&mut s)?, pt(&mut s)?);
                    cubic(&mut pts, at.map(cur), at.map(a), at.map(b), at.map(p));
                    c3 = Some(b);
                    Some(p)
                })(),
                b'Q' | b'T' => (|| {
                    let a = if up == b'Q' {
                        pt(&mut s)?
                    } else {
                        ctrl2.map_or(cur, |c: Pt| (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1))
                    };
                    let p = pt(&mut s)?;
                    let part = |o: Pt| {
                        (
                            o.0 + (a.0 - o.0) * 2.0 / 3.0,
                            o.1 + (a.1 - o.1) * 2.0 / 3.0,
                        )
                    };
                    let (m, n) = (part(cur), part(p));
                    cubic(&mut pts, at.map(cur), at.map(m), at.map(n), at.map(p));
                    c2 = Some(a);
                    Some(p)
                })(),
                b'A' => (|| {
                    let (rx, ry, rot) = (s.number()?, s.number()?, s.number()?);
                    let (large, sweep) = (s.flag()?, s.flag()?);
                    let p = pt(&mut s)?;
                    arc(&mut pts, cur, (rx, ry), rot, large, sweep, p, at);
                    Some(p)
                })(),
                _ => None,
            };
            let Some(p) = to else { break };
            if matches!(up, b'L' | b'H' | b'V') {
                pts.push(at.map(p));
            }
            cur = p;
            (ctrl3, ctrl2) = (c3, c2);
        }
        self.end_part(&mut pts, false);
    }

    fn end_part(&mut self, pts: &mut Vec<Pt>, closed: bool) {
        let pts = std::mem::take(pts);
        if !pts.is_empty() && pts.iter().all(|p| p.0.is_finite() && p.1.is_finite()) {
            self.parts.push((pts, closed));
        }
    }

    /// A part through these points (canvas pixels).
    pub fn poly(points: &[Pt], closed: bool) -> Path {
        let mut out = Path::new();
        out.end_part(&mut points.to_vec(), closed);
        out
    }

    pub fn line(a: Pt, b: Pt) -> Path {
        Path::poly(&[a, b], false)
    }

    pub fn circle(cx: f32, cy: f32, r: f32) -> Path {
        Path::poly(&disc((cx, cy), r), true)
    }

    /// A rectangle with corners of radius `r`.
    pub fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
        let r = r.clamp(0.0, w.min(h).max(0.0) / 2.0);
        if r < 0.05 {
            return Path::poly(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], true);
        }
        let n = arc_steps(r) / 4 + 1;
        let mut pts = Vec::with_capacity(4 * (n + 1));
        for (cx, cy, from) in [
            (x + w - r, y + r, -90.0f32),
            (x + w - r, y + h - r, 0.0),
            (x + r, y + h - r, 90.0),
            (x + r, y + r, 180.0),
        ] {
            for i in 0..=n {
                let a = (from + 90.0 * i as f32 / n as f32).to_radians();
                pts.push((cx + r * a.cos(), cy + r * a.sin()));
            }
        }
        Path::poly(&pts, true)
    }

    /// Adds the parts of another path.
    pub fn join(&mut self, other: Path) {
        self.parts.extend(other.parts);
    }

    /// Smallest box around the points: x0, y0, x1, y1.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        let mut it = self.parts.iter().flat_map(|(p, _)| p.iter());
        let &(x, y) = it.next()?;
        Some(it.fold((x, y, x, y), |b, p| {
            (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1))
        }))
    }
}

fn arc_steps(r: f32) -> usize {
    // Under a tenth of a pixel from the true circle.
    ((r.max(0.5)).sqrt() * 7.0).ceil().clamp(8.0, 256.0) as usize
}

fn disc(c: Pt, r: f32) -> Vec<Pt> {
    let n = arc_steps(r);
    (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        })
        .collect()
}

fn cubic(out: &mut Vec<Pt>, a: Pt, b: Pt, c: Pt, d: Pt) {
    let len = |p: Pt, q: Pt| (p.0 - q.0).hypot(p.1 - q.1);
    let n = ((len(a, b) + len(b, c) + len(c, d)).sqrt() * 1.5)
        .ceil()
        .clamp(4.0, 200.0) as usize;
    for i in 1..=n {
        let t = i as f32 / n as f32;
        let u = 1.0 - t;
        let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push((
            k0 * a.0 + k1 * b.0 + k2 * c.0 + k3 * d.0,
            k0 * a.1 + k1 * b.1 + k2 * c.1 + k3 * d.1,
        ));
    }
}

/// An SVG arc (end points to centre, SVG 1.1 appendix F.6).
#[allow(clippy::too_many_arguments)]
fn arc(out: &mut Vec<Pt>, a: Pt, r: Pt, rot: f32, large: bool, sweep: bool, b: Pt, at: At) {
    let (mut rx, mut ry) = (r.0.abs(), r.1.abs());
    if rx < 1e-6 || ry < 1e-6 || a == b {
        out.push(at.map(b));
        return;
    }
    let (sin, cos) = rot.to_radians().sin_cos();
    let (hx, hy) = ((a.0 - b.0) / 2.0, (a.1 - b.1) / 2.0);
    let (x1, y1) = (cos * hx + sin * hy, cos * hy - sin * hx);
    let l = (x1 / rx).powi(2) + (y1 / ry).powi(2);
    if l > 1.0 {
        rx *= l.sqrt();
        ry *= l.sqrt();
    }
    let den = (rx * y1).powi(2) + (ry * x1).powi(2);
    let mut k = (((rx * ry).powi(2) - den).max(0.0) / den.max(1e-12)).sqrt();
    if large == sweep {
        k = -k;
    }
    let (cx1, cy1) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let cx = cos * cx1 - sin * cy1 + (a.0 + b.0) / 2.0;
    let cy = sin * cx1 + cos * cy1 + (a.1 + b.1) / 2.0;
    let from = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let to = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
    let mut d = to - from;
    if sweep && d < 0.0 {
        d += std::f32::consts::TAU;
    } else if !sweep && d > 0.0 {
        d -= std::f32::consts::TAU;
    }
    let n = (arc_steps(rx.max(ry) * at.sx.max(at.sy)) as f32 * d.abs() / std::f32::consts::TAU)
        .ceil()
        .max(2.0) as usize;
    for i in 1..n {
        let t = from + d * i as f32 / n as f32;
        let (x, y) = (rx * t.cos(), ry * t.sin());
        out.push(at.map((cos * x - sin * y + cx, sin * x + cos * y + cy)));
    }
    out.push(at.map(b));
}

// --------------------------------------------------------------- filling

/// Rows sampled in each pixel. Across, the cover is exact.
const ROWS: i32 = 5;

/// Fills the path (non-zero winding) with `ink`.
pub fn fill(c: &mut Canvas, path: &Path, ink: u8) {
    let edges = edges_of(path.parts.iter().map(|(p, _)| p.as_slice()));
    fill_edges(c, &edges, ink);
}

/// Draws the outline of the path.
pub fn stroke(c: &mut Canvas, path: &Path, s: Stroke, ink: u8) {
    let r = s.width / 2.0;
    if r <= 0.0 {
        return;
    }
    // One shape per piece, all wound the same way: where they overlap the
    // winding only grows, so the whole stroke fills as one.
    let mut shapes: Vec<Vec<Pt>> = Vec::new();
    let mut cut = Path::new();
    let path = match s.dash {
        Some((on, off)) => {
            for (pts, closed) in &path.parts {
                dash(&mut cut, pts, *closed, on, off);
            }
            &cut
        }
        None => path,
    };
    for (pts, closed) in &path.parts {
        let mut p: Vec<Pt> = pts.clone();
        p.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 1e-3);
        if *closed && p.len() > 1 {
            let (a, z) = (p[0], p[p.len() - 1]);
            if (a.0 - z.0).hypot(a.1 - z.1) >= 1e-3 {
                p.push(a);
            }
        }
        if p.len() < 2 {
            if s.round {
                shapes.push(disc(p[0], r));
            }
            continue;
        }
        for w in p.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            let (nx, ny) = (-(b.1 - a.1) / len * r, (b.0 - a.0) / len * r);
            shapes.push(vec![
                (a.0 - nx, a.1 - ny),
                (b.0 - nx, b.1 - ny),
                (b.0 + nx, b.1 + ny),
                (a.0 + nx, a.1 + ny),
            ]);
        }
        let n = p.len();
        let joints = (1..n - 1).map(|i| (p[i - 1], p[i], p[i + 1]));
        let last = closed.then(|| (p[n - 2], p[0], p[1]));
        for (a, b, d) in joints.chain(last) {
            if s.round {
                // Nearly straight joints need no disc.
                let turn = turn_of(a, b, d);
                if turn.abs() > 0.02 {
                    shapes.push(disc(b, r));
                }
            } else {
                miter(&mut shapes, a, b, d, r);
            }
        }
        if s.round && !closed {
            shapes.push(disc(p[0], r));
            shapes.push(disc(p[n - 1], r));
        }
    }
    let edges = edges_of(shapes.iter().map(|p| p.as_slice()));
    fill_edges(c, &edges, ink);
}

fn turn_of(a: Pt, b: Pt, d: Pt) -> f32 {
    let (u, v) = ((b.0 - a.0, b.1 - a.1), (d.0 - b.0, d.1 - b.1));
    (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1)
}

/// The sharp corner at `b`, up to four half widths long.
fn miter(out: &mut Vec<Vec<Pt>>, a: Pt, b: Pt, d: Pt, r: f32) {
    let turn = turn_of(a, b, d);
    if turn.abs() < 1e-3 {
        return;
    }
    let side = -turn.signum();
    let normal = |p: Pt, q: Pt| {
        let l = (q.0 - p.0).hypot(q.1 - p.1).max(1e-6);
        (-(q.1 - p.1) / l * side * r, (q.0 - p.0) / l * side * r)
    };
    let (n1, n2) = (normal(a, b), normal(b, d));
    let (p, q) = ((b.0 + n1.0, b.1 + n1.1), (b.0 + n2.0, b.1 + n2.1));
    let half = (turn / 2.0).cos();
    let mut shape = vec![b, p];
    if half > 0.25 {
        let (mx, my) = ((n1.0 + n2.0) / 2.0, (n1.1 + n2.1) / 2.0);
        let k = 1.0 / (half * half);
        shape.push((b.0 + mx * k, b.1 + my * k));
    }
    shape.push(q);
    // Same winding as the segments.
    let area: f32 = (0..shape.len())
        .map(|i| {
            let (s, t) = (shape[i], shape[(i + 1) % shape.len()]);
            s.0 * t.1 - t.0 * s.1
        })
        .sum();
    if area < 0.0 {
        shape.reverse();
    }
    out.push(shape);
}

fn dash(out: &mut Path, pts: &[Pt], closed: bool, on: f32, off: f32) {
    if on <= 0.0 || off <= 0.0 {
        out.parts.push((pts.to_vec(), closed));
        return;
    }
    let mut p = pts.to_vec();
    if closed {
        p.push(pts[0]);
    }
    let (mut left, mut drawing) = (on, true);
    let mut cur = vec![p[0]];
    for w in p.windows(2) {
        let (mut a, b) = (w[0], w[1]);
        loop {
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            if len <= left {
                left -= len;
                if drawing {
                    cur.push(b);
                }
                break;
            }
            let t = left / len;
            a = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            if drawing {
                cur.push(a);
                out.parts.push((std::mem::take(&mut cur), false));
            } else {
                cur = vec![a];
            }
            drawing = !drawing;
            left = if drawing { on } else { off };
        }
    }
    if drawing && cur.len() > 1 {
        out.parts.push((cur, false));
    }
}

struct Edge {
    y0: f32,
    y1: f32,
    x0: f32,
    slope: f32,
    dir: i32,
}

fn edges_of<'a>(shapes: impl Iterator<Item = &'a [Pt]>) -> Vec<Edge> {
    let mut out = Vec::new();
    for p in shapes {
        for i in 0..p.len() {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            if a.1 == b.1 {
                continue;
            }
            let (t, u, dir) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
            out.push(Edge {
                y0: t.1,
                y1: u.1,
                x0: t.0,
                slope: (u.0 - t.0) / (u.1 - t.1),
                dir,
            });
        }
    }
    out.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    out
}

fn fill_edges(c: &mut Canvas, edges: &[Edge], ink: u8) {
    let (w, h) = (c.width as usize, c.height as i32);
    let Some(top) = edges.first().map(|e| e.y0) else {
        return;
    };
    let bottom = edges.iter().fold(top, |m, e| m.max(e.y1));
    let from = (top.floor().max(0.0)) as i32;
    let to = (bottom.ceil().min(h as f32)) as i32;
    let mut live: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut cover = vec![0.0f32; w + 1];
    let mut cross: Vec<(f32, i32)> = Vec::new();
    for y in from..to {
        let (mut lo, mut hi) = (w, 0usize);
        while next < edges.len() && edges[next].y0 < (y + 1) as f32 {
            live.push(next);
            next += 1;
        }
        live.retain(|&i| edges[i].y1 > y as f32);
        for k in 0..ROWS {
            let sy = y as f32 + (k as f32 + 0.5) / ROWS as f32;
            cross.clear();
            for &i in &live {
                let e = &edges[i];
                if e.y0 <= sy && sy < e.y1 {
                    cross.push((e.x0 + (sy - e.y0) * e.slope, e.dir));
                }
            }
            cross.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            let mut from_x = 0.0;
            for &(x, dir) in &cross {
                let before = wind;
                wind += dir;
                if before == 0 {
                    from_x = x;
                } else if wind == 0 {
                    span(&mut cover, w, from_x, x, &mut lo, &mut hi);
                }
            }
        }
        if lo >= hi {
            continue;
        }
        let row = &mut c.pixels[y as usize * w..(y as usize + 1) * w];
        for (p, a) in row[lo..hi].iter_mut().zip(&mut cover[lo..hi]) {
            let k = (*a / ROWS as f32).min(1.0);
            *a = 0.0;
            *p = (f32::from(*p) + (f32::from(ink) - f32::from(*p)) * k).round() as u8;
        }
    }
}

/// Adds one sample row of cover from `x0` to `x1`.
fn span(cover: &mut [f32], w: usize, x0: f32, x1: f32, lo: &mut usize, hi: &mut usize) {
    let (x0, x1) = (x0.clamp(0.0, w as f32), x1.clamp(0.0, w as f32));
    if x1 <= x0 {
        return;
    }
    let (a, b) = (x0 as usize, x1 as usize);
    *lo = (*lo).min(a);
    *hi = (*hi).max((b + 1).min(w));
    if a == b {
        cover[a] += x1 - x0;
        return;
    }
    cover[a] += (a + 1) as f32 - x0;
    for v in &mut cover[a + 1..b] {
        *v += 1.0;
    }
    cover[b] += x1 - b as f32;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Black in the canvas, in whole pixels.
    fn ink(c: &Canvas) -> f32 {
        c.pixels.iter().map(|&p| 1.0 - f32::from(p) / 255.0).sum()
    }

    #[test]
    fn areas_are_right() {
        let mut c = Canvas::new(100, 100);
        fill(&mut c, &Path::circle(50.0, 50.0, 30.0), 0);
        assert!((ink(&c) - 2827.4).abs() < 12.0, "{}", ink(&c));
        let mut c = Canvas::new(100, 100);
        let p = Path::parse("M10 10h40.5v20h-40.5z", At::ONE);
        fill(&mut c, &p, 0);
        assert!((ink(&c) - 810.0).abs() < 1.0, "{}", ink(&c));
        // A frame 4 px wide with sharp corners.
        let mut c = Canvas::new(100, 100);
        stroke(&mut c, &p, Stroke::sharp(4.0), 0);
        assert!((ink(&c) - 484.0).abs() < 3.0, "{}", ink(&c));
    }

    #[test]
    fn overlapping_strokes_are_one_shape() {
        // Down and back over the same line is still one line.
        let mut c = Canvas::new(60, 60);
        let p = Path::parse("M10 30H50H10", At::ONE);
        stroke(&mut c, &p, Stroke::sharp(6.0), 0);
        assert!((ink(&c) - 240.0).abs() < 2.0, "{}", ink(&c));
    }

    #[test]
    fn a_hole_stays_open() {
        let mut c = Canvas::new(60, 60);
        let p = Path::parse("M10 10H50V50H10ZM20 20V40H40V20Z", At::ONE);
        fill(&mut c, &p, 0);
        assert_eq!(c.pixels[30 * 60 + 30], 255);
        assert_eq!(c.pixels[15 * 60 + 15], 0);
    }

    #[test]
    fn arcs_meet_their_end_points() {
        // Two half circles, written compactly.
        let p = Path::parse("M20 50a30 30 0 0160 0A30 30 0 0 1 20 50Z", At::ONE);
        let (x0, y0, x1, y1) = p.bounds().unwrap();
        assert!((x0 - 20.0).abs() < 0.1 && (x1 - 80.0).abs() < 0.1);
        assert!((y0 - 20.0).abs() < 0.2 && (y1 - 80.0).abs() < 0.2);
    }

    #[test]
    fn dashes_cover_their_share() {
        let mut c = Canvas::new(220, 20);
        let p = Path::line((10.0, 10.0), (210.0, 10.0));
        stroke(&mut c, &p, Stroke::dashed(4.0, 12.0, 8.0), 0);
        assert!((ink(&c) - 480.0).abs() < 4.0, "{}", ink(&c));
    }

    #[test]
    fn bad_data_and_off_canvas_shapes_are_harmless() {
        for d in ["", "M", "M1", "L5 5", "M0 0 X 3", "M0 0A1 1 0 0", "Z", "M1 1e"] {
            let mut c = Canvas::new(10, 10);
            fill(&mut c, &Path::parse(d, At::ONE), 0);
        }
        let mut c = Canvas::new(10, 10);
        stroke(
            &mut c,
            &Path::parse("M-50 -50L90 80H-1000", At::ONE),
            Stroke::round(3.0),
            0,
        );
        assert!(ink(&c) > 5.0);
    }
}

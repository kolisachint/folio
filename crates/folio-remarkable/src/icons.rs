//! Simple line icons for the reading tools strip, drawn in code
//! with rectangles (the panel is 226 ppi; strokes are ~3 px at full
//! size, scaled with the screen). Each icon fits a `size` x `size`
//! box; `x, y` is its top-left.

use folio_layout::Canvas;

/// Plot a short thick segment: stamps a `t` x `t` block along the
/// line from `(x0, y0)` to `(x1, y1)` in steps of 1 px.
fn seg(canvas: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, t: i32, v: u8) {
    let steps = ((x1 - x0).abs().max((y1 - y0).abs())).max(1);
    for i in 0..=steps {
        let x = x0 + (x1 - x0) * i / steps;
        let y = y0 + (y1 - y0) * i / steps;
        canvas.fill_rect(x - t / 2, y - t / 2, t as u32, t as u32, v);
    }
}

fn thick(size: i32) -> i32 {
    (((size as f32) * 0.16).round() as i32).max(2)
}

/// Two solid pages with a white spine gap (Two pages).
pub fn two_pages(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let gap = size * 14 / 100;
    let half = (size - gap) / 2;
    let bg = 255 - v;
    for px0 in [x, x + half + gap] {
        canvas.fill_rect(px0, y, half.max(1) as u32, size as u32, v);
        let lt = (size as f32 * 0.09).round().max(1.0) as i32;
        for k in 0..3 {
            let ly = y + size * (28 + k * 22) / 100;
            canvas.fill_rect(
                px0 + half / 6,
                ly,
                (half * 2 / 3).max(1) as u32,
                lt as u32,
                bg,
            );
        }
    }
}

/// Page with margin lines (PDF trim toggle).
pub fn margins(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    seg(canvas, x, y, x + size, y, t, v);
    seg(canvas, x, y + size, x + size, y + size, t, v);
    seg(canvas, x, y, x, y + size, t, v);
    seg(canvas, x + size, y, x + size, y + size, t, v);
    seg(
        canvas,
        x + size / 4,
        y + size / 3,
        x + size * 3 / 4,
        y + size / 3,
        t,
        v,
    );
    seg(
        canvas,
        x + size / 4,
        y + size / 2,
        x + size * 3 / 4,
        y + size / 2,
        t,
        v,
    );
}

/// Minus sign.
pub fn minus(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    let cy = y + size / 2;
    seg(canvas, x, cy, x + size, cy, t, v);
}

/// Plus sign.
pub fn plus(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let cy = y + size / 2;
    let cx = x + size / 2;
    minus(canvas, x, y, size, v);
    let t = thick(size);
    seg(canvas, cx, y, cx, y + size, t, v);
    let _ = cy;
}

/// Two arrows round a circle: turn the picture by half.
pub fn turn(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let u = size as f32 / 24.0;
    let p = |px: f32, py: f32| (x as f32 + px * u, y as f32 + py * u);
    // The second half is the first turned by 180 degrees.
    for flip in [1.0, -1.0] {
        let q = |dx: f32, dy: f32| p(12.0 + flip * dx, 12.0 + flip * dy);
        let arc: Vec<_> = (0..=14)
            .map(|i| {
                let a = std::f32::consts::PI * (1.0 + i as f32 / 14.0 * 0.85);
                q(8.0 * a.cos(), 8.0 * a.sin())
            })
            .collect();
        crate::draw::polyline(canvas, &arc, 3.0 * u, v);
        let tip = [q(8.0, -9.0), q(7.2, -3.6), q(1.8, -4.4)];
        crate::draw::polyline(canvas, &tip, 3.0 * u, v);
    }
}

/// An arrow that turns back to the left.
pub fn undo(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let u = size as f32 / 24.0;
    let p = |px: f32, py: f32| (x as f32 + px * u, y as f32 + py * u);
    let head = [p(8.0, 3.0), p(3.0, 8.0), p(8.0, 13.0)];
    crate::draw::polyline(canvas, &head, 3.0 * u, v);
    // A line, half a circle of radius 6 round (14, 14), and its tail.
    let mut path = vec![p(3.0, 8.0)];
    for i in 0..=16 {
        let a = std::f32::consts::PI * (i as f32 / 16.0 - 0.5);
        path.push(p(14.0 + 6.0 * a.cos(), 14.0 + 6.0 * a.sin()));
    }
    path.push(p(12.0, 20.0));
    crate::draw::polyline(canvas, &path, 3.0 * u, v);
}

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
    ((size as f32) / 40.0 * 3.0).round().max(1.0) as i32
}

/// House outline (Home).
pub fn home(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    let mid = x + size / 2;
    seg(canvas, x, y + size * 3 / 8, mid, y, t, v);
    seg(canvas, mid, y, x + size, y + size * 3 / 8, t, v);
    seg(
        canvas,
        x + size / 5,
        y + size * 3 / 10,
        x + size / 5,
        y + size,
        t,
        v,
    );
    seg(
        canvas,
        x + size - size / 5,
        y + size * 3 / 10,
        x + size - size / 5,
        y + size,
        t,
        v,
    );
    seg(
        canvas,
        x + size / 5,
        y + size,
        x + size - size / 5,
        y + size,
        t,
        v,
    );
}

/// Three stacked lines with dots (Contents).
pub fn contents(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    for row in 0..3 {
        let cy = y + size * (2 + row * 3) / 10;
        canvas.fill_rect(x, cy - t, t as u32 * 2, t as u32 * 2, v);
        seg(canvas, x + size / 3, cy, x + size, cy, t, v);
    }
}

/// Diagonal pencil (Notes).
pub fn notes(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    seg(
        canvas,
        x + size / 4,
        y + size * 3 / 4,
        x + size * 3 / 4,
        y + size / 4,
        t,
        v,
    );
    seg(canvas, x + size * 3 / 4, y + size / 4, x + size, y, t, v);
    seg(
        canvas,
        x + size * 3 / 4,
        y + size / 4,
        x + size,
        y + size / 4,
        t,
        v,
    );
    seg(
        canvas,
        x + size / 4,
        y + size * 3 / 4,
        x + size / 2,
        y + size,
        t,
        v,
    );
    seg(
        canvas,
        x + size / 2,
        y + size,
        x + size * 3 / 4,
        y + size * 3 / 4,
        t,
        v,
    );
}

/// Two page outlines with a centre spine (Two pages; reserved —
/// the button is hidden until the spread lands).
pub fn two_pages(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    let mid = x + size / 2;
    seg(canvas, x, y, x, y + size, t, v);
    seg(canvas, x + size, y, x + size, y + size, t, v);
    seg(canvas, x, y, mid, y, t, v);
    seg(canvas, mid, y, x + size, y, t, v);
    seg(canvas, x, y + size, mid, y + size, t, v);
    seg(canvas, mid, y + size, x + size, y + size, t, v);
    seg(canvas, mid, y, mid, y + size, t, v);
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

/// Undo arrow (curved arrow pointing left).
pub fn undo(canvas: &mut Canvas, x: i32, y: i32, size: i32, v: u8) {
    let t = thick(size);
    // Arrow head at top-left, curve down and right.
    seg(canvas, x, y + size / 3, x + size / 3, y, t, v);
    seg(
        canvas,
        x,
        y + size / 3,
        x + size / 3,
        y + size * 2 / 3,
        t,
        v,
    );
    seg(
        canvas,
        x + size / 3,
        y + size * 2 / 3,
        x + size * 2 / 3,
        y + size * 2 / 3,
        t,
        v,
    );
    seg(
        canvas,
        x + size * 2 / 3,
        y + size * 2 / 3,
        x + size,
        y + size / 2,
        t,
        v,
    );
}

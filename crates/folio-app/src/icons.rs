//! Stroke icons for the screens (spec: 4 px strokes, square ends).
//!
//! Each icon is drawn with black-or-white pixels only. `v` is the ink colour,
//! so the same icon works on white and on a selected (inverted) row.

use folio_layout::Canvas;

/// Stroke width for every icon line, in pixels.
pub const STROKE: i32 = 4;

/// A line segment with a square brush `t` pixels wide.
pub fn line(c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, t: i32, v: u8) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    for i in 0..=steps {
        let x = x0 + (x1 - x0) * i / steps;
        let y = y0 + (y1 - y0) * i / steps;
        c.fill_rect(x - t / 2, y - t / 2, t as u32, t as u32, v);
    }
}

/// Rectangle outline, `t` pixels thick, drawn inside `x..x+w`, `y..y+h`.
pub fn outline(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, t: i32, v: u8) {
    c.fill_rect(x, y, w as u32, t as u32, v);
    c.fill_rect(x, y + h - t, w as u32, t as u32, v);
    c.fill_rect(x, y, t as u32, h as u32, v);
    c.fill_rect(x + w - t, y, t as u32, h as u32, v);
}

/// Rectangle outline with a dashed border: `dash` pixels on, `dash` off.
/// `(x, y, w, h)` is the box, `t` the border width.
pub fn dashed_outline(
    c: &mut Canvas,
    (x, y, w, h): (i32, i32, i32, i32),
    t: i32,
    dash: i32,
    v: u8,
) {
    let on = |i: i32| (i / dash) % 2 == 0;
    let mut i = 0;
    while i < w {
        if on(i) {
            c.fill_rect(x + i, y, dash.min(w - i) as u32, t as u32, v);
            c.fill_rect(x + i, y + h - t, dash.min(w - i) as u32, t as u32, v);
        }
        i += dash;
    }
    let mut j = 0;
    while j < h {
        if on(j) {
            c.fill_rect(x, y + j, t as u32, dash.min(h - j) as u32, v);
            c.fill_rect(x + w - t, y + j, t as u32, dash.min(h - j) as u32, v);
        }
        j += dash;
    }
}

/// Moon: a disc with a bite taken out of the upper right.
pub fn moon(c: &mut Canvas, cx: i32, cy: i32, r: i32, v: u8) {
    let bite = (cx + r / 2, cy - r / 3, r * 3 / 4);
    for y in cy - r..=cy + r {
        for x in cx - r..=cx + r {
            let (dx, dy) = (x - cx, y - cy);
            let inside = dx * dx + dy * dy <= r * r;
            let (bx, by, br) = bite;
            let cut = (x - bx) * (x - bx) + (y - by) * (y - by) <= br * br;
            if inside && !cut {
                c.fill_rect(x, y, 1, 1, v);
            }
        }
    }
}

/// Folder: a tab on top of a box.
pub fn folder(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, v: u8) {
    let tab_h = h / 4;
    // Tab, then the body below it. Both are outlines, sharing the top edge.
    outline(c, x, y, w / 2, tab_h + STROKE, STROKE, v);
    outline(c, x, y + tab_h, w, h - tab_h, STROKE, v);
}

/// Book: an outline with a spine line on the left.
pub fn book(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, v: u8) {
    outline(c, x, y, w, h, STROKE, v);
    c.fill_rect(x + w / 4, y, STROKE as u32, h as u32, v);
}

/// Wi-Fi: three arcs and a dot, centred on (cx, base).
pub fn wifi(c: &mut Canvas, cx: i32, base: i32, size: i32, v: u8) {
    for r in [size / 3, size * 2 / 3, size] {
        arc_up(c, cx, base, r, STROKE, v);
    }
    c.fill_rect(
        cx - STROKE,
        base - STROKE,
        (2 * STROKE) as u32,
        (2 * STROKE) as u32,
        v,
    );
}

/// Upper quarter-ring-ish arc (about 90 degrees) around (cx, cy).
fn arc_up(c: &mut Canvas, cx: i32, cy: i32, r: i32, t: i32, v: u8) {
    let (ro, ri) = (r, r - t);
    for y in cy - r..=cy {
        for x in cx - r..=cx + r {
            let (dx, dy) = (x - cx, y - cy);
            let d2 = dx * dx + dy * dy;
            if d2 <= ro * ro && d2 >= ri * ri && dy <= -dx.abs() / 2 {
                c.fill_rect(x, y, 1, 1, v);
            }
        }
    }
}

/// Chevron pointing left (`left == true`) or right, centred on (cx, cy).
pub fn chevron(c: &mut Canvas, cx: i32, cy: i32, size: i32, left: bool, v: u8) {
    let s = if left { -1 } else { 1 };
    line(
        c,
        cx - s * size / 2,
        cy - size / 2,
        cx + s * size / 2,
        cy,
        STROKE,
        v,
    );
    line(
        c,
        cx + s * size / 2,
        cy,
        cx - s * size / 2,
        cy + size / 2,
        STROKE,
        v,
    );
}

/// Exit: a box with an arrow leaving it to the right.
pub fn exit(c: &mut Canvas, cx: i32, cy: i32, size: i32, v: u8) {
    let half = size / 2;
    outline(c, cx - half, cy - half, size * 2 / 3, size, STROKE, v);
    line(c, cx - half / 2, cy, cx + half, cy, STROKE, v);
    line(c, cx + half / 4, cy - half / 2, cx + half, cy, STROKE, v);
    line(c, cx + half / 4, cy + half / 2, cx + half, cy, STROKE, v);
}

/// Check mark centred on (cx, cy).
pub fn check(c: &mut Canvas, cx: i32, cy: i32, size: i32, v: u8) {
    let h = size / 2;
    line(c, cx - h, cy, cx - h / 3, cy + h, STROKE, v);
    line(c, cx - h / 3, cy + h, cx + h, cy - h, STROKE, v);
}

/// Direction of an arrow icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// Arrow centred on (cx, cy), `size` long, with two head strokes at the tip.
pub fn arrow(c: &mut Canvas, cx: i32, cy: i32, size: i32, dir: Dir, v: u8) {
    let (dx, dy) = match dir {
        Dir::Up => (0.0f32, -1.0f32),
        Dir::Down => (0.0, 1.0),
        Dir::Left => (-1.0, 0.0),
        Dir::Right => (1.0, 0.0),
    };
    let h = size as f32 / 2.0;
    let (tx, ty) = (cx as f32 + dx * h, cy as f32 + dy * h);
    let (bx, by) = (cx as f32 - dx * h, cy as f32 - dy * h);
    line(
        c,
        bx.round() as i32,
        by.round() as i32,
        tx.round() as i32,
        ty.round() as i32,
        STROKE,
        v,
    );
    // Head strokes start at the tip and go back at 45 degrees either side.
    let head = size as f32 / 3.0;
    let (ux, uy) = (-dx, -dy); // back along the shaft
    let s = std::f32::consts::FRAC_1_SQRT_2;
    for sign in [1.0f32, -1.0] {
        let rx = (ux * s - uy * s * sign) * head;
        let ry = (ux * s * sign + uy * s) * head;
        line(
            c,
            tx.round() as i32,
            ty.round() as i32,
            (tx + rx).round() as i32,
            (ty + ry).round() as i32,
            STROKE,
            v,
        );
    }
}

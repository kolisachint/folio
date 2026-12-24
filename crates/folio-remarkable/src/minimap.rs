//! The page map of a zoomed PDF: geometry and view-frame mapping. Pure
//! functions; the PDF reader draws the thumbnail and frame.
//!
//! The outline box is 196 px wide, 28 px from the right and bottom edges,
//! and takes the page's own shape. Around it is an 8 px white halo so the
//! map reads over page text; the thumbnail is inset inside the outline and
//! the view frame stays inside it. `layout` returns the whole footprint
//! (halo included) and the thumbnail rect.

use crate::kit::Rect;

/// Width of the outline box at full size (1404 px), and the most it may be
/// high.
pub const CELL_W: f32 = 196.0;
pub const CELL_H: f32 = 330.0;
/// Gap to the right and bottom edges, before the halo.
pub const GAP: f32 = 28.0;
/// Black outline thickness, at full width.
pub const OUTLINE_PX: f32 = 4.0;
/// White halo width outside the outline, at full width.
pub const HALO_PX: f32 = 8.0;

/// Outline thickness in px on a `w`-wide screen.
pub fn outline_px(w: u32) -> i32 {
    (OUTLINE_PX * s(w)).round() as i32
}

/// Halo width in px on a `w`-wide screen.
pub fn halo_px(w: u32) -> i32 {
    (HALO_PX * s(w)).round() as i32
}

/// `r` shrunk by `by` px on every side (at least 1×1).
pub fn inset(r: Rect, by: i32) -> Rect {
    Rect::new(
        r.x + by,
        r.y + by,
        (r.w - 2 * by).max(1),
        (r.h - 2 * by).max(1),
    )
}
/// Scale for chrome sizes on a `w`-wide screen (1.0 at 1404 px).
fn s(w: u32) -> f32 {
    (w as f32 / 1404.0).clamp(0.25, 1.25)
}

/// Layout of the map for a page of aspect `page_aspect` (w/h):
/// `(footprint, thumb)`. The footprint is the outline box plus the white
/// halo on every side; the thumb is the box inside its outline.
pub fn layout(w: u32, h: u32, page_aspect: f32) -> (Rect, Rect) {
    let s = s(w);
    let aspect = if page_aspect > 0.0 && page_aspect.is_finite() {
        page_aspect
    } else {
        CELL_W / 253.0
    };
    let line = outline_px(w);
    // The width gives the height; a very tall page gets a narrower box.
    let most = (CELL_H * s).round() as i32 - 2 * line;
    let mut tw = (CELL_W * s).round() as i32 - 2 * line;
    let mut th = (tw as f32 / aspect).round() as i32;
    if th > most {
        th = most;
        tw = (th as f32 * aspect).round() as i32;
    }
    let (tw, th) = (tw.max(1), th.max(1));
    let edge = (GAP * s).round() as i32 + line;
    let thumb = Rect::new(w as i32 - edge - tw, h as i32 - edge - th, tw, th);
    (thumb.grow(line + halo_px(w)), thumb)
}

/// The visible-view frame inside `thumb`: the view rectangle
/// (`view_pos` top-left in zoomed page pixels, `view_size` in the
/// same pixels, of a page box `box_px` px) mapped into thumb
/// coordinates. Clamped to the thumb.
pub fn view_frame(
    thumb: Rect,
    box_px: (f32, f32),
    view_pos: (f32, f32),
    view_size: (f32, f32),
) -> Rect {
    if box_px.0 <= 0.0 || box_px.1 <= 0.0 {
        return thumb;
    }
    let fx0 = (view_pos.0 / box_px.0).clamp(0.0, 1.0);
    let fy0 = (view_pos.1 / box_px.1).clamp(0.0, 1.0);
    let fx1 = ((view_pos.0 + view_size.0) / box_px.0).clamp(0.0, 1.0);
    let fy1 = ((view_pos.1 + view_size.1) / box_px.1).clamp(0.0, 1.0);
    let x = thumb.x + (fx0 * thumb.w as f32).round() as i32;
    let y = thumb.y + (fy0 * thumb.h as f32).round() as i32;
    let x1 = thumb.x + (fx1 * thumb.w as f32).round() as i32;
    let y1 = thumb.y + (fy1 * thumb.h as f32).round() as i32;
    Rect::new(x, y, (x1 - x).max(1), (y1 - y).max(1))
}

/// Inverse of [`view_frame`]: the view top-left (zoomed page px)
/// that centres the view on thumb point `(px, py)`, clamped to
/// `[0, box_px - view_size]` per axis. Points outside the thumb
/// clamp to its edges first.
pub fn pos_for_point(
    thumb: Rect,
    box_px: (f32, f32),
    view_size: (f32, f32),
    px: i32,
    py: i32,
) -> (f32, f32) {
    if thumb.w <= 0 || thumb.h <= 0 {
        return (0.0, 0.0);
    }
    let fx = ((px - thumb.x) as f32 / thumb.w as f32).clamp(0.0, 1.0);
    let fy = ((py - thumb.y) as f32 / thumb.h as f32).clamp(0.0, 1.0);
    let max_x = (box_px.0 - view_size.0).max(0.0);
    let max_y = (box_px.1 - view_size.1).max(0.0);
    (
        (fx * box_px.0 - view_size.0 / 2.0).clamp(0.0, max_x),
        (fy * box_px.1 - view_size.1 / 2.0).clamp(0.0, max_y),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_bottom_right_and_takes_the_pages_shape() {
        for (w, h) in [(1404, 1872), (700, 900)] {
            for aspect in [612.0 / 792.0, 792.0 / 612.0, 0.2] {
                let (cell, thumb) = layout(w, h, aspect);
                let (gap, halo) = ((GAP * s(w)).round() as i32, halo_px(w));
                assert_eq!(cell.right(), w as i32 - gap + halo);
                assert_eq!(cell.bottom(), h as i32 - gap + halo);
                assert_eq!(thumb, inset(cell, halo + outline_px(w)));
                let got = thumb.w as f32 / thumb.h as f32;
                assert!((got - aspect).abs() < 0.03, "{got} for {aspect}");
            }
        }
        assert_eq!(layout(1404, 1872, 0.77).0.w, 196 + 16);
    }

    #[test]
    fn view_frame_maps_view_to_thumb() {
        let thumb = Rect::new(100, 100, 200, 260);
        // Whole page visible.
        let f = view_frame(thumb, (1000.0, 1000.0), (0.0, 0.0), (1000.0, 1000.0));
        assert_eq!(f, Rect::new(100, 100, 200, 260));
        // Top-left quarter view.
        let f = view_frame(thumb, (1000.0, 1000.0), (0.0, 0.0), (500.0, 500.0));
        assert_eq!(f, Rect::new(100, 100, 100, 130));
        // Bottom-right quarter.
        let f = view_frame(thumb, (1000.0, 1000.0), (500.0, 500.0), (500.0, 500.0));
        assert_eq!(f, Rect::new(200, 230, 100, 130));
        // Out-of-range clamps to the thumb.
        let f = view_frame(thumb, (1000.0, 1000.0), (-200.0, 900.0), (500.0, 500.0));
        assert!(thumb.x <= f.x && f.x + f.w <= thumb.x + thumb.w);
        assert!(thumb.y <= f.y && f.y + f.h <= thumb.y + thumb.h);
    }

    #[test]
    fn pos_for_point_is_the_inverse_of_view_frame() {
        let thumb = Rect::new(100, 100, 200, 260);
        let box_px = (2000.0, 3000.0);
        let view = (800.0, 600.0);
        // Centre of the thumb -> view centred on the page middle.
        let pos = pos_for_point(thumb, box_px, view, 200, 230);
        assert_eq!(pos, (600.0, 1200.0));
        // Round-trip: frame centre of that view is the tapped point.
        let f = view_frame(thumb, box_px, pos, view);
        assert_eq!(f.centre(), (200, 230));
        // Corners clamp.
        assert_eq!(pos_for_point(thumb, box_px, view, 100, 100), (0.0, 0.0));
        assert_eq!(
            pos_for_point(thumb, box_px, view, 300, 360),
            (1200.0, 2400.0)
        );
        assert_eq!(pos_for_point(thumb, box_px, view, -50, 9999), (0.0, 2400.0));
    }

    #[test]
    fn view_larger_than_page_clamps_to_thumb_and_origin() {
        let thumb = Rect::new(100, 100, 200, 260);
        // View bigger than the page: frame is the whole thumb.
        let f = view_frame(thumb, (100.0, 100.0), (0.0, 0.0), (500.0, 500.0));
        assert_eq!(f, thumb);
        // And no tap point can move the view off the page.
        assert_eq!(
            pos_for_point(thumb, (1000.0, 1000.0), (2000.0, 2000.0), 200, 230),
            (0.0, 0.0)
        );
        // Degenerate box: pos_for_point stays at the origin.
        assert_eq!(
            pos_for_point(thumb, (0.0, 0.0), (0.0, 0.0), 200, 230),
            (0.0, 0.0)
        );
    }
}

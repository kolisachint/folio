//! The PDF page map: geometry, view-frame mapping and visibility.
//!
//! Pure functions plus a tiny visibility state; the PDF reader
//! draws the thumbnail/frame and feeds this module sizes and
//! positions. Times are injected (message clock or wall clock —
//! the caller picks one consistently), so tests are deterministic.
//!
//! SPEC: 161×209 cell for a portrait page, 28 px from the right
//! edge and from the strip, keeping the page's own shape inside
//! the cell. The frame is 5 px, the outline 3 px (drawing sizes
//! live in the reader; only geometry is here).

use crate::ui::Rect;

/// Cell size at full width (1404 px).
pub const CELL_W: f32 = 161.0;
pub const CELL_H: f32 = 209.0;
/// Gap to the right edge and to the strip, at full width.
pub const GAP: f32 = 28.0;
/// How long the map stays after the last movement, in ms.
pub const HIDE_AFTER_MS: u64 = 4000;

/// Scale for chrome sizes on a `w`-wide screen (1.0 at 1404 px).
fn s(w: u32) -> f32 {
    (w as f32 / 1404.0).clamp(0.25, 1.25)
}

/// Layout of the map for a page of aspect `page_aspect` (w/h):
/// `(cell, thumb)`. The cell is bottom-right, `GAP` from the right
/// edge and from `strip_top` (the strip's top edge); the thumb
/// keeps the page shape, fitted inside the cell and centred.
pub fn layout(w: u32, h: u32, strip_top: i32, page_aspect: f32) -> (Rect, Rect) {
    let s = s(w);
    let cell_w = (CELL_W * s).round() as i32;
    let cell_h = (CELL_H * s).round() as i32;
    let gap = (GAP * s).round() as i32;
    let cell = Rect::new(
        w as i32 - gap - cell_w,
        strip_top - gap - cell_h,
        cell_w,
        cell_h,
    );
    let _ = h;
    let aspect = if page_aspect > 0.0 && page_aspect.is_finite() {
        page_aspect
    } else {
        161.0 / 209.0
    };
    // Fit the page aspect inside the cell.
    let (tw, th) = if cell_w as f32 / cell_h as f32 > aspect {
        let th = cell_h;
        ((th as f32 * aspect).round() as i32, th)
    } else {
        let tw = cell_w;
        (tw, (tw as f32 / aspect).round() as i32)
    };
    let thumb = Rect::new(
        cell.x + (cell_w - tw) / 2,
        cell.y + (cell_h - th) / 2,
        tw.max(1),
        th.max(1),
    );
    (cell, thumb)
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

/// Scrolling position + visibility. `enabled` is the strip button's
/// remembered preference; while a movement is happening the map is
/// up, then it hides [`HIDE_AFTER_MS`] after the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinimapState {
    /// Strip toggle: show the map at all (remembered in the place).
    pub enabled: bool,
    /// True while the finger is down in the map or on a drag/pinch
    /// that moved the view (the map must not vanish mid-gesture).
    pub dragging: bool,
    last_move_ms: Option<u64>,
}

impl Default for MinimapState {
    fn default() -> Self {
        MinimapState {
            enabled: true,
            dragging: false,
            last_move_ms: None,
        }
    }
}

impl MinimapState {
    pub fn new(enabled: bool) -> Self {
        MinimapState {
            enabled,
            dragging: false,
            last_move_ms: None,
        }
    }

    /// Records view movement at `now_ms` (any clock, used
    /// consistently by the caller).
    pub fn note_movement(&mut self, now_ms: u64) {
        self.last_move_ms = Some(now_ms);
    }

    pub fn visible_at(&self, now_ms: u64) -> bool {
        if !self.enabled {
            return false;
        }
        if self.dragging {
            return true;
        }
        match self.last_move_ms {
            Some(t) => now_ms.saturating_sub(t) < HIDE_AFTER_MS,
            None => false,
        }
    }

    /// True when the map was visible and has just aged out:
    /// callers use it to repaint the cell area once.
    pub fn just_expired(&self, now_ms: u64, was_visible: bool) -> bool {
        was_visible && !self.visible_at(now_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_bottom_right_above_the_strip_at_full_size() {
        let (cell, thumb) = layout(1404, 1872, 1724, 612.0 / 792.0);
        assert_eq!((cell.w, cell.h), (161, 209));
        assert_eq!(cell.x + cell.w, 1404 - 28);
        assert_eq!(cell.y + cell.h, 1724 - 28);
        // Letter aspect (0.773) in a 161x209 cell (0.770): thumb is
        // essentially the whole cell.
        assert!(thumb.w >= 155 && thumb.h >= 200, "{thumb:?}");
        assert!(cell.contains(thumb.x, thumb.y));
        assert!(cell.contains(thumb.x + thumb.w - 1, thumb.y + thumb.h - 1));
    }

    #[test]
    fn layout_keeps_a_landscape_pages_shape() {
        let (_, thumb) = layout(1404, 1872, 1724, 792.0 / 612.0);
        assert!(thumb.w > thumb.h, "landscape thumb is wide: {thumb:?}");
        assert!((thumb.w as f32 / thumb.h as f32 - 792.0 / 612.0).abs() < 0.1);
    }

    #[test]
    fn layout_scales_down_on_small_screens() {
        let (cell, _) = layout(700, 900, 800, 0.77);
        assert_eq!(cell.w, (161.0f32 * 700.0 / 1404.0).round() as i32);
        assert_eq!(cell.x + cell.w, 700 - 14);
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

    #[test]
    fn visibility_hides_four_seconds_after_last_movement() {
        let mut m = MinimapState::default();
        assert!(!m.visible_at(0), "never moved: hidden");
        m.note_movement(10_000);
        assert!(m.visible_at(10_000));
        assert!(m.visible_at(10_000 + HIDE_AFTER_MS - 1));
        assert!(!m.visible_at(10_000 + HIDE_AFTER_MS), "aged out");
        assert!(m.just_expired(10_000 + HIDE_AFTER_MS, true));
        assert!(!m.just_expired(10_000 + HIDE_AFTER_MS, false));
        // Dragging holds it up indefinitely.
        m.dragging = true;
        assert!(m.visible_at(u64::MAX - 1));
        // Disabled hides it even mid-drag.
        m.enabled = false;
        assert!(!m.visible_at(10_000));
        // Clock going backwards never shows a stale map wrongly:
        // saturating_sub keeps it visible only within the window.
        let mut m2 = MinimapState::default();
        m2.note_movement(5000);
        assert!(m2.visible_at(4000), "backwards clock: just moved");
    }
}

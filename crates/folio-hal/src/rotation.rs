//! Software rotation for landscape mode.
//!
//! The app draws into a logical canvas the size of the current orientation
//! and the frame is turned here before it goes to the panel. The
//! framebuffer's own rotation (an ioctl) is never changed: it is unverified
//! on the device. Touches are mapped back the other way, in one place
//! ([`Rotation::touch_to_logical`]).
//!
//! `Clockwise` is the device turned 90° clockwise from portrait, so the USB
//! port is on the left. The panel's top edge is then on the right of the
//! picture, and its bottom edge (the USB port) on the left.

/// How the logical picture sits on the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rotation {
    /// Portrait: logical and panel pixels are the same.
    #[default]
    None,
    /// Landscape, device turned clockwise (USB port on the left).
    Clockwise,
}

impl Rotation {
    /// Logical size for a panel of `panel_w` x `panel_h` pixels.
    pub fn logical_size(self, panel_w: u32, panel_h: u32) -> (u32, u32) {
        match self {
            Rotation::None => (panel_w, panel_h),
            Rotation::Clockwise => (panel_h, panel_w),
        }
    }

    /// The panel pixel that shows logical pixel `(x, y)`.
    pub fn logical_to_panel(self, x: i32, y: i32, panel_w: u32, panel_h: u32) -> (i32, i32) {
        let _ = panel_w;
        match self {
            Rotation::None => (x, y),
            // Logical x runs up the panel from its bottom edge; logical y
            // runs right along the panel from its left edge.
            Rotation::Clockwise => (y, panel_h as i32 - 1 - x),
        }
    }

    /// The logical point under a touch at panel pixel `(x, y)`. The inverse
    /// of [`Rotation::logical_to_panel`].
    pub fn touch_to_logical(self, x: i32, y: i32, panel_w: u32, panel_h: u32) -> (i32, i32) {
        let _ = panel_w;
        match self {
            Rotation::None => (x, y),
            Rotation::Clockwise => (panel_h as i32 - 1 - y, x),
        }
    }

    /// Maps a movement in panel pixels to the same movement in logical pixels,
    /// for swipe deltas. Same rule as [`Rotation::touch_to_logical`], without
    /// the offset: `touch_to_logical(p + d) - touch_to_logical(p) ==
    /// delta_to_logical(d)`.
    pub fn delta_to_logical(self, dx: i32, dy: i32) -> (i32, i32) {
        match self {
            Rotation::None => (dx, dy),
            Rotation::Clockwise => (-dy, dx),
        }
    }

    /// Turns a logical frame (`logical_size` bytes, row-major) into the
    /// panel's `panel_w * panel_h` layout. Returns `None` when the frame has
    /// the wrong size.
    pub fn to_panel(self, logical: &[u8], panel_w: u32, panel_h: u32) -> Option<Vec<u8>> {
        let (pw, ph) = (panel_w as usize, panel_h as usize);
        if logical.len() != pw * ph {
            return None;
        }
        match self {
            Rotation::None => Some(logical.to_vec()),
            Rotation::Clockwise => {
                // Logical rows are `ph` wide and there are `pw` of them.
                let lw = ph;
                let mut out = vec![0u8; pw * ph];
                for (ly, row) in logical.chunks_exact(lw).enumerate() {
                    for (lx, &v) in row.iter().enumerate() {
                        out[(ph - 1 - lx) * pw + ly] = v;
                    }
                }
                Some(out)
            }
        }
    }

    /// The inverse of [`Rotation::to_panel`]: a panel frame back in logical
    /// layout. For screenshots and tests.
    pub fn from_panel(self, panel: &[u8], panel_w: u32, panel_h: u32) -> Option<Vec<u8>> {
        let (pw, ph) = (panel_w as usize, panel_h as usize);
        if panel.len() != pw * ph {
            return None;
        }
        match self {
            Rotation::None => Some(panel.to_vec()),
            Rotation::Clockwise => {
                let lw = ph;
                let mut out = vec![0u8; pw * ph];
                for (ly, row) in out.chunks_exact_mut(lw).enumerate() {
                    for (lx, v) in row.iter_mut().enumerate() {
                        *v = panel[(ph - 1 - lx) * pw + ly];
                    }
                }
                Some(out)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landscape_is_800_wide_on_the_600_x_800_panel() {
        assert_eq!(Rotation::Clockwise.logical_size(600, 800), (800, 600));
        assert_eq!(Rotation::None.logical_size(600, 800), (600, 800));
    }

    #[test]
    fn clockwise_puts_logical_corners_where_the_turned_device_shows_them() {
        let r = Rotation::Clockwise;
        // Logical top-left is next to the USB port: the panel's bottom-left.
        assert_eq!(r.logical_to_panel(0, 0, 600, 800), (0, 799));
        // Logical top-right: the panel's top-left.
        assert_eq!(r.logical_to_panel(799, 0, 600, 800), (0, 0));
        // Logical bottom-left: the panel's bottom-right.
        assert_eq!(r.logical_to_panel(0, 599, 600, 800), (599, 799));
        // Logical bottom-right: the panel's top-right.
        assert_eq!(r.logical_to_panel(799, 599, 600, 800), (599, 0));
    }

    #[test]
    fn rotated_frame_puts_each_logical_pixel_on_its_panel_pixel() {
        let (pw, ph) = (600u32, 800u32);
        let (lw, lh) = Rotation::Clockwise.logical_size(pw, ph);
        let mut logical = vec![255u8; (lw * lh) as usize];
        let marks = [
            (0, 0, 1u8),
            (799, 0, 2),
            (0, 599, 3),
            (799, 599, 4),
            (123, 45, 5),
        ];
        for &(x, y, v) in &marks {
            logical[(y * lw as i32 + x) as usize] = v;
        }
        let panel = Rotation::Clockwise.to_panel(&logical, pw, ph).unwrap();
        assert_eq!(panel.len(), (pw * ph) as usize);
        for &(x, y, v) in &marks {
            let (px, py) = Rotation::Clockwise.logical_to_panel(x, y, pw, ph);
            assert_eq!(
                panel[(py * pw as i32 + px) as usize],
                v,
                "logical ({x},{y})"
            );
        }
        // Logical (123, 45) lands at panel (45, 800 - 1 - 123).
        assert_eq!(panel[(676 * 600 + 45) as usize], 5);
        assert_eq!(panel.iter().filter(|&&p| p != 255).count(), marks.len());
        // And back again.
        let back = Rotation::Clockwise.from_panel(&panel, pw, ph).unwrap();
        assert_eq!(back, logical);
    }

    #[test]
    fn portrait_frame_is_unchanged() {
        let frame: Vec<u8> = (0..600 * 800).map(|i| (i % 251) as u8).collect();
        assert_eq!(Rotation::None.to_panel(&frame, 600, 800).unwrap(), frame);
    }

    #[test]
    fn wrong_frame_size_is_refused() {
        assert!(Rotation::Clockwise.to_panel(&[0; 10], 600, 800).is_none());
        assert!(Rotation::Clockwise.from_panel(&[0; 10], 600, 800).is_none());
    }

    #[test]
    fn delta_to_logical_matches_touch_to_logical() {
        let r = Rotation::Clockwise;
        let (pw, ph) = (600u32, 800u32);
        let start = [(0, 0), (300, 400), (599, 799), (10, 590)];
        let steps = [(1, 0), (0, 1), (-5, 7), (40, -12), (-30, -30)];
        for &(x, y) in &start {
            for &(dx, dy) in &steps {
                let a = r.touch_to_logical(x, y, pw, ph);
                let b = r.touch_to_logical(x + dx, y + dy, pw, ph);
                assert_eq!(
                    r.delta_to_logical(dx, dy),
                    (b.0 - a.0, b.1 - a.1),
                    "panel delta ({dx},{dy}) at ({x},{y})"
                );
            }
        }
    }

    #[test]
    fn delta_in_landscape_is_a_swipe_along_the_picture() {
        // The device turned clockwise: a finger moving right along the panel's
        // top edge (+x on the panel) moves up the picture (-y in logical
        // coordinates); moving down the panel (+y) moves right in the picture.
        let r = Rotation::Clockwise;
        assert_eq!(r.delta_to_logical(40, 0), (0, 40));
        assert_eq!(r.delta_to_logical(0, 40), (-40, 0));
        assert_eq!(Rotation::None.delta_to_logical(40, -3), (40, -3));
    }

    #[test]
    fn touch_remap_round_trips_and_matches_the_picture() {
        let r = Rotation::Clockwise;
        for &(x, y) in &[(0, 0), (799, 599), (400, 300), (10, 590), (790, 5)] {
            let (px, py) = r.logical_to_panel(x, y, 600, 800);
            assert_eq!(r.touch_to_logical(px, py, 600, 800), (x, y));
        }
        // A touch at the panel's top-left (far from the USB port) is the
        // logical top-right in landscape.
        assert_eq!(r.touch_to_logical(0, 0, 600, 800), (799, 0));
        assert_eq!(Rotation::None.touch_to_logical(12, 34, 600, 800), (12, 34));
    }
}

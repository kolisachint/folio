//! Screens and hit areas. Every screen is drawn onto a full-size
//! `Canvas` (1404x1872 on the device, smaller in tests) and returns the
//! rectangles its taps act on, so drawing and hit-testing cannot drift.
//!
//! Sizes are in pixels at 226 ppi. Text size in points is converted
//! here as `pt * 226 / 72` (never the Kindle's `pt_to_px`).
//!
//! Layout scales with the screen width so the same code draws the
//! small test screens, but on the real panel every touch target is at
//! least 80 px (~9 mm).

use folio_layout::{wrap_lines, Canvas, Face, Family, Fonts, Settings};

use crate::proto::{PHASE_CANCEL, PHASE_DOWN, PHASE_UP};

/// reMarkable 2 density.
pub const PPI: f32 = 226.0;
/// Points to pixels at [`PPI`].
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PPI / 72.0
}

/// Reader settings for a screen of `w` x `h` at `font_pt` points.
/// Margins are generous and centred: at the default 11 pt the measure
/// is about 65 characters. Our own footer band replaces the Kindle's
/// fixed 30 px `FOOTER_PX`.
pub fn reader_settings(w: u32, h: u32, font_pt: u32) -> Settings {
    let s = (w as f32 / 1404.0).clamp(0.25, 1.25);
    // v2 reading geometry: body 34 px at 11 pt, 3 px a step (28..49 px
    // at full size); text starts at y 120 and runs within 1580 px. The
    // 1080 px measure itself is set by the PageStyle in the reader
    // (see Reader::rm_style).
    let size_px = (34.0 + (font_pt as f32 - 11.0) * 3.0).clamp(28.0, 49.0) * s;
    Settings {
        size_px,
        margin_px: (162.0 * s).max(24.0) as u32,
        top_px: (120.0 * s).max(20.0) as u32,
        bottom_px: (172.0 * s).max(28.0) as u32,
        width: w,
        height: h,
        family: Family::Book,
        roomy: false,
        justify: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// Scale factor for chrome sizes, 1.0 on the real panel.
fn scale(w: u32) -> f32 {
    (w as f32 / 1404.0).clamp(0.25, 1.25)
}

fn margin(w: u32) -> f32 {
    (104.0 * scale(w)).max(18.0)
}

// ---------------------------------------------------------------- taps

/// A tap: down and up within 24 px and 700 ms, from one finger.
/// A second finger down cancels the tap; PEN never reaches this.
#[derive(Debug, Default)]
pub struct TapTracker {
    active: Option<(i32, i32, i32, i32)>, // id, x, y, time_ms
    poisoned: bool,
}

impl TapTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one TOUCH message's fields. Returns the tap position
    /// `(x, y)` (the down point) when the up completes a tap.
    pub fn feed(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        time_ms: i32,
    ) -> Option<(i32, i32)> {
        match phase {
            PHASE_DOWN => {
                if self.active.is_some() {
                    // A second finger: ignore this tap entirely.
                    self.poisoned = true;
                } else {
                    self.active = Some((id, x, y, time_ms));
                    self.poisoned = false;
                }
                None
            }
            PHASE_UP => {
                let st = self.active.take();
                let poisoned = std::mem::replace(&mut self.poisoned, false);
                let (aid, ax, ay, at) = st?;
                if poisoned || aid != id {
                    return None;
                }
                let dt = time_ms.wrapping_sub(at);
                let dx = x.wrapping_sub(ax);
                let dy = y.wrapping_sub(ay);
                if !(0..=700).contains(&dt) {
                    return None;
                }
                if dx * dx + dy * dy > 24 * 24 {
                    return None;
                }
                Some((ax, ay))
            }
            PHASE_CANCEL => {
                self.active = None;
                self.poisoned = false;
                None
            }
            _ => None,
        }
    }

    pub fn reset(&mut self) {
        self.active = None;
        self.poisoned = false;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_lines(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    face: Face,
    size: f32,
    x: f32,
    baseline: f32,
    lines: &[String],
    lh: f32,
    ink: u8,
) {
    for (i, line) in lines.iter().enumerate() {
        fonts.draw_text_ink(canvas, face, size, x, baseline + i as f32 * lh, line, ink);
    }
}

// ---------------------------------------------------------------- error

/// A plain message screen; any tap dismisses it.
pub fn draw_error(fonts: &mut Fonts, w: u32, h: u32, message: &str) -> (Canvas, Rect) {
    let mut canvas = Canvas::new(w, h);
    let s = scale(w);
    let mx = margin(w);
    let size = (42.0 * s).max(18.0);
    let lines = wrap_lines(fonts, Face::Sans, size, message, w as f32 - 2.0 * mx, 8);
    draw_text_lines(
        fonts,
        &mut canvas,
        Face::Sans,
        size,
        mx,
        (240.0 * s).max(80.0),
        &lines,
        size * 1.35,
        0,
    );
    let hint = "Tap to go to Home.";
    let hsize = (36.0 * s).max(15.0);
    let lines = wrap_lines(fonts, Face::Sans, hsize, hint, w as f32 - 2.0 * mx, 3);
    let gap = lines_hint_gap(message, fonts, size, w, mx);
    draw_text_lines(
        fonts,
        &mut canvas,
        Face::Sans,
        hsize,
        mx,
        (240.0 * s).max(80.0) + size * 1.35 * gap,
        &lines,
        hsize * 1.35,
        110,
    );
    (canvas, Rect::new(0, 0, w as i32, h as i32))
}

fn lines_hint_gap(message: &str, fonts: &mut Fonts, size: f32, w: u32, mx: f32) -> f32 {
    wrap_lines(fonts, Face::Sans, size, message, w as f32 - 2.0 * mx, 8).len() as f32 + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PHASE_DOWN, PHASE_MOVE, PHASE_UP};

    #[test]
    fn tap_within_24px_and_700ms() {
        let mut t = TapTracker::new();
        assert_eq!(t.feed(PHASE_DOWN, 1, 100, 100, 1000), None);
        assert_eq!(t.feed(PHASE_UP, 1, 110, 108, 1500), Some((100, 100)));
        // Too far.
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 130, 100, 100), None);
        // Exactly 24 px (15-... use 24,0) passes; 25 fails.
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 124, 100, 100), Some((100, 100)));
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 125, 100, 100), None);
    }

    #[test]
    fn tap_too_slow_or_cancelled_or_moved() {
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        t.feed(PHASE_MOVE, 1, 12, 12, 800);
        assert_eq!(t.feed(PHASE_UP, 1, 10, 10, 701), None, "over 700 ms");
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        assert_eq!(
            t.feed(PHASE_UP, 1, 10, 10, 700),
            Some((10, 10)),
            "700 ms passes"
        );
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        t.feed(PHASE_CANCEL, 1, 10, 10, 10);
        assert_eq!(t.feed(PHASE_UP, 1, 10, 10, 20), None);
        // Up without down, and a different finger's up.
        let mut t = TapTracker::new();
        assert_eq!(t.feed(PHASE_UP, 4, 10, 10, 0), None);
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        assert_eq!(t.feed(PHASE_UP, 2, 10, 10, 10), None);
    }

    #[test]
    fn second_finger_cancels_tap() {
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        t.feed(PHASE_DOWN, 2, 300, 300, 50);
        assert_eq!(t.feed(PHASE_UP, 2, 300, 300, 80), None, "second finger up");
        assert_eq!(
            t.feed(PHASE_UP, 1, 100, 100, 100),
            None,
            "first finger poisoned"
        );
        // A clean tap afterwards still works.
        t.feed(PHASE_DOWN, 1, 100, 100, 200);
        assert_eq!(t.feed(PHASE_UP, 1, 100, 100, 250), Some((100, 100)));
    }

    #[test]
    fn pt_conversion_is_226ppi() {
        assert!((pt_to_px(11.0) - 11.0 * 226.0 / 72.0).abs() < 0.01);
        assert!((pt_to_px(72.0) - 226.0).abs() < 0.01);
        // It is not the Kindle conversion.
        assert!((pt_to_px(11.0) - 11.0 * 167.0 / 72.0).abs() > 1.0);
    }

    #[test]
    fn reader_settings_centred_measure_about_65_chars_at_default() {
        let s = reader_settings(1404, 1872, 11);
        assert_eq!(s.width, 1404);
        assert_eq!(s.margin_px, 162);
        assert!(
            s.bottom_px > folio_layout::FOOTER_PX,
            "own footer band, not the Kindle 30px"
        );
        let mut fonts = Fonts::new();
        let sample = "The quick brown fox jumps over the lazy dog while the library keeps";
        let w = fonts.measure_text(Face::Serif, s.size_px, sample);
        let content = s.width as f32 - 2.0 * s.margin_px as f32;
        // ~65 chars measured against the content width, within a loose band.
        let chars = sample.chars().count() as f32 * content / w;
        assert!(
            (55.0..=80.0).contains(&chars),
            "about {chars} chars per line"
        );
    }
}

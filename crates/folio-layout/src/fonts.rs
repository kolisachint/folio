//! Embedded fonts, shaping and glyph rasterization with swash (DESIGN §7.6).
//!
//! Five static Noto instances are embedded with `include_bytes!`: serif in
//! four styles for book text, and sans regular and bold for the UI chrome.
//! Bold italic is not shipped; it uses Bold.

use std::collections::HashMap;

use swash::scale::{image::Image, Render, ScaleContext, Source};
use swash::shape::ShapeContext;
use swash::zeno::Format;
use swash::FontRef;

use crate::canvas::Canvas;

static SERIF: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Regular.ttf");
static SERIF_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Italic.ttf");
static SERIF_BOLD: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Bold.ttf");
static SANS: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf");
static SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Bold.ttf");

/// Screen density of the Kindle 8th gen (DESIGN §7.9, "size is in points").
pub const PPI: f32 = 167.0;

/// Points to pixels at [`PPI`].
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PPI / 72.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Serif,
    SerifItalic,
    SerifBold,
    Sans,
    /// UI chrome: titles, row names, button labels, page label.
    SansBold,
}

impl Face {
    /// Body face for a run style. Bold wins over italic.
    pub fn for_style(bold: bool, italic: bool) -> Face {
        match (bold, italic) {
            (true, _) => Face::SerifBold,
            (false, true) => Face::SerifItalic,
            _ => Face::Serif,
        }
    }

    fn data(self) -> &'static [u8] {
        match self {
            Face::Serif => SERIF,
            Face::SerifItalic => SERIF_ITALIC,
            Face::SerifBold => SERIF_BOLD,
            Face::Sans => SANS,
            Face::SansBold => SANS_BOLD,
        }
    }

    fn font(self) -> FontRef<'static> {
        FontRef::from_index(self.data(), 0).expect("embedded font is valid")
    }
}

/// Vertical metrics in pixels. `descent` is positive (below the baseline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

impl LineMetrics {
    /// Baseline-to-baseline distance.
    pub fn height(&self) -> f32 {
        self.ascent + self.descent + self.line_gap
    }
}

struct Glyph {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    mask: Vec<u8>,
}

/// Shaping and raster state. One per app; not thread-safe.
pub struct Fonts {
    shape: ShapeContext,
    scale: ScaleContext,
    cache: HashMap<(Face, u32, u16), Option<Glyph>>,
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}

/// Cap on cached glyph masks; the cache is cleared when it is reached.
const CACHE_MAX: usize = 4096;

impl Fonts {
    pub fn new() -> Self {
        Fonts {
            shape: ShapeContext::new(),
            scale: ScaleContext::new(),
            cache: HashMap::new(),
        }
    }

    pub fn line_metrics(&self, face: Face, size_px: f32) -> LineMetrics {
        let m = face.font().metrics(&[]).scale(size_px);
        LineMetrics {
            ascent: m.ascent,
            descent: m.descent,
            line_gap: m.leading,
        }
    }

    /// Shape `text` and return (glyph id, x offset, y offset, advance) per glyph.
    fn shaped(&mut self, face: Face, size_px: f32, text: &str) -> Vec<(u16, f32, f32, f32)> {
        let mut out = Vec::new();
        let mut shaper = self.shape.builder(face.font()).size(size_px).build();
        shaper.add_str(text);
        shaper.shape_with(|c| {
            for g in c.glyphs {
                out.push((g.id, g.x, g.y, g.advance));
            }
        });
        out
    }

    /// Advance per byte of `text`: each cluster's advance is stored at its
    /// first byte, other bytes are 0. Shapes once, so widths of sub-ranges
    /// are prefix sums (kerning across a cut is ignored).
    pub fn byte_advances(&mut self, face: Face, size_px: f32, text: &str) -> Vec<f32> {
        let mut out = vec![0.0; text.len()];
        let mut shaper = self.shape.builder(face.font()).size(size_px).build();
        shaper.add_str(text);
        shaper.shape_with(|c| {
            let adv: f32 = c.glyphs.iter().map(|g| g.advance).sum();
            if let Some(slot) = out.get_mut(c.source.start as usize) {
                *slot += adv;
            }
        });
        out
    }

    /// Advance width of `text` in pixels.
    pub fn measure_text(&mut self, face: Face, size_px: f32, text: &str) -> f32 {
        self.shaped(face, size_px, text).iter().map(|g| g.3).sum()
    }

    /// Draw `text` with its baseline at `baseline_y`. Returns the advance.
    pub fn draw_text(
        &mut self,
        canvas: &mut Canvas,
        face: Face,
        size_px: f32,
        x: f32,
        baseline_y: f32,
        text: &str,
    ) -> f32 {
        let glyphs = self.shaped(face, size_px, text);
        let mut pen = x;
        for (id, gx, gy, adv) in glyphs {
            if let Some(g) = self.glyph(face, size_px, id) {
                let px = (pen + gx).round() as i32 + g.left;
                let py = (baseline_y - gy).round() as i32 - g.top;
                canvas.blend_mask(px, py, g.width, g.height, &g.mask);
            }
            pen += adv;
        }
        pen - x
    }

    /// Like [`Fonts::draw_text`], but the ink is `ink` (0 black, 136 grey,
    /// 255 white). Use it for grey meta text and for text on black.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_ink(
        &mut self,
        canvas: &mut Canvas,
        face: Face,
        size_px: f32,
        x: f32,
        baseline_y: f32,
        text: &str,
        ink: u8,
    ) -> f32 {
        let glyphs = self.shaped(face, size_px, text);
        let mut pen = x;
        for (id, gx, gy, adv) in glyphs {
            if let Some(g) = self.glyph(face, size_px, id) {
                let px = (pen + gx).round() as i32 + g.left;
                let py = (baseline_y - gy).round() as i32 - g.top;
                canvas.blend_ink(px, py, g.width, g.height, &g.mask, ink);
            }
            pen += adv;
        }
        pen - x
    }

    fn glyph(&mut self, face: Face, size_px: f32, id: u16) -> Option<&Glyph> {
        let key = (face, (size_px * 4.0).round() as u32, id);
        if !self.cache.contains_key(&key) {
            if self.cache.len() >= CACHE_MAX {
                self.cache.clear();
            }
            let mut scaler = self
                .scale
                .builder(face.font())
                .size(size_px)
                .hint(true)
                .build();
            let img: Option<Image> = Render::new(&[Source::Outline])
                .format(Format::Alpha)
                .render(&mut scaler, id);
            let g = img
                .filter(|i| i.placement.width > 0 && i.placement.height > 0)
                .map(|i| Glyph {
                    left: i.placement.left,
                    top: i.placement.top,
                    width: i.placement.width,
                    height: i.placement.height,
                    mask: i.data,
                });
            self.cache.insert(key, g);
        }
        self.cache.get(&key).and_then(|g| g.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_and_draws() {
        let mut f = Fonts::new();
        let px = pt_to_px(18.0);
        let a = f.measure_text(Face::Serif, px, "Hello");
        let b = f.measure_text(Face::Serif, px, "Hello world");
        assert!(a > 10.0 && b > a);
        let mut c = Canvas::new(300, 80);
        let adv = f.draw_text(&mut c, Face::Sans, px, 10.0, 50.0, "Hello");
        assert!((adv - f.measure_text(Face::Sans, px, "Hello")).abs() < 0.01);
        assert!(c.pixels.iter().any(|&p| p < 64), "some ink drawn");
        let m = f.line_metrics(Face::Serif, px);
        assert!(m.ascent > 0.0 && m.descent > 0.0);
    }
}

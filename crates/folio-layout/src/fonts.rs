//! Embedded fonts, shaping and glyph rasterization (DESIGN §7.6).
//!
//! Book text uses Noto Serif, Clear uses Noto Sans and Kids uses Andika.
//! The UI chrome uses Noto Sans. Every family has a Devanagari partner for
//! Hindi and Marathi titles and text: Noto Serif Devanagari, Noto Sans
//! Devanagari, and Baloo 2 for Kids. All fonts are static OFL instances
//! (see `assets/fonts/OFL.txt`).
//!
//! Latin runs are shaped and rasterized with swash. Devanagari runs are
//! shaped with harfrust (swash has no Indic shaper) and rasterized with
//! swash too. Clear and Kids have no italic file, so italic is a software
//! slant of [`SLANT_DEG`]. Devanagari has no italic file in any family, so
//! it is slanted the same way.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use harfrust::{Direction, Language, Script};
use swash::scale::{image::Image, Render, ScaleContext, Source};
use swash::shape::ShapeContext;
use swash::zeno::{Angle, Command, Format, PathData, Stroke, Transform};
use swash::FontRef;

use crate::canvas::Canvas;

static SERIF: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Regular.ttf");
static SERIF_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Italic.ttf");
static SERIF_BOLD: &[u8] = include_bytes!("../../../assets/fonts/NotoSerif-Bold.ttf");
static SANS: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf");
static SANS_BOLD: &[u8] = include_bytes!("../../../assets/fonts/NotoSans-Bold.ttf");
static ANDIKA: &[u8] = include_bytes!("../../../assets/fonts/Andika_400Regular.ttf");
static ANDIKA_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Andika_700Bold.ttf");
static DEVA_SERIF: &[u8] =
    include_bytes!("../../../assets/fonts/NotoSerifDevanagari_400Regular.ttf");
static DEVA_SERIF_BOLD: &[u8] =
    include_bytes!("../../../assets/fonts/NotoSerifDevanagari_700Bold.ttf");
static DEVA_SANS: &[u8] = include_bytes!("../../../assets/fonts/NotoSansDevanagari_400Regular.ttf");
static DEVA_SANS_BOLD: &[u8] =
    include_bytes!("../../../assets/fonts/NotoSansDevanagari_700Bold.ttf");
static BALOO: &[u8] = include_bytes!("../../../assets/fonts/Baloo2_400Regular.ttf");
static BALOO_BOLD: &[u8] = include_bytes!("../../../assets/fonts/Baloo2_700Bold.ttf");

/// Screen density of the Kindle 8th gen (DESIGN §7.9, "size is in points").
pub const PPI: f32 = 167.0;

/// Points to pixels at [`PPI`].
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PPI / 72.0
}

/// Slant of the synthetic italic, in degrees (top leans right).
pub const SLANT_DEG: f32 = 12.0;

/// Reader typeface family (DESIGN v6 "Book", "Clear", "Kids").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Family {
    /// Noto Serif.
    #[default]
    Book,
    /// Noto Sans.
    Clear,
    /// Andika.
    Kids,
}

/// A text face. The first group is the body faces of each family, which
/// [`Face::for_style`] picks from. The others are UI chrome (Noto Sans).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Serif,
    SerifItalic,
    SerifBold,
    Sans,
    /// Noto Sans with a synthetic slant (Clear italic).
    SansItalic,
    /// UI chrome: titles, row names, button labels, page label.
    SansBold,
    Andika,
    /// Andika with a synthetic slant (Kids italic).
    AndikaItalic,
    AndikaBold,
}

impl Face {
    /// Body face for a run style in `family`. Bold wins over italic.
    pub fn for_style(family: Family, bold: bool, italic: bool) -> Face {
        match (family, bold, italic) {
            (Family::Book, true, _) => Face::SerifBold,
            (Family::Book, false, true) => Face::SerifItalic,
            (Family::Book, false, false) => Face::Serif,
            (Family::Clear, true, _) => Face::SansBold,
            (Family::Clear, false, true) => Face::SansItalic,
            (Family::Clear, false, false) => Face::Sans,
            (Family::Kids, true, _) => Face::AndikaBold,
            (Family::Kids, false, true) => Face::AndikaItalic,
            (Family::Kids, false, false) => Face::Andika,
        }
    }

    /// The Latin font, and whether the glyphs are slanted in software.
    fn latin(self) -> (Font, bool) {
        match self {
            Face::Serif => (Font::SerifRegular, false),
            Face::SerifItalic => (Font::SerifItalic, false),
            Face::SerifBold => (Font::SerifBold, false),
            Face::Sans => (Font::SansRegular, false),
            Face::SansItalic => (Font::SansRegular, true),
            Face::SansBold => (Font::SansBold, false),
            Face::Andika => (Font::AndikaRegular, false),
            Face::AndikaItalic => (Font::AndikaRegular, true),
            Face::AndikaBold => (Font::AndikaBold, false),
        }
    }

    /// The Devanagari font for this face, and whether it is slanted.
    fn deva(self) -> (Font, bool) {
        match self {
            Face::Serif => (Font::DevaSerif, false),
            Face::SerifItalic => (Font::DevaSerif, true),
            Face::SerifBold => (Font::DevaSerifBold, false),
            Face::Sans => (Font::DevaSans, false),
            Face::SansItalic => (Font::DevaSans, true),
            Face::SansBold => (Font::DevaSansBold, false),
            Face::Andika => (Font::DevaBaloo, false),
            Face::AndikaItalic => (Font::DevaBaloo, true),
            Face::AndikaBold => (Font::DevaBalooBold, false),
        }
    }
}

/// One embedded font file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Font {
    SerifRegular,
    SerifItalic,
    SerifBold,
    SansRegular,
    SansBold,
    AndikaRegular,
    AndikaBold,
    DevaSerif,
    DevaSerifBold,
    DevaSans,
    DevaSansBold,
    DevaBaloo,
    DevaBalooBold,
}

impl Font {
    fn data(self) -> &'static [u8] {
        match self {
            Font::SerifRegular => SERIF,
            Font::SerifItalic => SERIF_ITALIC,
            Font::SerifBold => SERIF_BOLD,
            Font::SansRegular => SANS,
            Font::SansBold => SANS_BOLD,
            Font::AndikaRegular => ANDIKA,
            Font::AndikaBold => ANDIKA_BOLD,
            Font::DevaSerif => DEVA_SERIF,
            Font::DevaSerifBold => DEVA_SERIF_BOLD,
            Font::DevaSans => DEVA_SANS,
            Font::DevaSansBold => DEVA_SANS_BOLD,
            Font::DevaBaloo => BALOO,
            Font::DevaBalooBold => BALOO_BOLD,
        }
    }

    fn font_ref(self) -> FontRef<'static> {
        FontRef::from_index(self.data(), 0).expect("embedded font is valid")
    }
}

/// Which shaper a run goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Latin,
    Devanagari,
}

/// Whether `c` is written in Devanagari: the Devanagari block, its
/// extensions, and the joiners that shape conjuncts.
fn is_devanagari(c: char) -> bool {
    matches!(
        c as u32,
        0x0900..=0x097F | 0xA8E0..=0xA8FF | 0x1CD0..=0x1CFF | 0x200C | 0x200D
    )
}

/// Whether `text` contains any Devanagari char.
pub fn has_devanagari(text: &str) -> bool {
    text.chars().any(is_devanagari)
}

/// Spaces and punctuation: they follow the script around them.
fn is_neutral(c: char) -> bool {
    !is_devanagari(c)
        && (c.is_whitespace() || c.is_ascii_punctuation() || matches!(c as u32, 0x2000..=0x206F))
}

/// Split `text` into maximal runs of one script. A neutral char (space,
/// punctuation) joins Devanagari only when Devanagari is on both sides of
/// it, so "Page 3 पृष्ठ" gives a Latin run and a Devanagari run.
fn split_runs(text: &str) -> Vec<(Range<usize>, Kind)> {
    if text.is_ascii() {
        return vec![(0..text.len(), Kind::Latin)];
    }
    // 0 Latin, 1 Devanagari, 2 neutral (resolved below).
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut kinds: Vec<u8> = chars
        .iter()
        .map(|&(_, c)| {
            if is_devanagari(c) {
                1
            } else if is_neutral(c) {
                2
            } else {
                0
            }
        })
        .collect();
    let mut i = 0;
    while i < kinds.len() {
        if kinds[i] != 2 {
            i += 1;
            continue;
        }
        let start = i;
        while i < kinds.len() && kinds[i] == 2 {
            i += 1;
        }
        let before = start.checked_sub(1).map(|k| kinds[k]);
        let after = kinds.get(i).copied();
        let deva = before == Some(1) && after == Some(1);
        for k in &mut kinds[start..i] {
            *k = if deva { 1 } else { 0 };
        }
    }
    let mut runs: Vec<(Range<usize>, Kind)> = Vec::new();
    for (k, &(at, c)) in chars.iter().enumerate() {
        let kind = if kinds[k] == 1 {
            Kind::Devanagari
        } else {
            Kind::Latin
        };
        let end = at + c.len_utf8();
        match runs.last_mut() {
            Some((r, last)) if *last == kind => r.end = end,
            _ => runs.push((at..end, kind)),
        }
    }
    runs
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

/// A shaped glyph, positioned relative to the pen.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    font: Font,
    /// Software slant on rasterization.
    skew: bool,
    id: u16,
    /// Offsets from the pen, in pixels (y up).
    x: f32,
    y: f32,
    advance: f32,
    /// Byte offset in the text of the cluster this glyph belongs to.
    byte: usize,
}

/// harfrust state for one embedded Devanagari font, built once per font.
/// `font` parses the layout tables once and keeps them (harfrust caches the
/// shaping data on the font object). `plan` is the shape plan for Hindi:
/// left to right, Devanagari, no extra features. Both are reused for every run.
struct DevaShaper {
    font: harfrust::Font,
    plan: harfrust::ShapePlan,
    language: Option<Language>,
    /// Units per em. Shaping output is in font units, so this scales it.
    upem: f32,
}

impl DevaShaper {
    fn new(font: Font) -> Self {
        let font_ref = harfrust::Font::new(font.data(), 0).expect("embedded font is valid");
        let language = "hi".parse::<Language>().ok();
        let plan = harfrust::ShapePlan::new(
            &font_ref,
            Direction::LeftToRight,
            Some(Script::DEVANAGARI),
            language.as_ref(),
            &[],
        );
        let upem = f32::from(font_ref.units_per_em().max(1));
        DevaShaper {
            font: font_ref,
            plan,
            language,
            upem,
        }
    }
}

struct Glyph {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    mask: Vec<u8>,
}

/// One step of a glyph outline from [`Fonts::text_outline`], in pixels with
/// y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutlineStep {
    Move(f32, f32),
    Line(f32, f32),
    /// Control point, then end point.
    Quad([f32; 4]),
    /// Two control points, then the end point.
    Cubic([f32; 6]),
    Close,
}

/// Shaping and raster state. One per app; not thread-safe.
pub struct Fonts {
    shape: ShapeContext,
    scale: ScaleContext,
    /// harfrust data per Devanagari font, built once (see [`DevaShaper`]).
    hb: HashMap<Font, DevaShaper>,
    cache: HashMap<GlyphKey, Option<Glyph>>,
    /// Advances of words at [`WORD_PX`], per face: see [`Fonts::word_advances`].
    words: HashMap<Face, HashMap<Box<str>, Rc<[f32]>>>,
    words_n: usize,
    /// Parsed fonts. One [`FontRef`] per font, so that swash finds its own
    /// tables for it again; a new one each time would start from nothing.
    refs: HashMap<Font, FontRef<'static>>,
    /// Body-text contrast level (0 to 3); see [`Fonts::set_contrast`].
    contrast: u8,
    /// Coverage curve per level, built once in [`Fonts::new`]. The glyph
    /// cache stores raw coverage, so a level change needs no cache clear:
    /// the curve is applied when a mask is blended, never when it is made.
    contrast_tables: [[u8; 256]; 4],
}

/// Font, slanted, quarter-pixel size, glyph, darker.
type GlyphKey = (Font, bool, u32, u16, bool);

/// Size at which [`Fonts::word_advances`] measures; widths scale with size.
pub const WORD_PX: f32 = 1000.0;

/// Most words remembered with their widths; all are dropped past it.
const WORDS_MAX: usize = 24_000;

/// Width of the outline that darker text gets around each glyph.
const DARK_STROKE_PX: f32 = 0.9;

/// Coverage-curve exponent per body-text contrast level (0 to 3), applied
/// as `255 * (a/255)^exp` to a glyph's coverage `a` at blend time. Level 0
/// is the identity. Levels 1 to 3 were picked from renders at sizes 20 to
/// 40 in both body faces: thin strokes get clearly darker at every size,
/// and at 20 px no counter fills or matra gap closes even at level 3.
pub const CONTRAST_EXPONENTS: [f32; 4] = [1.0, 0.85, 0.70, 0.55];

/// The highest body-text contrast level ([`CONTRAST_EXPONENTS`] has one
/// entry per level, 0 included).
pub const CONTRAST_MAX: u8 = 3;

/// One coverage curve: 0 and 255 stay fixed, midtones rise toward full
/// coverage as `exp` drops below 1.
fn contrast_table(exp: f32) -> [u8; 256] {
    let mut table = [0u8; 256];
    for (a, t) in table.iter_mut().enumerate() {
        *t = (255.0 * (a as f32 / 255.0).powf(exp)).round() as u8;
    }
    table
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
            hb: HashMap::new(),
            cache: HashMap::new(),
            words: HashMap::new(),
            words_n: 0,
            refs: HashMap::new(),
            contrast: 0,
            contrast_tables: [
                contrast_table(CONTRAST_EXPONENTS[0]),
                contrast_table(CONTRAST_EXPONENTS[1]),
                contrast_table(CONTRAST_EXPONENTS[2]),
                contrast_table(CONTRAST_EXPONENTS[3]),
            ],
        }
    }

    /// The body-text contrast level (0 to 3); 0 is no curve.
    pub fn contrast(&self) -> u8 {
        self.contrast
    }

    /// Sets the body-text contrast level applied by
    /// [`Fonts::draw_text_body`]. A level above 3 is held at 3. The curve
    /// tables are built once in [`Fonts::new`], and the glyph cache stores
    /// raw coverage, so this costs nothing per glyph or per page turn.
    pub fn set_contrast(&mut self, level: u8) {
        self.contrast = level.min(CONTRAST_MAX);
    }

    pub fn line_metrics(&self, face: Face, size_px: f32) -> LineMetrics {
        let m = face.latin().0.font_ref().metrics(&[]).scale(size_px);
        LineMetrics {
            ascent: m.ascent,
            descent: m.descent,
            line_gap: m.leading,
        }
    }

    /// Shape `text` into positioned glyphs, one run at a time.
    fn shaped(&mut self, face: Face, size_px: f32, text: &str) -> Vec<Placed> {
        let mut out = Vec::new();
        for (range, kind) in split_runs(text) {
            let part = &text[range.clone()];
            match kind {
                Kind::Latin => self.shape_latin(face, size_px, part, range.start, &mut out),
                Kind::Devanagari => self.shape_deva(face, size_px, part, range.start, &mut out),
            }
        }
        out
    }

    /// How many glyphs of `text` are the font's missing-glyph box (`.notdef`,
    /// id 0) in `face`. Zero means every character has a glyph. Used by tests
    /// and checks; the screen never asks.
    pub fn missing_glyphs(&mut self, face: Face, size_px: f32, text: &str) -> usize {
        self.shaped(face, size_px, text)
            .iter()
            .filter(|g| g.id == 0)
            .count()
    }

    /// Shape a Latin run with swash. `base` is the run's byte offset.
    fn shape_latin(
        &mut self,
        face: Face,
        size_px: f32,
        text: &str,
        base: usize,
        out: &mut Vec<Placed>,
    ) {
        let (font, skew) = face.latin();
        let font_ref = *self.refs.entry(font).or_insert_with(|| font.font_ref());
        let mut shaper = self.shape.builder(font_ref).size(size_px).build();
        shaper.add_str(text);
        shaper.shape_with(|c| {
            for g in c.glyphs {
                out.push(Placed {
                    font,
                    skew,
                    id: g.id,
                    x: g.x,
                    y: g.y,
                    advance: g.advance,
                    byte: base + c.source.start as usize,
                });
            }
        });
    }

    /// Shape a Devanagari run with harfrust, as Hindi (LTR, Devanagari script).
    fn shape_deva(
        &mut self,
        face: Face,
        size_px: f32,
        text: &str,
        base: usize,
        out: &mut Vec<Placed>,
    ) {
        let (font, skew) = face.deva();
        let deva = self.hb.entry(font).or_insert_with(|| DevaShaper::new(font));
        let shaper = harfrust::ShaperFont::new(&deva.font);
        let mut buf = harfrust::Buffer::new();
        buf.push_str(text);
        buf.set_direction(Direction::LeftToRight);
        buf.set_script(Some(Script::DEVANAGARI));
        buf.set_language(deva.language.clone());
        let options = harfrust::ShapeOptions::new().plan(Some(&deva.plan));
        harfrust::shape(&shaper, &mut buf, options).expect("buffer matches its shape plan");
        let scale = size_px / deva.upem;
        for (info, p) in buf.glyph_infos().iter().zip(buf.glyph_positions()) {
            out.push(Placed {
                font,
                skew,
                id: info.glyph_id as u16,
                x: p.x_offset as f32 * scale,
                y: p.y_offset as f32 * scale,
                advance: p.x_advance as f32 * scale,
                byte: base + info.cluster as usize,
            });
        }
    }

    /// Advance per byte of `text`: each cluster's advance is stored at its
    /// first byte, other bytes are 0. Shapes once, so widths of sub-ranges
    /// are prefix sums (kerning across a cut is ignored).
    pub fn byte_advances(&mut self, face: Face, size_px: f32, text: &str) -> Vec<f32> {
        let mut out = vec![0.0; text.len()];
        for g in self.shaped(face, size_px, text) {
            if let Some(slot) = out.get_mut(g.byte) {
                *slot += g.advance;
            }
        }
        out
    }

    /// [`Fonts::byte_advances`] of one word at [`WORD_PX`], remembered: a
    /// book repeats its words, and a width grows in step with the size, so
    /// a new size, margin or line height shapes nothing again.
    pub fn word_advances(&mut self, face: Face, word: &str) -> Rc<[f32]> {
        if let Some(a) = self.words.get(&face).and_then(|m| m.get(word)) {
            return a.clone();
        }
        let a: Rc<[f32]> = self.byte_advances(face, WORD_PX, word).into();
        // A "word" of a broken file may be a page long: not worth keeping.
        if word.len() <= 64 {
            if self.words_n >= WORDS_MAX {
                self.words.clear();
                self.words_n = 0;
            }
            let m = self.words.entry(face).or_default();
            m.insert(word.into(), a.clone());
            self.words_n += 1;
        }
        a
    }

    /// How far right of the pen the ink of `text`'s first glyph starts.
    pub fn ink_left(&mut self, face: Face, size_px: f32, text: &str) -> f32 {
        let Some(g) = self.shaped(face, size_px, text).first().copied() else {
            return 0.0;
        };
        self.glyph(g.font, g.skew, size_px, g.id, false)
            .map_or(0.0, |m| m.left as f32)
    }

    /// Advance width of `text` in pixels.
    pub fn measure_text(&mut self, face: Face, size_px: f32, text: &str) -> f32 {
        self.shaped(face, size_px, text)
            .iter()
            .map(|g| g.advance)
            .sum()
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
        self.paint(
            canvas, face, size_px, x, baseline_y, text, None, false, false,
        )
    }

    /// Like [`Fonts::draw_text`], but black body text gets the coverage
    /// curve of the level set by [`Fonts::set_contrast`]: a glyph's coverage
    /// `a` is blended as `table[a]`, so thin strokes come out darker
    /// without growing. Level 0 draws exactly what [`Fonts::draw_text`]
    /// draws. This is for book body text only; the caller decides the
    /// scope, and nothing else in this crate applies the curve.
    pub fn draw_text_body(
        &mut self,
        canvas: &mut Canvas,
        face: Face,
        size_px: f32,
        x: f32,
        baseline_y: f32,
        text: &str,
    ) -> f32 {
        self.paint(
            canvas, face, size_px, x, baseline_y, text, None, false, true,
        )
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
        self.paint(
            canvas,
            face,
            size_px,
            x,
            baseline_y,
            text,
            Some(ink),
            false,
            false,
        )
    }

    /// Like [`Fonts::draw_text_ink`], a little bolder: every glyph gets a
    /// thin outline. Widths do not change, so no line breaks elsewhere.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_dark(
        &mut self,
        canvas: &mut Canvas,
        face: Face,
        size_px: f32,
        x: f32,
        baseline_y: f32,
        text: &str,
        ink: u8,
    ) -> f32 {
        self.paint(
            canvas,
            face,
            size_px,
            x,
            baseline_y,
            text,
            Some(ink),
            true,
            false,
        )
    }

    /// Shared body of the draw functions. `ink` None blends the glyph masks
    /// as black; `Some` blends them in that ink. `curve` blends black masks
    /// through this level's coverage table instead (see
    /// [`Fonts::draw_text_body`]); it never applies to inked text.
    #[allow(clippy::too_many_arguments)]
    fn paint(
        &mut self,
        canvas: &mut Canvas,
        face: Face,
        size_px: f32,
        x: f32,
        baseline_y: f32,
        text: &str,
        ink: Option<u8>,
        dark: bool,
        curve: bool,
    ) -> f32 {
        let glyphs = self.shaped(face, size_px, text);
        // Copied out (256 bytes, once per run) so the glyph cache can lend
        // its masks while a curve is applied.
        let table =
            (curve && self.contrast > 0).then(|| self.contrast_tables[self.contrast as usize]);
        let mut pen = x;
        for g in glyphs {
            if let Some(m) = self.glyph(g.font, g.skew, size_px, g.id, dark) {
                let px = (pen + g.x).round() as i32 + m.left;
                let py = (baseline_y - g.y).round() as i32 - m.top;
                match (ink, &table) {
                    (None, Some(table)) => {
                        canvas.blend_mask_mapped(px, py, m.width, m.height, &m.mask, table)
                    }
                    (None, None) => canvas.blend_mask(px, py, m.width, m.height, &m.mask),
                    (Some(v), _) => canvas.blend_ink(px, py, m.width, m.height, &m.mask, v),
                }
            }
            pen += g.advance;
        }
        pen - x
    }

    /// The outlines of `text` with its baseline starting at `(x, baseline_y)`:
    /// the shapes [`Fonts::draw_text`] fills, unhinted, for vector output
    /// (non-zero fill). Shaping is the same, so Hindi and Marathi join.
    pub fn text_outline(
        &mut self,
        face: Face,
        size_px: f32,
        x: f32,
        baseline_y: f32,
        text: &str,
    ) -> Vec<OutlineStep> {
        let glyphs = self.shaped(face, size_px, text);
        let slant = Transform::skew(Angle::from_degrees(SLANT_DEG), Angle::from_degrees(0.0));
        let mut out = Vec::new();
        let mut pen = x;
        for g in glyphs {
            let mut scaler = self
                .scale
                .builder(g.font.font_ref())
                .size(size_px)
                .hint(false)
                .build();
            if let Some(mut o) = scaler.scale_outline(g.id) {
                if g.skew {
                    o.transform(&slant);
                }
                let (ox, oy) = (pen + g.x, baseline_y - g.y);
                out.extend(o.path().commands().map(|c| match c {
                    Command::MoveTo(p) => OutlineStep::Move(ox + p.x, oy - p.y),
                    Command::LineTo(p) => OutlineStep::Line(ox + p.x, oy - p.y),
                    Command::QuadTo(a, p) => {
                        OutlineStep::Quad([ox + a.x, oy - a.y, ox + p.x, oy - p.y])
                    }
                    Command::CurveTo(a, b, p) => OutlineStep::Cubic([
                        ox + a.x,
                        oy - a.y,
                        ox + b.x,
                        oy - b.y,
                        ox + p.x,
                        oy - p.y,
                    ]),
                    Command::Close => OutlineStep::Close,
                }));
            }
            pen += g.advance;
        }
        out
    }

    fn glyph(
        &mut self,
        font: Font,
        skew: bool,
        size_px: f32,
        id: u16,
        dark: bool,
    ) -> Option<&Glyph> {
        let key = (font, skew, (size_px * 4.0).round() as u32, id, dark);
        if !self.cache.contains_key(&key) {
            if self.cache.len() >= CACHE_MAX {
                self.cache.clear();
            }
            let font_ref = *self.refs.entry(font).or_insert_with(|| font.font_ref());
            let mut scaler = self
                .scale
                .builder(font_ref)
                .size(size_px)
                .hint(true)
                .build();
            let slant = skew
                .then(|| Transform::skew(Angle::from_degrees(SLANT_DEG), Angle::from_degrees(0.0)));
            let mut draw = |outline: bool| -> Option<Glyph> {
                let mut r = Render::new(&[Source::Outline]);
                r.format(Format::Alpha).transform(slant);
                if outline {
                    r.style(Stroke::new(DARK_STROKE_PX));
                }
                let img: Option<Image> = r.render(&mut scaler, id);
                img.filter(|i| i.placement.width > 0 && i.placement.height > 0)
                    .map(|i| Glyph {
                        left: i.placement.left,
                        top: i.placement.top,
                        width: i.placement.width,
                        height: i.placement.height,
                        mask: i.data,
                    })
            };
            let mut g = draw(false);
            if dark {
                g = match (g, draw(true)) {
                    (Some(a), Some(b)) => Some(over(&a, &b)),
                    (a, b) => a.or(b),
                };
            }
            self.cache.insert(key, g);
        }
        self.cache.get(&key).and_then(|g| g.as_ref())
    }
}

/// Two masks of one glyph, one painted over the other.
fn over(a: &Glyph, b: &Glyph) -> Glyph {
    let left = a.left.min(b.left);
    let top = a.top.max(b.top);
    let right = (a.left + a.width as i32).max(b.left + b.width as i32);
    let bottom = (a.top - a.height as i32).min(b.top - b.height as i32);
    let (w, h) = ((right - left) as u32, (top - bottom) as u32);
    let mut mask = vec![0u8; (w * h) as usize];
    for g in [a, b] {
        let dx = (g.left - left) as usize;
        let dy = (top - g.top) as usize;
        for (y, row) in g.mask.chunks_exact(g.width as usize).enumerate() {
            let at = (y + dy) * w as usize + dx;
            for (d, s) in mask[at..at + row.len()].iter_mut().zip(row) {
                let (p, q) = (255 - u32::from(*d), 255 - u32::from(*s));
                *d = (255 - p * q / 255) as u8;
            }
        }
    }
    Glyph {
        left,
        top,
        width: w,
        height: h,
        mask,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(f: &mut Fonts, face: Face, text: &str) -> Vec<u16> {
        f.shaped(face, 40.0, text).iter().map(|g| g.id).collect()
    }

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

    #[test]
    fn contrast_tables_are_curves_that_only_darken() {
        let f = Fonts::new();
        assert_eq!(f.contrast(), 0, "the default is no curve");
        for (level, table) in f.contrast_tables.iter().enumerate() {
            assert_eq!(table[0], 0, "level {level}");
            assert_eq!(table[255], 255, "level {level}");
            assert!(
                table.windows(2).all(|w| w[0] <= w[1]),
                "level {level} is monotonic"
            );
            for (a, t) in table.iter().enumerate() {
                assert!(*t >= a as u8, "level {level} never lightens {a}");
            }
        }
        assert_eq!(f.contrast_tables[0][128], 128, "level 0 is the identity");
        assert!(
            f.contrast_tables[1][128] < f.contrast_tables[2][128]
                && f.contrast_tables[2][128] < f.contrast_tables[3][128],
            "higher levels darken more"
        );
    }

    #[test]
    fn contrast_level_zero_draws_exactly_like_plain_text() {
        for text in ["Reading in margins, millimetres", "पतली रेखाएँ और मोटे अक्षर"]
        {
            let mut f = Fonts::new();
            let mut plain = Canvas::new(500, 90);
            let mut body = Canvas::new(500, 90);
            f.draw_text(&mut plain, Face::Serif, 34.0, 10.0, 60.0, text);
            f.draw_text_body(&mut body, Face::Serif, 34.0, 10.0, 60.0, text);
            assert_eq!(plain.pixels, body.pixels, "level 0: {text}");
        }
    }

    #[test]
    fn contrast_darkens_body_text_and_never_lightens_it() {
        for level in [1u8, 2, 3] {
            let mut f = Fonts::new();
            let mut plain = Canvas::new(500, 90);
            let mut body = Canvas::new(500, 90);
            f.draw_text(
                &mut plain,
                Face::Sans,
                20.0,
                10.0,
                60.0,
                "millimetres in fine print",
            );
            f.set_contrast(level);
            assert_eq!(f.contrast(), level);
            f.draw_text_body(
                &mut body,
                Face::Sans,
                20.0,
                10.0,
                60.0,
                "millimetres in fine print",
            );
            assert!(
                body.pixels.iter().zip(&plain.pixels).all(|(b, p)| b <= p),
                "level {level} only darkens"
            );
            assert!(
                body.pixels.iter().zip(&plain.pixels).any(|(b, p)| b < p),
                "level {level} darkens something"
            );
            // Inked text is not curved, whatever the level.
            let mut inked = Canvas::new(500, 90);
            f.draw_text_ink(&mut inked, Face::Sans, 20.0, 10.0, 60.0, "millimetres", 136);
            let mut inked_plain = Canvas::new(500, 90);
            Fonts::new().draw_text_ink(
                &mut inked_plain,
                Face::Sans,
                20.0,
                10.0,
                60.0,
                "millimetres",
                136,
            );
            assert_eq!(
                inked.pixels, inked_plain.pixels,
                "grey ink ignores the curve"
            );
        }
    }

    #[test]
    fn contrast_level_is_held_at_the_maximum() {
        let mut f = Fonts::new();
        f.set_contrast(99);
        assert_eq!(f.contrast(), CONTRAST_MAX);
    }

    #[test]
    fn text_outline_covers_the_same_place_as_the_drawn_text() {
        let mut f = Fonts::new();
        for text in ["Answer page 2", "गणित, पृष्ठ 2"] {
            let o = f.text_outline(Face::Sans, 40.0, 10.0, 60.0, text);
            let w = f.measure_text(Face::Sans, 40.0, text);
            let ends: Vec<(f32, f32)> =
                o.iter()
                    .filter_map(|s| match *s {
                        OutlineStep::Move(x, y) | OutlineStep::Line(x, y) => Some((x, y)),
                        OutlineStep::Quad([_, _, x, y])
                        | OutlineStep::Cubic([_, _, _, _, x, y]) => Some((x, y)),
                        OutlineStep::Close => None,
                    })
                    .collect();
            assert!(ends.len() > 50, "{text}: outlines found");
            let hi = ends.iter().fold(0.0f32, |m, p| m.max(p.0));
            assert!(hi > w * 0.9 && hi < 10.0 + w + 5.0, "{text}: {hi} of {w}");
            assert!(ends.iter().all(|p| p.1 > 5.0 && p.1 < 80.0), "{text}");
        }
    }

    #[test]
    fn family_picks_body_faces() {
        assert_eq!(Face::for_style(Family::Book, false, false), Face::Serif);
        assert_eq!(
            Face::for_style(Family::Book, false, true),
            Face::SerifItalic
        );
        assert_eq!(Face::for_style(Family::Book, true, true), Face::SerifBold);
        assert_eq!(Face::for_style(Family::Clear, false, false), Face::Sans);
        assert_eq!(
            Face::for_style(Family::Clear, false, true),
            Face::SansItalic
        );
        assert_eq!(Face::for_style(Family::Kids, false, false), Face::Andika);
        assert_eq!(Face::for_style(Family::Kids, true, false), Face::AndikaBold);
        assert_eq!(Family::default(), Family::Book);
    }

    #[test]
    fn runs_split_by_script() {
        let text = "Page 3 पृष्ठ";
        let runs = split_runs(text);
        assert_eq!(runs.len(), 2, "{runs:?}");
        assert_eq!(&text[runs[0].0.clone()], "Page 3 ");
        assert_eq!(runs[0].1, Kind::Latin);
        assert_eq!(&text[runs[1].0.clone()], "पृष्ठ");
        assert_eq!(runs[1].1, Kind::Devanagari);
        // Space and danda between two Devanagari words stay Devanagari.
        let one = "प्यासा कौआ।";
        assert_eq!(split_runs(one).len(), 1);
        assert_eq!(split_runs("").len(), 1);
    }

    #[test]
    fn devanagari_has_no_notdef_in_any_font() {
        let words = [
            "क्षत्रिय",
            "प्यासा",
            "र्क",
            "कि",
            "श्रृंखला",
            "त्र",
            "पृष्ठ ३",
            "Page 3 पृष्ठ",
        ];
        let mut f = Fonts::new();
        for face in [
            Face::Serif,
            Face::SerifBold,
            Face::Sans,
            Face::SansBold,
            Face::Andika,
            Face::AndikaBold,
        ] {
            for w in words {
                let g = ids(&mut f, face, w);
                assert!(!g.is_empty(), "{w}");
                assert!(!g.contains(&0), "{face:?} {w}: .notdef in {g:?}");
            }
        }
    }

    #[test]
    fn conjuncts_make_fewer_glyphs_than_chars() {
        let mut f = Fonts::new();
        for face in [Face::Serif, Face::Sans, Face::Andika] {
            for w in ["क्षत्रिय", "श्रृंखला", "त्र"] {
                let chars = w.chars().count();
                let n = ids(&mut f, face, w).len();
                assert!(n < chars, "{face:?} {w}: {n} glyphs for {chars} chars");
            }
        }
    }

    #[test]
    fn i_matra_glyph_precedes_its_consonant() {
        // "कि" is ka + vowel sign i. The sign is written before the consonant,
        // so the glyph order is [sign, ka] and the last glyph is ka alone.
        let mut f = Fonts::new();
        for face in [Face::Serif, Face::Sans, Face::Andika] {
            let ka = ids(&mut f, face, "क");
            let ki = ids(&mut f, face, "कि");
            assert_eq!(ki.len(), 2, "{face:?}: {ki:?}");
            assert_eq!(ki[1], ka[0], "{face:?}: consonant comes last");
            assert_ne!(ki[0], ka[0], "{face:?}: sign is its own glyph");
        }
    }

    #[test]
    fn byte_advances_sum_to_measure() {
        let mut f = Fonts::new();
        let text = "Page 3 पृष्ठ";
        let adv: f32 = f.byte_advances(Face::Serif, 30.0, text).iter().sum();
        let m = f.measure_text(Face::Serif, 30.0, text);
        assert!((adv - m).abs() < 0.01, "{adv} vs {m}");
    }

    #[test]
    fn cluster_advance_sits_on_a_char_start() {
        let mut f = Fonts::new();
        let text = "कि";
        let adv = f.byte_advances(Face::Serif, 30.0, text);
        for (i, a) in adv.iter().enumerate() {
            if *a != 0.0 {
                assert!(text.is_char_boundary(i), "advance at byte {i}");
            }
        }
    }

    #[test]
    fn italic_slants_to_the_right_at_the_top() {
        // The top of a slanted "l" sits further right than its foot.
        let mut f = Fonts::new();
        let mut upright = Canvas::new(80, 80);
        let mut slanted = Canvas::new(80, 80);
        f.draw_text(&mut upright, Face::Sans, 48.0, 10.0, 60.0, "l");
        f.draw_text(&mut slanted, Face::SansItalic, 48.0, 10.0, 60.0, "l");
        let centre = |c: &Canvas, y0: u32, y1: u32| {
            let (mut sum, mut n) = (0u64, 0u64);
            for y in y0..y1 {
                for x in 0..c.width {
                    let ink = 255 - c.pixels[(y * c.width + x) as usize] as u64;
                    sum += ink * x as u64;
                    n += ink;
                }
            }
            sum as f64 / n.max(1) as f64
        };
        let top = centre(&slanted, 10, 35);
        let foot = centre(&slanted, 40, 60);
        assert!(top > foot + 1.0, "top {top} foot {foot}");
        let up_top = centre(&upright, 10, 35);
        let up_foot = centre(&upright, 40, 60);
        assert!((up_top - up_foot).abs() < 0.5, "{up_top} {up_foot}");
    }

    #[test]
    fn latin_and_devanagari_use_different_fonts() {
        // Glyph ids are per font, so the two scripts must not share a font.
        let mut f = Fonts::new();
        let a = f.shaped(Face::Serif, 30.0, "a");
        let d = f.shaped(Face::Serif, 30.0, "प");
        assert_ne!(a[0].font, d[0].font);
    }

    /// FNV-1a 64 over the glyph output of a fixed corpus: each glyph's font,
    /// id, offsets, advance and cluster byte, as bits (exact, no rounding).
    fn glyph_golden_hash(f: &mut Fonts) -> u64 {
        const CORPUS: [&str; 24] = [
            "नमस्ते दुनिया",
            "क्षत्रिय क्षेत्र यज्ञ विज्ञान श्रद्धा",
            "कर्म धर्म सूर्य गर्म",
            "क्रम क्रोध क्रिया त्रिभुज",
            "ज़रूर क़िला ड़ाल ख़बर ग़ज़ल",
            "प्रिय क्रिकेट हँसना माँ चाँद",
            "दुःख प्रातः अंतः",
            "१२३४५६७८९० 2024 ।",
            "क्‍ष ज्‌ञ र्‍या कार्‍या",
            "कळ जळ वाळू मळा",
            "मी मराठी बोलतो.",
            "ब्राह्मण तुम्ही ह्म",
            "Hello दुनिया, Folio ई-बुक",
            "ा ि ् ं ः",
            "कि की कु कू कृ के कै को कौ",
            "ऋषी कृपा तृप्ती ऑफिस",
            "प्रि क्रि ग्रि ल्ल्य",
            "श्री गणेशाय नमः",
            "शिवाजी महाराजांचा जयजयकार",
            "स्त्री पुरुष बालक वृद्ध",
            "सूरज पूर्व में उगता है।",
            "यज्ञ विज्ञान अज्ञान प्रज्ञा",
            "नदीला पूर येतो.",
            "Read the book, ज्ञान 100%",
        ];
        const FACES: [Face; 6] = [
            Face::Serif,
            Face::SerifBold,
            Face::SerifItalic,
            Face::Sans,
            Face::Andika,
            Face::AndikaBold,
        ];
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for b in bytes {
                h ^= *b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for face in FACES {
            for size in [30.0_f32, 56.0] {
                for text in CORPUS {
                    for g in f.shaped(face, size, text) {
                        let line = format!(
                            "{:?} {:?} {} {:08x} {:08x} {:08x} {}\n",
                            face,
                            g.font,
                            g.id,
                            g.x.to_bits(),
                            g.y.to_bits(),
                            g.advance.to_bits(),
                            g.byte
                        );
                        eat(line.as_bytes());
                    }
                }
            }
        }
        h
    }

    /// Pins the glyph output of [`glyph_golden_hash`]. A different shaper or
    /// shaping setting changes it; update only after checking the new glyphs.
    #[test]
    fn devanagari_glyph_output_is_pinned() {
        // Computed with the rustybuzz shaper (before the harfrust swap).
        const EXPECTED: u64 = 0x9d4c_1850_dd13_1a9f;
        let got = glyph_golden_hash(&mut Fonts::new());
        assert_eq!(got, EXPECTED, "glyph golden hash changed: {got:#018x}");
    }
}

//! Block layout and lazy pagination (DESIGN §7.2, §7.5, §7.9).
//!
//! A chapter is laid out one top-level block at a time, starting from a
//! stored position, only until one page is full. There is no pagination
//! cache. [`page_starts`] walks a whole chapter for backward paging.
//!
//! Positions are `(block, char)`: a top-level block index and a count of
//! chars into it, consistent with [`Block::text_len`]. List markers and
//! table separators count 0; images and rules count 1.
//!
//! Look (DESIGN v6, from the prototype's `.rt` CSS): line height 1.42 em
//! (1.7 when roomy), paragraphs indented 1.3 em on the first line, no gap
//! between paragraphs unless roomy, headings 1.15 em bold (levels 1 and 2,
//! centred) or 1.05 em bold (levels 3 to 6, left). Text is justified only
//! for body sizes up to 30 px, not in Kids, not for Devanagari, and when
//! the setting allows it. Lines from a block with Devanagari get 0.2 em
//! more height so the matras do not touch the line above.

use folio_doc::{Block, Chapter, Run, Style};

use crate::canvas::{quantize16, Canvas};
use crate::fonts::{has_devanagari, Face, Family, Fonts, LineMetrics};
use crate::linebreak::{break_lines_with, Limits};

mod fine;
pub use fine::{opening_title, title_size, Fine, LABEL_PX};

/// `(top-level block index, char offset in that block)`.
pub type Pos = (u32, u32);

/// Largest body size (px) that is justified. Bigger text stays ragged.
const JUSTIFY_MAX_PX: f32 = 30.0;

/// First-line indent of a paragraph, in ems of the body size.
const INDENT_EM: f32 = 1.3;

/// Most extra width a justified space may take, as a fraction of a normal
/// space (so a space may grow to 4x normal). A line left ragged in the middle of a
/// paragraph looks like its end, so this is generous.
const JUSTIFY_MAX_EXTRA: f32 = 3.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Body font size in pixels: one of the reader's Aa steps (20 to 56 px in
    /// the app, default 26).
    pub size_px: f32,
    /// Left and right margin in pixels.
    pub margin_px: u32,
    /// Top margin in pixels.
    pub top_px: u32,
    /// Band at the bottom of the page left for the footer, in pixels (`FOOTER_PX`).
    /// The app's own footer is drawn over it in `views::reader`.
    pub bottom_px: u32,
    pub width: u32,
    pub height: u32,
    /// Typeface family of the body text.
    pub family: Family,
    /// Roomy spacing: taller lines, no indent, a gap after paragraphs.
    pub roomy: bool,
    /// Justify body text when the size and family allow it.
    pub justify: bool,
}

/// Height of the band at the bottom of a reader page that text does not
/// enter (the page's footer is drawn there by the app). `fit`/`wrap` use it
/// only to know where the text ends; the bar at its top edge is 2 px.
pub const FOOTER_PX: u32 = 30;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            size_px: 26.0,
            margin_px: 12,
            top_px: 6,
            bottom_px: FOOTER_PX,
            width: 600,
            height: 800,
            family: Family::Book,
            roomy: false,
            justify: true,
        }
    }
}

/// Optional page style layered over [`Settings`] by new paginate
/// entry points (`paginate_from_styled` / `paginate_cached_styled`).
/// The default style reproduces the Kindle setting byte-for-byte:
/// the old entry points pass it implicitly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageStyle {
    /// Justify at every body size (the default caps at 30 px).
    pub justify_all_sizes: bool,
    /// Max extra per space as a multiple of a normal space width;
    /// 0 = the default [`JUSTIFY_MAX_EXTRA`]. Beyond it the line is
    /// left ragged (no hyphenation is inserted).
    pub justify_max_extra: f32,
    /// No gap after a level 1/2 heading (a chapter title).
    pub no_gap_after_title: bool,
    /// First-line paragraph indent in ems; 0 = default (1.3 em).
    pub indent_em: f32,
    /// Body line-height factor; 0 = default (roomy-aware).
    pub line_factor: f32,
    /// Devanagari line-height factor (replaces the +0.2 em bonus);
    /// 0 = default bonus.
    pub deva_line_factor: f32,
    /// Drop-initial indent: the first `drop_indent_lines` lines of a
    /// chapter's first paragraph are indented by this many px, and
    /// its initial letter (see [`drop_initial`]) is left to the
    /// caller to draw in the space. 0 = off.
    pub drop_indent_px: f32,
    pub drop_indent_lines: usize,
    /// Scale for the first word of a chapter's first paragraph when
    /// it is Devanagari (bold, same baseline, line height unchanged);
    /// 0 = off.
    pub hindi_first_word_scale: f32,
    /// Absolute left edge of the text box; -1 = `Settings.margin_px`.
    /// With `content_w_px` this moves the box without changing its
    /// measure, so line and page breaks are unaffected.
    pub left_px: i32,
    /// Text measure in px; 0 = `Settings` width minus both margins.
    pub content_w_px: f32,
    /// Chapter opening: the level 1/2 headings a chapter starts with
    /// are set flush left at this scale (regular weight, lines 1.5
    /// high) and followed by one empty body line. When there are two
    /// or more, the first is the chapter's name: 0.88 em, gray. A
    /// paragraph that repeats the title is left out. 0 = off.
    pub opening_title_scale: f32,
    /// Height kept free above a chapter's first line, for a chapter
    /// name the caller draws itself. Only with `opening_title_scale`.
    pub opening_name_px: f32,
    /// Fewest lines the first paragraph must fill to get its initial
    /// (Latin), or its big first word (Devanagari); 0 = any. The lines
    /// beside an initial then also stay on one page.
    pub initial_min_lines: usize,
    pub big_word_min_lines: usize,
    /// Images no larger than this on both sides (logos) keep their own
    /// size, and larger ones are enlarged smoothly. Half of it counts
    /// where a chapter has three images or more: those are pictures.
    /// 0 = off: every image is enlarged up to 2 times.
    pub small_image_px: u32,
    /// A chapter that is one picture with at most a few lines fills the
    /// page: the picture takes the room the text leaves, and both are
    /// centred. This is the picture's left edge and largest width; a
    /// width of 0 = off.
    pub picture_left_px: f32,
    pub picture_w_px: f32,
    /// Set the text like a printed book: see [`Fine`]. `None` = off.
    pub fine: Option<Fine>,
}

/// Size of the chapter name above an opening title, in ems.
pub const OPENING_NAME_EM: f32 = 0.88;
/// Gray of the chapter name.
const OPENING_NAME_INK: u8 = 68;
/// Line height of an opening title, in its own size.
const OPENING_TITLE_LH: f32 = 1.5;

/// How many level 1/2 headings `ch` starts with.
pub fn opening_headings(ch: &Chapter) -> usize {
    ch.blocks
        .iter()
        .take_while(|b| matches!(b, Block::Heading { level, .. } if *level <= 2))
        .count()
}

/// Whether block `b` is a paragraph that only repeats a heading above
/// it (Alice opens with a heading, then the title again as text).
pub fn repeats_title(ch: &Chapter, b: usize) -> bool {
    let Some(Block::Paragraph(runs)) = ch.blocks.get(b) else {
        return false;
    };
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    let t = text.trim().to_lowercase();
    ch.blocks[..b].iter().any(|x| match x {
        Block::Heading { text, .. } => {
            let h: String = text.iter().map(|r| r.text.as_str()).collect();
            h.trim().to_lowercase().ends_with(&t)
        }
        _ => false,
    })
}

impl Default for PageStyle {
    fn default() -> Self {
        PageStyle {
            justify_all_sizes: false,
            justify_max_extra: 0.0,
            no_gap_after_title: false,
            indent_em: 0.0,
            line_factor: 0.0,
            deva_line_factor: 0.0,
            drop_indent_px: 0.0,
            drop_indent_lines: 0,
            hindi_first_word_scale: 0.0,
            left_px: -1,
            content_w_px: 0.0,
            opening_title_scale: 0.0,
            opening_name_px: 0.0,
            initial_min_lines: 0,
            big_word_min_lines: 0,
            small_image_px: 0,
            picture_left_px: 0.0,
            picture_w_px: 0.0,
            fine: None,
        }
    }
}

impl PageStyle {
    fn justify_extra(&self) -> f32 {
        if self.justify_max_extra > 0.0 {
            self.justify_max_extra
        } else {
            JUSTIFY_MAX_EXTRA
        }
    }
}

/// The drop initial of a chapter's first paragraph: an ASCII letter
/// A-Z, optionally preceded by opening quotation marks (left out of
/// the initial). Returns the letter and how many chars to skip in
/// the text (quotes + letter). Digits, Hindi and anything else:
/// `None` — normal text, no initial.
pub fn drop_initial(text: &str) -> Option<(char, usize)> {
    let mut it = text.chars().peekable();
    let mut skip = 0usize;
    while matches!(it.peek(), Some(c) if matches!(c, '\u{201c}' | '\u{2018}' | '"' | '\'' | '\u{00ab}' | '\u{2039}'))
    {
        it.next();
        skip += 1;
    }
    let c = it.next()?;
    if c.is_ascii_alphabetic() {
        Some((c, skip + 1))
    } else {
        None
    }
}

impl Settings {
    fn content_w(&self) -> f32 {
        self.width.saturating_sub(2 * self.margin_px) as f32
    }
    fn content_h(&self) -> f32 {
        self.height.saturating_sub(self.top_px + self.bottom_px) as f32
    }
}

/// Decoded 8-bit gray image, 255 = white.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayImage {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

/// Supplies decoded images by the `src` the parser resolved.
pub trait ImageSource {
    fn load(&mut self, src: &str) -> Option<GrayImage>;

    /// The size of what `load` would return. Measuring pages
    /// ([`page_starts`], [`measure_cached`]) asks only this.
    fn size(&mut self, src: &str) -> Option<(u32, u32)> {
        self.load(src).map(|i| (i.w, i.h))
    }
}

/// An [`ImageSource`] with no images; every image shows its alt text.
pub struct NoImages;

impl ImageSource for NoImages {
    fn load(&mut self, _src: &str) -> Option<GrayImage> {
        None
    }
}

#[derive(Clone)]
enum Op {
    /// `x` absolute; baseline is the line's ascent.
    Text {
        face: Face,
        size: f32,
        x: f32,
        /// `x` plus this run's advance width.
        end_x: f32,
        /// Counted char offset in the block at the run's first char;
        /// `None` for uncounted text (list markers, image alt text).
        char: Option<u32>,
        text: String,
        /// 0 is black, as for all text but a chapter's name.
        ink: u8,
        /// Baseline moved down from the line's own (a drop initial).
        dy: f32,
        /// Drawn a little bolder ([`Fine::dark`]).
        dark: bool,
        /// Book body text, eligible for the contrast curve at render time.
        /// Omitted from the Debug form with the other hit-testing fields.
        body: bool,
    },
    /// `dy` relative to the line top.
    Rect {
        x: f32,
        dy: f32,
        w: f32,
        h: f32,
        v: u8,
    },
    Image {
        x: f32,
        img: GrayImage,
    },
}

#[derive(Clone)]
struct Line {
    /// Top-level block this line belongs to; set when a page is assembled
    /// (0 until then). Read-only geometry for hit-testing; rendering
    /// does not use it.
    block: u32,
    pos: u32,
    /// Height of the line box.
    height: f32,
    /// Baseline offset from the top of the line box.
    ascent: f32,
    /// Top margin of the block; set on its first line only. Collapses
    /// with the bottom margin of the block before (the larger wins).
    gap_before: f32,
    /// Bottom margin of the block; set on its last line only.
    gap_after: f32,
    /// Cannot start a page: it has no counted chars of its own.
    glued: bool,
    /// This many lines, from this one on, stay on one page (0 or 1: one).
    keep: usize,
    ops: Vec<Op>,
}

// Manual Debug impls that omit the hit-testing fields (`Op::Text`'s
// `end_x`/`char`, `Line`'s `block`), so a page's Debug form -- and the
// pinned pagination hash over it -- is exactly what it was before
// those fields existed.
impl std::fmt::Debug for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Op::Text {
                face,
                size,
                x,
                text,
                ..
            } => f
                .debug_struct("Text")
                .field("face", face)
                .field("size", size)
                .field("x", x)
                .field("text", text)
                .finish(),
            Op::Rect { x, dy, w, h, v } => f
                .debug_struct("Rect")
                .field("x", x)
                .field("dy", dy)
                .field("w", w)
                .field("h", h)
                .field("v", v)
                .finish(),
            Op::Image { x, img } => f
                .debug_struct("Image")
                .field("x", x)
                .field("img", img)
                .finish(),
        }
    }
}

impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Line")
            .field("pos", &self.pos)
            .field("height", &self.height)
            .field("ascent", &self.ascent)
            .field("gap_before", &self.gap_before)
            .field("gap_after", &self.gap_after)
            .field("glued", &self.glued)
            .field("ops", &self.ops)
            .finish()
    }
}

/// One laid-out page. `end` is the start of the next page.
#[derive(Debug, Clone)]
pub struct Page {
    pub start: Pos,
    pub end: Pos,
    pub at_chapter_end: bool,
    /// (y of line top, relative to the content area top; line)
    lines: Vec<(f32, Line)>,
    origin: (f32, f32),
}

/// One counted text run on a page: where it sits and which chars of
/// its block it shows. Read-only geometry for hit-testing (pen
/// highlights); rendering does not use it.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpan {
    /// Left edge in canvas pixels.
    pub x: f32,
    /// Right edge (`x` plus the run's advance width).
    pub end_x: f32,
    pub face: Face,
    pub size: f32,
    /// Counted char offset in the block at the run's first char.
    pub char: u32,
    pub text: String,
}

/// One laid-out text line on a page, with its counted spans in order.
#[derive(Debug, Clone, PartialEq)]
pub struct PageTextLine {
    /// Top-level block index the line belongs to.
    pub block: u32,
    /// Canvas y of the line top.
    pub y_top: f32,
    /// Line box height in pixels.
    pub height: f32,
    pub spans: Vec<TextSpan>,
}

impl Page {
    /// Counted text lines of this page, top to bottom, for mapping a
    /// pixel back to a text position. Lines with no counted text
    /// (images, rules, list markers alone) are left out.
    pub fn text_lines(&self) -> Vec<PageTextLine> {
        let mut out = Vec::new();
        for (y, line) in &self.lines {
            let spans: Vec<TextSpan> = line
                .ops
                .iter()
                .filter_map(|op| match op {
                    Op::Text {
                        face,
                        size,
                        x,
                        end_x,
                        char: Some(ch),
                        text,
                        ..
                    } => Some(TextSpan {
                        x: *x,
                        end_x: *end_x,
                        face: *face,
                        size: *size,
                        char: *ch,
                        text: text.clone(),
                    }),
                    _ => None,
                })
                .collect();
            if !spans.is_empty() {
                out.push(PageTextLine {
                    block: line.block,
                    y_top: self.origin.1 + y,
                    height: line.height,
                    spans,
                });
            }
        }
        out
    }

    /// Canvas y of the baseline of each line of [`Page::text_lines`].
    pub fn text_baselines(&self) -> Vec<f32> {
        self.lines
            .iter()
            .filter(|(_, l)| {
                l.ops
                    .iter()
                    .any(|op| matches!(op, Op::Text { char: Some(_), .. }))
            })
            .map(|(y, l)| (self.origin.1 + y + l.ascent).round())
            .collect()
    }
}

struct Ctx<'a> {
    fonts: &'a mut Fonts,
    images: &'a mut dyn ImageSource,
    /// Body size in px.
    px: f32,
    content_h: f32,
    margin: f32,
    content_w: f32,
    family: Family,
    roomy: bool,
    /// Setting on, size at most [`JUSTIFY_MAX_PX`], and not Kids.
    justify: bool,
    style: PageStyle,
    /// Tallest image; less for the logos on a picture page.
    image_h: f32,
    /// Only heights are wanted: images are sized, not decoded.
    measure: bool,
}

impl<'a> Ctx<'a> {
    #[allow(dead_code)]
    fn new(fonts: &'a mut Fonts, images: &'a mut dyn ImageSource, s: &Settings) -> Self {
        Self::with_style(fonts, images, s, PageStyle::default())
    }

    fn with_style(
        fonts: &'a mut Fonts,
        images: &'a mut dyn ImageSource,
        s: &Settings,
        style: PageStyle,
    ) -> Self {
        let mut margin = s.margin_px as f32;
        let mut content_w = s.content_w();
        if style.left_px >= 0 {
            margin = style.left_px as f32;
        }
        if style.content_w_px > 0.0 {
            content_w = style.content_w_px;
        }
        Ctx {
            fonts,
            images,
            px: s.size_px,
            content_h: s.content_h(),
            margin,
            content_w,
            family: s.family,
            roomy: s.roomy,
            justify: s.justify && style.fine.is_some()
                || s.justify
                    && s.family != Family::Kids
                    && (style.justify_all_sizes || s.size_px <= JUSTIFY_MAX_PX),
            style,
            image_h: s.content_h(),
            measure: false,
        }
    }

    /// Body line height as a multiple of the body size.
    fn line_factor(&self) -> f32 {
        if self.style.line_factor > 0.0 {
            self.style.line_factor
        } else if self.roomy {
            1.7
        } else {
            1.42
        }
    }

    /// Regular body face of the family.
    fn body_face(&self) -> Face {
        Face::for_style(self.family, false, false)
    }
}

/// How a line is placed across the width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Centre,
    /// Stretch the spaces of every line but the last.
    Justify,
}

/// How text is set: size, line height, alignment and first-line indent.
#[derive(Debug, Clone, Copy)]
struct Flow {
    /// Font size in px.
    size: f32,
    /// Line height as a multiple of `size`.
    lh_factor: f32,
    /// Add 0.2 em to the line height when the text has Devanagari.
    deva_bonus: bool,
    align: Align,
    force_bold: bool,
    /// First-line indent in px.
    indent: f32,
    /// Extra indent (px) on the first `drop_lines` lines.
    drop_indent_px: f32,
    drop_lines: usize,
    /// Chars to drop from the start of the text (a drop initial the
    /// caller draws itself); their counted positions stay consumed.
    skip_chars: usize,
    /// Scale the first word by this (0 = off).
    first_word_scale: f32,
    /// Book body text (paragraphs and what flows like them), as opposed to
    /// headings and titles. Body ops are drawn through the contrast curve
    /// when the caller asks for one (see [`Fonts::draw_text_body`]).
    body: bool,
}

/// One inline segment: text, its style, and whether its chars count
/// toward positions.
#[derive(Clone)]
struct Seg {
    text: String,
    style: Style,
    counted: bool,
    /// Size multiplier for this segment (1.0 normally).
    size_scale: f32,
}

fn face_of(family: Family, style: Style, force_bold: bool) -> Face {
    Face::for_style(family, style.bold || force_bold, style.italic)
}

/// Baseline offset from the top of a line box `lh` tall, centring the
/// font's ascent and descent in it.
fn baseline_in(fonts: &Fonts, face: Face, size: f32, lh: f32) -> f32 {
    let m: LineMetrics = fonts.line_metrics(face, size);
    (lh - (m.ascent + m.descent)) / 2.0 + m.ascent
}

/// Prefix sums of advances: `prefix[i]` is the width of `text[..i]`.
fn prefix_of(fonts: &mut Fonts, face: Face, size: f32, text: &str) -> Vec<f32> {
    let mut prefix = Vec::with_capacity(text.len() + 1);
    prefix.push(0.0f32);
    for a in fonts.byte_advances(face, size, text) {
        prefix.push(prefix.last().unwrap() + a);
    }
    prefix
}

/// A cut after byte `e` is allowed when a cluster starts there, that is
/// when the byte has a non-zero advance. The end of the text is always
/// allowed.
fn cut_ok_for(prefix: &[f32]) -> impl Fn(usize) -> bool + '_ {
    move |e| e + 1 >= prefix.len() || prefix[e + 1] != prefix[e]
}

/// Lay out inline segments into wrapped lines.
fn inline(ctx: &mut Ctx, segs: &[Seg], flow: &Flow, x0: f32, w: f32, char_base: u32) -> Vec<Line> {
    if let Some(f) = ctx.style.fine {
        return fine::inline(ctx, &f, segs, flow, x0, w, char_base);
    }
    // Owned copy only when a style transform applies (drop initial /
    // enlarged first word); the default path is untouched.
    let mut skipped_counted: u32 = 0;
    let mut owned: Vec<Seg> = if flow.skip_chars > 0 || flow.first_word_scale > 0.0 {
        segs.to_vec()
    } else {
        Vec::new()
    };
    let segs: &[Seg] = if flow.skip_chars > 0 || flow.first_word_scale > 0.0 {
        if flow.skip_chars > 0 {
            let mut left = flow.skip_chars;
            for seg in owned.iter_mut() {
                if left == 0 {
                    break;
                }
                let take = seg.text.chars().count().min(left);
                if take > 0 {
                    if seg.counted {
                        skipped_counted += take as u32;
                    }
                    let byte = seg
                        .text
                        .char_indices()
                        .nth(take)
                        .map(|(b, _)| b)
                        .unwrap_or(seg.text.len());
                    seg.text.drain(..byte);
                    left -= take;
                }
            }
        }
        if flow.first_word_scale > 0.0 {
            let joined: String = owned.iter().map(|x| x.text.as_str()).collect();
            if has_devanagari(&joined) {
                if let Some(pos) = owned.iter().position(|x| !x.text.trim().is_empty()) {
                    let seg = &mut owned[pos];
                    if let Some(sp) = seg.text.find(char::is_whitespace) {
                        if sp > 0 {
                            let rest = seg.text[sp..].to_string();
                            seg.text.truncate(sp);
                            seg.size_scale = flow.first_word_scale;
                            let style = seg.style;
                            seg.style.bold = true;
                            let counted = seg.counted;
                            owned.insert(
                                pos + 1,
                                Seg {
                                    text: rest,
                                    style,
                                    counted,
                                    size_scale: 1.0,
                                },
                            );
                        }
                    }
                }
            }
        }
        &owned
    } else {
        segs
    };
    let mut text = String::new();
    let mut spans = Vec::with_capacity(segs.len());
    for s in segs {
        let a = text.len();
        text.push_str(&s.text);
        spans.push((
            a,
            text.len(),
            face_of(ctx.family, s.style, flow.force_bold),
            s.counted,
            flow.size * s.size_scale,
        ));
    }

    let size = flow.size;
    let deva = has_devanagari(&text);
    let lh = size * flow.lh_factor
        + if flow.deva_bonus
            && deva
            && ctx.style.line_factor > 0.0
            && ctx.style.deva_line_factor > 0.0
        {
            (ctx.style.deva_line_factor - ctx.style.line_factor) * size
        } else if flow.deva_bonus && deva {
            0.2 * size
        } else {
            0.0
        };
    let body = Face::for_style(ctx.family, flow.force_bold, false);
    let fonts = &mut *ctx.fonts;
    let asc = baseline_in(fonts, body, size, lh);
    // Each span is shaped once; prefix sums give the width of any cut.
    let mut prefix = Vec::with_capacity(text.len() + 1);
    prefix.push(0.0f32);
    for &(sa, sb, face, _, sz) in &spans {
        for a in fonts.byte_advances(face, sz, &text[sa..sb]) {
            prefix.push(prefix.last().unwrap() + a);
        }
    }
    let justify_ok = flow.align == Align::Justify && !deva;
    let indent = flow.indent;
    let (drop_px, drop_lines) = (flow.drop_indent_px, flow.drop_lines);
    let width_at = |i: usize| {
        let mut v = w;
        if i == 0 {
            v -= indent;
        }
        if i < drop_lines {
            v -= drop_px;
        }
        v.max(0.0)
    };
    let ranges = {
        let base = text.as_ptr() as usize;
        let mut width_of = |s: &str| {
            let a = s.as_ptr() as usize - base;
            prefix[a + s.len()] - prefix[a]
        };
        let cut_ok = cut_ok_for(&prefix);
        let lim = Limits {
            width_at: &width_at,
            cut_ok: &cut_ok,
        };
        break_lines_with(&text, &lim, &mut width_of)
    };

    let space_w = fonts.measure_text(body, size, " ");
    // Counted chars before each byte, so a line's position costs O(1) however
    // long the paragraph is (a per-line scan made long paragraphs quadratic).
    let mut counted_before = Vec::with_capacity(text.len() + 1);
    let mut run = skipped_counted;
    for &(sa, sb, _, counted, _) in &spans {
        for i in sa..sb {
            counted_before.push(run);
            if counted && text.is_char_boundary(i) {
                run += 1;
            }
        }
    }
    counted_before.push(run);
    let last = ranges.len().saturating_sub(1);
    let mut out = Vec::with_capacity(ranges.len());
    for (i, r) in ranges.iter().enumerate() {
        let tend = r.start + text[r.start..r.end].trim_end_matches(' ').len();
        let nat = prefix[tend] - prefix[r.start];
        let avail = width_at(i);
        let mut x =
            x0 + if i == 0 { indent } else { 0.0 } + if i < drop_lines { drop_px } else { 0.0 };
        // Justified: every space grows by `extra`, unless that would take
        // a space past the limit, or the line has no spaces.
        let mut extra: Option<f32> = None;
        if justify_ok && i != last && tend > r.start {
            let n = text[r.start..tend].matches(' ').count();
            let e = (avail - nat) / n.max(1) as f32;
            if n > 0 && e >= 0.0 && e <= ctx.style.justify_extra() * space_w {
                extra = Some(e);
            }
        }
        if flow.align == Align::Centre {
            x += ((avail - nat) / 2.0).max(0.0);
        }
        let line_end = if extra.is_some() { tend } else { r.end };
        let mut ops = Vec::new();
        let mut pen = x;
        // Spans end in order, so a line starts at the first span it reaches.
        let first_span = spans.partition_point(|s| s.1 <= r.start);
        for &(sa, sb, face, _, span_size) in &spans[first_span..] {
            if sa >= line_end {
                break;
            }
            let (lo, hi) = (sa.max(r.start), sb.min(line_end));
            if lo >= hi {
                continue;
            }
            match extra {
                None => {
                    let t = &text[lo..hi];
                    let w = prefix[hi] - prefix[lo];
                    if !t.trim().is_empty() {
                        ops.push(Op::Text {
                            face,
                            size: span_size,
                            x: pen,
                            end_x: pen + w,
                            char: Some(char_base + counted_before[lo]),
                            text: t.to_string(),
                            ink: 0,
                            dy: 0.0,
                            dark: false,
                            body: flow.body,
                        });
                    }
                    pen += w;
                }
                Some(e) => {
                    // One op per word, so each space can be widened.
                    let mut a = lo;
                    while a < hi {
                        let b = text[a..hi].find(' ').map_or(hi, |k| a + k);
                        if b > a {
                            let w = prefix[b] - prefix[a];
                            if !text[a..b].trim().is_empty() {
                                ops.push(Op::Text {
                                    face,
                                    size,
                                    x: pen,
                                    end_x: pen + w,
                                    char: Some(char_base + counted_before[a]),
                                    text: text[a..b].to_string(),
                                    ink: 0,
                                    dy: 0.0,
                                    dark: false,
                                    body: flow.body,
                                });
                            }
                            pen += w;
                            a = b;
                        }
                        if a < hi {
                            pen += prefix[a + 1] - prefix[a] + e;
                            a += 1;
                        }
                    }
                }
            }
        }
        let pos = char_base + counted_before[r.start];
        out.push(Line {
            block: 0,
            pos,
            height: lh,
            ascent: asc,
            gap_before: 0.0,
            gap_after: 0.0,
            glued: false,
            keep: 0,
            ops,
        });
    }
    out
}

/// Most lines an image's alt text may take. Its lines share one position,
/// so a long alt text cannot be split across pages.
const ALT_MAX_LINES: usize = 3;

/// Keep the first [`ALT_MAX_LINES`] alt lines. If any were cut, end the last
/// kept line with "…" and trim it so the line still fits `w`.
fn cap_alt_lines(fonts: &mut Fonts, mut lines: Vec<Line>, x0: f32, w: f32) -> Vec<Line> {
    if lines.len() <= ALT_MAX_LINES {
        return lines;
    }
    lines.truncate(ALT_MAX_LINES);
    let last = &mut lines[ALT_MAX_LINES - 1];
    if let Some(Op::Text {
        face,
        size,
        x,
        text,
        ..
    }) = last
        .ops
        .iter_mut()
        .rev()
        .find(|o| matches!(o, Op::Text { .. }))
    {
        let limit = x0 + w - *x;
        let mut kept = text.trim_end().to_string();
        loop {
            let candidate = format!("{kept}…");
            if kept.is_empty() || fonts.measure_text(*face, *size, &candidate) <= limit {
                *text = candidate;
                break;
            }
            kept.pop();
        }
    }
    lines
}

fn runs_to_segs(runs: &[Run]) -> Vec<Seg> {
    runs.iter()
        .map(|r| Seg {
            text: r.text.clone(),
            style: r.style,
            counted: true,
            size_scale: 1.0,
        })
        .collect()
}

/// Flow of body text: the family's size, line height and justification.
fn body_flow(ctx: &Ctx, indent: f32) -> Flow {
    Flow {
        size: ctx.px,
        lh_factor: ctx.line_factor(),
        deva_bonus: true,
        align: if ctx.justify {
            Align::Justify
        } else {
            Align::Left
        },
        force_bold: false,
        indent,
        drop_indent_px: 0.0,
        drop_lines: 0,
        skip_chars: 0,
        first_word_scale: 0.0,
        body: true,
    }
}

/// The size of an `iw` x `ih` image scaled to fit `max_w` x `max_h`, at
/// most `most` times.
fn scaled_size(iw: u32, ih: u32, max_w: f32, max_h: f32, most: f32) -> (u32, u32) {
    let (iw, ih) = (iw.max(1), ih.max(1));
    let s = (max_w / iw as f32).min(max_h / ih as f32).min(most);
    let w = ((iw as f32 * s) as u32).max(1);
    let h = ((ih as f32 * s) as u32).max(1);
    (w, h)
}

/// An image of a size alone, for measuring.
fn unpainted((w, h): (u32, u32)) -> GrayImage {
    GrayImage {
        w,
        h,
        pixels: Vec::new(),
    }
}

/// The image at `src`; without pixels when only measuring.
fn source_image(ctx: &mut Ctx, src: &str) -> Option<GrayImage> {
    if ctx.measure {
        ctx.images.size(src).map(unpainted)
    } else {
        ctx.images.load(src)
    }
}

fn scale_image(img: &GrayImage, max_w: f32, max_h: f32) -> GrayImage {
    let (w, h) = scaled_size(img.w, img.h, max_w, max_h, 2.0);
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let sy = ((y as u64 * img.h as u64) / h as u64).min(img.h.saturating_sub(1) as u64) as u32;
        for x in 0..w {
            let sx =
                ((x as u64 * img.w as u64) / w as u64).min(img.w.saturating_sub(1) as u64) as u32;
            let v = img
                .pixels
                .get((sy * img.w + sx) as usize)
                .copied()
                .unwrap_or(255);
            pixels.push(quantize16(v));
        }
    }
    GrayImage { w, h, pixels }
}

/// Scales to fit `max_w` x `max_h`, at most `most` times, with bilinear
/// samples when enlarging and averages when shrinking.
pub fn smooth_image(img: &GrayImage, max_w: f32, max_h: f32, most: f32) -> GrayImage {
    let (iw, ih) = (img.w.max(1), img.h.max(1));
    let (w, h) = scaled_size(iw, ih, max_w, max_h, most);
    if img.pixels.len() < (iw * ih) as usize {
        return scale_image(img, max_w, max_h);
    }
    // For every output column or row: the first source index, and the
    // weights of the sources it covers.
    let weights = |out: u32, src: u32| -> Vec<(usize, Vec<f32>)> {
        let step = src as f32 / out as f32;
        let reach = step.max(1.0);
        (0..out)
            .map(|i| {
                let mid = (i as f32 + 0.5) * step - 0.5;
                let a = (mid - reach).ceil().max(0.0) as usize;
                let b = ((mid + reach).floor().max(0.0) as usize).min(src as usize - 1);
                let mut v: Vec<f32> = (a..=b.max(a))
                    .map(|k| (1.0 - (k as f32 - mid).abs() / reach).max(0.0))
                    .collect();
                let sum: f32 = v.iter().sum();
                if sum > 0.0 {
                    v.iter_mut().for_each(|x| *x /= sum);
                } else {
                    v[0] = 1.0;
                }
                (a.min(src as usize - 1), v)
            })
            .collect()
    };
    let cols = weights(w, iw);
    let mut rows = Vec::with_capacity((w * ih) as usize);
    for line in img.pixels.chunks_exact(iw as usize).take(ih as usize) {
        for (a, v) in &cols {
            let sum: f32 = v.iter().zip(&line[*a..]).map(|(k, p)| k * *p as f32).sum();
            rows.push(sum);
        }
    }
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for (a, v) in weights(h, ih) {
        for x in 0..w as usize {
            let sum: f32 = v
                .iter()
                .enumerate()
                .map(|(k, f)| f * rows[(a + k) * w as usize + x])
                .sum();
            pixels.push(quantize16(sum.round().clamp(0.0, 255.0) as u8));
        }
    }
    GrayImage { w, h, pixels }
}

/// Append the lines of `block` (nested blocks too) to `out`. `indent` is
/// the first-line indent of a top-level paragraph; nested blocks pass 0.
#[allow(clippy::too_many_arguments)]
fn flatten(
    ctx: &mut Ctx,
    block: &Block,
    x0: f32,
    w: f32,
    char_base: u32,
    indent: f32,
    first_para: bool,
    out: &mut Vec<Line>,
) {
    let px = ctx.px;
    match block {
        Block::Heading { level, text } => {
            let (f, lh_factor, align) = if *level <= 2 {
                (1.15, 1.3, Align::Centre)
            } else {
                (1.05, 1.4, Align::Left)
            };
            let flow = Flow {
                size: px * f,
                lh_factor,
                deva_bonus: false,
                align,
                force_bold: true,
                indent: 0.0,
                drop_indent_px: 0.0,
                drop_lines: 0,
                skip_chars: 0,
                first_word_scale: 0.0,
                body: false,
            };
            out.extend(inline(ctx, &runs_to_segs(text), &flow, x0, w, char_base));
        }
        Block::Paragraph(runs) => {
            let mut flow = body_flow(ctx, indent);
            if first_para {
                flow.first_word_scale = ctx.style.hindi_first_word_scale;
                if ctx.style.drop_indent_px > 0.0 {
                    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                    if let Some((_, skip)) = drop_initial(&text) {
                        flow.skip_chars = skip;
                        flow.drop_indent_px = ctx.style.drop_indent_px;
                        flow.drop_lines = ctx.style.drop_indent_lines;
                    }
                }
            }
            let segs = runs_to_segs(runs);
            let mut lines = inline(ctx, &segs, &flow, x0, w, char_base);
            let min = if flow.skip_chars > 0 {
                ctx.style.initial_min_lines
            } else {
                ctx.style.big_word_min_lines
            };
            if first_para && lines.len() < min {
                lines = inline(ctx, &segs, &body_flow(ctx, indent), x0, w, char_base);
            } else if flow.skip_chars > 0 && min > 0 {
                lines[0].keep = flow.drop_lines;
            }
            out.extend(lines);
        }
        Block::List {
            ordered,
            start,
            items,
        } => {
            let hang = 1.5 * px;
            let mut base = char_base;
            let face = ctx.body_face();
            for (i, item) in items.iter().enumerate() {
                let marker = if *ordered {
                    format!("{}. ", start + i as u64)
                } else {
                    "• ".to_string()
                };
                let first = out.len();
                for b in item {
                    flatten(ctx, b, x0 + hang, w - hang, base, 0.0, false, out);
                    base += b.text_len() as u32;
                }
                if out.len() == first {
                    // Empty item: still draw its marker on a line of its own.
                    let lh = px * ctx.line_factor();
                    out.push(Line {
                        block: 0,
                        pos: base,
                        height: lh,
                        ascent: baseline_in(ctx.fonts, face, px, lh),
                        gap_before: 0.0,
                        gap_after: 0.0,
                        glued: false,
                        keep: 0,
                        ops: vec![],
                    });
                }
                let mw = ctx.fonts.measure_text(face, px, &marker);
                out[first].ops.push(Op::Text {
                    face,
                    size: px,
                    x: x0 + hang - mw,
                    end_x: x0 + hang,
                    char: None,
                    text: marker,
                    ink: 0,
                    dy: 0.0,
                    dark: false,
                    body: true,
                });
            }
        }
        Block::Quote(blocks) => {
            let indent_q = px;
            let first = out.len();
            let mut base = char_base;
            for b in blocks {
                flatten(ctx, b, x0 + indent_q, w - indent_q, base, 0.0, false, out);
                base += b.text_len() as u32;
            }
            for l in &mut out[first..] {
                let h = l.height;
                l.ops.insert(
                    0,
                    Op::Rect {
                        x: x0 + 0.3 * px,
                        dy: 0.0,
                        w: 3.0,
                        h,
                        v: 128,
                    },
                );
            }
        }
        Block::Code(code) => {
            let seg = [Seg {
                text: code.clone(),
                style: Style::PLAIN,
                counted: true,
                size_scale: 1.0,
            }];
            // Code keeps the font's natural line height, as before.
            let size = px * 0.85;
            let natural = ctx.fonts.line_metrics(ctx.body_face(), size).height();
            let flow = Flow {
                size,
                lh_factor: natural / size,
                deva_bonus: false,
                align: Align::Left,
                force_bold: false,
                indent: 0.0,
                drop_indent_px: 0.0,
                drop_lines: 0,
                skip_chars: 0,
                first_word_scale: 0.0,
                body: true,
            };
            let mut lines = inline(ctx, &seg, &flow, x0 + 0.3 * px, w - 0.6 * px, char_base);
            for l in &mut lines {
                let h = l.height;
                l.ops.insert(
                    0,
                    Op::Rect {
                        x: x0,
                        dy: 0.0,
                        w,
                        h,
                        v: 230,
                    },
                );
            }
            out.extend(lines);
        }
        Block::Table { rows } => {
            let mut base = char_base;
            let flow = Flow {
                align: Align::Left,
                ..body_flow(ctx, 0.0)
            };
            for row in rows {
                let mut segs = Vec::new();
                let mut n = 0u32;
                for (c, cell) in row.iter().enumerate() {
                    if c > 0 {
                        segs.push(Seg {
                            text: "  |  ".into(),
                            style: Style::PLAIN,
                            counted: false,
                            size_scale: 1.0,
                        });
                    }
                    for r in cell {
                        n += r.text.chars().count() as u32;
                        segs.push(Seg {
                            text: r.text.clone(),
                            style: r.style,
                            counted: true,
                            size_scale: 1.0,
                        });
                    }
                }
                out.extend(inline(ctx, &segs, &flow, x0, w, base));
                base += n;
            }
        }
        Block::Rule => {
            let face = ctx.body_face();
            let m = ctx.fonts.line_metrics(face, px);
            let h = m.height();
            out.push(Line {
                block: 0,
                pos: char_base,
                height: h,
                ascent: m.ascent,
                gap_before: 0.0,
                gap_after: 0.0,
                glued: false,
                keep: 0,
                ops: vec![Op::Rect {
                    x: x0 + w / 4.0,
                    dy: (h / 2.0).round(),
                    w: w / 2.0,
                    h: 1.0,
                    v: 0,
                }],
            });
        }
        Block::Image { src, alt } => match source_image(ctx, src) {
            Some(img) => {
                let small = ctx.style.small_image_px;
                let img = if ctx.measure {
                    let most = if small > 0 && img.w.max(img.h) <= small {
                        1.0
                    } else {
                        2.0
                    };
                    let max_h = if small == 0 {
                        ctx.content_h
                    } else {
                        ctx.image_h
                    };
                    unpainted(scaled_size(img.w, img.h, w, max_h, most))
                } else if small == 0 {
                    scale_image(&img, w, ctx.content_h)
                } else {
                    let most = if img.w.max(img.h) <= small { 1.0 } else { 2.0 };
                    smooth_image(&img, w, ctx.image_h, most)
                };
                let x = x0 + ((w - img.w as f32) / 2.0).max(0.0);
                out.push(Line {
                    block: 0,
                    pos: char_base,
                    height: img.h as f32,
                    ascent: 0.0,
                    gap_before: 0.0,
                    gap_after: 0.0,
                    glued: false,
                    keep: 0,
                    ops: vec![Op::Image { x, img }],
                });
            }
            None => {
                // Alt text counts as the image's 1 char; its wrapped lines
                // share one position, so they stay together on a page.
                let text = if alt.trim().is_empty() {
                    "[image]".to_string()
                } else {
                    alt.clone()
                };
                let seg = [Seg {
                    text,
                    style: Style::ITALIC,
                    counted: false,
                    size_scale: 1.0,
                }];
                let flow = Flow {
                    align: Align::Left,
                    ..body_flow(ctx, 0.0)
                };
                let lines = inline(ctx, &seg, &flow, x0, w, char_base);
                out.extend(cap_alt_lines(ctx.fonts, lines, x0, w));
            }
        },
    }
}

/// All lines of one top-level block, with glue and the block's margins.
///
/// `indent_first` says the block follows a paragraph or list and so gets
/// the first-line indent. The first paragraph of a chapter, one after a
/// heading, image or rule, and every paragraph in roomy mode get none.
fn block_lines(ctx: &mut Ctx, block: &Block, indent_first: bool, is_first: bool) -> Vec<Line> {
    let px = ctx.px;
    let indent_em = if ctx.style.indent_em > 0.0 {
        ctx.style.indent_em
    } else {
        INDENT_EM
    };
    let indent = if indent_first && !ctx.roomy && matches!(block, Block::Paragraph(_)) {
        indent_em * px
    } else {
        0.0
    };
    let (before, after) = match block {
        Block::Heading { level, .. } => {
            if *level <= 2 {
                let hs = px * 1.15;
                let after = if ctx.style.no_gap_after_title {
                    0.0
                } else {
                    0.7 * hs
                };
                (0.25 * hs, after)
            } else {
                let hs = px * 1.05;
                (0.8 * hs, 0.4 * hs)
            }
        }
        Block::Paragraph(_) => (0.0, if ctx.roomy { 0.6 * px } else { 0.0 }),
        _ => {
            let half = 0.5 * px * ctx.line_factor();
            (half, half)
        }
    };
    let mut lines = Vec::new();
    let (x0, w) = (ctx.margin, ctx.content_w);
    flatten(ctx, block, x0, w, 0, indent, is_first, &mut lines);
    for i in 1..lines.len() {
        if lines[i].pos <= lines[i - 1].pos {
            lines[i].glued = true;
        }
    }
    if let Some(first) = lines.first_mut() {
        first.gap_before = before;
    }
    if let Some(last) = lines.last_mut() {
        last.gap_after = after;
    }
    lines
}

/// Lines of one heading of a chapter opening (see
/// [`PageStyle::opening_title_scale`]). `name` is the small gray line
/// above the title; `last` ends the opening with an empty body line.
fn opening_lines(ctx: &mut Ctx, runs: &[Run], name: bool, last: bool) -> Vec<Line> {
    let px = ctx.px;
    let flow = if name {
        Flow {
            size: px * OPENING_NAME_EM,
            align: Align::Left,
            body: false,
            ..body_flow(ctx, 0.0)
        }
    } else {
        Flow {
            size: px * ctx.style.opening_title_scale,
            lh_factor: OPENING_TITLE_LH,
            deva_bonus: false,
            align: Align::Left,
            body: false,
            ..body_flow(ctx, 0.0)
        }
    };
    let (x0, w) = (ctx.margin, ctx.content_w);
    let mut lines = inline(ctx, &runs_to_segs(runs), &flow, x0, w, 0);
    if name {
        for op in lines.iter_mut().flat_map(|l| l.ops.iter_mut()) {
            if let Op::Text { ink, .. } = op {
                *ink = OPENING_NAME_INK;
            }
        }
    }
    if last {
        let gap = px * ctx.line_factor();
        if let Some(l) = lines.last_mut() {
            l.gap_after = gap;
        }
    }
    lines
}

/// Most text on a picture page, in chars.
const PICTURE_TEXT: usize = 600;

/// Tallest other image on a picture page, as a share of its height.
const PICTURE_LOGO: f32 = 0.1;

/// How a picture page is laid out: the picture's block, its line, and
/// the y the page starts at.
struct Picture {
    block: usize,
    line: Line,
    top: f32,
}

/// The plan when `ch` is a picture page, see [`PageStyle::picture_w_px`].
fn picture_page(ctx: &mut Ctx, ch: &Chapter) -> Option<Picture> {
    if ctx.style.picture_w_px <= 0.0 {
        return None;
    }
    let mut text = 0;
    for b in &ch.blocks {
        match b {
            Block::Image { .. } => {}
            Block::Paragraph(_) | Block::Heading { .. } => text += b.text_len(),
            _ => return None,
        }
    }
    if text > PICTURE_TEXT {
        return None;
    }
    let mut best: Option<(usize, GrayImage)> = None;
    for (i, b) in ch.blocks.iter().enumerate() {
        if let Block::Image { src, .. } = b {
            if let Some(img) = source_image(ctx, src) {
                let area = |g: &GrayImage| u64::from(g.w) * u64::from(g.h);
                if best.as_ref().is_none_or(|(_, o)| area(&img) > area(o)) {
                    best = Some((i, img));
                }
            }
        }
    }
    let (block, img) = best?;
    if img.w.max(img.h) <= ctx.style.small_image_px {
        return None;
    }
    // Everything but the picture, with its margins collapsed.
    let gap = 0.5 * ctx.px * ctx.line_factor();
    let (mut rest, mut after, mut any) = (0.0f32, 0.0f32, false);
    for (i, b) in ch.blocks.iter().enumerate() {
        let (before, h, next) = if i == block {
            (gap, 0.0, gap)
        } else {
            let lines = block_lines(ctx, b, false, false);
            let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
                continue;
            };
            let h = lines.iter().map(|l| l.height).sum();
            (first.gap_before, h, last.gap_after)
        };
        if any {
            rest += before.max(after);
        }
        rest += h;
        after = next;
        any = true;
    }
    // A pixel to spare, so rounding never sends the last line over.
    let room = ctx.content_h - rest - 1.0;
    if room < 0.35 * ctx.content_h {
        return None;
    }
    let max_w = ctx.style.picture_w_px;
    let img = if ctx.measure {
        unpainted(scaled_size(img.w, img.h, max_w, room, 4.0))
    } else {
        smooth_image(&img, max_w, room, 4.0)
    };
    let x = ctx.style.picture_left_px + (ctx.style.picture_w_px - img.w as f32) / 2.0;
    Some(Picture {
        block,
        top: ((room - img.h as f32) / 2.0).max(0.0).floor(),
        line: Line {
            block: 0,
            pos: 0,
            height: img.h as f32,
            ascent: 0.0,
            gap_before: gap,
            gap_after: gap,
            glued: false,
            keep: 0,
            ops: vec![Op::Image { x, img }],
        },
    })
}

/// The lines of one block, kept while the pages of a chapter are laid out.
/// The block index says which block they are.
type BlockMemo = Option<(usize, Vec<Line>)>;

/// Lay out one page starting at `start`.
pub fn paginate_from(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
) -> Page {
    let style = PageStyle::default();
    paginate_with(fonts, s, ch, start, images, &mut None, style, false)
}

/// Like [`paginate_from`] with an explicit [`PageStyle`].
pub fn paginate_from_styled(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
    style: PageStyle,
) -> Page {
    paginate_with(fonts, s, ch, start, images, &mut None, style, false)
}

/// Lays out a page like [`paginate_from`], reusing the block lines in `cache`.
/// Use one cache per chapter: call [`PageCache::clear`] when the chapter
/// changes. The cache follows `s` itself and starts over when it changes.
pub fn paginate_cached(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
    cache: &mut PageCache,
) -> Page {
    paginate_cached_styled(fonts, s, ch, start, images, cache, PageStyle::default())
}

/// Like [`paginate_cached`] with an explicit [`PageStyle`]; the cache
/// restarts when the style changes.
pub fn paginate_cached_styled(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
    cache: &mut PageCache,
    style: PageStyle,
) -> Page {
    cache.restart_for(s, style, false);
    paginate_with(fonts, s, ch, start, images, &mut cache.block, style, false)
}

/// [`paginate_cached`] for counting pages: the same `start`, `end` and
/// `at_chapter_end`, but images are only sized ([`ImageSource::size`]), so
/// the page must not be drawn (its images would be missing). A cache passed
/// to both starts over at each change, so lines without pixels are never drawn.
pub fn measure_cached(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
    cache: &mut PageCache,
) -> Page {
    let style = PageStyle::default();
    cache.restart_for(s, style, true);
    paginate_with(fonts, s, ch, start, images, &mut cache.block, style, true)
}

/// Block lines for [`paginate_cached`]. A long block is laid out once, not
/// once per page of it.
#[derive(Debug, Default)]
pub struct PageCache {
    settings: Option<Settings>,
    style: PageStyle,
    measure: bool,
    block: BlockMemo,
}

impl PageCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the lines, for a new chapter.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Drops the lines if they were made another way.
    fn restart_for(&mut self, s: &Settings, style: PageStyle, measure: bool) {
        if self.settings.as_ref() != Some(s) || self.style != style || self.measure != measure {
            self.settings = Some(s.clone());
            self.style = style;
            self.measure = measure;
            self.block = None;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paginate_with(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
    memo: &mut BlockMemo,
    style: PageStyle,
    measure: bool,
) -> Page {
    let mut ctx = Ctx::with_style(fonts, images, s, style);
    ctx.measure = measure;
    let images = |b: &&Block| matches!(b, Block::Image { .. });
    if ch.blocks.iter().filter(images).count() > 2 {
        ctx.style.small_image_px /= 2;
    }
    let content_h = ctx.content_h;
    let mut placed: Vec<(f32, Line)> = Vec::new();
    let mut y = 0.0f32;
    // Bottom margin of the last placed line; collapses with the next top margin.
    let mut prev_after = 0.0f32;
    let origin = (0.0, s.top_px as f32);
    let mut picture = if start == (0, 0) {
        // Beside the picture itself, images are publishers' logos.
        ctx.image_h = PICTURE_LOGO * content_h;
        let plan = picture_page(&mut ctx, ch);
        if plan.is_none() {
            ctx.image_h = content_h;
        }
        plan
    } else {
        None
    };
    let plain = picture.is_some();
    let opening = if plain {
        *memo = None;
        y = picture.as_ref().map_or(0.0, |p| p.top);
        0
    } else if style.opening_title_scale > 0.0 {
        opening_headings(ch)
    } else {
        0
    };
    if opening > 0 && start == (0, 0) && style.fine.is_none() {
        y = style.opening_name_px;
    }
    let mut b = start.0 as usize;
    while b < ch.blocks.len() {
        let known = matches!(memo, Some((m, _)) if *m == b);
        let is_picture = picture.as_ref().is_some_and(|p| p.block == b);
        if let (false, false, Some(f)) = (known, is_picture, &style.fine) {
            *memo = Some((b, fine::lines(&mut ctx, f, ch, b, opening, plain)));
        } else if !known {
            let indent_first = b > 0
                && !matches!(
                    ch.blocks[b - 1],
                    Block::Heading { .. } | Block::Image { .. } | Block::Rule
                );
            // First body paragraph of the chapter: every block
            // before it is a heading or a title-repeating paragraph
            // (Alice opens heading, title paragraph, then body).
            // `all` stops at the first body paragraph, so later blocks
            // do not scan the chapter again.
            let is_title_para = |blk: &Block| -> bool {
                let Block::Paragraph(runs) = blk else {
                    return false;
                };
                let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                let t = text.trim();
                ch.blocks[..b].iter().any(|x| match x {
                    Block::Heading { text, .. } => {
                        let h: String = text.iter().map(|r| r.text.as_str()).collect();
                        let h = h.trim();
                        h.eq_ignore_ascii_case(t)
                            || h.to_ascii_lowercase().ends_with(&t.to_ascii_lowercase())
                    }
                    _ => false,
                })
            };
            let first_para = !plain
                && matches!(ch.blocks[b], Block::Paragraph(_))
                && ch.blocks[..b]
                    .iter()
                    .all(|x| matches!(x, Block::Heading { .. }) || is_title_para(x))
                && !is_title_para(&ch.blocks[b]);
            let lines = match &ch.blocks[b] {
                _ if picture.as_ref().is_some_and(|p| p.block == b) => {
                    picture.take().map(|p| vec![p.line]).unwrap_or_default()
                }
                block if plain => block_lines(&mut ctx, block, false, false),
                Block::Heading { text, .. } if b < opening => {
                    opening_lines(&mut ctx, text, b == 0 && opening > 1, b + 1 == opening)
                }
                Block::Paragraph(_) if opening > 0 && repeats_title(ch, b) => Vec::new(),
                // The text after an opening starts flush left.
                block => block_lines(
                    &mut ctx,
                    block,
                    indent_first && !(opening > 0 && first_para),
                    first_para,
                ),
            };
            *memo = Some((b, lines));
        }
        let Some((_, lines)) = memo.as_ref() else {
            break;
        };
        let skip = if b == start.0 as usize {
            lines
                .iter()
                .rposition(|l| l.pos <= start.1 && !l.glued)
                .unwrap_or(0)
        } else {
            0
        };
        for (i, line) in lines.iter().enumerate().skip(skip) {
            // A page starts with no top margin.
            let sb = if placed.is_empty() {
                0.0
            } else if i == 0 && style.fine.is_some() {
                line.gap_before + prev_after
            } else if i == 0 {
                // Margins collapse: the gap is the larger of the two.
                line.gap_before.max(prev_after)
            } else {
                0.0
            };
            if !placed.is_empty()
                && !line.glued
                && y + sb + line.height * line.keep.max(1) as f32 > content_h
            {
                let end = if style.fine.is_some() {
                    fine::page_break(&mut placed, ch, lines, b, skip, i, opening)
                } else {
                    (b as u32, line.pos)
                };
                return Page {
                    start,
                    end,
                    at_chapter_end: false,
                    lines: placed,
                    origin,
                };
            }
            y += sb;
            let h = line.height;
            prev_after = line.gap_after;
            let mut placed_line = line.clone();
            placed_line.block = b as u32;
            placed.push((y, placed_line));
            y += h;
        }
        b += 1;
    }
    Page {
        start,
        end: (ch.blocks.len() as u32, 0),
        at_chapter_end: true,
        lines: placed,
        origin,
    }
}

/// Draw a page onto `canvas`. The canvas is not cleared first.
pub fn render(fonts: &mut Fonts, page: &Page, canvas: &mut Canvas) {
    render_clipped(fonts, page, canvas, 0, canvas.height as i32);
}

/// Draw a page moved down by `dy` pixels (negative moves it up). A line
/// whose bottom, once moved, is below `max_y` is left out whole, so a
/// panel that covers the page from `max_y` down never cuts a line in half.
/// Images are lines too, so a cut image is left out as well.
pub fn render_clipped(fonts: &mut Fonts, page: &Page, canvas: &mut Canvas, dy: i32, max_y: i32) {
    let max_y = max_y as f32;
    for (y, line) in &page.lines {
        let top = page.origin.1 + y + dy as f32;
        if top + line.height > max_y {
            continue;
        }
        for op in &line.ops {
            match op {
                Op::Text {
                    face,
                    size,
                    x,
                    text,
                    ink,
                    dy,
                    dark,
                    body,
                    ..
                } => {
                    let base = (top + line.ascent + dy).round();
                    if *dark {
                        fonts.draw_text_dark(canvas, *face, *size, *x, base, text, *ink);
                    } else if *body && *ink == 0 {
                        fonts.draw_text_body(canvas, *face, *size, *x, base, text);
                    } else if *ink == 0 {
                        fonts.draw_text(canvas, *face, *size, *x, base, text);
                    } else {
                        fonts.draw_text_ink(canvas, *face, *size, *x, base, text, *ink);
                    }
                }
                Op::Rect { x, dy, w, h, v } => {
                    canvas.fill_rect(
                        x.round() as i32,
                        (top + dy).round() as i32,
                        w.round() as u32,
                        h.round().max(1.0) as u32,
                        *v,
                    );
                }
                Op::Image { x, img } => {
                    // A measured page has sizes only.
                    if img.pixels.len() < (img.w * img.h) as usize {
                        continue;
                    }
                    let (x0, y0) = (x.round() as i32, top.round() as i32);
                    for iy in 0..img.h as i32 {
                        for ix in 0..img.w as i32 {
                            let (cx, cy) = (x0 + ix, y0 + iy);
                            if cx >= 0
                                && cy >= 0
                                && (cx as u32) < canvas.width
                                && (cy as u32) < canvas.height
                            {
                                canvas.pixels[(cy as u32 * canvas.width + cx as u32) as usize] =
                                    img.pixels[(iy as u32 * img.w + ix as u32) as usize];
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Start position of every page in the chapter. Never empty.
pub fn page_starts(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    images: &mut dyn ImageSource,
) -> Vec<Pos> {
    page_starts_from(fonts, s, ch, (0, 0), images)
}

/// The start of every page from `from` on, `from` first, to the chapter's
/// end. `from` is a page start of the layout at `s`. Each block is laid out
/// once for the whole run, so a long block costs the same per page as a short one.
pub fn page_starts_from(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    from: Pos,
    images: &mut dyn ImageSource,
) -> Vec<Pos> {
    measure_starts(fonts, s, ch, from, images, PageStyle::default())
}

fn measure_starts(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    from: Pos,
    images: &mut dyn ImageSource,
    style: PageStyle,
) -> Vec<Pos> {
    let mut starts = vec![from];
    let mut memo: BlockMemo = None;
    loop {
        let at = starts.last().copied().unwrap_or(from);
        let p = paginate_with(fonts, s, ch, at, images, &mut memo, style, true);
        if p.at_chapter_end || p.end <= p.start {
            return starts;
        }
        starts.push(p.end);
    }
}

/// Canvas row of the first line of `page` whose top is at or below `min_y`,
/// so a line starting there is shown in full under an overlay that covers
/// the rows above `min_y`. `None` if no line starts at or below `min_y`.
pub fn first_line_top_below(page: &Page, min_y: u32) -> Option<u32> {
    page.lines
        .iter()
        .map(|(y, _)| (page.origin.1 + y).round().max(0.0) as u32)
        .filter(|&top| top >= min_y)
        .min()
}

/// Index of the page that contains `p`: the last start `<= p`.
pub fn page_index_for(starts: &[Pos], p: Pos) -> usize {
    starts.partition_point(|&s| s <= p).saturating_sub(1)
}

/// The reader footer (demo `.foot` and `.fbar`). `left` is the chapter or
/// title in grey on the left, `right` the page count in grey on the right, and
/// `fraction` (0 to 1) fills a 2 px progress bar across the full width at
/// y 756, over a grey track.
pub fn draw_footer(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    s: &Settings,
    left: &str,
    right: &str,
    fraction: f32,
) {
    const GREY: u8 = 136;
    let (w, h) = (s.width as f32, s.height as f32);
    let size = 17.0;
    let margin = s.margin_px as f32;
    // Both labels are plain 17 px grey text, 5 px above the bottom edge.
    let baseline = h - 5.0;
    let right_w = fonts.measure_text(Face::Sans, size, right);
    let room = (w - 2.0 * margin - right_w - 24.0).max(0.0);
    let left = fit(fonts, Face::Sans, size, left, room);
    fonts.draw_text_ink(canvas, Face::Sans, size, margin, baseline, &left, GREY);
    fonts.draw_text_ink(
        canvas,
        Face::Sans,
        size,
        w - margin - right_w,
        baseline,
        right,
        GREY,
    );
    // The bar is the top of the footer band, wherever the screen ends.
    let bar_y = s.height.saturating_sub(s.bottom_px) as i32;
    canvas.fill_rect(0, bar_y, s.width, 2, GREY);
    let fill = (fraction.clamp(0.0, 1.0) * w).round() as u32;
    canvas.fill_rect(0, bar_y, fill, 2, 0);
}

/// Cut `text` with an ellipsis so it fits `max_w` pixels.
///
/// The old pop-one-char-and-remeasure loop was quadratic on a long
/// label. Width grows with the kept prefix, so binary-search the
/// largest kept prefix (in chars) whose trimmed form plus `…` fits;
/// this returns the same string as the linear scan for normal text.
/// The cut never falls inside a Devanagari cluster.
pub fn fit(fonts: &mut Fonts, face: Face, px: f32, text: &str, max_w: f32) -> String {
    if fonts.measure_text(face, px, text) <= max_w {
        return text.to_string();
    }
    let adv = fonts.byte_advances(face, px, text);
    // Byte end of the prefix holding k chars, for each k. A prefix may end
    // only where a cluster starts (the next byte has an advance).
    let ends: Vec<usize> = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .filter(|&e| e == text.len() || adv[e] != 0.0)
        .collect();
    let mut lo = 0usize; // kept count known/believed to fit (0 = just "…")
    let mut hi = ends.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("{}…", text[..ends[mid - 1]].trim_end());
        if fonts.measure_text(face, px, &cand) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        return "…".to_string();
    }
    format!("{}…", text[..ends[lo - 1]].trim_end())
}

/// Word-wrap `text` into at most `max_lines` lines of at most `max_w`
/// pixels. A word too long for a line is cut at a cluster boundary. If
/// text is left over, the last kept line ends with "…" (see [`fit`]).
pub fn wrap_lines(
    fonts: &mut Fonts,
    face: Face,
    px: f32,
    text: &str,
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let prefix = prefix_of(fonts, face, px, text);
    let ranges = {
        let base = text.as_ptr() as usize;
        let mut width_of = |s: &str| {
            let a = s.as_ptr() as usize - base;
            prefix[a + s.len()] - prefix[a]
        };
        let cut_ok = cut_ok_for(&prefix);
        let lim = Limits {
            width_at: &|_| max_w,
            cut_ok: &cut_ok,
        };
        break_lines_with(text, &lim, &mut width_of)
    };
    let mut lines: Vec<String> = ranges
        .iter()
        .map(|r| text[r.clone()].trim_end().to_string())
        .collect();
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            let cut = format!("{last}…");
            *last = fit(fonts, face, px, &cut, max_w);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_doc::Run;

    fn para(s: &str) -> Block {
        Block::Paragraph(vec![Run::plain(s)])
    }

    fn words(n: usize) -> String {
        (0..n)
            .map(|i| format!("word{}", i % 97))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn chapter(blocks: Vec<Block>) -> Chapter {
        Chapter {
            blocks,
            byte_offsets: vec![],
            anchors: vec![],
        }
    }

    fn check_chain(ch: &Chapter) -> Vec<Pos> {
        let mut f = Fonts::new();
        let s = Settings::default();
        let starts = page_starts(&mut f, &s, ch, &mut NoImages);
        assert_eq!(starts[0], (0, 0));
        for w in starts.windows(2) {
            assert!(w[0] < w[1], "{:?}", starts);
        }
        for i in 0..starts.len() {
            let p = paginate_from(&mut f, &s, ch, starts[i], &mut NoImages);
            if i + 1 < starts.len() {
                assert_eq!(p.end, starts[i + 1]);
                assert!(!p.at_chapter_end);
            } else {
                assert!(p.at_chapter_end);
            }
        }
        starts
    }

    #[test]
    fn long_paragraph_spans_pages() {
        let ch = chapter(vec![para(&words(3000))]);
        let starts = check_chain(&ch);
        assert!(starts.len() > 2, "{}", starts.len());
        assert!(starts.iter().all(|s| s.0 == 0));
    }

    #[test]
    fn many_blocks_chain() {
        let mut blocks = vec![Block::Heading {
            level: 1,
            text: vec![Run::plain("Title")],
        }];
        for i in 0..60 {
            blocks.push(para(&words(20 + i)));
        }
        blocks.push(Block::Rule);
        blocks.push(Block::Code("fn main() {\n    x\n}\n\n\nend".into()));
        check_chain(&chapter(blocks));
    }

    #[test]
    fn roomy_and_families_chain() {
        for (family, roomy) in [
            (Family::Book, true),
            (Family::Clear, false),
            (Family::Kids, true),
        ] {
            let mut blocks = vec![Block::Heading {
                level: 2,
                text: vec![Run::plain("Part")],
            }];
            for i in 0..30 {
                blocks.push(para(&words(40 + i)));
            }
            blocks.push(Block::Heading {
                level: 4,
                text: vec![Run::plain("Sub")],
            });
            blocks.push(para("प्यासा कौआ पानी की खोज में दूर-दूर तक उड़ा।"));
            let ch = chapter(blocks);
            let mut f = Fonts::new();
            let s = Settings {
                family,
                roomy,
                ..Settings::default()
            };
            let starts = page_starts(&mut f, &s, &ch, &mut NoImages);
            assert!(starts.len() > 2, "{family:?} {roomy}: {starts:?}");
            for i in 0..starts.len() {
                let p = paginate_from(&mut f, &s, &ch, starts[i], &mut NoImages);
                assert_eq!(p.end, starts.get(i + 1).copied().unwrap_or(p.end));
            }
        }
    }

    #[test]
    fn first_full_line_is_the_first_below_the_bar() {
        let ch = chapter(vec![para(&words(400))]);
        let mut f = Fonts::new();
        let s = Settings::default();
        let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let top = first_line_top_below(&page, 150).expect("a line below the bar");
        assert!(top >= 150, "{top}");
        // The line above it starts above the bar, so it is the partial one.
        let above = page
            .lines
            .iter()
            .map(|(y, _)| (page.origin.1 + y).round() as u32)
            .filter(|&t| t < 150)
            .max()
            .expect("a line above the bar");
        assert!(above < 150 && top - above < 60, "{above} {top}");
        assert_eq!(first_line_top_below(&page, 10_000), None);
    }

    #[test]
    fn mid_page_anchor_maps_to_page() {
        let ch = chapter(vec![para(&words(3000))]);
        let starts = check_chain(&ch);
        let mid = (0, (starts[1].1 + starts[2].1) / 2);
        assert_eq!(page_index_for(&starts, mid), 1);
        assert_eq!(page_index_for(&starts, starts[2]), 2);
        assert_eq!(page_index_for(&starts, (0, 0)), 0);
        // A mid-page start lays out from the line containing it.
        let mut f = Fonts::new();
        let p = paginate_from(&mut f, &Settings::default(), &ch, mid, &mut NoImages);
        assert!(p.end > mid);
    }

    struct Big;
    impl ImageSource for Big {
        fn load(&mut self, _: &str) -> Option<GrayImage> {
            Some(GrayImage {
                w: 10,
                h: 5000,
                pixels: vec![0; 50_000],
            })
        }
    }

    #[test]
    fn always_advances_with_giant_image() {
        let img = || Block::Image {
            src: "a".into(),
            alt: String::new(),
        };
        let ch = chapter(vec![img(), img(), para("after")]);
        let mut f = Fonts::new();
        let starts = page_starts(&mut f, &Settings::default(), &ch, &mut Big);
        assert_eq!(starts, vec![(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn long_alt_text_is_capped_and_fits_one_page() {
        // 2000 chars of alt text with no image: must not overflow the page.
        let alt = "word ".repeat(400);
        let ch = chapter(vec![Block::Image {
            src: "a".into(),
            alt,
        }]);
        let s = Settings::default();
        let mut f = Fonts::new();
        let p = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        assert!(p.end > (0, 0));
        assert!(p.lines.len() <= ALT_MAX_LINES, "{}", p.lines.len());
        for (y, line) in &p.lines {
            assert!(
                y + line.height <= s.content_h() + 0.5,
                "{y} + {} > {}",
                line.height,
                s.content_h()
            );
        }
        let last_text = p.lines.last().and_then(|(_, l)| {
            l.ops.iter().rev().find_map(|o| match o {
                Op::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
        });
        assert!(last_text.unwrap().ends_with('\u{2026}'));
    }

    #[test]
    fn list_positions_stay_within_text_len() {
        let item = |s: &str| vec![para(s)];
        let list = Block::List {
            ordered: true,
            start: 3,
            items: vec![
                item(&words(80)),
                vec![
                    para("nested:"),
                    Block::List {
                        ordered: false,
                        start: 1,
                        items: vec![item(&words(60)), item("x")],
                    },
                ],
            ],
        };
        let len = list.text_len() as u32;
        let mut f = Fonts::new();
        let s = Settings::default();
        let mut none = NoImages;
        let mut ctx = Ctx::new(&mut f, &mut none, &s);
        let lines = block_lines(&mut ctx, &list, false, false);
        assert!(lines.len() > 4);
        for w in lines.windows(2) {
            assert!(w[0].pos < w[1].pos);
        }
        assert!(lines.iter().all(|l| l.pos < len));
        check_chain(&chapter(vec![list]));
    }

    #[test]
    fn table_separators_do_not_count() {
        let cell = |s: &str| vec![Run::plain(s)];
        let t = Block::Table {
            rows: vec![vec![cell("ab"), cell("cd")], vec![cell("ef"), cell("g")]],
        };
        let mut f = Fonts::new();
        let s = Settings::default();
        let mut none = NoImages;
        let mut ctx = Ctx::new(&mut f, &mut none, &s);
        let lines = block_lines(&mut ctx, &t, false, false);
        assert_eq!(lines.iter().map(|l| l.pos).collect::<Vec<_>>(), vec![0, 4]);
    }

    #[test]
    fn fit_matches_the_linear_scan_and_handles_long_text() {
        let mut f = Fonts::new();
        // Short text is unchanged.
        assert_eq!(fit(&mut f, Face::Sans, 20.0, "short", 400.0), "short");
        // For a normal string the result is the same one the old
        // pop-and-remeasure scan produced.
        let text = "A rather long chapter title with trailing spaces   \nnext";
        let brute = {
            let mut chars: Vec<char> = text.chars().collect();
            let mut out = "…".to_string();
            while chars.pop().is_some() {
                let cand = format!("{}…", chars.iter().collect::<String>().trim_end());
                if f.measure_text(Face::Sans, 20.0, &cand) <= 300.0 {
                    out = cand;
                    break;
                }
            }
            out
        };
        assert_eq!(fit(&mut f, Face::Sans, 20.0, text, 300.0), brute);
        // A 10 KB label fits (the binary search does not scan it
        // char by char), and the result measures within the budget.
        let big = "w".repeat(10_000);
        let fitted = fit(&mut f, Face::Sans, 20.0, &big, 400.0);
        assert!(fitted.ends_with('…'), "{fitted:.40}");
        assert!(fitted.chars().count() < 100, "{}", fitted.chars().count());
        assert!(f.measure_text(Face::Sans, 20.0, &fitted) <= 400.0);
    }

    #[test]
    fn fit_never_cuts_inside_a_cluster() {
        let mut f = Fonts::new();
        let text = "क्षत्रिय क्षत्रिय क्षत्रिय";
        for max in [40.0, 80.0, 120.0] {
            let out = fit(&mut f, Face::Serif, 30.0, text, max);
            assert!(out.ends_with('…'), "{out}");
            let body = out.trim_end_matches('…');
            // A cut prefix must be a whole number of clusters: re-shaping
            // it must give the same glyphs as the prefix of the full text.
            if !body.is_empty() {
                let full = f.byte_advances(Face::Serif, 30.0, text);
                let end = body.len();
                assert!(
                    full[end] != 0.0 || end == text.len(),
                    "cut at {end} in {out}"
                );
            }
            assert!(f.measure_text(Face::Serif, 30.0, &out) <= max + 0.01);
        }
    }

    #[test]
    fn wrap_lines_caps_and_ellipsizes() {
        let mut f = Fonts::new();
        let text = words(60);
        let lines = wrap_lines(&mut f, Face::SansBold, 20.0, &text, 200.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
        for l in &lines {
            assert!(
                f.measure_text(Face::SansBold, 20.0, l) <= 200.0 + 0.01,
                "{l}"
            );
        }
        // Text that fits is not ellipsized.
        let short = wrap_lines(&mut f, Face::SansBold, 20.0, "one two", 300.0, 2);
        assert_eq!(short, vec!["one two".to_string()]);
        assert!(wrap_lines(&mut f, Face::Sans, 20.0, "x", 100.0, 0).is_empty());
    }

    #[test]
    fn wrap_lines_breaks_long_devanagari_words_at_clusters() {
        let mut f = Fonts::new();
        let word = "क्षत्रिय".repeat(12);
        let lines = wrap_lines(&mut f, Face::Serif, 30.0, &word, 120.0, 4);
        assert!(lines.len() > 1, "{lines:?}");
        let joined: String = lines
            .iter()
            .map(|l| l.trim_end_matches('…'))
            .collect::<Vec<_>>()
            .concat();
        assert!(word.starts_with(&joined), "lines are a prefix of the word");
    }

    #[test]
    fn justified_lines_fill_the_width_and_skip_the_last() {
        let mut f = Fonts::new();
        let s = Settings::default();
        let ch = chapter(vec![para(&words(200))]);
        let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let (_, first) = &page.lines[1];
        let right = first
            .ops
            .iter()
            .filter_map(|o| match o {
                Op::Text {
                    face,
                    size,
                    x,
                    text,
                    ..
                } => Some(x + f.measure_text(*face, *size, text.trim_end())),
                _ => None,
            })
            .fold(0.0f32, f32::max);
        // Justified: the first full line reaches the right margin.
        assert!(right > s.content_w() + 12.0 - 2.0, "{right}");
    }

    #[test]
    fn ragged_when_justify_is_off_or_kids_or_big() {
        let s0 = Settings {
            justify: false,
            ..Settings::default()
        };
        let s1 = Settings {
            family: Family::Kids,
            ..Settings::default()
        };
        let s2 = Settings {
            size_px: 34.0,
            ..Settings::default()
        };
        let ch = chapter(vec![para(&words(200))]);
        for s in [s0, s1, s2] {
            let mut f = Fonts::new();
            let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
            let (_, first) = &page.lines[1];
            // Ragged lines keep one op per span: a single paragraph op.
            assert_eq!(first.ops.len(), 1, "{s:?}");
        }
    }

    #[test]
    fn deva_paragraph_is_not_justified_and_gets_taller_lines() {
        let mut f = Fonts::new();
        let s = Settings::default();
        let deva = "प्यासा कौआ पानी की खोज में दूर-दूर तक उड़ा, पर उसे कहीं पानी नहीं मिला। ".repeat(8);
        let ch = chapter(vec![para(&deva)]);
        let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let h = page.lines[0].1.height;
        assert!(
            (h - (s.size_px * 1.42 + 0.2 * s.size_px)).abs() < 0.01,
            "{h}"
        );
        let (_, l1) = &page.lines[1];
        assert_eq!(l1.ops.len(), 1, "no justified word split");
    }

    #[test]
    fn first_line_indent_only_after_a_paragraph() {
        let mut f = Fonts::new();
        let s = Settings::default();
        let x_of_first = |ch: &Chapter, b: usize, after_para: bool, f: &mut Fonts| {
            let mut none = NoImages;
            let mut ctx = Ctx::new(f, &mut none, &s);
            let lines = block_lines(&mut ctx, &ch.blocks[b], after_para, b == 0);
            match &lines[0].ops[0] {
                Op::Text { x, .. } => *x,
                _ => panic!("text first"),
            }
        };
        let ch = chapter(vec![
            para(&words(20)),
            para(&words(20)),
            Block::Rule,
            para(&words(20)),
        ]);
        let margin = s.margin_px as f32;
        let indent = INDENT_EM * s.size_px;
        // Block 0 is the first of the chapter: no indent.
        assert!((x_of_first(&ch, 0, false, &mut f) - margin).abs() < 0.01);
        // Block 1 follows a paragraph: indented.
        assert!((x_of_first(&ch, 1, true, &mut f) - (margin + indent)).abs() < 0.01);
        // Block 3 follows a rule: no indent.
        assert!(
            (x_of_first(&ch, 3, false, &mut f) - margin).abs() < 0.01,
            "after a rule"
        );
    }

    #[test]
    fn render_clipped_leaves_out_lines_below_the_bar() {
        let mut f = Fonts::new();
        let s = Settings::default();
        let ch = chapter(vec![para(&words(400))]);
        let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let mut full = Canvas::new(s.width, s.height);
        render(&mut f, &page, &mut full);
        // Clip at 300: nothing below 300 may be drawn.
        let mut cut = Canvas::new(s.width, s.height);
        render_clipped(&mut f, &page, &mut cut, 0, 300);
        for y in 300..s.height {
            let row = (y * s.width) as usize..((y + 1) * s.width) as usize;
            assert!(cut.pixels[row].iter().all(|&p| p == 255), "ink at row {y}");
        }
        assert!(cut.pixels.iter().any(|&p| p < 128), "some text kept");
    }

    #[test]
    fn contrast_curves_body_text_only() {
        let s = Settings::default();
        let ch = chapter(vec![
            Block::Heading {
                level: 3,
                text: vec![Run::plain("A heading in fine print")],
            },
            para(&words(60)),
        ]);
        let render_at = |level: u8| {
            let mut f = Fonts::new();
            f.set_contrast(level);
            let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
            let mut c = Canvas::new(s.width, s.height);
            render(&mut f, &page, &mut c);
            (page, c)
        };
        let (page, plain) = render_at(0);
        let (_, curved) = render_at(3);
        let rows_of = |(y, line): &(f32, Line)| {
            let top = (page.origin.1 + y) as u32;
            top..top + line.height as u32
        };
        // The heading (first line) is pixel-identical at both levels.
        let head = rows_of(&page.lines[0]);
        for y in head {
            let row = (y * s.width) as usize..((y + 1) * s.width) as usize;
            assert_eq!(
                plain.pixels[row.clone()],
                curved.pixels[row],
                "heading row {y} must not curve"
            );
        }
        // Body lines only ever darken, and do darken.
        let mut darker = false;
        for pair in page.lines.iter().skip(1) {
            for y in rows_of(pair) {
                let row = (y * s.width) as usize..((y + 1) * s.width) as usize;
                for (b, p) in curved.pixels[row.clone()].iter().zip(&plain.pixels[row]) {
                    assert!(b <= p, "curved body pixel lighter than plain");
                    darker |= b < p;
                }
            }
        }
        assert!(darker, "body text darkened at level 3");
    }

    #[test]
    fn text_lines_expose_counted_spans_in_reading_order() {
        let mut f = Fonts::new();
        let s = Settings::default();
        let text = words(40);
        let ch = chapter(vec![para(&text), para("second block here")]);
        let page = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let lines = page.text_lines();
        assert!(!lines.is_empty());
        assert!(lines.iter().all(|l| l.block == 0 || l.block == 1));
        assert!(lines.windows(2).all(|w| w[0].y_top < w[1].y_top));
        // Span char offsets are counted positions in words(120): the
        // joined span texts (spaces between justified word spans lost)
        // still appear in order and chars never go backwards.
        let mut last = (0u32, 0u32);
        let mut joined = String::new();
        for l in &lines {
            for sp in &l.spans {
                assert!(
                    (l.block, sp.char) >= last,
                    "{last:?} then {:?}",
                    (l.block, sp.char)
                );
                assert!(sp.end_x > sp.x);
                last = (l.block, sp.char);
                joined.push_str(&sp.text);
                joined.push(' ');
            }
        }
        assert!(joined.contains("word0"), "{joined}");
        assert!(joined.contains("second"), "{joined}");
        // First span starts at the margin with char 0.
        let first = &lines[0].spans[0];
        assert_eq!(first.char, 0);
        assert_eq!(first.x, s.margin_px as f32);
    }

    #[test]
    fn empty_chapter() {
        let mut f = Fonts::new();
        let ch = chapter(vec![]);
        assert_eq!(
            page_starts(&mut f, &Settings::default(), &ch, &mut NoImages),
            vec![(0, 0)]
        );
    }
    #[test]
    fn drop_initial_cases() {
        assert_eq!(drop_initial("Hello world"), Some(('H', 1)));
        assert_eq!(drop_initial("\u{201c}Hello"), Some(('H', 2)));
        assert_eq!(drop_initial("\"Hi"), Some(('H', 2)));
        assert_eq!(drop_initial("9 lives"), None, "digits: no initial");
        assert_eq!(drop_initial("गली के"), None, "Hindi: no initial");
        assert_eq!(drop_initial(""), None);
        assert_eq!(drop_initial(" hi"), None);
    }

    #[test]
    fn styled_drop_indent_skips_letter_and_indents_three_lines() {
        let mut f = Fonts::new();
        let s = Settings {
            size_px: 34.0,
            margin_px: 162,
            width: 1404,
            height: 1872,
            top_px: 120,
            bottom_px: 172,
            ..Settings::default()
        };
        let style = PageStyle {
            drop_indent_px: 156.0,
            drop_indent_lines: 3,
            ..PageStyle::default()
        };
        let text = format!("Hello {}", words(120));
        let ch = chapter(vec![para(&text)]);
        let page = paginate_from_styled(&mut f, &s, &ch, (0, 0), &mut NoImages, style);
        let lines = page.text_lines();
        assert!(lines.len() > 3);
        let first_text: String = lines[0].spans.iter().map(|sp| sp.text.as_str()).collect();
        assert!(
            first_text.starts_with("ello"),
            "letter left out: {first_text}"
        );
        assert!(
            (lines[0].spans[0].x - (162.0 + 156.0)).abs() < 1.0,
            "x0={}",
            lines[0].spans[0].x
        );
        assert!(
            (lines[3].spans[0].x - 162.0).abs() < 1.0,
            "4th line not indented: {}",
            lines[3].spans[0].x
        );
        // Positions still count the skipped letter.
        assert_eq!(lines[0].spans[0].char, 1);
    }

    #[test]
    fn styled_left_move_keeps_line_breaks() {
        let mut f = Fonts::new();
        let s = Settings {
            size_px: 34.0,
            margin_px: 162,
            width: 1404,
            height: 1872,
            ..Settings::default()
        };
        let ch = chapter(vec![para(&words(200))]);
        let plain = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let style = PageStyle {
            left_px: 56,
            content_w_px: 1080.0,
            ..PageStyle::default()
        };
        let moved = paginate_from_styled(&mut f, &s, &ch, (0, 0), &mut NoImages, style);
        assert_eq!(plain.end, moved.end);
        let texts = |pg: &Page| -> Vec<String> {
            pg.text_lines()
                .iter()
                .map(|l| l.spans.iter().map(|sp| sp.text.as_str()).collect())
                .collect()
        };
        assert_eq!(texts(&plain), texts(&moved), "same breaks, only x moved");
        assert!(
            (moved.text_lines()[0].spans[0].x - plain.text_lines()[0].spans[0].x + 106.0).abs()
                < 1.0
        );
    }

    #[test]
    fn styled_justify_beyond_default_cap() {
        let mut f = Fonts::new();
        let s = Settings {
            size_px: 40.0,
            margin_px: 20,
            width: 600,
            height: 800,
            justify: true,
            ..Settings::default()
        };
        let ch = chapter(vec![para(&words(80))]);
        let max_end = |pg: &Page| {
            pg.text_lines()
                .iter()
                .flat_map(|l| l.spans.iter().map(|sp| sp.end_x))
                .fold(0.0f32, f32::max)
        };
        let plain = paginate_from(&mut f, &s, &ch, (0, 0), &mut NoImages);
        let style = PageStyle {
            justify_all_sizes: true,
            ..PageStyle::default()
        };
        let styled = paginate_from_styled(&mut f, &s, &ch, (0, 0), &mut NoImages, style);
        let right = 600.0 - 20.0;
        assert!(
            max_end(&styled) > max_end(&plain) + 10.0,
            "styled reaches further: plain {} styled {}",
            max_end(&plain),
            max_end(&styled)
        );
        assert!(
            max_end(&styled) > right - 2.0,
            "styled justified to the edge: {}",
            max_end(&styled)
        );
    }

    #[test]
    fn styled_hindi_first_word_is_larger() {
        let mut f = Fonts::new();
        let s = Settings {
            size_px: 34.0,
            margin_px: 162,
            width: 1404,
            height: 1872,
            ..Settings::default()
        };
        let style = PageStyle {
            hindi_first_word_scale: 1.75,
            ..PageStyle::default()
        };
        let ch = chapter(vec![para(
            "नमस्ते दुनिया यह एक परीक्षण वाक्य है जिसे हर पंक्ति में जगह चाहिए और आगे भी शब्द हैं",
        )]);
        let page = paginate_from_styled(&mut f, &s, &ch, (0, 0), &mut NoImages, style);
        let lines = page.text_lines();
        let first = &lines[0].spans[0];
        assert_eq!(first.text, "नमस्ते");
        assert!(
            (first.size - 34.0 * 1.75).abs() < 0.01,
            "size {}",
            first.size
        );
        assert!(
            (lines[0].height - 34.0 * 1.62).abs() < 34.0 * 0.25,
            "line height ~1.62em-ish: {}",
            lines[0].height
        );
    }

    fn opening_style() -> PageStyle {
        PageStyle {
            opening_title_scale: 1.6,
            line_factor: 1.5,
            deva_line_factor: 1.6,
            hindi_first_word_scale: 1.75,
            drop_indent_px: 80.0,
            drop_indent_lines: 3,
            indent_em: 1.4,
            ..PageStyle::default()
        }
    }

    fn head(s: &str) -> Block {
        Block::Heading {
            level: 1,
            text: vec![Run::plain(s)],
        }
    }

    #[test]
    fn opening_reserves_its_height_and_leaves_one_empty_line() {
        let s = Settings::default();
        let px = s.size_px;
        let mut fonts = Fonts::new();
        for (blocks, titles, reserve) in [
            (vec![head("Down"), para(&words(80))], 1usize, 0.0f32),
            (vec![head("Down"), para(&words(80))], 1, 30.0),
            (
                vec![head("Chapter One"), head("Down"), para(&words(80))],
                2,
                0.0,
            ),
            (vec![head(&words(14)), para(&words(80))], 1, 0.0),
        ] {
            let ch = chapter(blocks);
            let style = PageStyle {
                opening_name_px: reserve,
                ..opening_style()
            };
            let p = paginate_from_styled(&mut fonts, &s, &ch, (0, 0), &mut NoImages, style);
            let lines = p.text_lines();
            assert_eq!(lines[0].y_top, s.top_px as f32 + reserve);
            // No two lines overlap.
            for w in lines.windows(2) {
                assert!(w[1].y_top >= w[0].y_top + w[0].height - 0.01);
            }
            let at = lines.iter().position(|l| l.block == titles as u32).unwrap();
            let above = &lines[at - 1];
            assert!((above.height - 1.6 * 1.5 * px).abs() < 0.01);
            let gap = lines[at].y_top - (above.y_top + above.height);
            assert!((gap - 1.5 * px).abs() < 0.01, "one empty line: {gap}");
        }
    }

    #[test]
    fn opening_hides_a_repeated_title_and_does_not_indent_the_text() {
        let s = Settings::default();
        let mut fonts = Fonts::new();
        let ch = chapter(vec![
            head("I. Down the Hole"),
            para("Down the Hole"),
            para(&format!("Alice {}", words(80))),
        ]);
        let p = paginate_from_styled(&mut fonts, &s, &ch, (0, 0), &mut NoImages, opening_style());
        let lines = p.text_lines();
        assert!(lines.iter().all(|l| l.block != 1), "repeat left out");
        let body: Vec<_> = lines.iter().filter(|l| l.block == 2).collect();
        assert_eq!(body[0].spans[0].x, body[1].spans[0].x, "indented once");
        assert!(repeats_title(&ch, 1) && !repeats_title(&ch, 2));
    }

    #[test]
    fn only_the_first_hindi_word_is_bold() {
        let s = Settings::default();
        let mut fonts = Fonts::new();
        let ch = chapter(vec![head("पहला"), para("गली के आखिरी मकान की ऊपरी खिड़की")]);
        let p = paginate_from_styled(&mut fonts, &s, &ch, (0, 0), &mut NoImages, opening_style());
        let lines = p.text_lines();
        let l = lines.iter().find(|l| l.block == 1).unwrap();
        assert_eq!(l.spans[0].face, Face::SerifBold);
        assert_eq!(l.spans[1].face, Face::Serif);
    }

    struct OneImage(u32, u32);
    impl ImageSource for OneImage {
        fn load(&mut self, _: &str) -> Option<GrayImage> {
            Some(GrayImage {
                w: self.0,
                h: self.1,
                pixels: vec![90; (self.0 * self.1) as usize],
            })
        }
    }

    fn image_of(p: &Page) -> (f32, f32, u32, u32) {
        let found = p.lines.iter().find_map(|(y, l)| match l.ops.first() {
            Some(Op::Image { x, img }) => Some((*x, *y, img.w, img.h)),
            _ => None,
        });
        found.expect("an image on the page")
    }

    #[test]
    fn a_picture_page_fills_and_is_centred() {
        let s = Settings::default();
        let style = PageStyle {
            small_image_px: 100,
            picture_left_px: 20.0,
            picture_w_px: 560.0,
            ..opening_style()
        };
        let mut f = Fonts::new();
        let pic = || Block::Image {
            src: "a".into(),
            alt: String::new(),
        };
        let lay = |f: &mut Fonts, blocks, w, h| {
            let ch = chapter(blocks);
            paginate_from_styled(f, &s, &ch, (0, 0), &mut OneImage(w, h), style)
        };
        // Wide: the full width, in the middle of the height.
        let p = lay(&mut f, vec![pic(), para("One short line.")], 280, 140);
        let (x, y, w, h) = image_of(&p);
        assert_eq!((x, w, h), (20.0, 560, 280));
        let last = p.text_lines().pop().unwrap();
        let below = s.height as f32 - s.bottom_px as f32 - (last.y_top + last.height);
        assert!((below - y).abs() < 3.0, "centred: {y} above, {below} below");
        assert!(p.at_chapter_end);
        // Tall: the room the text leaves; both stay on one page.
        let p = lay(&mut f, vec![pic(), para("One short line.")], 200, 400);
        let (_, _, _, h) = image_of(&p);
        assert!(p.at_chapter_end && h > 600, "{h}");
        // Much text, or only a logo: laid out as before.
        let p = lay(&mut f, vec![pic(), para(&words(400))], 280, 140);
        assert_eq!(image_of(&p).1, 0.0);
        let p = lay(&mut f, vec![pic(), para("Publisher")], 90, 40);
        assert_eq!((image_of(&p).2, image_of(&p).3), (90, 40), "its own size");
    }

    #[test]
    fn an_initial_needs_three_lines_of_text() {
        let s = Settings::default();
        let style = PageStyle {
            initial_min_lines: 3,
            ..opening_style()
        };
        let mut f = Fonts::new();
        let first = |f: &mut Fonts, text: &str| {
            let ch = chapter(vec![para(text), para("More.")]);
            let p = paginate_from_styled(f, &s, &ch, (0, 0), &mut NoImages, style);
            p.text_lines()[0].spans[0].char
        };
        assert_eq!(first(&mut f, "CONTRACT BAIT"), 0, "plain");
        assert_eq!(
            first(&mut f, &format!("The {}", words(60))),
            1,
            "an initial"
        );
        // The three lines beside it stay together.
        let mut blocks: Vec<Block> = (0..1).map(|_| head(&words(70))).collect();
        blocks.push(para(&format!("The {}", words(60))));
        let ch = chapter(blocks);
        let mut at = (0, 0);
        loop {
            let p = paginate_from_styled(&mut f, &s, &ch, at, &mut NoImages, style);
            let n = p.text_lines().iter().filter(|l| l.block == 1).count();
            assert!(
                n == 0 || n >= 3 || p.start.1 > 0,
                "{n} lines beside an initial"
            );
            if p.at_chapter_end {
                break;
            }
            at = p.end;
        }
    }

    /// Images named "WxH"; any other name is missing. Counts the loads.
    struct Named(usize);
    impl ImageSource for Named {
        fn load(&mut self, src: &str) -> Option<GrayImage> {
            self.0 += 1;
            let (w, h) = self.size(src)?;
            Some(GrayImage {
                w,
                h,
                pixels: vec![90; (w * h) as usize],
            })
        }
        fn size(&mut self, src: &str) -> Option<(u32, u32)> {
            let (w, h) = src.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        }
    }

    #[test]
    fn measured_starts_match_decoded_pages_and_load_nothing() {
        let pic = |src: &str| Block::Image {
            src: src.into(),
            alt: "a picture ".repeat(30),
        };
        let mut long = vec![head("Title"), para("Title")];
        for src in [
            "40x30", "600x800", "90x900", "900x90", "1x1", "gone", "280x140",
        ] {
            long.push(para(&words(70)));
            long.push(pic(src));
        }
        long.push(para(&words(200)));
        let chapters = [
            chapter(long),
            chapter(vec![pic("280x140"), para("One short line.")]),
            chapter(vec![pic("90x40"), pic("200x400"), para("Two.")]),
        ];
        let small = Settings::default();
        let big = Settings {
            size_px: 40.0,
            roomy: true,
            ..Settings::default()
        };
        let picture = PageStyle {
            small_image_px: 100,
            picture_left_px: 20.0,
            picture_w_px: 560.0,
            ..opening_style()
        };
        let fine = PageStyle {
            fine: Some(Fine {
                line_px: 36.0,
                deva_line_px: 40.0,
                hyphenate: true,
                para_gap_px: 0.0,
                dark: false,
            }),
            ..picture
        };
        let mut f = Fonts::new();
        for ch in &chapters {
            for s in [&small, &big] {
                for style in [PageStyle::default(), picture, fine] {
                    let mut drawn = vec![(0, 0)];
                    loop {
                        let at = drawn[drawn.len() - 1];
                        let p = paginate_from_styled(&mut f, s, ch, at, &mut Named(0), style);
                        if p.at_chapter_end || p.end <= p.start {
                            break;
                        }
                        drawn.push(p.end);
                    }
                    let mut images = Named(0);
                    let measured = measure_starts(&mut f, s, ch, (0, 0), &mut images, style);
                    assert_eq!(measured, drawn, "{s:?} {style:?}");
                    assert_eq!(images.0, 0, "measuring loads nothing");
                }
            }
        }
    }

    #[test]
    fn a_shared_cache_never_draws_measured_lines() {
        let ch = chapter(vec![Block::Image {
            src: "40x30".into(),
            alt: String::new(),
        }]);
        let (mut f, s) = (Fonts::new(), Settings::default());
        let (mut images, mut cache) = (Named(0), PageCache::new());
        let m = measure_cached(&mut f, &s, &ch, (0, 0), &mut images, &mut cache);
        assert_eq!(images.0, 0);
        let p = paginate_cached(&mut f, &s, &ch, (0, 0), &mut images, &mut cache);
        assert_eq!((m.end, image_of(&m)), (p.end, image_of(&p)));
        let mut c = Canvas::new(s.width, s.height);
        render(&mut f, &m, &mut c);
        assert!(c.pixels.iter().all(|&v| v == 255));
        render(&mut f, &p, &mut c);
        assert!(c.pixels.iter().any(|&v| v < 255));
    }

    #[test]
    fn smooth_images_keep_flat_areas_and_edges() {
        let mut img = GrayImage {
            w: 4,
            h: 2,
            pixels: vec![0, 0, 255, 255, 0, 0, 255, 255],
        };
        for (w, h) in [(16.0, 8.0), (2.0, 1.0), (4.0, 2.0)] {
            let out = smooth_image(&img, w, h, 9.0);
            assert_eq!((out.w as f32, out.h as f32), (w, h));
            let (a, b) = (out.pixels[0], out.pixels[out.w as usize - 1]);
            assert!(a < 60 && b > 195, "{a} {b}");
            assert!(w < 4.0 || (a, b) == (0, 255));
        }
        img.pixels.clear();
        smooth_image(&img, 10.0, 10.0, 2.0);
    }
}

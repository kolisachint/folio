//! Block layout and lazy pagination (DESIGN §7.2, §7.5, §7.9).
//!
//! A chapter is laid out one top-level block at a time, starting from a
//! stored position, only until one page is full. There is no pagination
//! cache. [`page_starts`] walks a whole chapter for backward paging.
//!
//! Positions are `(block, char)`: a top-level block index and a count of
//! chars into it, consistent with [`Block::text_len`]. List markers and
//! table separators count 0; images and rules count 1.

use folio_doc::{Block, Chapter, Run, Style};

use crate::canvas::{quantize16, Canvas};
use crate::fonts::{Face, Fonts};
use crate::linebreak::break_lines;

/// `(top-level block index, char offset in that block)`.
pub type Pos = (u32, u32);

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Body font size in pixels (spec: steps of 18 to 48 px, default 26).
    pub size_px: f32,
    /// Left and right margin in pixels.
    pub margin_px: u32,
    /// Top margin in pixels (14: the screen is small, so the text uses most of it).
    pub top_px: u32,
    /// Band at the bottom for the footer, in pixels (`FOOTER_PX`).
    pub bottom_px: u32,
    pub width: u32,
    pub height: u32,
}

/// Height of the footer band at the bottom of a reader page: a 2 px
/// progress bar, a small gap and one line of 17 px labels.
pub const FOOTER_PX: u32 = 26;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            size_px: 26.0,
            margin_px: 12,
            top_px: 14,
            bottom_px: FOOTER_PX,
            width: 600,
            height: 800,
        }
    }
}

impl Settings {
    fn body_px(&self) -> f32 {
        self.size_px
    }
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
}

/// An [`ImageSource`] with no images; every image shows its alt text.
pub struct NoImages;

impl ImageSource for NoImages {
    fn load(&mut self, _src: &str) -> Option<GrayImage> {
        None
    }
}

#[derive(Debug, Clone)]
enum Op {
    /// `x` absolute; baseline is the line's ascent.
    Text {
        face: Face,
        size: f32,
        x: f32,
        text: String,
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

#[derive(Debug, Clone)]
struct Line {
    pos: u32,
    height: f32,
    ascent: f32,
    space_before: f32,
    /// Cannot start a page: it has no counted chars of its own.
    glued: bool,
    ops: Vec<Op>,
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

struct Ctx<'a> {
    fonts: &'a mut Fonts,
    images: &'a mut dyn ImageSource,
    px: f32,
    content_h: f32,
}

/// One inline segment: text, its style, and whether its chars count
/// toward positions.
struct Seg {
    text: String,
    style: Style,
    counted: bool,
}

fn face_of(style: Style, force_bold: bool) -> Face {
    Face::for_style(style.bold || force_bold, style.italic)
}

/// Lay out inline segments into wrapped lines.
fn inline(
    ctx: &mut Ctx,
    segs: &[Seg],
    size: f32,
    force_bold: bool,
    x0: f32,
    w: f32,
    char_base: u32,
) -> Vec<Line> {
    let mut text = String::new();
    let mut spans = Vec::with_capacity(segs.len());
    for s in segs {
        let a = text.len();
        text.push_str(&s.text);
        spans.push((a, text.len(), face_of(s.style, force_bold), s.counted));
    }

    let fonts = &mut *ctx.fonts;
    // prefix[i] = advance of text[..i]. Each span is shaped once.
    let mut prefix = Vec::with_capacity(text.len() + 1);
    prefix.push(0.0f32);
    for &(sa, sb, face, _) in &spans {
        for a in fonts.byte_advances(face, size, &text[sa..sb]) {
            prefix.push(prefix.last().unwrap() + a);
        }
    }
    let base = text.as_ptr() as usize;
    let ranges = {
        let mut width_of = |s: &str| {
            let a = s.as_ptr() as usize - base;
            prefix[a + s.len()] - prefix[a]
        };
        break_lines(&text, w, &mut width_of)
    };

    let m = fonts.line_metrics(face_of(Style::PLAIN, force_bold), size);
    let mut out = Vec::with_capacity(ranges.len());
    for r in ranges {
        let mut pos = char_base;
        for &(sa, sb, _, counted) in &spans {
            if counted && sa < r.start {
                pos += text[sa..sb.min(r.start)].chars().count() as u32;
            }
        }
        let mut ops = Vec::new();
        let mut x = x0;
        for &(sa, sb, face, _) in &spans {
            let (lo, hi) = (sa.max(r.start), sb.min(r.end));
            if lo < hi {
                let t = &text[lo..hi];
                let adv = prefix[hi] - prefix[lo];
                if !t.trim().is_empty() {
                    ops.push(Op::Text {
                        face,
                        size,
                        x,
                        text: t.to_string(),
                    });
                }
                x += adv;
            }
        }
        out.push(Line {
            pos,
            height: m.height(),
            ascent: m.ascent,
            space_before: 0.0,
            glued: false,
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
        })
        .collect()
}

fn scale_image(img: &GrayImage, max_w: f32, max_h: f32) -> GrayImage {
    let s = (max_w / img.w.max(1) as f32)
        .min(max_h / img.h.max(1) as f32)
        .min(2.0);
    let w = ((img.w as f32 * s) as u32).max(1);
    let h = ((img.h as f32 * s) as u32).max(1);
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

/// Append the lines of `block` (nested blocks too) to `out`.
fn flatten(ctx: &mut Ctx, block: &Block, x0: f32, w: f32, char_base: u32, out: &mut Vec<Line>) {
    let px = ctx.px;
    match block {
        Block::Heading { level, text } => {
            let f = match level {
                1 => 1.6,
                2 => 1.35,
                3 => 1.15,
                _ => 1.0,
            };
            out.extend(inline(
                ctx,
                &runs_to_segs(text),
                px * f,
                true,
                x0,
                w,
                char_base,
            ));
        }
        Block::Paragraph(runs) => {
            out.extend(inline(
                ctx,
                &runs_to_segs(runs),
                px,
                false,
                x0,
                w,
                char_base,
            ));
        }
        Block::List {
            ordered,
            start,
            items,
        } => {
            let indent = 1.5 * px;
            let mut base = char_base;
            for (i, item) in items.iter().enumerate() {
                let marker = if *ordered {
                    format!("{}. ", start + i as u64)
                } else {
                    "• ".to_string()
                };
                let first = out.len();
                for b in item {
                    flatten(ctx, b, x0 + indent, w - indent, base, out);
                    base += b.text_len() as u32;
                }
                if out.len() == first {
                    // Empty item: still draw its marker on a line of its own.
                    let m = ctx.fonts.line_metrics(Face::Serif, px);
                    out.push(Line {
                        pos: base,
                        height: m.height(),
                        ascent: m.ascent,
                        space_before: 0.0,
                        glued: false,
                        ops: vec![],
                    });
                }
                let mw = ctx.fonts.measure_text(Face::Serif, px, &marker);
                out[first].ops.push(Op::Text {
                    face: Face::Serif,
                    size: px,
                    x: x0 + indent - mw,
                    text: marker,
                });
            }
        }
        Block::Quote(blocks) => {
            let indent = px;
            let first = out.len();
            let mut base = char_base;
            for b in blocks {
                flatten(ctx, b, x0 + indent, w - indent, base, out);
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
            }];
            let mut lines = inline(
                ctx,
                &seg,
                px * 0.85,
                false,
                x0 + 0.3 * px,
                w - 0.6 * px,
                char_base,
            );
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
            for row in rows {
                let mut segs = Vec::new();
                let mut n = 0u32;
                for (c, cell) in row.iter().enumerate() {
                    if c > 0 {
                        segs.push(Seg {
                            text: "  |  ".into(),
                            style: Style::PLAIN,
                            counted: false,
                        });
                    }
                    for r in cell {
                        n += r.text.chars().count() as u32;
                        segs.push(Seg {
                            text: r.text.clone(),
                            style: r.style,
                            counted: true,
                        });
                    }
                }
                out.extend(inline(ctx, &segs, px, false, x0, w, base));
                base += n;
            }
        }
        Block::Rule => {
            let m = ctx.fonts.line_metrics(Face::Serif, px);
            let h = m.height();
            out.push(Line {
                pos: char_base,
                height: h,
                ascent: m.ascent,
                space_before: 0.0,
                glued: false,
                ops: vec![Op::Rect {
                    x: x0 + w / 4.0,
                    dy: (h / 2.0).round(),
                    w: w / 2.0,
                    h: 1.0,
                    v: 0,
                }],
            });
        }
        Block::Image { src, alt } => match ctx.images.load(src) {
            Some(img) => {
                let img = scale_image(&img, w, ctx.content_h);
                let x = x0 + ((w - img.w as f32) / 2.0).max(0.0);
                out.push(Line {
                    pos: char_base,
                    height: img.h as f32,
                    ascent: 0.0,
                    space_before: 0.0,
                    glued: false,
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
                }];
                let lines = inline(ctx, &seg, px, false, x0, w, char_base);
                out.extend(cap_alt_lines(&mut *ctx.fonts, lines, x0, w));
            }
        },
    }
}

/// All lines of one top-level block, with block spacing and glue set.
fn block_lines(ctx: &mut Ctx, block: &Block, s: &Settings) -> Vec<Line> {
    let mut lines = Vec::new();
    flatten(ctx, block, s.margin_px as f32, s.content_w(), 0, &mut lines);
    for i in 1..lines.len() {
        if lines[i].pos <= lines[i - 1].pos {
            lines[i].glued = true;
        }
    }
    let lh = ctx.fonts.line_metrics(Face::Serif, ctx.px).height();
    if let Some(first) = lines.first_mut() {
        first.space_before = match block {
            Block::Heading { .. } => 0.8 * lh,
            _ => 0.5 * lh,
        };
    }
    lines
}

/// Lay out one page starting at `start`.
pub fn paginate_from(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    start: Pos,
    images: &mut dyn ImageSource,
) -> Page {
    let mut ctx = Ctx {
        fonts,
        images,
        px: s.body_px(),
        content_h: s.content_h(),
    };
    let content_h = ctx.content_h;
    let mut placed: Vec<(f32, Line)> = Vec::new();
    let mut y = 0.0f32;
    let origin = (0.0, s.top_px as f32);
    let mut b = start.0 as usize;
    while b < ch.blocks.len() {
        let lines = block_lines(&mut ctx, &ch.blocks[b], s);
        let skip = if b == start.0 as usize {
            lines
                .iter()
                .rposition(|l| l.pos <= start.1 && !l.glued)
                .unwrap_or(0)
        } else {
            0
        };
        for (i, line) in lines.into_iter().enumerate().skip(skip) {
            let sb = if placed.is_empty() || i != 0 {
                0.0
            } else {
                line.space_before
            };
            if !placed.is_empty() && !line.glued && y + sb + line.height > content_h {
                let end = (b as u32, line.pos);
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
            placed.push((y, line));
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
    for (y, line) in &page.lines {
        let top = page.origin.1 + y;
        for op in &line.ops {
            match op {
                Op::Text {
                    face,
                    size,
                    x,
                    text,
                } => {
                    fonts.draw_text(canvas, *face, *size, *x, (top + line.ascent).round(), text);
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
    let mut starts = vec![(0, 0)];
    loop {
        let p = paginate_from(fonts, s, ch, *starts.last().unwrap(), images);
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
pub fn fit(fonts: &mut Fonts, face: Face, px: f32, text: &str, max_w: f32) -> String {
    if fonts.measure_text(face, px, text) <= max_w {
        return text.to_string();
    }
    // Byte end of the prefix holding k chars, for each k.
    let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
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
        let mut ctx = Ctx {
            fonts: &mut f,
            images: &mut NoImages,
            px: s.body_px(),
            content_h: s.content_h(),
        };
        let lines = block_lines(&mut ctx, &list, &s);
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
        let mut ctx = Ctx {
            fonts: &mut f,
            images: &mut NoImages,
            px: s.body_px(),
            content_h: s.content_h(),
        };
        let lines = block_lines(&mut ctx, &t, &s);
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
    fn empty_chapter() {
        let mut f = Fonts::new();
        let ch = chapter(vec![]);
        assert_eq!(
            page_starts(&mut f, &Settings::default(), &ch, &mut NoImages),
            vec![(0, 0)]
        );
    }
}

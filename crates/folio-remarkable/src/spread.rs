//! Two pages side by side (SPEC.md "Two pages"): the owner turns the
//! tablet sideways, the panel and its frame stay portrait. A spread is
//! drawn on a 1872x1404 landscape canvas and then turned by 90 degrees
//! into the 1404x1872 frame.
//!
//! Pure: no files, no clock. Everything here is in landscape pixels
//! unless a name says portrait; [`SpreadGeometry`] converts.
//!
//! Pages are counted per chapter, so a chapter always opens on the
//! left page.

use folio_doc::{Block, Chapter};
use folio_layout::fonts::has_devanagari;
use folio_layout::layout::{paginate_cached_styled, PageCache};
use folio_layout::{
    drop_initial, fit, page_index_for, render, wrap_lines, Canvas, Face, Family, Fonts,
    ImageSource, Page, PageStyle, PageTextLine, Pos, Settings,
};

use crate::highlights::{draw_bands, highlight_rects, stroke_range, ChapterText};
use crate::icons;
use crate::ui::Rect;

/// Landscape canvas size.
pub const LAND_W: u32 = 1872;
pub const LAND_H: u32 = 1404;
/// Portrait frame size.
pub const PORT_W: u32 = LAND_H;
pub const PORT_H: u32 = LAND_W;

pub const COLUMN_W: i32 = 752;
pub const LEFT_X: i32 = 112;
pub const RIGHT_X: i32 = 1008;
pub const TEXT_TOP: i32 = 84;
pub const TEXT_H: i32 = 1150;
/// The body is this much smaller than on the portrait page.
pub const BODY_STEP_DOWN: f32 = 3.0;

const GUTTER_X: i32 = 935;
const STRIP_H: i32 = 148;
const TOP_TAP_H: i32 = 110;
const PROGRESS_Y: i32 = 1318;
const PROGRESS_X0: i32 = LEFT_X;
const PROGRESS_X1: i32 = RIGHT_X + COLUMN_W;
const MAX_TICKS: usize = 60;

const INK: u8 = 0;
const GRAY68: u8 = 68;
const RULE85: u8 = 85;
const ORNAMENT119: u8 = 119;
const WHITE: u8 = 255;

/// Room kept on both sides of a column for glyphs that lean out of it.
const BLEED: i32 = 40;

// ---------------------------------------------------------- rotation

/// Which way the owner turns the tablet from upright.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turn {
    /// The tablet's top edge ends up on the right.
    #[default]
    Clockwise,
    /// The tablet's top edge ends up on the left.
    CounterClockwise,
}

/// Maps between the landscape canvas and the portrait frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpreadGeometry {
    pub turn: Turn,
}

/// Side of the blocks the rotation goes through: 32 rows of 32 bytes
/// stay inside a 32 KB L1 cache in both images.
const BLOCK: usize = 32;

impl SpreadGeometry {
    pub fn new(turn: Turn) -> Self {
        SpreadGeometry { turn }
    }

    /// Portrait point (touch, pen) to landscape.
    pub fn to_landscape(&self, x: i32, y: i32) -> (i32, i32) {
        match self.turn {
            Turn::Clockwise => (LAND_W as i32 - 1 - y, x),
            Turn::CounterClockwise => (y, LAND_H as i32 - 1 - x),
        }
    }

    /// Landscape point to portrait; the inverse of [`Self::to_landscape`].
    pub fn point_to_portrait(&self, x: i32, y: i32) -> (i32, i32) {
        match self.turn {
            Turn::Clockwise => (y, LAND_W as i32 - 1 - x),
            Turn::CounterClockwise => (LAND_H as i32 - 1 - y, x),
        }
    }

    /// Landscape rectangle to portrait, for a partial present.
    pub fn to_portrait(&self, r: Rect) -> Rect {
        match self.turn {
            Turn::Clockwise => Rect::new(r.y, LAND_W as i32 - r.x - r.w, r.h, r.w),
            Turn::CounterClockwise => Rect::new(LAND_H as i32 - r.y - r.h, r.x, r.h, r.w),
        }
    }

    /// The landscape canvas as a new portrait canvas.
    pub fn rotate_canvas(&self, land: &Canvas) -> Canvas {
        let mut port = Canvas::new(PORT_W, PORT_H);
        self.rotate_rect(
            land,
            &mut port,
            Rect::new(0, 0, LAND_W as i32, LAND_H as i32),
        );
        port
    }

    /// Turns only the landscape rectangle `r` into `port` and returns
    /// the portrait rectangle that changed (clipped to the frame).
    pub fn rotate_rect(&self, land: &Canvas, port: &mut Canvas, r: Rect) -> Rect {
        assert_eq!((land.width, land.height), (LAND_W, LAND_H));
        assert_eq!((port.width, port.height), (PORT_W, PORT_H));
        let x0 = r.x.clamp(0, LAND_W as i32);
        let y0 = r.y.clamp(0, LAND_H as i32);
        let x1 = (r.x + r.w).clamp(x0, LAND_W as i32);
        let y1 = (r.y + r.h).clamp(y0, LAND_H as i32);
        let out = self.to_portrait(Rect::new(x0, y0, x1 - x0, y1 - y0));
        let (lw, pw) = (LAND_W as usize, PORT_W as usize);
        let (px0, px1) = (out.x as usize, (out.x + out.w) as usize);
        let (py0, py1) = (out.y as usize, (out.y + out.h) as usize);
        for by in (py0..py1).step_by(BLOCK) {
            for bx in (px0..px1).step_by(BLOCK) {
                let ex = (bx + BLOCK).min(px1);
                for py in by..(by + BLOCK).min(py1) {
                    let row = &mut port.pixels[py * pw + bx..py * pw + ex];
                    match self.turn {
                        Turn::Clockwise => {
                            let src = &land.pixels[bx * lw + (lw - 1 - py)..];
                            for (d, s) in row.iter_mut().zip(src.iter().step_by(lw)) {
                                *d = *s;
                            }
                        }
                        Turn::CounterClockwise => {
                            let src = &land.pixels[(pw - ex) * lw + py..];
                            for (d, s) in row.iter_mut().rev().zip(src.iter().step_by(lw)) {
                                *d = *s;
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

// ------------------------------------------------------------- column

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    fn column_x(self) -> i32 {
        match self {
            Side::Left => LEFT_X,
            Side::Right => RIGHT_X,
        }
    }
}

/// Body line height: size x 1.48, in whole pixels.
fn line_h(size: f32) -> f32 {
    (size * 1.48).round()
}

/// Side of the ruled initial: three lines minus 14 px.
fn initial_side(size: f32) -> i32 {
    3 * line_h(size) as i32 - 14
}

/// Settings of one column for the portrait body size `portrait_px`.
/// A page is laid out on its own narrow canvas, so the same layout
/// serves the left and the right side.
pub fn column_settings(portrait_px: f32) -> Settings {
    Settings {
        size_px: portrait_px - BODY_STEP_DOWN,
        margin_px: BLEED as u32,
        top_px: TEXT_TOP as u32,
        // One spare pixel, so a sum of line heights that is off by a
        // rounding error does not lose the last line.
        bottom_px: (LAND_H as i32 - TEXT_TOP - TEXT_H - 1) as u32,
        width: (COLUMN_W + 2 * BLEED) as u32,
        height: LAND_H,
        family: Family::Book,
        roomy: false,
        justify: true,
    }
}

/// Page style of one column.
pub fn column_style(settings: &Settings) -> PageStyle {
    let size = settings.size_px;
    PageStyle {
        justify_all_sizes: true,
        no_gap_after_title: true,
        indent_em: 1.4,
        line_factor: line_h(size) / size,
        deva_line_factor: (size * 1.62).round() / size,
        drop_indent_px: (initial_side(size) + 20) as f32,
        drop_indent_lines: 3,
        hindi_first_word_scale: 1.75,
        left_px: BLEED,
        content_w_px: COLUMN_W as f32,
        ..PageStyle::default()
    }
}

/// How a chapter opens: its name and title (drawn here, not by the
/// layout), the block the text starts at, and the ruled initial.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Opening {
    pub name: String,
    pub title: String,
    /// First block after the headings and a paragraph repeating them.
    pub body: u32,
    /// Block, letter, and chars the layout leaves out for it.
    pub initial: Option<(u32, char, usize)>,
}

impl Opening {
    /// `fallback_name` is used when the chapter has a single heading
    /// ("Chapter Seven" from the contents); empty for none.
    pub fn of(chapter: &Chapter, fallback_name: &str) -> Self {
        let text_of = |runs: &[folio_doc::Run]| -> String {
            runs.iter().map(|r| r.text.as_str()).collect::<String>()
        };
        let mut heads: Vec<String> = Vec::new();
        let mut body = 0usize;
        for b in &chapter.blocks {
            match b {
                Block::Heading { level, text } if *level <= 2 => heads.push(text_of(text)),
                _ => break,
            }
            body += 1;
        }
        // Same test as the layout's, so both agree on the paragraph
        // that carries the initial.
        let repeats = |heads: &[String], t: &str| {
            let t = t.trim().to_ascii_lowercase();
            heads
                .iter()
                .any(|h| h.trim().to_ascii_lowercase().ends_with(&t))
        };
        while let Some(Block::Paragraph(runs)) = chapter.blocks.get(body) {
            if !repeats(&heads, &text_of(runs)) {
                break;
            }
            body += 1;
        }
        let mut initial = None;
        let mut seen: Vec<String> = Vec::new();
        for (i, b) in chapter.blocks.iter().enumerate() {
            match b {
                Block::Heading { text, .. } => seen.push(text_of(text)),
                Block::Paragraph(runs) => {
                    let t = text_of(runs);
                    if repeats(&seen, &t) {
                        continue;
                    }
                    initial = drop_initial(&t).map(|(c, skip)| (i as u32, c, skip));
                    break;
                }
                _ => break,
            }
        }
        let (name, title) = match heads.len() {
            0 => (String::new(), String::new()),
            1 => {
                let title = heads.remove(0);
                let same = fallback_name.trim().eq_ignore_ascii_case(title.trim());
                let name = if same { "" } else { fallback_name };
                (name.to_string(), title)
            }
            _ => (heads[0].clone(), heads[1..].join(" ")),
        };
        Opening {
            name,
            title,
            body: body as u32,
            initial,
        }
    }

    fn title_lines(&self, fonts: &mut Fonts, size: f32) -> Vec<String> {
        wrap_lines(
            fonts,
            Face::Serif,
            size * 1.6,
            &self.title,
            COLUMN_W as f32,
            4,
        )
    }

    /// Height of name, title and the empty line below them.
    fn height(&self, fonts: &mut Fonts, size: f32) -> i32 {
        if self.title.trim().is_empty() {
            return 0;
        }
        let lh = line_h(size);
        let name = if self.name.is_empty() { 0.0 } else { lh };
        let title = self.title_lines(fonts, size).len() as f32 * (lh * 1.5).round();
        (name + title + lh) as i32
    }
}

/// One laid-out column. `start` is the reading position it stands for:
/// (0, 0) for a chapter's first page, also when the text proper starts
/// at a later block.
#[derive(Debug, Clone)]
pub struct ColumnPage {
    pub start: Pos,
    pub page: Page,
    size_px: f32,
    is_opening: bool,
}

/// Lays out the column that starts at `start`. Use one cache per
/// chapter. Breaks depend only on `settings`, `chapter` and `opening`.
pub fn column_page(
    fonts: &mut Fonts,
    settings: &Settings,
    chapter: &Chapter,
    opening: &Opening,
    start: Pos,
    images: &mut dyn ImageSource,
    cache: &mut PageCache,
) -> ColumnPage {
    let style = column_style(settings);
    let is_opening = start == (0, 0);
    let mut s = settings.clone();
    let mut from = start;
    if is_opening {
        s.top_px += opening.height(fonts, s.size_px) as u32;
        from = (opening.body, 0);
    }
    ColumnPage {
        start,
        page: paginate_cached_styled(fonts, &s, chapter, from, images, cache, style),
        size_px: settings.size_px,
        is_opening,
    }
}

/// Start of every column of the chapter. Never empty.
pub fn column_starts(
    fonts: &mut Fonts,
    settings: &Settings,
    chapter: &Chapter,
    opening: &Opening,
    images: &mut dyn ImageSource,
) -> Vec<Pos> {
    let mut cache = PageCache::new();
    let mut starts = vec![(0, 0)];
    loop {
        let at = *starts.last().unwrap_or(&(0, 0));
        let p = column_page(fonts, settings, chapter, opening, at, images, &mut cache).page;
        if p.at_chapter_end || p.end <= at {
            return starts;
        }
        starts.push(p.end);
    }
}

// ------------------------------------------------------------- paging

/// Result of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turned {
    Moved,
    /// Already at the first spread: open the previous chapter at its end.
    ChapterStart,
    /// Already at the last spread: open the next chapter.
    ChapterEnd,
}

/// Where the reader is in a chapter's columns. The left page always has
/// an even index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadPager {
    starts: Vec<Pos>,
    left: usize,
    /// Text the reader came from, until the first turn.
    anchor: Option<Pos>,
}

impl SpreadPager {
    /// Opens the spread that shows `at`, for example the start of the
    /// portrait page the reader is leaving.
    pub fn new(starts: Vec<Pos>, at: Pos) -> Self {
        let starts = if starts.is_empty() {
            vec![(0, 0)]
        } else {
            starts
        };
        let left = page_index_for(&starts, at) & !1;
        SpreadPager {
            starts,
            left,
            anchor: Some(at),
        }
    }

    /// Opens the last spread, after turning back from the next chapter.
    pub fn at_end(starts: Vec<Pos>) -> Self {
        let mut p = Self::new(starts, (u32::MAX, u32::MAX));
        p.anchor = None;
        p
    }

    /// New breaks (another text size): stays at the same text.
    pub fn relayout(&mut self, starts: Vec<Pos>) {
        *self = Self::new(starts, self.resume_position());
    }

    /// The reading position: the start of the left page.
    pub fn position(&self) -> Pos {
        self.starts[self.left]
    }

    /// The position to give the portrait reader. Before the first turn
    /// it is the text the reader came from, so switching back and forth
    /// never drifts; after that it is [`Self::position`].
    pub fn resume_position(&self) -> Pos {
        self.anchor.unwrap_or_else(|| self.position())
    }

    pub fn left_index(&self) -> usize {
        self.left
    }

    pub fn page_count(&self) -> usize {
        self.starts.len()
    }

    /// Starts of the left and right page; an odd last page has none
    /// on the right.
    pub fn pages(&self) -> (Pos, Option<Pos>) {
        (self.position(), self.starts.get(self.left + 1).copied())
    }

    /// Pages read at the end of this spread, for the progress line.
    pub fn pages_read(&self) -> usize {
        (self.left + 2).min(self.starts.len())
    }

    /// Shows the next two pages.
    pub fn turn_next(&mut self) -> Turned {
        if self.left + 2 >= self.starts.len() {
            return Turned::ChapterEnd;
        }
        self.left += 2;
        self.anchor = None;
        Turned::Moved
    }

    /// Shows the previous two pages.
    pub fn turn_back(&mut self) -> Turned {
        if self.left == 0 {
            return Turned::ChapterStart;
        }
        self.left -= 2;
        self.anchor = None;
        Turned::Moved
    }
}

// ------------------------------------------------------------ drawing

/// One side of a spread. `marks` are (store index, range) of the page's
/// chapter; ranges on other pages are ignored.
#[derive(Clone, Copy)]
pub struct SpreadPage<'a> {
    pub column: &'a ColumnPage,
    pub opening: &'a Opening,
    pub marks: &'a [(usize, (Pos, Pos))],
}

/// What lies over the bottom of the spread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overlay<'a> {
    #[default]
    None,
    /// The tools strip; chapter on the left, "Page 11 of 18" right.
    Tools { left: &'a str, right: &'a str },
    /// The quote panel; an empty note or label is left out.
    Quote {
        quote: &'a str,
        note: &'a str,
        page_label: &'a str,
    },
    /// The Undo button, bottom right.
    Undo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpreadToolsHits {
    pub strip: Rect,
    pub home: Rect,
    pub contents: Rect,
    pub notes: Rect,
    pub one_page: Rect,
    pub minus: Rect,
    pub plus: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpreadPanelHits {
    pub panel: Rect,
    pub remove: Rect,
    pub all_notes: Rect,
    pub done: Rect,
}

/// Touch areas and text geometry of a drawn spread, in landscape.
#[derive(Debug, Clone, Default)]
pub struct SpreadHits {
    pub left_lines: Vec<PageTextLine>,
    pub right_lines: Vec<PageTextLine>,
    /// (store index, band) of every mark shown.
    pub marks: Vec<(usize, Rect)>,
    pub tools: Option<SpreadToolsHits>,
    pub panel: Option<SpreadPanelHits>,
    pub undo: Option<Rect>,
}

/// What a tap on the spread means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpreadTap {
    ShowTools,
    /// A tap beside the open strip or panel.
    CloseOverlay,
    Back,
    Next,
    Mark(usize),
    Home,
    Contents,
    Notes,
    OnePage,
    Smaller,
    Larger,
    Remove,
    Done,
    Undo,
    /// On the strip or panel, but on no button.
    Nothing,
}

impl SpreadHits {
    /// The meaning of a tap at a landscape point.
    pub fn tap(&self, x: i32, y: i32) -> SpreadTap {
        let find = |list: &[(Rect, SpreadTap)]| {
            list.iter()
                .find(|(r, _)| r.contains(x, y))
                .map(|&(_, t)| t)
                .unwrap_or(SpreadTap::Nothing)
        };
        if let Some(p) = &self.panel {
            if !p.panel.contains(x, y) {
                return SpreadTap::CloseOverlay;
            }
            return find(&[
                (p.remove, SpreadTap::Remove),
                (p.all_notes, SpreadTap::Notes),
                (p.done, SpreadTap::Done),
            ]);
        }
        if let Some(t) = &self.tools {
            if !t.strip.contains(x, y) {
                return SpreadTap::CloseOverlay;
            }
            return find(&[
                (t.home, SpreadTap::Home),
                (t.contents, SpreadTap::Contents),
                (t.notes, SpreadTap::Notes),
                (t.one_page, SpreadTap::OnePage),
                (t.minus, SpreadTap::Smaller),
                (t.plus, SpreadTap::Larger),
            ]);
        }
        if self.undo.is_some_and(|r| r.contains(x, y)) {
            return SpreadTap::Undo;
        }
        if let Some((i, _)) = self.marks.iter().find(|(_, r)| r.contains(x, y)) {
            return SpreadTap::Mark(*i);
        }
        if !(TOP_TAP_H..LAND_H as i32 - STRIP_H).contains(&y) {
            SpreadTap::ShowTools
        } else if x < LAND_W as i32 / 3 {
            SpreadTap::Back
        } else {
            SpreadTap::Next
        }
    }

    /// The page and words a landscape stroke marks. The stroke belongs
    /// to the page where it starts; the chapter text is that page's.
    pub fn stroke(
        &self,
        fonts: &mut Fonts,
        left: &ChapterText,
        right: &ChapterText,
        points: &[(i32, i32)],
    ) -> Option<(Side, (Pos, Pos))> {
        let (side, points) = stroke_on_page(points)?;
        let (lines, text) = match side {
            Side::Left => (&self.left_lines, left),
            Side::Right => (&self.right_lines, right),
        };
        stroke_range(fonts, lines, text, &points).map(|r| (side, r))
    }
}

/// The page a landscape stroke starts on, and its points kept within
/// that page's column. `None` for a stroke that never touches it.
pub fn stroke_on_page(points: &[(i32, i32)]) -> Option<(Side, Vec<(i32, i32)>)> {
    let side = if points.first()?.0 <= GUTTER_X {
        Side::Left
    } else {
        Side::Right
    };
    let x0 = side.column_x();
    let x1 = x0 + COLUMN_W - 1;
    if !points.iter().any(|p| (x0..=x1).contains(&p.0)) {
        return None;
    }
    let kept = points.iter().map(|&(x, y)| (x.clamp(x0, x1), y)).collect();
    Some((side, kept))
}

/// Draws a spread. `progress` (end of the right page) and `ticks`
/// (chapter starts) are 0..1; more than 60 chapters draw no ticks.
pub fn draw(
    fonts: &mut Fonts,
    left: SpreadPage,
    right: Option<SpreadPage>,
    progress: f32,
    ticks: &[f32],
    overlay: Overlay,
) -> (Canvas, SpreadHits) {
    let mut canvas = Canvas::new(LAND_W, LAND_H);
    canvas.fill(WHITE);
    let mut hits = SpreadHits::default();
    hits.left_lines = draw_page(fonts, &mut canvas, &mut hits.marks, left, Side::Left);
    if let Some(right) = right {
        hits.right_lines = draw_page(fonts, &mut canvas, &mut hits.marks, right, Side::Right);
    }
    canvas.fill_rect(GUTTER_X, TEXT_TOP, 2, TEXT_H as u32, RULE85);
    let undo = Rect::new(PROGRESS_X1 - 200, LAND_H as i32 - 24 - 100, 200, 100);
    match overlay {
        Overlay::None => draw_progress(&mut canvas, PROGRESS_X1, progress, ticks),
        Overlay::Undo => {
            draw_progress(&mut canvas, undo.x - 24, progress, ticks);
            outline(&mut canvas, undo);
            icons::undo(&mut canvas, undo.x + 24, undo.y + 32, 36, INK);
            text_mid(
                fonts,
                &mut canvas,
                Face::SansBold,
                30.0,
                undo.x + 80,
                undo.y,
                100,
                "Undo",
                INK,
            );
            hits.undo = Some(undo);
        }
        Overlay::Tools { left, right } => {
            hits.tools = Some(draw_tools(fonts, &mut canvas, left, right));
        }
        Overlay::Quote {
            quote,
            note,
            page_label,
        } => {
            let panel = draw_panel(fonts, &mut canvas, quote, note, page_label);
            // A line the panel would cut in half is left out whole.
            let top = panel.panel.y;
            for (side, lines) in [
                (Side::Left, &hits.left_lines),
                (Side::Right, &hits.right_lines),
            ] {
                let cut = lines
                    .iter()
                    .map(|l| (l.y_top as i32, (l.y_top + l.height) as i32))
                    .find(|&(a, b)| a < top && b > top);
                if let Some((y, _)) = cut {
                    let (x, w) = (side.column_x() - BLEED, COLUMN_W + 2 * BLEED);
                    canvas.fill_rect(x, y, w as u32, (top - y) as u32, WHITE);
                }
            }
            hits.panel = Some(panel);
        }
    }
    (canvas, hits)
}

/// Draws one page and returns its text lines in landscape pixels.
fn draw_page(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    marks_out: &mut Vec<(usize, Rect)>,
    p: SpreadPage,
    side: Side,
) -> Vec<PageTextLine> {
    let size = p.column.size_px;
    let lh = line_h(size) as i32;
    let mut col = Canvas::new((COLUMN_W + 2 * BLEED) as u32, LAND_H);
    col.fill(WHITE);
    render(fonts, &p.column.page, &mut col);
    let mut lines = p.column.page.text_lines();

    if p.column.is_opening && !p.opening.title.trim().is_empty() {
        let mut y = TEXT_TOP;
        if !p.opening.name.is_empty() {
            let nsize = size * 0.88;
            let name = fit(fonts, Face::Serif, nsize, &p.opening.name, COLUMN_W as f32);
            text_mid(
                fonts,
                &mut col,
                Face::Serif,
                nsize,
                BLEED,
                y,
                lh,
                &name,
                GRAY68,
            );
            y += lh;
        }
        let tlh = (lh as f32 * 1.5).round() as i32;
        for line in p.opening.title_lines(fonts, size) {
            text_mid(
                fonts,
                &mut col,
                Face::Serif,
                size * 1.6,
                BLEED,
                y,
                tlh,
                &line,
                INK,
            );
            y += tlh;
        }
    }
    if let Some((block, letter, skip)) = p.opening.initial {
        let mut own = lines.iter().filter(|l| l.block == block);
        // The paragraph's first line, not a later part of it.
        if let Some(first) = own.next().filter(|l| l.spans[0].char <= skip as u32) {
            // A paragraph under three lines gets a smaller square, so
            // that it never covers the next paragraph.
            let n = (1 + own.count()).min(3) as i32;
            draw_initial(
                fonts,
                &mut col,
                BLEED,
                first.y_top.round() as i32 + 8,
                n * lh - 14,
                letter,
            );
        }
    }

    let dx = side.column_x() - BLEED;
    let (cw, lw) = (col.width as usize, canvas.width as usize);
    for (src, dst) in col
        .pixels
        .chunks_exact(cw)
        .zip(canvas.pixels.chunks_exact_mut(lw))
    {
        dst[dx as usize..dx as usize + cw].copy_from_slice(src);
    }
    for l in &mut lines {
        for s in &mut l.spans {
            s.x += dx as f32;
            s.end_x += dx as f32;
        }
    }

    let ranges: Vec<(Pos, Pos)> = p.marks.iter().map(|m| m.1).collect();
    // 2 px free above and below keep the lines of a mark apart.
    let bands: Vec<(usize, Rect)> = highlight_rects(fonts, &lines, &ranges)
        .into_iter()
        .map(|(i, r)| (p.marks[i].0, Rect::new(r.x, r.y + 2, r.w, r.h - 4)))
        .collect();
    draw_bands(canvas, &bands);
    marks_out.extend(bands);
    lines
}

/// Text at `x`, centred in a line box of height `h` from `y`.
#[allow(clippy::too_many_arguments)]
fn text_mid(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    face: Face,
    size: f32,
    x: i32,
    y: i32,
    h: i32,
    text: &str,
    ink: u8,
) {
    let m = fonts.line_metrics(face, size);
    let base = y as f32 + (h as f32 - m.ascent - m.descent) / 2.0 + m.ascent;
    fonts.draw_text_ink(canvas, face, size, x as f32, base.round(), text, ink);
}

/// Frame of thickness `t` just inside `r`.
fn frame(canvas: &mut Canvas, r: Rect, t: i32, v: u8) {
    canvas.fill_rect(r.x, r.y, r.w as u32, t as u32, v);
    canvas.fill_rect(r.x, r.y + r.h - t, r.w as u32, t as u32, v);
    canvas.fill_rect(r.x, r.y, t as u32, r.h as u32, v);
    canvas.fill_rect(r.x + r.w - t, r.y, t as u32, r.h as u32, v);
}

fn outline(canvas: &mut Canvas, r: Rect) {
    canvas.fill_rect(r.x, r.y, r.w as u32, r.h as u32, WHITE);
    frame(canvas, r, 3, INK);
}

fn draw_initial(fonts: &mut Fonts, canvas: &mut Canvas, x: i32, y: i32, side: i32, letter: char) {
    canvas.fill_rect(x, y, side as u32, side as u32, WHITE);
    let mut ly = y + 16;
    while ly < y + side - 12 {
        canvas.fill_rect(x + 12, ly, (side - 24).max(0) as u32, 2, ORNAMENT119);
        ly += 8;
    }
    frame(canvas, Rect::new(x, y, side, side), 4, INK);
    frame(
        canvas,
        Rect::new(x + 7, y + 7, side - 14, side - 14),
        2,
        INK,
    );
    let size = 0.76 * side as f32;
    let text = letter.to_string();
    let tx = x as f32 + (side as f32 - fonts.measure_text(Face::SerifBold, size, &text)) / 2.0;
    let base = y as f32 + 0.77 * side as f32;
    for (dx, dy) in [
        (-5.0, 0.0),
        (5.0, 0.0),
        (0.0, -5.0),
        (0.0, 5.0),
        (-3.5, -3.5),
        (3.5, -3.5),
        (-3.5, 3.5),
        (3.5, 3.5),
    ] {
        fonts.draw_text_ink(
            canvas,
            Face::SerifBold,
            size,
            tx + dx,
            base + dy,
            &text,
            WHITE,
        );
    }
    fonts.draw_text_ink(canvas, Face::SerifBold, size, tx, base, &text, INK);
}

fn draw_progress(canvas: &mut Canvas, x1: i32, progress: f32, ticks: &[f32]) {
    let w = (x1 - PROGRESS_X0) as f32;
    canvas.fill_rect(PROGRESS_X0, PROGRESS_Y, w as u32, 2, RULE85);
    let read = (w * progress.clamp(0.0, 1.0)).round() as u32;
    canvas.fill_rect(PROGRESS_X0, PROGRESS_Y - 3, read, 8, INK);
    if ticks.len() > MAX_TICKS {
        return;
    }
    for t in ticks.iter().filter(|t| **t > 0.0 && **t < 1.0) {
        let x = PROGRESS_X0 + (w * t).round() as i32;
        canvas.fill_rect(x - 1, PROGRESS_Y - 11, 2, 24, INK);
    }
}

/// Upright page with two lines ("One page").
fn page_icon(canvas: &mut Canvas, x: i32, y: i32) {
    frame(canvas, Rect::new(x + 9, y + 4, 23, 33), 3, INK);
    canvas.fill_rect(x + 15, y + 12, 11, 3, INK);
    canvas.fill_rect(x + 15, y + 19, 11, 3, INK);
}

fn draw_tools(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    info_left: &str,
    info_right: &str,
) -> SpreadToolsHits {
    let w = LAND_W as i32;
    let top = LAND_H as i32 - STRIP_H;
    canvas.fill_rect(0, top, LAND_W, STRIP_H as u32, WHITE);
    canvas.fill_rect(0, top, LAND_W, 3, INK);

    let right_w = fonts.measure_text(Face::Sans, 25.0, info_right).ceil() as i32;
    let room = (w - 64 - right_w - 40 - 64) as f32;
    let info_left = fit(fonts, Face::Sans, 25.0, info_left, room);
    text_mid(
        fonts,
        canvas,
        Face::Sans,
        25.0,
        64,
        top + 9,
        36,
        &info_left,
        GRAY68,
    );
    text_mid(
        fonts,
        canvas,
        Face::Sans,
        25.0,
        w - 64 - right_w,
        top + 9,
        36,
        info_right,
        GRAY68,
    );

    // Spread evenly between x 40 and 1832: equal gaps between tools.
    let y = top + 44;
    let tools: [(&str, Face, f32, bool); 6] = [
        ("Home", Face::Sans, 28.0, true),
        ("Contents", Face::Sans, 28.0, true),
        ("Notes", Face::Sans, 28.0, true),
        ("One page", Face::Sans, 28.0, true),
        ("A−", Face::Serif, 32.0, false),
        ("A+", Face::Serif, 46.0, false),
    ];
    let inner = tools.map(|(label, face, size, icon)| {
        fonts.measure_text(face, size, label).ceil() as i32 + if icon { 52 } else { 0 }
    });
    let widths = inner.map(|v| (v + 32).max(100));
    let free = w - 80 - widths.iter().sum::<i32>();
    let mut rects = [Rect::new(0, 0, 0, 0); 6];
    let mut before = 0;
    for (i, &(label, face, size, icon)) in tools.iter().enumerate() {
        let r = Rect::new(40 + before + free * i as i32 / 5, y, widths[i], 100);
        before += widths[i];
        let mut x = r.x + (r.w - inner[i]) / 2;
        if icon {
            match i {
                0 => crate::screens::icon(
                    canvas,
                    crate::screens::Icon::Home,
                    x as f32,
                    (y + 30) as f32,
                    40.0,
                ),
                1 => crate::screens::icon(
                    canvas,
                    crate::screens::Icon::List,
                    x as f32,
                    (y + 30) as f32,
                    40.0,
                ),
                2 => crate::screens::icon(
                    canvas,
                    crate::screens::Icon::Pencil,
                    x as f32,
                    (y + 30) as f32,
                    40.0,
                ),
                _ => page_icon(canvas, x, y + 30),
            }
            x += 52;
        }
        text_mid(fonts, canvas, face, size, x, y, 100, label, INK);
        rects[i] = r;
    }
    let [home, contents, notes, one_page, minus, plus] = rects;
    SpreadToolsHits {
        strip: Rect::new(0, top, w, STRIP_H),
        home,
        contents,
        notes,
        one_page,
        minus,
        plus,
    }
}

fn draw_panel(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    quote: &str,
    note: &str,
    page_label: &str,
) -> SpreadPanelHits {
    const PAD_X: i32 = 162;
    let w = LAND_W as i32;
    let room = (w - 2 * PAD_X) as f32;
    let face = if has_devanagari(quote) {
        Face::Serif
    } else {
        Face::SerifItalic
    };
    let quote = wrap_lines(fonts, face, 38.0, quote, room, 6);
    let note = if note.trim().is_empty() {
        Vec::new()
    } else {
        wrap_lines(fonts, Face::Sans, 28.0, note, room, 3)
    };
    let label_h = if page_label.is_empty() { 0 } else { 48 };
    let text_h = quote.len() as i32 * 58 + note.len() as i32 * 42 + 12 + label_h;
    let h = 36 + text_h + 24 + 100 + 40;
    let top = LAND_H as i32 - h;
    canvas.fill_rect(0, top, LAND_W, h as u32, WHITE);
    canvas.fill_rect(0, top, LAND_W, 3, INK);
    let mut y = top + 36;
    for line in &quote {
        text_mid(fonts, canvas, face, 38.0, PAD_X, y, 58, line, INK);
        y += 58;
    }
    for line in &note {
        text_mid(fonts, canvas, Face::Sans, 28.0, PAD_X, y, 42, line, INK);
        y += 42;
    }
    y += 12;
    if label_h > 0 {
        text_mid(
            fonts,
            canvas,
            Face::Serif,
            30.0,
            PAD_X,
            y,
            label_h,
            page_label,
            GRAY68,
        );
    }
    y += label_h + 24;
    let mut button = |x: i32, from_right: bool, label: &str, black: bool| {
        let tw = fonts.measure_text(Face::SansBold, 30.0, label).ceil() as i32;
        let bw = tw + 66;
        let r = Rect::new(if from_right { x - bw } else { x }, y, bw, 100);
        outline(canvas, r);
        if black {
            canvas.fill_rect(r.x, r.y, r.w as u32, r.h as u32, INK);
        }
        let ink = if black { WHITE } else { INK };
        text_mid(
            fonts,
            canvas,
            Face::SansBold,
            30.0,
            r.x + 33,
            y,
            100,
            label,
            ink,
        );
        r
    };
    let remove = button(PAD_X, false, "Remove", false);
    let all_notes = button(remove.x + remove.w + 24, false, "All notes", false);
    let done = button(w - PAD_X, true, "Done", true);
    SpreadPanelHits {
        panel: Rect::new(0, top, w, h),
        remove,
        all_notes,
        done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use folio_doc::Run;
    use folio_layout::NoImages;

    const TURNS: [Turn; 2] = [Turn::Clockwise, Turn::CounterClockwise];

    fn para(s: &str) -> Block {
        Block::Paragraph(vec![Run::plain(s)])
    }

    fn chapter(paras: usize) -> Chapter {
        let mut blocks = vec![Block::Heading {
            level: 1,
            text: vec![Run::plain("A Mad Tea-Party")],
        }];
        let text = "There was a table set out under a tree in front of the house, and the \
                    March Hare and the Hatter were having tea at it while a Dormouse was \
                    sitting between them, fast asleep, and the other two were talking. ";
        blocks.extend((0..paras).map(|_| para(&text.repeat(2))));
        Chapter {
            blocks,
            byte_offsets: vec![],
            anchors: vec![],
        }
    }

    struct Laid {
        fonts: Fonts,
        ch: Chapter,
        op: Opening,
        s: Settings,
        starts: Vec<Pos>,
    }

    fn laid(paras: usize) -> Laid {
        let mut fonts = Fonts::new();
        let ch = chapter(paras);
        let op = Opening::of(&ch, "Chapter Seven");
        let s = column_settings(34.0);
        let starts = column_starts(&mut fonts, &s, &ch, &op, &mut NoImages);
        Laid {
            fonts,
            ch,
            op,
            s,
            starts,
        }
    }

    impl Laid {
        fn col(&mut self, i: usize) -> ColumnPage {
            column_page(
                &mut self.fonts,
                &self.s,
                &self.ch,
                &self.op,
                self.starts[i],
                &mut NoImages,
                &mut PageCache::new(),
            )
        }

        fn drawn(&mut self, marks: &[(usize, (Pos, Pos))], o: Overlay) -> (Canvas, SpreadHits) {
            let (l, r) = (self.col(0), self.col(1));
            let op = self.op.clone();
            let page = |column| SpreadPage {
                column,
                opening: &op,
                marks,
            };
            draw(
                &mut self.fonts,
                page(&l),
                Some(page(&r)),
                0.5,
                &[0.0, 0.3],
                o,
            )
        }
    }

    #[test]
    fn points_are_exact_inverses_on_every_edge_pixel() {
        for turn in TURNS {
            let g = SpreadGeometry::new(turn);
            let (w, h) = (LAND_W as i32, LAND_H as i32);
            let edge = (0..w)
                .flat_map(|x| [(x, 0), (x, h - 1)])
                .chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
            for (x, y) in edge {
                let (px, py) = g.point_to_portrait(x, y);
                assert!((0..PORT_W as i32).contains(&px) && (0..PORT_H as i32).contains(&py));
                assert_eq!(g.to_landscape(px, py), (x, y), "{turn:?}");
                let one = g.to_portrait(Rect::new(x, y, 1, 1));
                assert_eq!(one, Rect::new(px, py, 1, 1), "{turn:?}");
            }
        }
    }

    #[test]
    fn turning_directions_put_the_corners_where_they_belong() {
        let cw = SpreadGeometry::new(Turn::Clockwise);
        assert_eq!(cw.point_to_portrait(0, 0), (0, 1871));
        assert_eq!(cw.point_to_portrait(1871, 0), (0, 0));
        let ccw = SpreadGeometry::new(Turn::CounterClockwise);
        assert_eq!(ccw.point_to_portrait(0, 0), (1403, 0));
        assert_eq!(ccw.point_to_portrait(1871, 0), (1403, 1871));
    }

    #[test]
    fn rotation_moves_every_pixel_to_its_mapped_point() {
        let mut land = Canvas::new(LAND_W, LAND_H);
        for (i, p) in land.pixels.iter_mut().enumerate() {
            *p = ((i as u32).wrapping_mul(2_654_435_761) >> 24) as u8;
        }
        for turn in TURNS {
            let g = SpreadGeometry::new(turn);
            let port = g.rotate_canvas(&land);
            assert_eq!((port.width, port.height), (PORT_W, PORT_H));
            for y in 0..LAND_H as i32 {
                for x in 0..LAND_W as i32 {
                    let (px, py) = g.point_to_portrait(x, y);
                    let a = land.pixels[(y as u32 * LAND_W + x as u32) as usize];
                    let b = port.pixels[(py as u32 * PORT_W + px as u32) as usize];
                    assert!(a == b, "{turn:?} {x},{y}");
                }
            }
        }
    }

    #[test]
    fn partial_rotation_changes_only_its_rectangle() {
        let mut land = Canvas::new(LAND_W, LAND_H);
        land.fill(7);
        for turn in TURNS {
            let g = SpreadGeometry::new(turn);
            for r in [
                Rect::new(101, 53, 77, 35),
                Rect::new(-10, 1390, 50, 50),
                Rect::new(1860, -5, 40, 9),
            ] {
                let mut port = Canvas::new(PORT_W, PORT_H);
                port.fill(200);
                let out = g.rotate_rect(&land, &mut port, r);
                let mut n = 0;
                for (i, p) in port.pixels.iter().enumerate() {
                    let (x, y) = (i as u32 % PORT_W, i as u32 / PORT_W);
                    let inside = out.contains(x as i32, y as i32);
                    assert_eq!(*p == 7, inside);
                    n += i32::from(inside);
                }
                assert_eq!(n, out.w * out.h);
                assert!(n > 0);
            }
        }
    }

    #[test]
    fn a_full_column_holds_25_lines_inside_its_box() {
        let mut l = laid(40);
        assert!(l.starts.len() > 3);
        let lines = l.col(1).page.text_lines();
        assert_eq!(lines.len(), 25);
        assert_eq!(lines[0].y_top, TEXT_TOP as f32);
        for line in &lines {
            assert!(line.y_top + line.height <= (TEXT_TOP + TEXT_H) as f32 + 0.5);
            assert!(line.spans[0].x >= BLEED as f32);
            assert!(line.spans.last().unwrap().end_x <= (BLEED + COLUMN_W) as f32 + 1.0);
        }
    }

    #[test]
    fn opening_takes_the_heading_and_the_initial() {
        let mut l = laid(40);
        assert_eq!(l.op.name, "Chapter Seven");
        assert_eq!(l.op.title, "A Mad Tea-Party");
        assert_eq!(l.op.body, 1);
        assert_eq!(l.op.initial, Some((1, 'T', 1)));
        let page = l.col(0);
        assert_eq!(page.start, (0, 0), "still the chapter's start");
        let lines = page.page.text_lines();
        // Name 46, title 69, empty line 46.
        assert_eq!(lines[0].y_top, (TEXT_TOP + 161) as f32);
        assert_eq!(lines[0].spans[0].x, (BLEED + 144) as f32);
        // A picture before the text must not be lost.
        let mut ch = chapter(1);
        ch.blocks.insert(1, Block::Rule);
        let op = Opening::of(&ch, "");
        assert_eq!((op.body, op.initial), (1, None));
        // No heading at all: nothing above the text.
        ch.blocks = vec![para("“Oh dear!” said the Rabbit.")];
        let op = Opening::of(&ch, "One");
        assert_eq!((op.body, op.initial), (0, Some((0, 'O', 2))));
        assert_eq!(op.height(&mut l.fonts, 31.0), 0);
    }

    fn starts(n: u32) -> Vec<Pos> {
        (0..n).map(|i| (i, 0)).collect()
    }

    #[test]
    fn spreads_start_on_even_pages_and_turn_by_two() {
        let mut p = SpreadPager::new(starts(5), (3, 9));
        assert_eq!(p.left_index(), 2, "page 3 is the right page of 2-3");
        assert_eq!(p.pages(), ((2, 0), Some((3, 0))));
        assert_eq!(p.pages_read(), 4);
        assert_eq!(p.turn_next(), Turned::Moved);
        assert_eq!(p.pages(), ((4, 0), None), "odd last page");
        assert_eq!(p.pages_read(), 5);
        assert_eq!(p.turn_next(), Turned::ChapterEnd);
        assert_eq!(p.position(), (4, 0));
        assert_eq!(p.turn_back(), Turned::Moved);
        assert_eq!(p.turn_back(), Turned::Moved);
        assert_eq!(p.turn_back(), Turned::ChapterStart);
        assert_eq!(p.position(), (0, 0));
        assert_eq!(SpreadPager::at_end(starts(6)).position(), (4, 0));
        assert_eq!(SpreadPager::at_end(starts(5)).position(), (4, 0));
        assert_eq!(SpreadPager::new(vec![], (0, 0)).page_count(), 1);
    }

    #[test]
    fn switching_layouts_stays_at_the_same_text() {
        let at = (3, 5);
        let mut p = SpreadPager::new(starts(8), at);
        assert_eq!(p.resume_position(), at, "back to portrait without a turn");
        // Another size: the old text is still on the spread.
        p.relayout((0..20).map(|i| (i / 2, (i % 2) * 4)).collect());
        let (l, _) = p.pages();
        assert!(l <= at);
        assert_eq!(p.resume_position(), at);
        p.turn_next();
        assert_eq!(p.resume_position(), p.position());
    }

    #[test]
    fn strokes_belong_to_the_page_where_they_start() {
        let mut l = laid(40);
        let (_, hits) = l.drawn(&[], Overlay::None);
        let text = ChapterText::build(&l.ch);
        let line = hits.left_lines[5].clone();
        let y = (line.y_top + line.height / 2.0) as i32;
        // Starts on the left page, ends on the right one.
        let across = [(700, y), (935, y), (1300, y)];
        let (side, (a, b)) = hits.stroke(&mut l.fonts, &text, &text, &across).unwrap();
        assert_eq!(side, Side::Left);
        assert!(a >= l.starts[0] && b <= l.starts[1]);
        let end = line.spans.last().unwrap();
        assert!(b.1 >= end.char, "to the end of the line");
        // The other way: the right page, from its line's start.
        let back = [(1300, y), (935, y), (700, y)];
        let (side, (a, _)) = hits.stroke(&mut l.fonts, &text, &text, &back).unwrap();
        assert_eq!(side, Side::Right);
        assert!(a >= l.starts[1]);
        // Only in the gutter or the outer margin: nothing.
        assert_eq!(stroke_on_page(&[(900, y), (930, y)]), None);
        assert_eq!(stroke_on_page(&[(5, 100), (60, 900)]), None);
        assert_eq!(stroke_on_page(&[]), None);
    }

    #[test]
    fn taps_follow_the_page_marks_and_overlays() {
        let mut l = laid(40);
        let start = l.starts[1];
        let marks = [(7usize, (start, (start.0, start.1 + 20)))];
        let (_, h) = l.drawn(&marks, Overlay::None);
        assert_eq!(h.marks[0].0, 7);
        assert!(h.marks[0].1.x >= RIGHT_X - 1, "on the right page only");
        let (x, y) = h.marks[0].1.centre();
        // The first line starts above the strip's tap band.
        assert_eq!(h.tap(x, y), SpreadTap::Mark(7));
        assert_eq!(h.tap(900, 50), SpreadTap::ShowTools);
        assert_eq!(h.tap(900, 1300), SpreadTap::ShowTools);
        assert_eq!(h.tap(623, 700), SpreadTap::Back);
        assert_eq!(h.tap(624, 700), SpreadTap::Next);

        let tools = Overlay::Tools {
            left: "Chapter Seven: A Mad Tea-Party",
            right: "Page 11 of 18",
        };
        let (_, h) = l.drawn(&[], tools);
        let t = h.tools.unwrap();
        assert_eq!(t.strip, Rect::new(0, 1256, 1872, 148));
        let row = [t.home, t.contents, t.notes, t.one_page, t.minus, t.plus];
        assert_eq!(row[0].x, 40);
        assert_eq!(row[5].x + row[5].w, 1832);
        for r in row {
            assert!(r.w >= 100 && r.h == 100 && r.y + r.h <= 1404);
        }
        for w in row.windows(2) {
            assert!(w[0].x + w[0].w < w[1].x);
        }
        let (x, y) = t.one_page.centre();
        assert_eq!(h.tap(x, y), SpreadTap::OnePage);
        assert_eq!(h.tap(100, 700), SpreadTap::CloseOverlay);

        let quote = Overlay::Quote {
            quote: "“Why is a raven like a writing-desk?”",
            note: "",
            page_label: "page 12",
        };
        let (_, h) = l.drawn(&[], quote);
        let p = h.panel.unwrap();
        assert_eq!(p.panel.y + p.panel.h, 1404);
        assert_eq!(p.done.x + p.done.w, 1872 - 162);
        let (x, y) = p.remove.centre();
        assert_eq!(h.tap(x, y), SpreadTap::Remove);

        let (_, h) = l.drawn(&[], Overlay::Undo);
        let u = h.undo.unwrap();
        assert_eq!((u.x + u.w, u.y + u.h), (1760, 1380));
        assert!(u.y >= TEXT_TOP + TEXT_H, "never over text");
        assert_eq!(h.tap(u.x + 9, u.y + 9), SpreadTap::Undo);
    }

    #[test]
    fn an_odd_last_page_leaves_the_right_side_white() {
        let mut l = laid(2);
        assert_eq!(l.starts.len(), 1);
        let page = l.col(0);
        let left = SpreadPage {
            column: &page,
            opening: &l.op,
            marks: &[],
        };
        let (c, h) = draw(&mut l.fonts, left, None, 1.0, &[], Overlay::None);
        assert!(h.right_lines.is_empty());
        for y in 0..(TEXT_TOP + TEXT_H) as u32 {
            let row = &c.pixels[(y * LAND_W) as usize..((y + 1) * LAND_W) as usize];
            assert!(row[937..].iter().all(|p| *p == 255), "row {y}");
        }
    }
}

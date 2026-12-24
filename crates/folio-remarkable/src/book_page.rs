//! The reading page of a book, version 6: text settings, page geometry,
//! drawing, bookmarks and the share of the book read.
//!
//! Numbers and words are the prototype's (`remarkable/prototype/
//! folio-rm-v6.html`: `geo`, `flowHtml`, `readerEl`, `edges`, `ribbonSvg`,
//! `QUICK`). The line and page breaking itself is `folio_layout`'s
//! ([`folio_layout::Fine`]).
//!
//! Pure: no files, no clock, no state. A caller lays pages out with
//! [`TextSettings::layout`], tells [`draw`] what it knows in a
//! [`PageInfo`], and gets a canvas and the touch areas.
//!
//! Places are `(block, char)` in a chapter, never page numbers, so a place,
//! a bookmark and a highlight stay with their words when a setting
//! changes. Keep the stored place when that happens and show the page that
//! holds it ([`page_of`]); overwriting it with the new page's start would
//! creep backwards with every change.

use folio_doc::{Block, Chapter};
use folio_layout::{
    fit, page_index_for, render, wrap_lines, Canvas, Face, Family, Fine, Fonts, Page, PageStyle,
    PageTextLine, Pos, Settings, LABEL_PX,
};
use serde::{Deserialize, Serialize};

use crate::draw;
use crate::highlights::{block_text, highlight_rects, HIGHLIGHT_GRAY};
use crate::kit::Rect;

pub const W: u32 = 1404;
pub const H: u32 = 1872;

const INK: u8 = 0;
const SOFT: u8 = 0x44;
const PAPER: u8 = 255;

// ---------------------------------------------------------- settings

/// Body sizes in pixels; [`TextSettings::size`] is an index into them.
pub const SIZES: [f32; 8] = [28.0, 31.0, 34.0, 38.0, 42.0, 47.0, 53.0, 60.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Letters {
    #[default]
    Book,
    Clear,
    Kids,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lines {
    /// "Super compact"
    Tight,
    Compact,
    #[default]
    Normal,
    Relaxed,
    Wide,
}

impl Lines {
    /// Line height in ems.
    pub fn factor(self) -> f32 {
        match self {
            Lines::Tight => 1.2,
            Lines::Compact => 1.33,
            Lines::Normal => 1.47,
            Lines::Relaxed => 1.65,
            Lines::Wide => 1.86,
        }
    }
}

/// More line height for Hindi and Marathi, in ems.
const INDIC_LINES: f32 = 0.16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Margins {
    Thin,
    #[default]
    Normal,
    Wide,
}

impl Margins {
    pub fn px(self) -> u32 {
        match self {
            Margins::Thin => 44,
            Margins::Normal => 104,
            Margins::Wide => 202,
        }
    }
}

/// Everything on the Text sheet that a book page depends on. A field that
/// is missing in a stored file gets its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextSettings {
    /// 0..=7, into [`SIZES`].
    pub size: u8,
    pub letters: Letters,
    /// Darkness "Darker".
    pub darker: bool,
    pub lines: Lines,
    pub margins: Margins,
    /// Paragraphs "Space between"; else "Indented".
    pub space_between: bool,
    /// Right side "Ragged"; else "Even".
    pub ragged: bool,
    pub page_edge: bool,
    pub bottom_line: bool,
}

impl Default for TextSettings {
    fn default() -> Self {
        TextSettings {
            size: 2,
            letters: Letters::Book,
            darker: false,
            lines: Lines::Normal,
            margins: Margins::Normal,
            space_between: false,
            ragged: false,
            page_edge: true,
            bottom_line: true,
        }
    }
}

/// The quick sets of the Text sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    /// "Most on a page"
    Most,
    Balanced,
    /// "Easy to read"
    Easy,
}

impl Quick {
    pub const ALL: [Quick; 3] = [Quick::Most, Quick::Balanced, Quick::Easy];

    /// `s` with this set's size, lines, margins, paragraphs and darkness.
    /// Letters, right side, page edge and bottom line stay as they are.
    pub fn apply(self, s: TextSettings) -> TextSettings {
        let (size, lines, margins, space_between, darker) = match self {
            Quick::Most => (1, Lines::Tight, Margins::Thin, false, false),
            Quick::Balanced => (2, Lines::Normal, Margins::Normal, false, false),
            Quick::Easy => (4, Lines::Relaxed, Margins::Normal, true, true),
        };
        TextSettings {
            size,
            lines,
            margins,
            space_between,
            darker,
            ..s
        }
    }

    /// The set that `s` is, if any.
    pub fn of(s: TextSettings) -> Option<Quick> {
        Quick::ALL.into_iter().find(|q| q.apply(s) == s)
    }
}

/// What the page needs to know of a book's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    /// Long words are cut with a hyphen, and the minutes left are shown.
    #[default]
    English,
    /// Hindi or Marathi: taller lines, Devanagari digits, no hyphens.
    Indic,
    /// Another language in Latin letters: like English without hyphens.
    Other,
}

impl Lang {
    /// Guesses from a piece of the book, a page or more; the book files do
    /// not say. Short text without a sign of another language is English.
    pub fn guess(text: &str) -> Lang {
        const COMMON: [&str; 12] = [
            "the", "and", "of", "to", "a", "in", "was", "that", "he", "it", "is", "i",
        ];
        let (mut deva, mut latin) = (0u32, 0u32);
        for c in text.chars().take(20_000) {
            if ('\u{900}'..='\u{97f}').contains(&c) {
                deva += 1;
            } else if c.is_alphabetic() {
                latin += 1;
            }
        }
        if deva > latin {
            return Lang::Indic;
        }
        let (mut words, mut common) = (0, 0);
        for w in text.split_whitespace().take(3000) {
            let w = w.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase();
            if !w.is_empty() {
                words += 1;
                common += usize::from(COMMON.contains(&w.as_str()));
            }
        }
        if words >= 40 && common * 100 < words * 8 {
            Lang::Other
        } else {
            Lang::English
        }
    }

    /// [`Lang::guess`] for a chapter, from its first few thousand words.
    pub fn of_chapter(ch: &Chapter) -> Lang {
        let mut text = String::new();
        for b in &ch.blocks {
            text.push_str(&block_text(b));
            text.push(' ');
            if text.len() > 30_000 {
                break;
            }
        }
        Lang::guess(&text)
    }

    /// Digits in the script of the book.
    pub fn digits(self, n: usize) -> String {
        let s = n.to_string();
        if self != Lang::Indic {
            return s;
        }
        s.chars()
            .filter_map(|c| c.to_digit(10))
            .filter_map(|d| char::from_u32(0x966 + d))
            .collect()
    }
}

/// Where things stand on the page, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub size: f32,
    pub line_h: f32,
    /// The text box: whole lines only.
    pub text: Rect,
    /// Top of the bottom line's 36 px box.
    pub bottom_line_y: i32,
}

impl TextSettings {
    pub fn size_px(&self) -> f32 {
        SIZES[usize::from(self.size).min(SIZES.len() - 1)]
    }

    pub fn geometry(&self, lang: Lang) -> Geometry {
        let size = self.size_px();
        let more = if lang == Lang::Indic {
            INDIC_LINES
        } else {
            0.0
        };
        let line_h = (size * (self.lines.factor() + more)).round();
        let x = self.margins.px() as i32;
        let thin = self.margins == Margins::Thin;
        let y = if thin { 84 } else { 124 };
        let bottom = match (thin, self.bottom_line) {
            (true, true) => 1794,
            (true, false) => 1838,
            (false, true) => 1754,
            (false, false) => 1800,
        };
        let h = ((bottom - y) as f32 / line_h).floor() * line_h;
        Geometry {
            size,
            line_h,
            text: Rect::new(x, y, W as i32 - 2 * x, h as i32),
            bottom_line_y: if thin { 1808 } else { 1776 },
        }
    }

    /// What `folio_layout` needs to lay out a page
    /// (`paginate_cached_styled`). `named`: the chapter has a name that is
    /// not in its text, so its opening keeps a line free for it (see
    /// [`PageInfo::name`]).
    pub fn layout(&self, lang: Lang, named: bool) -> (Settings, PageStyle) {
        let g = self.geometry(lang);
        let settings = Settings {
            size_px: g.size,
            margin_px: g.text.x as u32,
            top_px: g.text.y as u32,
            bottom_px: H - (g.text.y + g.text.h) as u32,
            width: W,
            height: H,
            family: match self.letters {
                Letters::Book => Family::Book,
                Letters::Clear => Family::Clear,
                Letters::Kids => Family::Kids,
            },
            roomy: false,
            justify: !self.ragged,
        };
        let style = PageStyle {
            // Turns the opening on; its look is `fine`'s.
            opening_title_scale: 1.0,
            opening_name_px: if named { LABEL_PX } else { 0.0 },
            small_image_px: 320,
            picture_left_px: 44.0,
            picture_w_px: 1316.0,
            fine: Some(Fine {
                line_px: g.line_h,
                deva_line_px: (g.size * (self.lines.factor() + INDIC_LINES)).round(),
                hyphenate: lang == Lang::English,
                para_gap_px: if self.space_between {
                    (g.line_h * 0.6).round()
                } else {
                    0.0
                },
                dark: self.darker,
            }),
            ..PageStyle::default()
        };
        (settings, style)
    }

    /// Whether the text breaks into the same pages under `other`, so counted
    /// pages can be kept. Darkness and the page edge change no break.
    pub fn same_pages(&self, other: &TextSettings) -> bool {
        TextSettings {
            darker: other.darker,
            page_edge: other.page_edge,
            ..*self
        } == *other
    }
}

// ------------------------------------------------------------ places

/// Index of the page that holds `at`.
pub fn page_of(starts: &[Pos], at: Pos) -> usize {
    page_index_for(starts, at)
}

/// A kept page: the first word on it, and the words it starts with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bookmark {
    pub spine: u32,
    /// `(block, char)` of the page's first whole word.
    pub at: Pos,
    /// The first words from there; shown in the list, and used to find the
    /// place again when the file has changed.
    #[serde(default)]
    pub words: String,
}

/// Words kept with a bookmark.
const BOOKMARK_WORDS: usize = 14;

impl Bookmark {
    /// The bookmark for the page from `start` to `end`.
    pub fn new(ch: &Chapter, spine: u32, start: Pos, end: Pos) -> Bookmark {
        let at = first_word(ch, start, end);
        Bookmark {
            spine,
            at,
            words: words_from(ch, at, BOOKMARK_WORDS),
        }
    }

    /// Whether it belongs to the page from `start` to `end`.
    pub fn on_page(&self, spine: u32, start: Pos, end: Pos) -> bool {
        self.spine == spine && self.at >= start && self.at < end
    }

    /// The list's text: first words and an ellipsis.
    pub fn label(&self) -> String {
        format!("{}…", self.words)
    }

    /// Where it is in this chapter now: its own position while the words
    /// there are the same, else the nearest place with those words, else
    /// the position as stored (kept within the chapter).
    pub fn find(&self, ch: &Chapter) -> Pos {
        if self.words.is_empty() || words_from(ch, self.at, BOOKMARK_WORDS) == self.words {
            return clamp(ch, self.at);
        }
        let first = self.words.split(' ').next().unwrap_or_default();
        let near = self.at.0 as usize;
        let mut blocks: Vec<usize> = (0..ch.blocks.len()).collect();
        blocks.sort_by_key(|&b| b.abs_diff(near));
        for b in blocks {
            let text = block_text(&ch.blocks[b]);
            for (i, _) in text.match_indices(first) {
                let word_start = text[..i]
                    .chars()
                    .next_back()
                    .is_none_or(char::is_whitespace);
                let at = (b as u32, text[..i].chars().count() as u32);
                if word_start && words_from(ch, at, BOOKMARK_WORDS) == self.words {
                    return at;
                }
            }
        }
        clamp(ch, self.at)
    }
}

fn clamp(ch: &Chapter, at: Pos) -> Pos {
    if (at.0 as usize) < ch.blocks.len() {
        at
    } else {
        (0, 0)
    }
}

/// The first word that starts on the page from `start` to `end`; `start`
/// itself when none does. A page can begin inside a hyphenated word.
pub fn first_word(ch: &Chapter, start: Pos, end: Pos) -> Pos {
    for b in start.0..=end.0 {
        let Some(block) = ch.blocks.get(b as usize) else {
            break;
        };
        if matches!(block, Block::Image { .. } | Block::Rule) {
            continue;
        }
        let from = if b == start.0 { start.1 } else { 0 };
        let mut inside = false;
        for (i, c) in block_text(block).chars().enumerate() {
            let i = i as u32;
            if c.is_whitespace() {
                inside = false;
            } else if !inside {
                inside = true;
                if i >= from {
                    return if (b, i) < end { (b, i) } else { start };
                }
            }
        }
    }
    start
}

/// `n` words of the chapter's text from `at` on, joined by single spaces.
pub fn words_from(ch: &Chapter, at: Pos, n: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    for (i, block) in ch.blocks.iter().enumerate().skip(at.0 as usize) {
        if matches!(block, Block::Image { .. } | Block::Rule) {
            continue;
        }
        let skip = if i == at.0 as usize { at.1 as usize } else { 0 };
        let text: String = block_text(block).chars().skip(skip).collect();
        out.extend(
            text.split_whitespace()
                .take(n - out.len())
                .map(|w| w.replace('\u{ad}', "")),
        );
        if out.len() >= n {
            break;
        }
    }
    out.join(" ")
}

/// Words read in a minute.
const WORDS_A_MINUTE: f32 = 210.0;

/// The words of one chapter, counted once when it is loaded. Headings do
/// not count.
#[derive(Debug, Clone, Default)]
pub struct ChapterWords {
    /// Words before each block, and the total last.
    before: Vec<u32>,
}

impl ChapterWords {
    pub fn new(ch: &Chapter) -> Self {
        let mut before = Vec::with_capacity(ch.blocks.len() + 1);
        let mut n = 0u32;
        for b in &ch.blocks {
            before.push(n);
            if !matches!(b, Block::Heading { .. } | Block::Image { .. } | Block::Rule) {
                n += block_text(b).split_whitespace().count() as u32;
            }
        }
        before.push(n);
        ChapterWords { before }
    }

    pub fn total(&self) -> u32 {
        self.before.last().copied().unwrap_or(0)
    }

    /// Words that start before `at`.
    pub fn before(&self, ch: &Chapter, at: Pos) -> u32 {
        let b = at.0 as usize;
        let Some(&n) = self.before.get(b) else {
            return self.total();
        };
        match ch.blocks.get(b) {
            Some(block) if at.1 > 0 && self.before[b + 1] > n => {
                let text: String = block_text(block).chars().take(at.1 as usize).collect();
                n + text.split_whitespace().count() as u32
            }
            _ => n,
        }
    }

    /// Minutes of reading left in the chapter after a page's `end`.
    pub fn minutes_left(&self, ch: &Chapter, end: Pos) -> u32 {
        let left = self.total() - self.before(ch, end);
        ((left as f32 / WORDS_A_MINUTE).round() as u32).max(1)
    }

    /// Share of the chapter that lies before `at`, 0 to 1.
    pub fn share(&self, ch: &Chapter, at: Pos) -> f32 {
        if at.0 as usize >= ch.blocks.len() {
            return 1.0;
        }
        self.before(ch, at) as f32 / self.total().max(1) as f32
    }
}

/// Share of the book that lies before a point `part` (0 to 1) into chapter
/// `spine`. `sizes` are the chapters' lengths, in any unit. The same at
/// every text size, so the page edge never jumps when a setting changes.
pub fn share_of_book(sizes: &[u64], spine: usize, part: f32) -> f32 {
    let total: u64 = sizes.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let before: u64 = sizes.iter().take(spine).sum();
    let own = sizes.get(spine).copied().unwrap_or(0);
    ((before as f64 + own as f64 * f64::from(part.clamp(0.0, 1.0))) / total as f64) as f32
}

// ------------------------------------------------------------ drawing

/// What is around the text of a page.
#[derive(Debug, Clone, Default)]
pub struct PageInfo<'a> {
    pub text: TextSettings,
    pub lang: Lang,
    /// Chapter name above the title, only on the page that opens a chapter
    /// laid out with `named`; else empty.
    pub name: &'a str,
    /// Bottom line, left: the chapter's title.
    pub chapter: &'a str,
    /// The page number in the book; `None` while pages are still counted.
    pub page: Option<usize>,
    /// Minutes left in the chapter; `None` on its last page.
    pub minutes_left: Option<u32>,
    /// Share of the book read at the end of this page, 0 to 1.
    pub place: f32,
    /// Shares of the book at which its bookmarks lie.
    pub bookmarks: &'a [f32],
    /// This page has a bookmark.
    pub bookmarked: bool,
    /// (index of the caller's, range) of this chapter's highlights.
    pub highlights: &'a [(usize, (Pos, Pos))],
    /// Show the Undo button.
    pub undo: bool,
}

/// Touch areas of a drawn page, and its text for the pen.
#[derive(Debug, Clone)]
pub struct PageHits {
    pub lines: Vec<PageTextLine>,
    /// (index, area) of every highlight, one area per line.
    pub highlights: Vec<(usize, Rect)>,
    pub ribbon: Rect,
    pub undo: Option<Rect>,
    /// Where the pen marks text; a stroke that starts outside does nothing.
    pub text: Rect,
}

/// What a tap on the page does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tap {
    Undo,
    Ribbon,
    /// The top or the bottom of the page.
    Tools,
    Highlight(usize),
    Previous,
    Next,
}

/// Height of the bands at the top and the bottom that open the tools.
const TOOLS_BAND: i32 = 130;

impl PageHits {
    pub fn tap(&self, x: i32, y: i32) -> Tap {
        if self.undo.is_some_and(|r| r.contains(x, y)) {
            Tap::Undo
        } else if self.ribbon.contains(x, y) {
            Tap::Ribbon
        } else if y < TOOLS_BAND || y > H as i32 - TOOLS_BAND {
            Tap::Tools
        } else if let Some((i, _)) = self.highlights.iter().find(|(_, r)| r.contains(x, y)) {
            Tap::Highlight(*i)
        } else if x < W as i32 / 3 {
            Tap::Previous
        } else {
            Tap::Next
        }
    }
}

/// Draws the whole reading page.
pub fn draw(fonts: &mut Fonts, page: &Page, info: &PageInfo) -> (Canvas, PageHits) {
    let mut c = Canvas::new(W, H);
    let g = info.text.geometry(info.lang);
    let thin = info.text.margins == Margins::Thin;
    if info.text.page_edge {
        draw_edge(&mut c, info.place, info.bookmarks, thin);
    }
    draw_handle(&mut c);

    let lines = page.text_lines();
    let highlights = mark_rects(fonts, page, &lines, info.highlights);
    for (_, r) in &highlights {
        c.fill_rect(r.x, r.y, r.w as u32, r.h as u32, HIGHLIGHT_GRAY);
    }
    render(fonts, page, &mut c);
    if !info.name.is_empty() && page.start == (0, 0) {
        let name = fit(fonts, Face::Sans, LABEL_PX, info.name, g.text.w as f32);
        let base = baseline(fonts, Face::Sans, LABEL_PX, 28.0);
        let y = g.text.y as f32 + 2.0 * g.line_h + base;
        let x = g.text.x as f32;
        if info.text.darker {
            fonts.draw_text_dark(&mut c, Face::Sans, LABEL_PX, x, y, &name, SOFT);
        } else {
            fonts.draw_text_ink(&mut c, Face::Sans, LABEL_PX, x, y, &name, SOFT);
        }
    }
    if info.text.bottom_line {
        draw_bottom_line(fonts, &mut c, &g, info);
    }
    draw_ribbon(&mut c, info.bookmarked, if thin { 52 } else { 84 });
    let undo = info.undo.then(|| draw_undo(fonts, &mut c));
    let hits = PageHits {
        lines,
        highlights,
        ribbon: Rect::new(W as i32 - 180, 0, 180, 150),
        undo,
        text: Rect::new(g.text.x - 30, g.text.y - 20, g.text.w + 60, g.text.h + 40),
    };
    (c, hits)
}

/// Baseline within a line box, in whole pixels as in the prototype.
fn baseline(fonts: &Fonts, face: Face, size: f32, line_h: f32) -> f32 {
    let m = fonts.line_metrics(face, size);
    let (a, d) = (m.ascent.round(), m.descent.round());
    a + ((line_h - a - d) / 2.0).floor()
}

/// The areas of the highlights on this page. An area is as tall as the
/// letters' box, so two marked lines keep a white line between them unless
/// the lines stand close.
fn mark_rects(
    fonts: &mut Fonts,
    page: &Page,
    lines: &[PageTextLine],
    marks: &[(usize, (Pos, Pos))],
) -> Vec<(usize, Rect)> {
    let mut out = Vec::new();
    let mut ranges: Vec<(Pos, Pos)> = Vec::new();
    let mut ids = Vec::new();
    for &(id, (a, b)) in marks {
        if a < page.end && b > page.start {
            ranges.push((a, b));
            ids.push(id);
        }
    }
    if ranges.is_empty() {
        return out;
    }
    let bases = page.text_baselines();
    for (line, base) in lines.iter().zip(bases) {
        let Some(s) = line.spans.last() else { continue };
        let m = fonts.line_metrics(s.face, s.size);
        let (up, down) = (m.ascent.round() as i32, m.descent.round() as i32);
        for (i, r) in highlight_rects(fonts, std::slice::from_ref(line), &ranges) {
            out.push((ids[i], Rect::new(r.x, base as i32 - up, r.w, up + down)));
        }
    }
    out
}

/// The edge of the page block: leaves still to read at the right, leaves
/// read at the left, a tab for every bookmark and a ring at the place.
fn draw_edge(c: &mut Canvas, place: f32, bookmarks: &[f32], thin: bool) {
    let f = place.clamp(0.0, 1.0);
    let (w, h) = (W as i32, H as i32);
    let most = if thin { 3 } else { 11 };
    let right = ((1.0 - f) * most as f32).round() as i32 + i32::from(f < 1.0);
    let left = (f * most as f32).round() as i32 + i32::from(f > 0.0);
    let mut leaf = |x: i32, i: i32| {
        let y = (most - i) * 3;
        c.fill_rect(x - 1, y, 2, (h - 2 * y) as u32, 0x55);
    };
    for i in 0..right {
        leaf(w - 2 - i * 5, i);
    }
    for i in 0..left {
        leaf(2 + i * 5, i);
    }
    let at = |q: f32| 190.0 + q.clamp(0.0, 1.0) * (h - 260) as f32;
    let x = (w - 2 - right * 5 - if thin { 8 } else { 20 }) as f32;
    let edge = w as f32;
    for &q in bookmarks {
        let y = at(q);
        let tab = [
            (edge, y - 11.0),
            (x, y - 11.0),
            (x + 9.0, y),
            (x, y + 11.0),
            (edge, y + 11.0),
        ];
        draw::polygon_fill(c, &tab, INK);
    }
    draw::circle_fill(c, edge, at(f), 20.0, INK);
    draw::circle_fill(c, edge, at(f), 14.0, PAPER);
}

/// A short bar at the lower edge: pull it up, or tap there, for the tools.
fn draw_handle(c: &mut Canvas) {
    let (x, y) = (W as f32 / 2.0 - 70.0, H as f32 - 24.0);
    draw::rounded_fill(c, x - 5.0, y - 5.0, 150.0, 18.0, 9.0, PAPER);
    draw::rounded_fill(c, x, y, 140.0, 8.0, 4.0, INK);
}

fn draw_bottom_line(fonts: &mut Fonts, c: &mut Canvas, g: &Geometry, info: &PageInfo) {
    const GAP: f32 = 40.0;
    let y = g.bottom_line_y as f32;
    let (left, right) = (g.text.x as f32, (g.text.x + g.text.w) as f32);
    let number = info.page.map(|n| info.lang.digits(n)).unwrap_or_default();
    let nw = fonts.measure_text(Face::SansBold, 30.0, &number);
    let base = baseline(fonts, Face::SansBold, 30.0, 36.0);
    fonts.draw_text(c, Face::SansBold, 30.0, right - nw, y + base, &number);
    let base = baseline(fonts, Face::Sans, 26.0, 36.0);
    let middle = match info.minutes_left {
        _ if info.lang == Lang::Indic => String::new(),
        None => "chapter ends here".to_string(),
        Some(m) => format!("{m} min left in chapter"),
    };
    let mw = fonts.measure_text(Face::Sans, 26.0, &middle);
    let mx = right - nw - GAP - mw;
    fonts.draw_text_ink(c, Face::Sans, 26.0, mx, y + base, &middle, SOFT);
    let chapter = fit(fonts, Face::Sans, 26.0, info.chapter, mx - GAP - left);
    fonts.draw_text_ink(c, Face::Sans, 26.0, left, y + base, &chapter, SOFT);
}

/// The ribbon hangs from the top edge, `right` px from the right edge:
/// black and long on a kept page, a gray outline on others.
fn draw_ribbon(c: &mut Canvas, on: bool, right: i32) {
    let x = (W as i32 - right - 46) as f32;
    let h = if on { 86.0 } else { 58.0 };
    let shape = [
        (x + 2.0, -4.0),
        (x + 2.0, h - 3.0),
        (x + 23.0, h - 16.56),
        (x + 44.0, h - 3.0),
        (x + 44.0, -4.0),
    ];
    draw::polygon_fill(c, &shape, if on { INK } else { PAPER });
    draw::polyline(c, &shape, 4.0, if on { INK } else { 0x66 });
}

/// The Undo button, bottom right.
fn draw_undo(fonts: &mut Fonts, c: &mut Canvas) -> Rect {
    let tw = fonts.measure_text(Face::SansBold, 32.0, "Undo");
    let w = (4.0 + 34.0 + 44.0 + 16.0 + tw + 34.0 + 4.0).round();
    let (x, y, h) = (W as f32 - 44.0 - w, H as f32 - 44.0 - 104.0, 104.0);
    draw::rounded_fill(c, x, y, w, h, 10.0, INK);
    draw::rounded_fill(c, x + 4.0, y + 4.0, w - 8.0, h - 8.0, 6.0, PAPER);
    // The arrow, drawn on a grid of 24 in a box of 44.
    let k = 44.0 / 24.0;
    let p = |a: f32, b: f32| (x + 38.0 + a * k, y + 30.0 + b * k);
    draw::polyline(c, &[p(8.0, 4.0), p(4.0, 8.0), p(8.0, 12.0)], 2.0 * k, INK);
    let mut arrow = vec![p(4.0, 8.0), p(18.0, 8.0)];
    for i in 1..=16 {
        let t = std::f32::consts::PI * i as f32 / 16.0;
        arrow.push(p(18.0 + 5.5 * t.sin(), 13.5 - 5.5 * t.cos()));
    }
    arrow.push(p(9.0, 19.0));
    draw::polyline(c, &arrow, 2.0 * k, INK);
    let base = baseline(fonts, Face::SansBold, 32.0, 32.0);
    let ty = y + (h - 32.0) / 2.0 + base;
    fonts.draw_text(c, Face::SansBold, 32.0, x + 98.0, ty, "Undo");
    Rect::new(x as i32, y as i32, w as i32, h as i32)
}

/// The quote on the sheet of a tapped highlight: at most 4 lines on gray.
/// `y` is the top of the text. Returns the height it takes; with a canvas
/// of `None` it only measures.
pub fn draw_quote(fonts: &mut Fonts, c: Option<&mut Canvas>, y: i32, quote: &str) -> i32 {
    const SIZE: f32 = 42.0;
    const LINE: i32 = 64;
    let x = 104;
    let quote = quote.replace('\u{ad}', "");
    let one_line = quote.split_whitespace().collect::<Vec<_>>().join(" ");
    let face = Face::Serif;
    let max_w = (W as i32 - 2 * x) as f32;
    let lines = wrap_lines(fonts, face, SIZE, &one_line, max_w, 4);
    if let Some(c) = c {
        let m = fonts.line_metrics(face, SIZE);
        let (up, down) = (m.ascent.round() as i32, m.descent.round() as i32);
        let base = baseline(fonts, face, SIZE, LINE as f32) as i32;
        for (i, l) in lines.iter().enumerate() {
            let by = y + i as i32 * LINE + base;
            let l = l.trim_end();
            let w = fonts.measure_text(face, SIZE, l).ceil() as u32;
            c.fill_rect(x, by - up, w, (up + down) as u32, HIGHLIGHT_GRAY);
            fonts.draw_text(c, face, SIZE, x as f32, by as f32, l);
        }
    }
    lines.len() as i32 * LINE
}

#[cfg(test)]
#[path = "book_page_tests.rs"]
mod tests;

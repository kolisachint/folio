//! The reading page of a book, version 6: what the text settings mean in
//! pixels, drawing, bookmarks and reading time.
//!
//! Numbers and words are the prototype's (`remarkable/prototype/
//! folio-rm-v6.html`: `geo`, `flowHtml`, `readerEl`). The line and page
//! breaking itself is `folio_layout`'s ([`folio_layout::Fine`]).
//!
//! Pure: no files, no clock, no state. A caller lays pages out with
//! [`Settings::layout`], tells [`draw`] what it knows in a [`PageInfo`],
//! and gets a canvas, the lines and the areas of the highlights.
//!
//! Places are `(block, char)` in a chapter, never page numbers, so a place,
//! a bookmark and a highlight stay with their words when a setting
//! changes. Keep the stored place when that happens and show the page that
//! holds it ([`page_of`]); overwriting it with the new page's start would
//! creep backwards with every change.

use folio_doc::{Block, Chapter};
use folio_layout::{
    fit, page_index_for, render, Canvas, Face, Family, Fine, Fonts, Page, PageStyle, PageTextLine,
    Pos, LABEL_PX,
};

use crate::highlights::{block_text, highlight_rects, HIGHLIGHT_GRAY};
use crate::kit::{shapes, Rect};
use crate::state::{Bookmark, Face as Letters, Lines, Margin, Para, Settings, Sides, Weight};

pub const W: u32 = 1404;
pub const H: u32 = 1872;

const SOFT: u8 = 0x44;

// ---------------------------------------------------------- settings

/// Body sizes in pixels; [`Settings::size`] is an index into them.
pub const SIZES: [f32; 8] = [28.0, 31.0, 34.0, 38.0, 42.0, 47.0, 53.0, 60.0];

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

impl Margin {
    pub fn px(self) -> u32 {
        match self {
            Margin::Thin => 44,
            Margin::Normal => 104,
            Margin::Wide => 202,
        }
    }
}

/// What the page needs to know of a book's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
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

impl Settings {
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
        let x = self.margin.px() as i32;
        let thin = self.margin == Margin::Thin;
        let y = if thin { 84 } else { 124 };
        let bottom = match (thin, self.foot) {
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
    pub fn layout(&self, lang: Lang, named: bool) -> (folio_layout::Settings, PageStyle) {
        let g = self.geometry(lang);
        let settings = folio_layout::Settings {
            size_px: g.size,
            margin_px: g.text.x as u32,
            top_px: g.text.y as u32,
            bottom_px: H - (g.text.y + g.text.h) as u32,
            width: W,
            height: H,
            family: match self.face {
                Letters::Book => Family::Book,
                Letters::Clear => Family::Clear,
                Letters::Kids => Family::Kids,
            },
            roomy: false,
            justify: self.sides == Sides::Even,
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
                para_gap_px: if self.para == Para::Space {
                    (g.line_h * 0.6).round()
                } else {
                    0.0
                },
                dark: self.weight == Weight::Dark,
            }),
            ..PageStyle::default()
        };
        (settings, style)
    }

    /// Whether the text breaks into the same pages under `other`, so counted
    /// pages can be kept. Darkness and the page edge change no break.
    pub fn same_pages(&self, other: &Settings) -> bool {
        let of = |s: &Settings| (s.size, s.face, s.lines, s.margin, s.para, s.sides, s.foot);
        of(self) == of(other)
    }
}

// ------------------------------------------------------------ places

/// Index of the page that holds `at`.
pub fn page_of(starts: &[Pos], at: Pos) -> usize {
    page_index_for(starts, at)
}

/// Words kept with a bookmark.
const BOOKMARK_WORDS: usize = 14;

impl Bookmark {
    /// The bookmark for the page from `start` to `end`.
    pub fn new(ch: &Chapter, spine: u32, start: Pos, end: Pos) -> Bookmark {
        let at = first_word(ch, start, end);
        Bookmark {
            spine,
            block: at.0,
            ch: at.1,
            made_ms: 0,
            words: bookmark_words(ch, at),
        }
    }

    /// Whether it belongs to the page from `start` to `end`.
    pub fn on_page(&self, spine: u32, start: Pos, end: Pos) -> bool {
        self.spine == spine && self.pos() >= start && self.pos() < end
    }

    /// Where it is in this chapter now: its own position while the words
    /// there are the same, else the nearest place with those words, else
    /// the position as stored (kept within the chapter).
    pub fn find(&self, ch: &Chapter) -> Pos {
        if self.words.is_empty() || bookmark_words(ch, self.pos()) == self.words {
            return clamp(ch, self.pos());
        }
        let first = self.words.split(' ').next().unwrap_or_default();
        let near = self.block as usize;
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
                if word_start && bookmark_words(ch, at) == self.words {
                    return at;
                }
            }
        }
        clamp(ch, self.pos())
    }
}

/// The words kept with a bookmark at `at`. At the opening of a chapter
/// they are those of its text: the list has the title already.
pub fn bookmark_words(ch: &Chapter, at: Pos) -> String {
    let text = folio_layout::opening_headings(ch) as u32;
    if at.0 < text {
        let words = words_from(ch, (text, 0), BOOKMARK_WORDS);
        if !words.is_empty() {
            return words;
        }
    }
    words_from(ch, at, BOOKMARK_WORDS)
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

    /// Minutes of reading between two places.
    pub fn minutes(&self, ch: &Chapter, from: Pos, to: Pos) -> u32 {
        let words = self.before(ch, to).saturating_sub(self.before(ch, from));
        ((words as f32 / WORDS_A_MINUTE).round() as u32).max(1)
    }
}

// ------------------------------------------------------------ drawing

/// What is around the text of a page.
#[derive(Debug, Clone, Default)]
pub struct PageInfo<'a> {
    pub set: Settings,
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
}

/// A drawn page, and its text for the pen.
#[derive(Debug, Clone)]
pub struct Drawn {
    pub canvas: Canvas,
    pub lines: Vec<PageTextLine>,
    /// (index, area) of every highlight, one area per line.
    pub highlights: Vec<(usize, Rect)>,
}

/// Draws the whole reading page.
pub fn draw(fonts: &mut Fonts, page: &Page, info: &PageInfo) -> Drawn {
    let mut c = Canvas::new(W, H);
    let g = info.set.geometry(info.lang);
    let thin = info.set.margin == Margin::Thin;
    if info.set.edge {
        shapes::page_edge(&mut c, info.place, info.bookmarks, thin);
    }
    shapes::handle(&mut c);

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
        if info.set.weight == Weight::Dark {
            fonts.draw_text_dark(&mut c, Face::Sans, LABEL_PX, x, y, &name, SOFT);
        } else {
            fonts.draw_text_ink(&mut c, Face::Sans, LABEL_PX, x, y, &name, SOFT);
        }
    }
    if info.set.foot {
        draw_bottom_line(fonts, &mut c, &g, info);
    }
    shapes::page_ribbon(&mut c, thin, info.bookmarked);
    Drawn {
        canvas: c,
        lines,
        highlights,
    }
}

/// Where the pen marks text; a stroke that starts outside does nothing.
pub fn pen_area(set: &Settings, lang: Lang) -> Rect {
    let r = set.geometry(lang).text;
    Rect::new(r.x - 30, r.y - 20, r.w + 60, r.h + 40)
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

#[cfg(test)]
#[path = "book_page_tests.rs"]
mod tests;

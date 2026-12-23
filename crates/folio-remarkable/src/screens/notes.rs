//! Notes (SPEC "Notes"): every marked passage of the book, six a page,
//! each with its chapter, quote, typed note and page. A tap goes there.
//!
//! `entries` holds only this page's entries, at most [`PER_PAGE`]. `total`
//! is the count for the whole book, shown under the title.

use folio_layout::{Canvas, Face, Fonts};

use super::{
    block, bottom_strip, fit_line, fit_title, hit, lines, new_page, text, text_mid, text_right,
    Action, Hit, Icon, StripItem, INK, SECOND,
};
use crate::draw;

/// Passages on one page.
pub const PER_PAGE: usize = 6;
/// Blocks stop before this y, so the last one clears the strip.
const LIST_END: f32 = 1716.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteEntry {
    pub chapter: String,
    pub quote: String,
    /// The typed note; empty for a plain mark.
    pub note: String,
    /// `None` until pages are counted.
    pub page: Option<u32>,
    pub target: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotesData {
    pub title: String,
    /// Marked passages in all, for the line under the title.
    pub total: usize,
    pub entries: Vec<NoteEntry>,
    /// Zero-based page. Paging shows only when `pages > 1`.
    pub page: usize,
    pub pages: usize,
}

const LEFT: f32 = 112.0;
const WIDTH: f32 = 1180.0;
const LIST_TOP: f32 = 226.0;

pub fn draw(fonts: &mut Fonts, data: &NotesData) -> (Canvas, Vec<Hit>) {
    let mut c = new_page();
    let mut hits = Vec::new();
    let title = fit_title(fonts, Face::SerifBold, 60.0, &data.title, WIDTH);
    text(
        fonts,
        &mut c,
        Face::SerifBold,
        60.0,
        LEFT,
        76.0,
        80.0,
        &title,
        INK,
    );
    let count = if data.total == 1 {
        "1 passage marked".to_string()
    } else {
        format!("{} passages marked", data.total)
    };
    text(
        fonts,
        &mut c,
        Face::Serif,
        30.0,
        LEFT,
        160.0,
        42.0,
        &count,
        SECOND,
    );
    if data.total == 0 && data.entries.is_empty() {
        block(
            fonts,
            &mut c,
            Face::Serif,
            36.0,
            LEFT,
            LIST_TOP,
            54.0,
            WIDTH,
            3,
            super::home::NO_MARKS_HELP,
            INK,
        );
    }
    let mut y = LIST_TOP;
    let mut prev: Option<&str> = None;
    for e in data.entries.iter().take(PER_PAGE) {
        // Consecutive passages of one chapter share one heading.
        let head = prev != Some(e.chapter.as_str());
        prev = Some(e.chapter.as_str());
        let l = layout(fonts, e, head);
        if y + l.h > LIST_END {
            break;
        }
        draw_entry(fonts, &mut c, &mut hits, e, &l, y);
        y += l.h;
    }
    let pages = data.pages;
    let back = if pages > 1 {
        "Page"
    } else {
        "Back to the page"
    };
    let mut items = vec![
        StripItem::Tool {
            icon: Icon::ChevronLeft,
            label: back.into(),
            action: Some(Action::BackToPage),
        },
        StripItem::Tool {
            icon: Icon::Home,
            label: "Home".into(),
            action: Some(Action::Home),
        },
        StripItem::Tool {
            icon: Icon::List,
            label: "Contents".into(),
            action: Some(Action::Contents),
        },
    ];
    if pages > 1 {
        items.push(StripItem::Tool {
            icon: Icon::ChevronLeft,
            label: "Previous".into(),
            action: (data.page > 0).then_some(Action::PrevPage),
        });
        items.push(StripItem::Label(format!("{} of {}", data.page + 1, pages)));
        items.push(StripItem::Tool {
            icon: Icon::ChevronRight,
            label: "Next".into(),
            action: (data.page + 1 < pages).then_some(Action::NextPage),
        });
    }
    hits.extend(bottom_strip(fonts, &mut c, &items));
    (c, hits)
}

/// Splits the book's passages into pages: at most [`PER_PAGE`], and never
/// more than fit, so no passage is left out. Returns `(start, end)` pairs.
pub fn paginate(fonts: &mut Fonts, entries: &[NoteEntry]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut y = LIST_TOP;
    for (i, e) in entries.iter().enumerate() {
        let head = |i: usize, start: usize| i == start || entries[i - 1].chapter != e.chapter;
        let mut h = layout(fonts, e, head(i, start)).h;
        if i > start && (i - start >= PER_PAGE || y + h > LIST_END) {
            out.push((start, i));
            start = i;
            y = LIST_TOP;
            h = layout(fonts, e, true).h;
        }
        y += h;
    }
    if start < entries.len() {
        out.push((start, entries.len()));
    }
    out
}

/// How one entry is set: its quote lines, its note and its height.
struct Layout {
    head: bool,
    top: f32,
    quote: Vec<String>,
    note: String,
    page: String,
    h: f32,
}

/// Wrap an entry and work out its height. A block with a heading is taller;
/// a continuation starts right under the previous passage. The touch area is
/// the whole block, at least 100 px high.
fn layout(fonts: &mut Fonts, e: &NoteEntry, head: bool) -> Layout {
    let top = if head { 77.0 } else { 26.0 };
    let page = e.page.map(|p| format!("page {p}")).unwrap_or_default();
    let pw = fonts.measure_text(Face::Serif, 29.0, &page);
    let quote = lines(
        fonts,
        Face::SerifItalic,
        35.0,
        &e.quote,
        WIDTH - pw - 40.0,
        3,
    );
    let note = if e.note.is_empty() {
        String::new()
    } else {
        fit_line(fonts, Face::Sans, 28.0, &e.note, WIDTH)
    };
    let mut bottom = top + quote.len().max(1) as f32 * 52.0;
    if !note.is_empty() {
        bottom += 48.0;
    }
    Layout {
        head,
        top,
        quote,
        note,
        page,
        h: (bottom + 24.0).max(100.0),
    }
}

/// Draw one entry with its rule at `y0` (if it opens a chapter) and record
/// its touch area.
fn draw_entry(
    fonts: &mut Fonts,
    c: &mut Canvas,
    hits: &mut Vec<Hit>,
    e: &NoteEntry,
    l: &Layout,
    y0: f32,
) {
    if l.head {
        draw::rect_fill(c, LEFT, y0, WIDTH, 3.0, INK);
        let chapter = fit_line(fonts, Face::SerifBold, 32.0, &e.chapter, WIDTH);
        text(
            fonts,
            c,
            Face::SerifBold,
            32.0,
            LEFT,
            y0 + 18.0,
            50.0,
            &chapter,
            INK,
        );
    }
    let quote_top = y0 + l.top;
    for (i, q) in l.quote.iter().enumerate() {
        text(
            fonts,
            c,
            Face::SerifItalic,
            35.0,
            LEFT,
            quote_top + i as f32 * 52.0,
            52.0,
            q,
            INK,
        );
    }
    text_right(
        fonts,
        c,
        Face::Serif,
        29.0,
        LEFT + WIDTH,
        quote_top + 26.0 - 21.0,
        42.0,
        &l.page,
        INK,
    );
    if !l.note.is_empty() {
        let note_y = quote_top + l.quote.len().max(1) as f32 * 52.0 + 20.0;
        text_mid(fonts, c, Face::Sans, 28.0, LEFT, note_y, &l.note, INK);
    }
    hits.push(hit(
        LEFT as i32,
        y0 as i32,
        WIDTH as i32,
        l.h as i32,
        e.target.clone(),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::assert_hits;

    fn entry_n(i: usize, note: &str) -> NoteEntry {
        NoteEntry {
            chapter: format!("Chapter {i} — Down the Rabbit-Hole"),
            quote: "“and what is the use of a book,” thought Alice “without pictures or conversations?” and more words".repeat(2),
            note: note.into(),
            page: Some(i as u32),
            target: Action::GoTo { spine: 1, block: 2, ch: i },
        }
    }

    #[test]
    fn six_entries_fit_and_have_valid_touches() {
        let entries: Vec<NoteEntry> = (0..6)
            .map(|i| entry_n(i, "No answer is ever given."))
            .collect();
        let data = NotesData {
            title: "Alice’s Adventures in Wonderland".into(),
            total: 6,
            entries,
            page: 0,
            pages: 2,
        };
        let (_, hits) = draw(&mut Fonts::new(), &data);
        assert_hits(&hits);
        let rows = hits
            .iter()
            .filter(|h| matches!(h.action, Action::GoTo { .. }))
            .count();
        assert!((1..=6).contains(&rows));
        assert!(hits.iter().any(|h| h.action == Action::NextPage));
    }

    #[test]
    fn paging_leaves_no_passage_out() {
        let mut f = Fonts::new();
        let entries: Vec<NoteEntry> = (0..20).map(|i| entry_n(i, "A note.")).collect();
        let pages = paginate(&mut f, &entries);
        let mut at = 0;
        for (p, &(a, b)) in pages.iter().enumerate() {
            assert_eq!(a, at);
            at = b;
            let data = NotesData {
                title: "T".into(),
                total: 20,
                entries: entries[a..b].to_vec(),
                page: p,
                pages: pages.len(),
            };
            let (_, hits) = draw(&mut f, &data);
            let rows = hits
                .iter()
                .filter(|h| matches!(h.action, Action::GoTo { .. }))
                .count();
            assert_eq!(rows, b - a, "every passage of the page is drawn");
        }
        assert_eq!(at, 20);
    }

    #[test]
    fn none_state_shows_help_and_no_rows() {
        let data = NotesData {
            title: "Book".into(),
            total: 0,
            entries: vec![],
            page: 0,
            pages: 0,
        };
        let (_, hits) = draw(&mut Fonts::new(), &data);
        assert_hits(&hits);
        assert!(hits
            .iter()
            .all(|h| !matches!(h.action, Action::GoTo { .. })));
        assert!(hits.iter().any(|h| h.action == Action::Contents));
    }

    #[test]
    fn hindi_and_long_text_do_not_panic() {
        let mut e = entry_n(0, &"टिप्पणी ".repeat(200));
        e.quote = "क".repeat(3000);
        e.chapter = String::new();
        let data = NotesData {
            title: "गोदान".into(),
            total: 1,
            entries: vec![e],
            page: 0,
            pages: 1,
        };
        let (_, hits) = draw(&mut Fonts::new(), &data);
        assert_hits(&hits);
    }
}

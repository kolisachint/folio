//! All books (SPEC "All books"): title, sort words, eleven rows a page and
//! the bottom strip with paging.
//!
//! The app sorts and pages the rows. `rows` holds only the rows on this
//! page, at most [`ROWS_PER_PAGE`]; extra rows are not drawn.

use folio_layout::{Canvas, Face, Fonts};

use super::{
    bottom_strip, fit_line, fit_title, hit, measure, new_page, text, text_mid, Action, Hit, Icon,
    StripItem, INK, MARK, PAPER, RULE, SECOND,
};
use crate::draw;

pub const ROWS_PER_PAGE: usize = 11;

/// The chosen sort order (the app does the sorting).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Recent,
    Title,
    Author,
}

/// One row. `index` is the library index; `status` is drawn at the right
/// as given ("71%", "New", "page 1 of 3").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookRow {
    pub index: usize,
    pub title: String,
    pub author: String,
    pub status: String,
    /// A shelf (folder) and how many books are under it: `index` is its
    /// place in the app's list of shelves, `author` the shelves inside.
    pub shelf: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BooksData {
    /// "All books", or the open shelf: "Hindi, Stories".
    pub title: String,
    /// A shelf is open: the strip has Back.
    pub in_shelf: bool,
    pub sort: Sort,
    pub rows: Vec<BookRow>,
    /// Zero-based page and the page count. Paging shows only when `pages > 1`.
    pub page: usize,
    pub pages: usize,
}

const ROW_TOP: f32 = 199.0;
const ROW_H: f32 = 136.0;
const LEFT: f32 = 112.0;
const WIDTH: f32 = 1180.0;
/// Width kept for "25 books", and of a shelf's drawing.
const COUNT_W: f32 = 130.0;
const SPINES_W: f32 = 350.0;
/// Most books drawn on a shelf.
const MAX_SPINES: usize = 32;

/// A shelf's drawing, 350x92: a board and one spine for each book. Only
/// the count decides it, so a shelf always looks the same.
fn spines(c: &mut Canvas, x: f32, y: f32, books: usize) {
    const WIDTHS: [f32; 7] = [9.0, 12.0, 8.0, 10.0, 14.0, 8.0, 11.0];
    const HEIGHTS: [f32; 11] = [
        62.0, 54.0, 70.0, 58.0, 66.0, 50.0, 74.0, 60.0, 68.0, 56.0, 64.0,
    ];
    let n = books.min(MAX_SPINES);
    let total: f32 = (0..n).map(|i| WIDTHS[i % 7]).sum();
    let mut at = x + SPINES_W - 6.0 - total;
    for i in 0..n {
        let (w, h) = (WIDTHS[i % 7], HEIGHTS[i % 11]);
        let fill = if i % 5 == 3 {
            SECOND
        } else if i % 7 == 5 {
            MARK
        } else {
            PAPER
        };
        // Neighbours share an outline.
        draw::rect_fill(c, at - 1.0, y + 83.0 - h, w + 2.0, h + 2.0, INK);
        draw::rect_fill(c, at + 1.0, y + 85.0 - h, w - 2.0, h - 2.0, fill);
        at += w;
    }
    draw::rect_fill(c, x, y + 84.0, SPINES_W, 4.0, INK);
}

pub fn draw(fonts: &mut Fonts, data: &BooksData) -> (Canvas, Vec<Hit>) {
    let mut c = new_page();
    let mut hits = Vec::new();
    sort_words(fonts, &mut c, &mut hits, data.sort);
    let words = hits.iter().map(|h| h.rect.x).min().unwrap_or(1292);
    let room = words as f32 - LEFT - 24.0;
    let title = fit_title(fonts, Face::SerifBold, 60.0, &data.title, room);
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
    draw::rect_fill(&mut c, LEFT, 196.0, WIDTH, 3.0, INK);
    for (i, row) in data.rows.iter().take(ROWS_PER_PAGE).enumerate() {
        row_at(fonts, &mut c, &mut hits, row, ROW_TOP + ROW_H * i as f32);
    }
    // Home far left, then Back, then tools, then the pager at the right.
    let mut items = vec![StripItem::tool(Icon::Home, "Home", Some(Action::Home))];
    if data.in_shelf {
        items.push(StripItem::tool(Icon::Back, "Back", Some(Action::ShelfUp)));
    }
    items.push(StripItem::tool(Icon::Plus, "Add books", Some(Action::AddBooks)).with_short("Add"));
    if data.pages > 1 {
        items.push(
            StripItem::tool(
                Icon::ChevronLeft,
                "Previous",
                (data.page > 0).then_some(Action::PrevPage),
            )
            .with_short("Prev"),
        );
        items.push(StripItem::Label(format!(
            "{} of {}",
            data.page + 1,
            data.pages
        )));
        items.push(
            StripItem::tool(
                Icon::ChevronRight,
                "Next",
                (data.page + 1 < data.pages).then_some(Action::NextPage),
            )
            .with_icon_after(),
        );
    }
    hits.extend(bottom_strip(fonts, &mut c, &items));
    (c, hits)
}

/// The three sort words, right-aligned at 1292, each a touch area at
/// least 110 px wide. The chosen one is bold with a 5 px rule under it.
fn sort_words(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, sort: Sort) {
    let words = [
        ("Author", Sort::Author, Action::SortAuthor),
        ("Title", Sort::Title, Action::SortTitle),
        ("Recent", Sort::Recent, Action::SortRecent),
    ];
    let mut cursor = 1292.0;
    for (label, which, action) in words {
        let chosen = which == sort;
        let face = if chosen { Face::SansBold } else { Face::Sans };
        let tw = measure(fonts, face, 29.0, label);
        let w = (tw + 24.0).max(110.0);
        let x = cursor - w;
        hits.push(hit(x as i32, 66, w as i32, 100, action));
        let tx = x + (w - tw) / 2.0;
        text_mid(fonts, c, face, 29.0, tx, 116.0, label, INK);
        if chosen {
            draw::rect_fill(c, tx, 134.0, tw, 5.0, INK);
        }
        cursor = x - 16.0;
    }
}

fn row_at(fonts: &mut Fonts, c: &mut Canvas, hits: &mut Vec<Hit>, row: &BookRow, top: f32) {
    let (status, face) = match row.shelf {
        Some(1) => ("1 book".to_string(), Face::SerifBold),
        Some(n) => (format!("{n} books"), Face::SerifBold),
        None => (row.status.clone(), Face::Serif),
    };
    let status_w = measure(fonts, Face::Serif, 29.0, &status);
    // A shelf's drawing stands left of its count.
    let room = match row.shelf {
        Some(_) => WIDTH - COUNT_W - 40.0 - SPINES_W - 40.0,
        None => (WIDTH - status_w - 40.0).max(80.0),
    };
    if let Some(n) = row.shelf {
        let x = LEFT + WIDTH - COUNT_W - 40.0 - SPINES_W;
        spines(c, x, top + 21.0, n);
    }
    let title = fit_title(fonts, face, 40.0, &row.title, room);
    text(fonts, c, face, 40.0, LEFT, top + 16.0, 58.0, &title, INK);
    if !row.author.is_empty() {
        let author = fit_line(fonts, Face::SerifItalic, 29.0, &row.author, room);
        text(
            fonts,
            c,
            Face::SerifItalic,
            29.0,
            LEFT,
            top + 74.0,
            44.0,
            &author,
            SECOND,
        );
    }
    if !status.is_empty() {
        text_mid(
            fonts,
            c,
            Face::Serif,
            29.0,
            1292.0 - status_w,
            top + 68.0,
            &status,
            INK,
        );
    }
    draw::rect_fill(c, LEFT, top + ROW_H - 2.0, WIDTH, 2.0, RULE);
    hits.push(hit(
        LEFT as i32,
        top as i32,
        WIDTH as i32,
        ROW_H as i32,
        if row.shelf.is_some() {
            Action::OpenShelf(row.index)
        } else {
            Action::OpenBook(row.index)
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::assert_hits;

    fn row(i: usize, title: &str) -> BookRow {
        BookRow {
            index: i,
            title: title.into(),
            author: "Herman Melville".into(),
            status: "38%".into(),
            shelf: None,
        }
    }

    #[test]
    fn full_page_rows_and_paging_hits() {
        let rows: Vec<BookRow> = (0..11)
            .map(|i| {
                row(
                    i,
                    "The Life and Strange Surprizing Adventures of Robinson Crusoe",
                )
            })
            .collect();
        let data = BooksData {
            title: "All books".into(),
            in_shelf: false,
            sort: Sort::Title,
            rows,
            page: 1,
            pages: 3,
        };
        let (_, hits) = draw(&mut Fonts::new(), &data);
        assert_hits(&hits);
        let row_hits = hits
            .iter()
            .filter(|h| matches!(h.action, Action::OpenBook(_)))
            .count();
        assert_eq!(row_hits, 11);
        assert!(hits.iter().any(|h| h.action == Action::PrevPage));
        assert!(hits.iter().any(|h| h.action == Action::NextPage));
    }

    #[test]
    fn first_and_last_page_hide_one_arrow_each() {
        let mut f = Fonts::new();
        let first = BooksData {
            title: "All books".into(),
            in_shelf: false,
            sort: Sort::Recent,
            rows: vec![row(0, "A")],
            page: 0,
            pages: 2,
        };
        let (_, h) = draw(&mut f, &first);
        assert!(!h.iter().any(|x| x.action == Action::PrevPage));
        assert!(h.iter().any(|x| x.action == Action::NextPage));
        let last = BooksData { page: 1, ..first };
        let (_, h) = draw(&mut f, &last);
        assert!(h.iter().any(|x| x.action == Action::PrevPage));
        assert!(!h.iter().any(|x| x.action == Action::NextPage));
    }

    #[test]
    fn a_shelf_is_drawn_by_its_count_alone() {
        let mut f = Fonts::new();
        let page = |f: &mut Fonts, n| {
            let shelf = |title: &str| BookRow {
                shelf: Some(n),
                status: String::new(),
                author: "गोष्टी, Picture Books, Stories ".repeat(9),
                ..row(0, title)
            };
            let data = BooksData {
                title: "मराठी, गोष्टी".into(),
                in_shelf: true,
                sort: Sort::Recent,
                rows: vec![
                    shelf("मराठी"),
                    shelf("English and a very long name indeed ok"),
                ],
                page: 0,
                pages: 1,
            };
            let (c, hits) = draw(f, &data);
            assert_hits(&hits);
            assert!(hits.iter().any(|h| h.action == Action::OpenShelf(0)));
            assert!(hits.iter().any(|h| h.action == Action::AddBooks));
            let part = |top: usize| -> Vec<u8> {
                (top..top + 130)
                    .flat_map(|y| c.pixels[y * 1404 + 772..y * 1404 + 1292].to_vec())
                    .collect()
            };
            let (a, b) = (part(199), part(335));
            assert!(a == b, "the name does not matter");
            a
        };
        let (none, two, many, more) = (
            page(&mut f, 0),
            page(&mut f, 2),
            page(&mut f, 32),
            page(&mut f, 500),
        );
        assert!(none != two && two != many);
        let ink = |v: &[u8]| v.iter().filter(|&&p| p < 128).count();
        assert!(ink(&none) < ink(&two) && ink(&two) < ink(&many));
        // 32 spines at most; only the count's text differs.
        let left =
            |v: &[u8]| -> Vec<u8> { v.chunks(520).flat_map(|r| r[..350].to_vec()).collect() };
        assert!(left(&many) == left(&more));
    }

    #[test]
    fn open_shelf_strip_is_home_then_back_then_tools() {
        let data = BooksData {
            title: "Hindi, मराठी".into(),
            in_shelf: true,
            sort: Sort::Recent,
            rows: vec![BookRow {
                index: 0,
                title: "Stories".into(),
                author: String::new(),
                status: String::new(),
                shelf: Some(3),
            }],
            page: 0,
            pages: 2,
        };
        let (_, hits) = draw(&mut Fonts::new(), &data);
        assert_hits(&hits);
        let at = |a: &Action| {
            hits.iter()
                .find(|h| &h.action == a)
                .unwrap_or_else(|| panic!("{a:?} missing"))
                .rect
                .x
        };
        assert!(at(&Action::Home) < at(&Action::ShelfUp));
        assert!(at(&Action::ShelfUp) < at(&Action::AddBooks));
        assert!(at(&Action::AddBooks) < at(&Action::NextPage));
        // The shelf row itself opens the shelf.
        assert!(hits.iter().any(|h| h.action == Action::OpenShelf(0)));
    }

    #[test]
    fn empty_list_and_odd_text_do_not_panic() {
        let mut f = Fonts::new();
        let data = BooksData {
            title: "All books".into(),
            in_shelf: false,
            sort: Sort::Author,
            rows: vec![],
            page: 0,
            pages: 0,
        };
        let (_, h) = draw(&mut f, &data);
        assert_hits(&h);
        let odd = BooksData {
            title: "All books".into(),
            in_shelf: false,
            sort: Sort::Recent,
            rows: vec![BookRow {
                index: 9,
                title: "x".repeat(900),
                author: String::new(),
                status: String::new(),
                shelf: None,
            }],
            page: 0,
            pages: 1,
        };
        let (_, h) = draw(&mut f, &odd);
        assert_hits(&h);
    }
}

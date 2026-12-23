//! All books (SPEC "All books"): title, sort words, eleven rows a page and
//! the bottom strip with paging.
//!
//! The app sorts and pages the rows. `rows` holds only the rows on this
//! page, at most [`ROWS_PER_PAGE`]; extra rows are not drawn.

use folio_layout::{Canvas, Face, Fonts};

use super::{
    bottom_strip, fit_line, fit_title, hit, icon, measure, new_page, text, text_mid, Action, Hit,
    Icon, StripItem, INK, RULE, SECOND,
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
    /// A shelf (folder): `index` is its place in the app's list of
    /// shelves, `author` the count, and a chevron stands for `status`.
    pub shelf: bool,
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
    let mut items = vec![StripItem::Tool {
        icon: Icon::Home,
        label: "Home".into(),
        action: Some(Action::Home),
    }];
    if data.in_shelf {
        items.push(StripItem::Tool {
            icon: Icon::ChevronLeft,
            label: "Back".into(),
            action: Some(Action::ShelfUp),
        });
    }
    if data.pages > 1 {
        items.push(StripItem::Tool {
            icon: Icon::ChevronLeft,
            label: "Previous".into(),
            action: (data.page > 0).then_some(Action::PrevPage),
        });
        items.push(StripItem::Label(format!(
            "{} of {}",
            data.page + 1,
            data.pages
        )));
        items.push(StripItem::Tool {
            icon: Icon::ChevronRight,
            label: "Next".into(),
            action: (data.page + 1 < data.pages).then_some(Action::NextPage),
        });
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
    let status_w = measure(fonts, Face::Serif, 29.0, &row.status);
    let title_w = (WIDTH - status_w - 40.0).max(80.0);
    let title = fit_title(fonts, Face::Serif, 40.0, &row.title, title_w);
    text(
        fonts,
        c,
        Face::Serif,
        40.0,
        LEFT,
        top + 20.0,
        58.0,
        &title,
        INK,
    );
    if !row.author.is_empty() {
        let author = fit_line(fonts, Face::SerifItalic, 29.0, &row.author, WIDTH);
        text(
            fonts,
            c,
            if row.shelf {
                Face::Serif
            } else {
                Face::SerifItalic
            },
            29.0,
            LEFT,
            top + 78.0,
            44.0,
            &author,
            SECOND,
        );
    }
    if !row.status.is_empty() {
        text_mid(
            fonts,
            c,
            Face::Serif,
            29.0,
            1292.0 - status_w,
            top + 68.0,
            &row.status,
            INK,
        );
    }
    if row.shelf {
        icon(c, Icon::ChevronRight, 1252.0, top + 48.0, 40.0);
    }
    draw::rect_fill(c, LEFT, top + ROW_H - 2.0, WIDTH, 2.0, RULE);
    hits.push(hit(
        LEFT as i32,
        top as i32,
        WIDTH as i32,
        ROW_H as i32,
        if row.shelf {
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
            shelf: false,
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
                shelf: false,
            }],
            page: 0,
            pages: 1,
        };
        let (_, h) = draw(&mut f, &odd);
        assert_hits(&h);
    }
}

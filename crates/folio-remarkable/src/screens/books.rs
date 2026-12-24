//! All books: shelves as boards, books as covers, five in a row. Also the
//! sheets about one book: the held book, Move, Remove, Clear writing, and
//! a file that cannot be opened.

use folio_layout::{Canvas, Face, Fonts};

use super::covers::{cover, BookFace};
use super::{bottom_bar, Act as All, Drawn, Hits, Rect, Screen};
use crate::kit::text::{self, cut, lines, one, text, text_right, title_lines};
use crate::kit::{self, bars, pager, seg, sheet, Button, Icon, H, INK, SECOND, W};
use crate::state::Sort;

/// What only this area does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Sort(Sort),
    /// Opens a shelf by its path; "" is All books.
    Shelf(String),
    /// Page of the list, back or on.
    Turn(i32),
    /// The sheet of a held book, by its path.
    Hold(String),
    AskMove(String),
    MoveTo {
        rel: String,
        shelf: String,
    },
    AskRemove(String),
    Remove(String),
    AskClear(String),
    Clear(String),
    /// Opens the book's Export.
    Export(String),
}

const LEFT: i32 = 80;
const WIDE: i32 = 1244;
pub const COLUMNS: usize = 5;
const COVER: (i32, i32) = (212, 297);
const GAP: i32 = (WIDE - 5 * COVER.0) / 4;
const TILE: i32 = 430;
const SHELF_H: i32 = 132;

/// Books on the first page under `shelves` boards, and on each page after.
pub fn per_page(shelves: usize) -> (usize, usize) {
    let rows = (1432 - shelves as i32 * SHELF_H).max(0) / (TILE + 22);
    (rows.max(1) as usize * COLUMNS, 3 * COLUMNS)
}

/// Pages the list has.
pub fn pages(shelves: usize, books: usize) -> usize {
    let (first, rest) = per_page(shelves);
    1 + books.saturating_sub(first).div_ceil(rest)
}

/// The books of one page, as a range.
pub fn range(shelves: usize, books: usize, page: usize) -> std::ops::Range<usize> {
    let (first, rest) = per_page(shelves);
    let (a, b) = match page {
        0 => (0, first),
        p => (first + (p - 1) * rest, first + p * rest),
    };
    a.min(books)..b.min(books)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub path: String,
    pub name: String,
    /// "Classics, Stories": the shelves on it.
    pub inside: String,
    pub count: usize,
    /// The books standing on it, for their spines.
    pub books: Vec<BookFace>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub book: BookFace,
    /// "New", "41%", "Finished".
    pub state: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BooksData {
    /// Path of the open shelf; "" for All books.
    pub shelf: String,
    pub sort: Sort,
    /// Boards; only on the first page.
    pub boards: Vec<Board>,
    pub tiles: Vec<Tile>,
    pub page: usize,
    pub pages: usize,
}

pub fn draw(f: &mut Fonts, d: &BooksData) -> Drawn {
    let mut c = kit::page();
    let c = &mut c;
    let mut hits = Hits::new();
    let mut x = LEFT;
    if let Some((up, _)) = d
        .shelf
        .rsplit_once('/')
        .or(Some(("", "")))
        .filter(|_| !d.shelf.is_empty())
    {
        let label = up.rsplit('/').next().filter(|s| !s.is_empty());
        let back = Button::new(label.unwrap_or("All books"))
            .icon(Icon::Left)
            .pad(24.0);
        let r = back.draw(f, c, x, 44);
        hits.add(r, All::Books(Act::Shelf(up.to_string())));
        x = r.right() + 26;
    }
    let (title, px) = match d.shelf.rsplit('/').next() {
        Some(s) if !s.is_empty() => (s, 52.0),
        _ => ("All books", 68.0),
    };
    let w = (if d.shelf.is_empty() { 720 } else { 880 } - x) as f32;
    one(
        f,
        c,
        Face::SerifBold,
        px,
        x as f32,
        46.0,
        100.0,
        w,
        title,
        INK,
    );

    if !d.tiles.is_empty() || !d.boards.is_empty() {
        let sorts = [
            ("Recent", Sort::Recent),
            ("Title", Sort::Title),
            ("Author", Sort::Author),
        ];
        let labels = sorts.map(|(s, _)| (s, Face::Sans));
        // Its width is known only after drawing, so it is measured first.
        let mut probe = Canvas::new(1, 1);
        let v = seg(f, &mut probe, 0, 0, &labels, None, false);
        let x = W - LEFT - v[2].right() - 4;
        let on = sorts.iter().position(|s| s.1 == d.sort);
        for (r, (_, s)) in seg(f, c, x, 42, &labels, on, false).into_iter().zip(sorts) {
            hits.add(r, All::Books(Act::Sort(s)));
        }
    }
    let mut y = 172;
    for b in &d.boards {
        board(f, c, y, b);
        hits.add(
            Rect::new(LEFT, y, WIDE, SHELF_H),
            All::Books(Act::Shelf(b.path.clone())),
        );
        y += SHELF_H;
    }
    y += if d.boards.is_empty() { 8 } else { 30 };
    for (i, t) in d.tiles.iter().enumerate() {
        let (col, row) = ((i % COLUMNS) as i32, (i / COLUMNS) as i32);
        let r = Rect::new(
            LEFT + col * (COVER.0 + GAP),
            y + row * (TILE + 22),
            COVER.0,
            TILE,
        );
        tile(f, c, r, t);
        hits.book(r, All::Open(t.book.rel.clone()), &t.book.rel);
    }
    if d.tiles.is_empty() && d.boards.is_empty() {
        let s = format!(
            "{} Send some from your phone and they will stand here.",
            if d.shelf.is_empty() {
                "No books yet."
            } else {
                "This shelf is empty."
            }
        );
        let n = text::block(
            f,
            c,
            Face::Serif,
            40.0,
            80.0,
            y as f32 + 60.0,
            60.0,
            900.0,
            4,
            &s,
            INK,
        );
        let add = Button::new("Add books").icon(Icon::Plus).main();
        let at = y + 100 + n as i32 * 60;
        hits.add(add.draw(f, c, LEFT, at), All::Go(Screen::Add));
    }
    if d.pages > 1 {
        // Previous and Next stand together in the middle.
        let (p, n) = pager(f, c, 306, 1098, H - 148 - 104, d.page, d.pages);
        hits.opt(p, All::Books(Act::Turn(-1)));
        hits.opt(n, All::Books(Act::Turn(1)));
    }
    bottom_bar(f, c, &mut hits, Some(Screen::Books));
    Drawn {
        canvas: std::mem::replace(c, Canvas::new(1, 1)),
        hits,
    }
}

fn board(f: &mut Fonts, c: &mut Canvas, y: i32, b: &Board) {
    let base = y + SHELF_H - 9;
    kit::block(c, Rect::new(LEFT, base, WIDE, 9), INK);
    let x = LEFT as f32 + 4.0;
    let two = !b.inside.is_empty();
    let top = (base - 5 - if two { 98 } else { 58 }) as f32;
    one(
        f,
        c,
        Face::SerifBold,
        44.0,
        x,
        top,
        58.0,
        420.0,
        &b.name,
        INK,
    );
    if two {
        one(
            f,
            c,
            Face::SerifItalic,
            28.0,
            x,
            top + 58.0,
            40.0,
            420.0,
            &b.inside,
            SECOND,
        );
    }
    standing(c, LEFT + 450, base, 640, &b.books);
    let s = format!(
        "{} {}",
        b.count,
        if b.count == 1 { "book" } else { "books" }
    );
    text_right(
        f,
        c,
        Face::Sans,
        28.0,
        (LEFT + WIDE - 4) as f32,
        base as f32 - 49.0,
        40.0,
        &s,
        INK,
    );
}

/// CALL SITE for the art: spines of books standing on a board, bottoms at
/// `base`, at most `w` wide and 100 high.
fn standing(c: &mut Canvas, x: i32, base: i32, w: i32, books: &[BookFace]) {
    let mut pen = x;
    for b in books {
        let k = super::covers::seed(&b.title);
        let (bw, bh) = (24 + (k % 5) as i32 * 6, 72 + (k / 7 % 5) as i32 * 7);
        if pen + bw > x + w {
            break;
        }
        let r = Rect::new(pen, base - bh, bw, bh);
        kit::block(
            c,
            r,
            if k.is_multiple_of(3) {
                kit::MARK
            } else {
                kit::PAPER
            },
        );
        kit::shapes::outline(c, r, 4, INK);
        pen += bw - 4;
    }
}

fn tile(f: &mut Fonts, c: &mut Canvas, r: Rect, t: &Tile) {
    cover(f, c, Rect::new(r.x, r.y, COVER.0, COVER.1), &t.book);
    let deva = folio_layout::fonts::has_devanagari(&t.book.title);
    let lh = if deva { 38.0 } else { 34.0 };
    let (x, mut y) = (r.x as f32, (r.y + COVER.1) as f32 + 12.0);
    for l in title_lines(f, Face::SansBold, 26.0, &t.book.title, COVER.0 as f32, 2) {
        text(f, c, Face::SansBold, 26.0, x, y, lh, &l, INK);
        y += lh;
    }
    text(f, c, Face::Sans, 26.0, x, y, 38.0, &t.state, SECOND);
}

// ------------------------------------------------------------- sheets

/// The sheet of a held book.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldData {
    pub book: BookFace,
    /// "Hindi, Stories"; empty for no shelf.
    pub shelf: String,
    /// "2 bookmarks · 1 highlight · 41% read", or the pages of a
    /// worksheet with writing.
    pub facts: String,
    /// A PDF with writing: Clear writing and Export.
    pub written: bool,
}

pub fn held(f: &mut Fonts, c: &mut Canvas, d: &HeldData) -> Hits {
    let mut hits = Hits::new();
    let top = sheet(c, 8 + 44 + 300 + 30 + bars::BAR_H);
    let rel = &d.book.rel;
    cover(f, c, Rect::new(80, top + 44, 214, 300), &d.book);
    let deva = folio_layout::fonts::has_devanagari(&d.book.title);
    let lh = if deva { 72.0 } else { 62.0 };
    let (x, mut y, w) = (338.0, top as f32 + 44.0, 838.0);
    y += lh
        * text::block(
            f,
            c,
            Face::SerifBold,
            52.0,
            x,
            y,
            lh,
            w,
            2,
            &d.book.title,
            INK,
        ) as f32;
    one(
        f,
        c,
        Face::SerifItalic,
        34.0,
        x,
        y,
        52.0,
        w,
        &d.book.author,
        INK,
    );
    let shelf = match d.shelf.as_str() {
        "" => "On no shelf".to_string(),
        s => format!("On shelf {s}"),
    };
    one(f, c, Face::Sans, 28.0, x, y + 60.0, 44.0, w, &shelf, SECOND);
    one(
        f,
        c,
        Face::Sans,
        28.0,
        x,
        y + 104.0,
        44.0,
        w,
        &d.facts,
        SECOND,
    );
    hits.add(
        Button::sign(Icon::Close).draw_right(f, c, W - 80, top + 44),
        All::Shut,
    );

    let mut items = vec![(Icon::Page, "Open", All::Open(rel.clone()))];
    if d.written {
        items.push((
            Icon::Eraser,
            "Clear writing",
            All::Books(Act::AskClear(rel.clone())),
        ));
        items.push((Icon::Export, "Export", All::Books(Act::Export(rel.clone()))));
    } else {
        items.push((Icon::Again, "Start again", All::Restart(rel.clone())));
    }
    items.push((
        Icon::Move,
        "Move to shelf",
        All::Books(Act::AskMove(rel.clone())),
    ));
    items.push((Icon::Bin, "Remove", All::Books(Act::AskRemove(rel.clone()))));
    let labels: Vec<(Icon, &str)> = items.iter().map(|(i, s, _)| (*i, *s)).collect();
    let cells = bars::cells(f, c, H - bars::BAR_H, &labels, None, true);
    for (r, (_, _, act)) in cells.into_iter().zip(items) {
        hits.add(r, act);
    }
    hits
}

/// "Move to…": "No shelf" and every shelf, the present one black.
/// `shelves` are paths, "" first.
pub fn move_to(f: &mut Fonts, c: &mut Canvas, rel: &str, now: &str, shelves: &[String]) -> Hits {
    let mut hits = Hits::new();
    // More rows than fit are left out; the owner has a handful.
    let shown = &shelves[..shelves.len().min(24)];
    let rows = shown.len().div_ceil(2) as i32;
    let top = sheet(c, 8 + 40 + 86 + rows * 124 - 20 + 50);
    text(
        f,
        c,
        Face::SerifBold,
        46.0,
        80.0,
        top as f32 + 40.0,
        66.0,
        "Move to…",
        INK,
    );
    for (i, p) in shown.iter().enumerate() {
        let i = i as i32;
        let name = if p.is_empty() {
            "No shelf".to_string()
        } else {
            p.replace('/', ", ")
        };
        let name = cut(f, Face::SansBold, 32.0, &name, 480.0);
        let b = Button::new(&name)
            .icon(Icon::Books)
            .wide(608)
            .left()
            .on(p == now);
        let r = b.draw(f, c, 80 + (i % 2) * 636, top + 126 + (i / 2) * 124);
        let (rel, shelf) = (rel.to_string(), p.clone());
        hits.add(r, All::Books(Act::MoveTo { rel, shelf }));
    }
    hits
}

/// A question or a message: a title, some lines, and up to two buttons,
/// `no` (black) at the right.
pub struct Ask<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub yes: Option<(Icon, &'a str, All)>,
    pub no: &'a str,
}

pub fn ask(f: &mut Fonts, c: &mut Canvas, d: &Ask) -> Hits {
    let mut hits = Hits::new();
    let title = lines(f, Face::SerifBold, 50.0, d.title, 1196.0, 3);
    let body = lines(f, Face::Serif, 36.0, d.body, 1196.0, 6);
    let (a, b) = (title.len() as i32 * 68, body.len() as i32 * 54);
    let top = sheet(c, 8 + 50 + a + 16 + b + 40 + 104 + 50);
    let mut y = top as f32 + 50.0;
    for l in &title {
        text(f, c, Face::SerifBold, 50.0, 104.0, y, 68.0, l, INK);
        y += 68.0;
    }
    y += 16.0;
    for l in &body {
        text(f, c, Face::Serif, 36.0, 104.0, y, 54.0, l, INK);
        y += 54.0;
    }
    let y = y as i32 + 40;
    if let Some((kind, label, act)) = &d.yes {
        hits.add(
            Button::new(label).icon(*kind).draw(f, c, 104, y),
            act.clone(),
        );
    }
    hits.add(
        Button::new(d.no).main().draw_right(f, c, 1300, y),
        All::Shut,
    );
    hits
}

pub fn ask_remove(f: &mut Fonts, c: &mut Canvas, rel: &str, title: &str) -> Hits {
    ask(
        f,
        c,
        &Ask {
            title: &format!("Remove “{title}” from the tablet?"),
            body: "The file goes. Your bookmarks, highlights and writing stay, and come back if you send it again.",
            yes: Some((Icon::Bin, "Remove", All::Books(Act::Remove(rel.into())))),
            no: "Keep it",
        },
    )
}

pub fn ask_clear(f: &mut Fonts, c: &mut Canvas, rel: &str, title: &str) -> Hits {
    ask(
        f,
        c,
        &Ask {
            title: &format!("Clear all writing in “{title}”?"),
            body: "The answers and the added pages go. The worksheet is empty again, ready for another try.",
            yes: Some((Icon::Eraser, "Clear writing", All::Books(Act::Clear(rel.into())))),
            no: "Keep it",
        },
    )
}

/// A book that does not open.
pub fn trouble(f: &mut Fonts, c: &mut Canvas, title: &str, body: &str) -> Hits {
    ask(
        f,
        c,
        &Ask {
            title,
            body,
            yes: None,
            no: "OK",
        },
    )
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    fn tile(i: usize) -> Tile {
        Tile {
            book: BookFace {
                rel: format!("{i}.epub"),
                title: ["ईदगाह", "The Time Machine and Other Stories of the World"][i % 2].into(),
                author: "H. G. Wells".into(),
                image: None,
            },
            state: "41%".into(),
        }
    }

    #[test]
    fn pages_hold_every_book_once() {
        for shelves in 0..6 {
            for books in [0, 1, 5, 15, 16, 43] {
                let n = pages(shelves, books);
                let mut at = 0;
                for p in 0..n {
                    let r = range(shelves, books, p);
                    assert_eq!(r.start, at);
                    at = r.end;
                }
                assert_eq!(at, books);
            }
        }
    }

    #[test]
    fn everything_can_be_tapped_and_books_held() {
        let mut f = Fonts::new();
        let d = BooksData {
            boards: vec![Board {
                path: "Hindi".into(),
                name: "Hindi".into(),
                inside: "Stories".into(),
                count: 3,
                books: vec![tile(0).book],
            }],
            tiles: (0..10).map(tile).collect(),
            page: 0,
            pages: 2,
            ..Default::default()
        };
        let out = draw(&mut f, &d);
        assert_hits(&out.hits);
        assert_eq!(out.hits.0.iter().filter(|h| h.hold.is_some()).count(), 10);
        // Inside a shelf the way back is the shelf above.
        let d = BooksData {
            shelf: "Hindi/Stories".into(),
            pages: 1,
            ..d
        };
        let out = draw(&mut f, &d);
        assert!(out
            .hits
            .of(&All::Books(Act::Shelf("Hindi".into())))
            .is_some());
        let out = draw(
            &mut f,
            &BooksData {
                pages: 1,
                ..Default::default()
            },
        );
        assert_hits(&out.hits);
    }

    #[test]
    fn sheets_about_a_book() {
        let mut f = Fonts::new();
        let mut c = kit::page();
        for written in [false, true] {
            let d = HeldData {
                book: tile(1).book,
                shelf: "Hindi, Stories".into(),
                facts: "2 bookmarks · 41% read".into(),
                written,
            };
            let h = held(&mut f, &mut c, &d);
            assert_hits(&h);
            assert_eq!(h.of(&All::Restart("1.epub".into())).is_some(), !written);
        }
        let shelves: Vec<String> = ["", "English", "Hindi/Stories"].map(String::from).into();
        let h = move_to(&mut f, &mut c, "1.epub", "English", &shelves);
        assert_hits(&h);
        assert_eq!(h.0.len(), 3);
        assert_hits(&ask_remove(&mut f, &mut c, "1.epub", "ईदगाह"));
        assert_hits(&ask_clear(&mut f, &mut c, "1.epub", "Maths Worksheet 4"));
        assert_eq!(
            trouble(&mut f, &mut c, "This file is locked", "x").0.len(),
            1
        );
    }
}

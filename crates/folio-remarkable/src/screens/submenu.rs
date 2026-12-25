//! The tools and the submenus above the reader's bar: Home, Contents or
//! Pages, Bookmarks, Highlights, Text; and the sheet of one highlight.

use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::covers::{cover, BookFace};
use super::{Act as All, Hits, Rect, Screen, Tab};
use crate::kit::shapes::{chapter_leaves, outline, ribbon, Scrub};
use crate::kit::text::{self, lines, measure, one, text, text_centre, text_right};
use crate::kit::{
    self, bar, block, frame, icon, seg, sheet, stepper, Button, Frame, FrameRects, Head, Icon,
    BAR_H, H, INK, MARK, RULE, SECOND,
};
use crate::state::{
    Bookmark, Face as Letters, Fade, Lines, Margin, Para, Quick, Settings, Sides, Turn, Weight,
    SIZE_MAX,
};

/// One change of a setting, from the Text submenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Set {
    Quick(Quick),
    /// Text size, or zoom in a PDF: a step down or up.
    Size(i32),
    Face(Letters),
    Weight(Weight),
    Lines(Lines),
    Margin(Margin),
    Para(Para),
    Sides(Sides),
    Turn(Turn),
    Edge(bool),
    Foot(bool),
    Fade(Fade),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Previous and Next in a list.
    Page(i32),
    /// The two halves of Text.
    TextTab(usize),
    Set(Set),
    /// Opens a place of the book.
    GoTo {
        spine: usize,
        pos: (u32, u32),
    },
    ToBookmark(Bookmark),
    DropBookmark(Bookmark),
    /// "Back to page 12".
    Back,
    /// The finger is on the scrub line.
    Scrub,
    RemoveHighlight(usize),
}

fn go(a: Act) -> All {
    All::Menus(a)
}

/// The kinds of open book, for what the submenus offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Text,
    Pdf,
    Picture,
}

/// The six places of the bar. `on` is the open submenu.
fn six(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, kind: Kind, on: Option<Tab>) {
    let fixed = kind != Kind::Text;
    let last = match kind {
        Kind::Pdf => (Icon::Pen, "Write"),
        _ => (Icon::Moon, "Rest"),
    };
    let items = [
        (Icon::Home, "Home"),
        if fixed {
            (Icon::Grid, "Pages")
        } else {
            (Icon::List, "Contents")
        },
        (Icon::Mark, "Bookmarks"),
        (Icon::Highlight, "Highlights"),
        (Icon::Text, "Text"),
        last,
    ];
    let tabs = [
        Tab::Home,
        Tab::Contents,
        Tab::Bookmarks,
        Tab::Highlights,
        Tab::Text,
    ];
    let at = on.and_then(|t| tabs.iter().position(|x| *x == t));
    for (i, r) in bar(f, c, &items, at).into_iter().enumerate() {
        let act = match (tabs.get(i), kind) {
            (Some(t), _) => All::Menu(*t),
            (None, Kind::Pdf) => All::Read(super::read::Act::Write),
            _ => All::Rest,
        };
        hits.add(r, act);
    }
}

/// A frame with its bar, close button and pager.
fn panel(
    f: &mut Fonts,
    c: &mut Canvas,
    hits: &mut Hits,
    kind: Kind,
    tab: Tab,
    d: &Frame,
) -> FrameRects {
    let r = frame(f, c, d);
    hits.add(r.close, All::Shut);
    hits.opt(r.previous, go(Act::Page(-1)));
    hits.opt(r.next, go(Act::Page(1)));
    six(f, c, hits, kind, Some(tab));
    r
}

// -------------------------------------------------------------- tools

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolsData {
    pub kind: Kind,
    /// "Chapter Seven: A Mad Tea-Party".
    pub where_: String,
    /// "41 of 84"; empty while pages are counted.
    pub number: String,
    /// "Back to page 12".
    pub back: Option<String>,
    /// A PDF with writing.
    pub export: bool,
    pub kept: bool,
    /// Up to four bookmarks near this page, with their page numbers.
    pub near: Vec<(Bookmark, String)>,
    pub scrub: Scrub,
}

/// Top of the scrub line's row.
pub const SCRUB_Y: i32 = H - BAR_H - 128;

pub fn tools(f: &mut Fonts, c: &mut Canvas, d: &ToolsData) -> Hits {
    let mut hits = Hits::new();
    let chips = d.kind != Kind::Picture;
    let top = sheet(c, 8 + 112 + if chips { 112 } else { 0 } + 128 + BAR_H);
    let row = top as f32 + 10.0;
    let mut right = 1340.0;
    if !d.number.is_empty() {
        text_right(f, c, Face::Sans, 31.0, right, row, 102.0, &d.number, INK);
        right -= measure(f, Face::Sans, 31.0, &d.number) + 40.0;
    }
    if d.export {
        let b = Button::new("Export").icon(Icon::Export).high(92);
        let r = b.draw_right(f, c, right as i32, top + 15);
        hits.add(r, All::Go(Screen::Export));
        right = r.x as f32 - 40.0;
    }
    if let Some(s) = &d.back {
        let b = Button::new(s).icon(Icon::Undo).high(92);
        let r = b.draw_right(f, c, right as i32, top + 15);
        hits.add(r, go(Act::Back));
        right = r.x as f32 - 40.0;
    }
    one(
        f,
        c,
        Face::SansBold,
        31.0,
        64.0,
        row,
        102.0,
        right - 64.0,
        &d.where_,
        INK,
    );
    if chips {
        let y = top + 112 + 4;
        let (sign, s) = match d.kept {
            true => (Icon::MarkOn, "Bookmarked"),
            false => (Icon::Mark, "Bookmark this page"),
        };
        let mut b = Button::new(s).icon(sign).pad(26.0);
        if d.kept {
            b = b.main();
        }
        hits.add(b.draw(f, c, 64, y), All::Mark);
        let mut right = 1340;
        for (m, page) in d.near.iter().rev() {
            let r = Button::new(page)
                .icon(Icon::MarkOn)
                .chip()
                .draw_right(f, c, right, y);
            hits.add(r, go(Act::ToBookmark(m.clone())));
            right = r.x - 16;
        }
    }
    hits.add(kit::shapes::scrub(c, SCRUB_Y, &d.scrub), go(Act::Scrub));
    six(f, c, &mut hits, d.kind, None);
    hits
}

// --------------------------------------------------------------- home

/// Up to four books to go to straight away.
pub fn home(f: &mut Fonts, c: &mut Canvas, kind: Kind, books: &[BookFace]) -> Hits {
    let mut hits = Hits::new();
    let books = &books[..books.len().min(4)];
    let d = Frame {
        title: "Home",
        head: Head::None,
        body: if books.is_empty() { 174 } else { 665 },
        pages: None,
    };
    let r = panel(f, c, &mut hits, kind, Tab::Home, &d);
    let y = r.body.y + 34;
    let mut x = 64;
    let first = Button::new("Home screen").icon(Icon::Home).main();
    for (b, act) in [
        (first, All::Go(Screen::Home)),
        (
            Button::new("All books").icon(Icon::Books),
            All::Go(Screen::Books),
        ),
        (Button::new("Rest").icon(Icon::Moon), All::Rest),
    ] {
        let r = b.draw(f, c, x, y);
        x = r.right() + 20;
        hits.add(r, act);
    }
    let close = Button::new("Close Folio").icon(Icon::Exit);
    hits.add(close.draw_right(f, c, 1340, y), All::CloseFolio);
    if !books.is_empty() {
        let s = "Or go straight to another book";
        text(
            f,
            c,
            Face::Sans,
            28.0,
            64.0,
            (y + 138) as f32,
            44.0,
            s,
            SECOND,
        );
    }
    for (i, b) in books.iter().enumerate() {
        let r = Rect::new(64 + i as i32 * 330, y + 196, 285, 399);
        cover(f, c, r, b);
        hits.add(r, All::Open(b.rel.clone()));
    }
    hits
}

// ------------------------------------------------------------ contents

/// Height of the body of Contents, Pages, Bookmarks and Highlights.
pub const BODY: i32 = 1180;
const ROOM: i32 = 1160;

/// Rows of Contents on one page, for a book of `n` chapters.
pub fn chapters_per_page(n: usize) -> usize {
    (ROOM / row_h(n)) as usize
}

fn row_h(n: usize) -> i32 {
    if n <= 12 {
        96
    } else {
        116
    }
}

/// Pages, bookmarks and highlights of one page of their lists.
pub const THUMBS: usize = 8;
pub const ROWS: usize = 6;
/// Width of a page in Pages, and in a list of bookmarks.
pub const THUMB_W: i32 = 262;
pub const MARK_W: i32 = 124;
/// A strip of a PDF page round a highlight.
pub const STRIP: (i32, i32) = (1076, 140);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chapter {
    pub number: usize,
    pub title: String,
    pub here: bool,
    /// `(pages, pages read)`; `None` while pages are counted.
    pub leaves: Option<(usize, usize)>,
    pub bookmarks: usize,
    pub page: Option<usize>,
    pub spine: usize,
    pub pos: (u32, u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct List<T> {
    /// The name of the book, in the head.
    pub book: String,
    /// The rows of this page.
    pub rows: Vec<T>,
    pub page: usize,
    pub pages: usize,
}

impl<T> Default for List<T> {
    fn default() -> Self {
        List {
            book: String::new(),
            rows: Vec::new(),
            page: 0,
            pages: 1,
        }
    }
}

impl<T> List<T> {
    fn frame<'a>(&'a self, title: &'a str) -> Frame<'a> {
        Frame {
            title,
            head: Head::Sub(&self.book),
            body: BODY,
            pages: Some((self.page, self.pages)),
        }
    }
}

/// `all`: chapters in the whole book, for the height of a row.
pub fn contents(f: &mut Fonts, c: &mut Canvas, d: &List<Chapter>, all: usize) -> Hits {
    let mut hits = Hits::new();
    let at = panel(
        f,
        c,
        &mut hits,
        Kind::Text,
        Tab::Contents,
        &d.frame("Contents"),
    )
    .body;
    let h = row_h(all);
    for (i, r) in d.rows.iter().enumerate() {
        let row = Rect::new(at.x, at.y + i as i32 * h, at.w, h);
        let mid = row.y as f32 + (h as f32 - 60.0) / 2.0;
        let (face, ink) = if r.here {
            (Face::SansBold, INK)
        } else {
            (Face::Sans, SECOND)
        };
        text_right(
            f,
            c,
            face,
            30.0,
            138.0,
            mid,
            60.0,
            &r.number.to_string(),
            ink,
        );
        let mut right = 1328.0;
        if let Some(p) = r.page {
            text_right(
                f,
                c,
                Face::Sans,
                32.0,
                right,
                mid,
                60.0,
                &p.to_string(),
                INK,
            );
        }
        right -= 84.0 + 26.0;
        let n = r.bookmarks.min(4) as i32;
        if n > 0 {
            let w = n * 30 - 6;
            for k in 0..n {
                let x = right - (w - k * 30) as f32;
                let y = row.y as f32 + (h as f32 - 34.0) / 2.0;
                ribbon(c, x, y, 24.0, 34.0, true);
            }
            right -= w as f32 + 26.0;
        }
        let face = if r.here { Face::SerifBold } else { Face::Serif };
        let lh = if h > 99 { 54.0 } else { 48.0 };
        let top = row.y as f32 + (h as f32 - lh - 24.0) / 2.0;
        one(
            f,
            c,
            face,
            37.0,
            164.0,
            top,
            lh,
            right - 164.0,
            &r.title,
            INK,
        );
        if let Some((pages, read)) = r.leaves {
            chapter_leaves(c, 164, (top + lh) as i32, pages, read);
        }
        block(c, Rect::new(row.x, row.bottom() - 2, row.w, 2), kit::LIGHT);
        let (spine, pos) = (r.spine, r.pos);
        hits.add(row, go(Act::GoTo { spine, pos }));
    }
    hits
}

/// One page of a PDF in Pages.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Thumb {
    pub page: usize,
    /// "3", "Question 1", "Answer 2".
    pub name: String,
    pub here: bool,
    /// The page, [`THUMB_W`] wide; `None` while it is drawn.
    pub image: Option<GrayImage>,
}

pub fn pages(f: &mut Fonts, c: &mut Canvas, kind: Kind, d: &List<Thumb>) -> Hits {
    let mut hits = Hits::new();
    let at = panel(f, c, &mut hits, kind, Tab::Contents, &d.frame("Pages")).body;
    let h = 340.max(
        d.rows
            .iter()
            .filter_map(|t| t.image.as_ref())
            .map(|i| i.h as i32)
            .max()
            .unwrap_or(0),
    );
    let h = h.min(500);
    let gap = (at.w - 4 * THUMB_W) / 3;
    for (i, t) in d.rows.iter().enumerate() {
        let i = i as i32;
        let (x, y) = (
            at.x + i % 4 * (THUMB_W + gap),
            at.y + 30 + i / 4 * (h + 62 + 28),
        );
        thumb(c, Rect::new(x, y, THUMB_W, h), t.image.as_ref(), t.here);
        let face = if t.here { Face::SansBold } else { Face::Sans };
        let (cx, top) = ((x + THUMB_W / 2) as f32, (y + h + 10) as f32);
        text_centre(f, c, face, 29.0, cx, top, 52.0, &t.name, INK);
        let r = Rect::new(x, y, THUMB_W, h + 62);
        hits.add(r, All::Pdf(super::pdf::Act::Page(t.page)));
    }
    hits
}

/// A page with its outline, centred in `r`.
fn thumb(c: &mut Canvas, r: Rect, img: Option<&GrayImage>, here: bool) {
    let r = match img {
        Some(i) => {
            let (w, h) = ((i.w as i32).min(r.w), (i.h as i32).min(r.h));
            Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
        }
        None => r,
    };
    let t = if here { 10 } else { 3 };
    outline(c, r.grow(t), t, INK);
    if let Some(img) = img {
        paste(c, r, img);
    }
}

/// Copies the top left part of a picture that fills `r`.
fn paste(c: &mut Canvas, r: Rect, img: &GrayImage) {
    for y in 0..r.h as usize {
        let from = y * img.w as usize;
        let to = (r.y as usize + y) * c.width as usize + r.x as usize;
        c.pixels[to..to + r.w as usize].copy_from_slice(&img.pixels[from..from + r.w as usize]);
    }
}

/// A list with nothing in it: a sign, a line, and what to do.
fn empty(f: &mut Fonts, c: &mut Canvas, y: i32, sign: Icon, head: &str, body: &str) {
    icon(c, sign, 64.0, y as f32 + 64.0, 130.0, INK);
    let (x, y) = (238.0, y as f32 + 64.0);
    text(f, c, Face::SerifBold, 38.0, x, y, 58.0, head, INK);
    text::block(
        f,
        c,
        Face::Serif,
        38.0,
        x,
        y + 58.0,
        58.0,
        1100.0,
        4,
        body,
        INK,
    );
}

// ----------------------------------------------------------- bookmarks

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub mark: Bookmark,
    /// Its page; empty while pages are counted.
    pub page: String,
    /// In a book its chapter and first words; in a PDF the page's name.
    pub chapter: String,
    pub words: String,
    /// In a PDF, the page itself, [`MARK_W`] wide.
    pub image: Option<GrayImage>,
}

/// `kept`: the page on screen is bookmarked.
pub fn bookmarks(f: &mut Fonts, c: &mut Canvas, kind: Kind, kept: bool, d: &List<Mark>) -> Hits {
    let mut hits = Hits::new();
    let at = panel(f, c, &mut hits, kind, Tab::Bookmarks, &d.frame("Bookmarks")).body;
    let b = match kept {
        true => Button::new("Take the bookmark out")
            .icon(Icon::MarkOn)
            .pad(8.0),
        false => Button::new("Bookmark this page").icon(Icon::Mark).main(),
    };
    hits.add(b.wide(480).draw(f, c, 64, at.y + 28), All::Mark);
    let s = "Or tap the ribbon in the top right corner of any page.";
    let y = at.y as f32 + 60.0;
    text::block(f, c, Face::Sans, 28.0, 578.0, y, 40.0, 762.0, 2, s, SECOND);
    let y = at.y + 160;
    block(c, Rect::new(at.x, y, at.w, 4), INK);
    let y = y + 4;
    if d.rows.is_empty() {
        empty(
            f,
            c,
            y,
            Icon::Mark,
            "No bookmarks in this book yet.",
            "Tap the button above and this page is kept here. You can keep as many pages as you like.",
        );
        return hits;
    }
    // Six rows of 190 do not fit under the button; they are cut to fit.
    let h = if kind == Kind::Text {
        158
    } else {
        ((at.bottom() - y) / ROWS as i32).min(190)
    };
    for (i, m) in d.rows.iter().enumerate() {
        let top = y + i as i32 * h;
        let mid = top as f32 + h as f32 / 2.0;
        let x = if kind == Kind::Text {
            ribbon(c, 64.0, mid - 35.0, 46.0, 70.0, true);
            142.0
        } else {
            thumb(
                c,
                Rect::new(64, top + 8, MARK_W, h - 16),
                m.image.as_ref(),
                false,
            );
            220.0
        };
        text(
            f,
            c,
            Face::SansBold,
            42.0,
            x,
            mid - 30.0,
            60.0,
            &m.page,
            INK,
        );
        let (tx, w) = (x + 122.0, 1236.0 - x - 122.0);
        if kind == Kind::Text {
            one(
                f,
                c,
                Face::Sans,
                27.0,
                tx,
                mid - 48.0,
                42.0,
                w,
                &m.chapter,
                SECOND,
            );
            one(
                f,
                c,
                Face::Serif,
                35.0,
                tx,
                mid - 6.0,
                54.0,
                w,
                &m.words,
                INK,
            );
        } else {
            one(
                f,
                c,
                Face::Serif,
                36.0,
                tx,
                mid - 30.0,
                60.0,
                w,
                &m.chapter,
                INK,
            );
        }
        block(c, Rect::new(at.x, top + h - 2, at.w, 2), kit::LIGHT);
        hits.add(
            Rect::new(64, top, 1172, h),
            go(Act::ToBookmark(m.mark.clone())),
        );
        let r = Button::sign(Icon::Close).draw(f, c, 1236, mid as i32 - 52);
        hits.add(r, go(Act::DropBookmark(m.mark.clone())));
    }
    hits
}

// ---------------------------------------------------------- highlights

#[derive(Debug, Clone, PartialEq)]
pub enum Mine {
    /// Words of a book.
    Quote {
        chapter: String,
        quote: String,
        page: String,
        spine: usize,
        pos: (u32, u32),
    },
    /// A strip of a PDF page, [`STRIP`] large.
    Strip {
        image: Option<GrayImage>,
        name: String,
        page: usize,
    },
}

pub fn highlights(f: &mut Fonts, c: &mut Canvas, kind: Kind, d: &List<Mine>) -> Hits {
    let mut hits = Hits::new();
    let at = panel(
        f,
        c,
        &mut hits,
        kind,
        Tab::Highlights,
        &d.frame("Highlights"),
    )
    .body;
    if d.rows.is_empty() {
        let s = match kind {
            Kind::Text => "Draw over a line with the pen. The words you mark are kept here.",
            Kind::Pdf => "Tap Write, choose Highlight, and draw over a line.",
            Kind::Picture => "Picture books cannot be highlighted.",
        };
        empty(f, c, at.y, Icon::Highlight, "No highlights yet.", s);
        return hits;
    }
    for (i, m) in d.rows.iter().enumerate() {
        let h = if kind == Kind::Text { 190 } else { 186 };
        let row = Rect::new(at.x, at.y + i as i32 * h, at.w, h);
        let mid = (row.y + h / 2) as f32;
        let act = match m {
            Mine::Quote {
                chapter,
                quote,
                page,
                spine,
                pos,
            } => {
                text_right(f, c, Face::Sans, 32.0, 1340.0, mid - 30.0, 60.0, page, INK);
                let w = 1340.0 - 34.0 - 64.0 - measure(f, Face::Sans, 32.0, page);
                let ls = lines(f, Face::Serif, 36.0, quote, w, 2);
                let top = mid - (42.0 + ls.len() as f32 * 54.0) / 2.0;
                one(f, c, Face::Sans, 27.0, 64.0, top, 42.0, w, chapter, SECOND);
                marked(f, c, 36.0, 64.0, top + 42.0, 54.0, &ls);
                go(Act::GoTo {
                    spine: *spine,
                    pos: *pos,
                })
            }
            Mine::Strip { image, name, page } => {
                text_right(f, c, Face::Sans, 30.0, 1340.0, mid - 30.0, 60.0, name, INK);
                if let Some(i) = image {
                    paste(c, Rect::new(64, row.y + 22, STRIP.0, STRIP.1), i);
                }
                All::Pdf(super::pdf::Act::Page(*page))
            }
        };
        block(c, Rect::new(row.x, row.bottom() - 2, row.w, 2), kit::LIGHT);
        hits.add(row, act);
    }
    hits
}

/// Lines on the gray of a highlight.
fn marked(f: &mut Fonts, c: &mut Canvas, px: f32, x: f32, top: f32, lh: f32, ls: &[String]) {
    for (i, l) in ls.iter().enumerate() {
        let y = top + i as f32 * lh;
        let w = measure(f, Face::Serif, px, l).ceil() as i32;
        let h = (px * 1.3).round() as i32;
        let r = Rect::new(x as i32, (y + (lh - h as f32) / 2.0) as i32, w, h);
        block(c, r, MARK);
        text(f, c, Face::Serif, px, x, y, lh, l, INK);
    }
}

/// One highlight: read it or take it away. `index` is its place in the
/// store.
pub fn highlight(f: &mut Fonts, c: &mut Canvas, index: usize, quote: &str) -> Hits {
    let mut hits = Hits::new();
    let ls = lines(f, Face::Serif, 42.0, quote, 1196.0, 4);
    let top = sheet(c, 8 + 40 + ls.len() as i32 * 64 + 36 + 104 + 44);
    marked(f, c, 42.0, 104.0, top as f32 + 40.0, 64.0, &ls);
    let y = H - 44 - 104;
    let r = Button::new("Remove highlight")
        .icon(Icon::Bin)
        .draw(f, c, 104, y);
    hits.add(r, go(Act::RemoveHighlight(index)));
    let r = Button::new("Done").main().draw_right(f, c, 1300, y);
    hits.add(r, All::Shut);
    let all = Button::new("All highlights").icon(Icon::Highlight);
    hits.add(
        all.draw_right(f, c, r.x - 28, y),
        All::Menu(Tab::Highlights),
    );
    hits
}

// ---------------------------------------------------------------- text

#[derive(Debug, Clone, PartialEq)]
pub struct TextData {
    pub kind: Kind,
    pub set: Settings,
    /// 0: "Letters and lines" ("Size" in a PDF); 1: "Page".
    pub tab: usize,
    /// PDF: the zoom, its step of [`ZOOMS`], and its name.
    pub zoom: f32,
    pub zoom_name: String,
}

/// Steps of the zoom in a PDF.
pub const ZOOMS: [f32; 6] = [1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

/// One row of choices.
fn choices<T: Copy + PartialEq>(
    f: &mut Fonts,
    c: &mut Canvas,
    hits: &mut Hits,
    y: i32,
    items: &[(&str, T)],
    now: Option<T>,
    act: fn(T) -> Set,
) {
    let faced: Vec<(&str, Face)> = items
        .iter()
        .map(|(s, _)| {
            let face = match *s {
                "Book" => Face::Serif,
                "Clear" => Face::Sans,
                "Kids" => Face::Andika,
                _ => Face::Sans,
            };
            (*s, face)
        })
        .collect();
    let on = items.iter().position(|(_, v)| Some(*v) == now);
    for (r, (_, v)) in seg(f, c, 300, y + 4, &faced, on, false)
        .into_iter()
        .zip(items)
    {
        hits.add(r, go(Act::Set(act(*v))));
    }
}

pub fn text_menu(f: &mut Fonts, c: &mut Canvas, d: &TextData) -> Hits {
    let mut hits = Hits::new();
    if d.kind == Kind::Picture {
        let fr = Frame {
            title: "Text",
            head: Head::None,
            body: 188,
            pages: None,
        };
        let at = panel(f, c, &mut hits, d.kind, Tab::Text, &fr).body;
        let s = "This is a picture book. The words are part of the pictures.";
        text::block(
            f,
            c,
            Face::Serif,
            36.0,
            64.0,
            at.y as f32 + 40.0,
            54.0,
            1276.0,
            2,
            s,
            INK,
        );
        return hits;
    }
    let pdf = d.kind == Kind::Pdf;
    let tabs = [if pdf { "Size" } else { "Letters and lines" }, "Page"];
    let fr = Frame {
        title: "Text",
        head: Head::Tabs(&tabs, d.tab),
        body: 710,
        pages: None,
    };
    let r = panel(f, c, &mut hits, d.kind, Tab::Text, &fr);
    for (i, t) in r.tabs.iter().enumerate() {
        hits.add(*t, go(Act::TextTab(i)));
    }
    let mut y = r.body.y - 116;
    let mut row = |f: &mut Fonts, c: &mut Canvas, label: &str| {
        y += 116;
        text(f, c, Face::Sans, 30.0, 64.0, y as f32, 114.0, label, INK);
        block(c, Rect::new(64, y + 114, 1276, 2), RULE);
        y
    };
    let by = |f: &mut Fonts, c: &mut Canvas, y: i32| {
        text(
            f,
            c,
            Face::Sans,
            29.0,
            300.0,
            y as f32,
            114.0,
            "Set by the PDF",
            SECOND,
        );
    };
    let s = &d.set;
    let h = &mut hits;
    if d.tab == 0 {
        let y = row(f, c, "Quick set");
        let most = if pdf {
            "Fill the screen"
        } else {
            "Most on a page"
        };
        let l = [
            (most, Quick::Most),
            ("Balanced", Quick::Balanced),
            ("Easy to read", Quick::Easy),
        ];
        let now = if pdf {
            Quick::of_pdf(s, d.zoom)
        } else {
            Quick::of(s)
        };
        choices(f, c, h, y, &l, now, Set::Quick);
        let y = row(f, c, "Size");
        let (at, n, name) = if pdf {
            let at = ZOOMS.iter().rposition(|z| *z <= d.zoom + 0.01).unwrap_or(0);
            (at, ZOOMS.len(), Some(d.zoom_name.as_str()))
        } else {
            (usize::from(s.size), usize::from(SIZE_MAX) + 1, None)
        };
        let (less, more) = stepper(f, c, 300, y + 57, at, n, name);
        h.opt(less, go(Act::Set(Set::Size(-1))));
        h.opt(more, go(Act::Set(Set::Size(1))));
        let y = row(f, c, "Letters");
        if pdf {
            by(f, c, y);
        } else {
            let l = [
                ("Book", Letters::Book),
                ("Clear", Letters::Clear),
                ("Kids", Letters::Kids),
            ];
            choices(f, c, h, y, &l, Some(s.face), Set::Face);
        }
        let y = row(f, c, "Darkness");
        let l = [("Normal", Weight::Normal), ("Darker", Weight::Dark)];
        choices(f, c, h, y, &l, Some(s.weight), Set::Weight);
        let y = row(f, c, "Lines");
        if pdf {
            by(f, c, y);
        } else {
            let l = [
                ("Super compact", Lines::Tight),
                ("Compact", Lines::Compact),
                ("Normal", Lines::Normal),
                ("Relaxed", Lines::Relaxed),
                ("Wide", Lines::Wide),
            ];
            choices(f, c, h, y, &l, Some(s.lines), Set::Lines);
        }
        return hits;
    }
    let y = row(f, c, "Margins");
    let wide = if pdf { "As printed" } else { "Wide" };
    let l = [
        ("Thin", Margin::Thin),
        ("Normal", Margin::Normal),
        (wide, Margin::Wide),
    ];
    let now = if pdf { s.pdf_margin } else { s.margin };
    choices(f, c, h, y, &l, Some(now), Set::Margin);
    let y = row(f, c, "Paragraphs");
    if pdf {
        by(f, c, y);
    } else {
        let l = [("Indented", Para::Indent), ("Space between", Para::Space)];
        choices(f, c, h, y, &l, Some(s.para), Set::Para);
    }
    let y = row(f, c, "Right side");
    if pdf {
        by(f, c, y);
    } else {
        let l = [("Even", Sides::Even), ("Ragged", Sides::Ragged)];
        choices(f, c, h, y, &l, Some(s.sides), Set::Sides);
    }
    let y = row(f, c, "Page turn");
    let l = [("Still", Turn::Still), ("Sweep", Turn::Sweep)];
    choices(f, c, h, y, &l, Some(s.turn), Set::Turn);
    if pdf {
        let y = row(f, c, "While writing");
        let l = [
            ("Print turns gray", Fade::Gray),
            ("Print stays black", Fade::Black),
        ];
        choices(f, c, h, y, &l, Some(s.fade), Set::Fade);
    } else {
        let l = [("Shown", true), ("Hidden", false)];
        let y = row(f, c, "Page edge");
        choices(f, c, h, y, &l, Some(s.edge), Set::Edge);
        let y = row(f, c, "Bottom line");
        choices(f, c, h, y, &l, Some(s.foot), Set::Foot);
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    fn m(spine: u32) -> Bookmark {
        Bookmark {
            spine,
            ..Bookmark::default()
        }
    }

    #[test]
    fn the_tools_have_the_bar_and_the_bookmarks() {
        let mut f = Fonts::new();
        for kind in [Kind::Text, Kind::Pdf, Kind::Picture] {
            let d = ToolsData {
                kind,
                where_: "Chapter Seven: A Mad Tea-Party and a very long title indeed".into(),
                number: "41 of 84".into(),
                back: Some("Back to page 12".into()),
                export: kind == Kind::Pdf,
                near: (0..4).map(|i| (m(i), format!("{}", 97 + i))).collect(),
                ..Default::default()
            };
            let h = tools(&mut f, &mut kit::page(), &d);
            assert_hits(&h);
            let write = All::Read(super::super::read::Act::Write);
            assert_eq!(h.of(&write).is_some(), kind == Kind::Pdf);
            assert_eq!(h.of(&All::Mark).is_some(), kind != Kind::Picture);
        }
    }

    #[test]
    fn every_submenu_can_be_tapped() {
        let mut f = Fonts::new();
        let c = &mut kit::page();
        let b = BookFace::default();
        assert_hits(&home(
            &mut f,
            c,
            Kind::Text,
            &[b.clone(), b.clone(), b.clone(), b],
        ));
        assert_hits(&home(&mut f, c, Kind::Pdf, &[]));
        for all in [12, 135] {
            let rows = (0..chapters_per_page(all))
                .map(|i| Chapter {
                    number: i + 1,
                    title: "A Caucus-Race and a Long Tale".into(),
                    here: i == 3,
                    leaves: Some((7, 2)),
                    bookmarks: i,
                    page: Some(i * 9 + 1),
                    spine: i,
                    pos: (0, 0),
                })
                .collect();
            let d = List {
                book: "Alice".into(),
                rows,
                page: 0,
                pages: all / 10,
            };
            assert_hits(&contents(&mut f, c, &d, all));
        }
        let rows = (0..THUMBS)
            .map(|page| Thumb {
                page,
                name: format!("{}", page + 1),
                here: page == 0,
                image: None,
            })
            .collect();
        let d = List {
            rows,
            pages: 2,
            ..Default::default()
        };
        assert_hits(&pages(&mut f, c, Kind::Pdf, &d));
        for kind in [Kind::Text, Kind::Pdf] {
            for n in [0, ROWS] {
                let rows = (0..n)
                    .map(|i| Mark {
                        mark: m(i as u32),
                        page: "41".into(),
                        chapter: "A Mad Tea-Party".into(),
                        words: "There was a table set out under a tree…".into(),
                        image: None,
                    })
                    .collect();
                let d = List {
                    rows,
                    pages: 1,
                    ..Default::default()
                };
                assert_hits(&bookmarks(&mut f, c, kind, n > 0, &d));
            }
        }
        let rows = (0..ROWS)
            .map(|i| Mine::Quote {
                chapter: "ईदगाह".into(),
                quote: "Have some wine, the March Hare said in an encouraging tone. ".repeat(3),
                page: "४१".into(),
                spine: i,
                pos: (1, 2),
            })
            .collect();
        let d = List {
            rows,
            pages: 1,
            ..Default::default()
        };
        assert_hits(&highlights(&mut f, c, Kind::Text, &d));
        assert_hits(&highlight(&mut f, c, 0, "Have some wine"));
    }

    #[test]
    fn text_shows_what_a_pdf_cannot_change() {
        let mut f = Fonts::new();
        let c = &mut kit::page();
        for kind in [Kind::Text, Kind::Pdf, Kind::Picture] {
            for tab in 0..2 {
                let d = TextData {
                    kind,
                    set: Settings::default(),
                    tab,
                    zoom: 1.0,
                    zoom_name: "Whole page".into(),
                };
                let h = text_menu(&mut f, c, &d);
                assert_hits(&h);
                let kids = go(Act::Set(Set::Face(Letters::Kids)));
                assert_eq!(h.of(&kids).is_some(), kind == Kind::Text && tab == 0);
                let gray = go(Act::Set(Set::Fade(Fade::Gray)));
                assert_eq!(h.of(&gray).is_some(), kind == Kind::Pdf && tab == 1);
            }
        }
    }
}

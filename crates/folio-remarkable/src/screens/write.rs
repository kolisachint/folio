//! Writing on a PDF: the bar at the top, the sheet that adds answer pages,
//! the bar between question and answer, and Done.

use folio_layout::{Canvas, Face, Fonts};

use super::{Act as All, Hits, Rect, Screen};
use crate::ink::{Area, PEN_DEFAULT};
use crate::kit::path::{stroke, Path, Stroke};
use crate::kit::text::{text, text_centre};
use crate::kit::{self, block, icon, seg, sheet, Button, Icon, INK, LIGHT, PAPER, W};
use crate::worksheet::{draw_paper_sample, Paper};

/// Height of the bar.
pub const BAR: i32 = 124;
/// Height of the question above an answer page, and of the bar between.
pub const QUESTION: i32 = 650;
pub const BETWEEN: i32 = 92;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Pen,
    Highlight,
    Eraser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Tool(Tool),
    /// Pen 0 to 2: everyday, bold, marker.
    Pen(usize),
    Undo,
    Turn(i32),
    /// The sheet for answer pages.
    AddPage,
    /// "New" after the last answer page: one more like it.
    More,
    /// Choices of the sheet.
    Paper(Paper),
    Many(usize),
    AtEnd(bool),
    AddNow,
    RemovePage,
    /// The question above the answer page, or not.
    Split(bool),
    /// Moves the question up or down.
    Question(i32),
    /// Top or bottom half of the answer page.
    Half(usize),
    /// The Done sheet, and "Close" in it.
    Done,
    Close,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub tool: Tool,
    pub pen: usize,
    /// The three nibs on the glass now, in screen pixels: what the short
    /// stroke in each button is drawn with, and what the pen lays down.
    pub pen_px: [i32; 3],
    pub can_undo: bool,
    /// From 0.
    pub page: usize,
    pub pages: usize,
    /// "Question", "Answer 2".
    pub name: String,
    /// The last page is an answer page: "New" takes the place of the
    /// arrow.
    pub last_answer: bool,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar {
            tool: Tool::Pen,
            pen: PEN_DEFAULT,
            // The default nibs at a scale of about 1 (3, 4 and 5 pixels);
            // the app sets the widths for the page actually on screen.
            pen_px: [3, 4, 5],
            can_undo: false,
            page: 0,
            pages: 1,
            name: String::new(),
            last_answer: false,
        }
    }
}

pub fn bar(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, d: &Bar) {
    block(c, Rect::new(0, 0, W, BAR), PAPER);
    block(c, Rect::new(0, BAR - 5, W, 5), INK);
    let mut x = 0;
    let line = |c: &mut Canvas, x: &mut i32| {
        block(c, Rect::new(*x, 0, 3, BAR - 5), INK);
        *x += 3;
    };
    let mut place = |f: &mut Fonts,
                     c: &mut Canvas,
                     x: &mut i32,
                     w: i32,
                     what: (Option<Icon>, &str),
                     on: bool,
                     act: Option<Act>| {
        let r = Rect::new(*x, 0, w, BAR - 5);
        *x += w;
        let ink = match (on, &act) {
            (true, _) => {
                block(c, r, INK);
                PAPER
            }
            (_, None) => LIGHT,
            _ => INK,
        };
        let cx = r.x as f32 + w as f32 / 2.0;
        let top = if what.1.is_empty() { 37.0 } else { 20.0 };
        if let Some(kind) = what.0 {
            icon(c, kind, cx - 22.0, top, 44.0, ink);
        }
        text_centre(f, c, Face::Sans, 24.0, cx, 72.0, 30.0, what.1, ink);
        if let Some(a) = act {
            hits.add(r, All::Write(a));
        }
    };
    let (tool, o) = (d.tool, None::<Act>);
    place(
        f,
        c,
        &mut x,
        140,
        (Some(Icon::Check), "Done"),
        false,
        Some(Act::Done),
    );
    line(c, &mut x);
    for (t, w, kind, s) in [
        (Tool::Pen, 112, Icon::Pen, "Pen"),
        (Tool::Highlight, 142, Icon::Highlight, "Highlight"),
        (Tool::Eraser, 112, Icon::Eraser, "Eraser"),
    ] {
        place(
            f,
            c,
            &mut x,
            w,
            (Some(kind), s),
            tool == t,
            Some(Act::Tool(t)),
        );
    }
    line(c, &mut x);
    for i in 0..3 {
        let on = tool == Tool::Pen && d.pen == i;
        place(f, c, &mut x, 78, (None, ""), on, Some(Act::Pen(i)));
        // A short stroke of the nib itself, as wide as it writes now;
        // paper-coloured on the black chosen button, ink otherwise.
        let cy = (BAR - 5) as f32 / 2.0;
        let cx = x as f32 - 39.0;
        let p = Path::line((cx - 24.0, cy), (cx + 24.0, cy));
        stroke(
            c,
            &p,
            Stroke::round(d.pen_px[i] as f32),
            if on { PAPER } else { INK },
        );
    }
    line(c, &mut x);
    let act = if d.can_undo {
        Some(Act::Undo)
    } else {
        o.clone()
    };
    place(f, c, &mut x, 112, (Some(Icon::Undo), "Undo"), false, act);
    line(c, &mut x);
    let act = (d.page > 0).then_some(Act::Turn(-1));
    place(f, c, &mut x, 84, (Some(Icon::Left), ""), false, act);
    let cx = x as f32 + 64.0;
    let s = format!("{} of {}", d.page + 1, d.pages);
    text_centre(f, c, Face::SansBold, 28.0, cx, 24.0, 36.0, &s, INK);
    text_centre(f, c, Face::Sans, 24.0, cx, 62.0, 32.0, &d.name, INK);
    x += 128;
    let last = d.page + 1 >= d.pages;
    if last && d.last_answer {
        place(
            f,
            c,
            &mut x,
            84,
            (Some(Icon::Plus), "New"),
            false,
            Some(Act::More),
        );
    } else {
        let act = (!last).then_some(Act::Turn(1));
        place(f, c, &mut x, 84, (Some(Icon::Right), ""), false, act);
    }
    line(c, &mut x);
    let rest = W - x;
    place(
        f,
        c,
        &mut x,
        rest,
        (Some(Icon::AddPage), "Add page"),
        false,
        Some(Act::AddPage),
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AddPages {
    pub paper: Paper,
    pub many: usize,
    pub at_end: bool,
    /// The page on screen is an answer page: it can be removed.
    pub on_answer: bool,
}

impl Default for AddPages {
    fn default() -> Self {
        AddPages {
            paper: Paper::Lined,
            many: 1,
            at_end: true,
            on_answer: false,
        }
    }
}

pub fn add_pages(f: &mut Fonts, c: &mut Canvas, d: &AddPages) -> Hits {
    let mut hits = Hits::new();
    let top = sheet(c, 994);
    text(
        f,
        c,
        Face::SerifBold,
        50.0,
        80.0,
        top as f32 + 40.0,
        68.0,
        "Add answer pages",
        INK,
    );
    let y = top + 40 + 68 + 26 + 12;
    for (i, (kind, s)) in [
        (Paper::Lined, "Lined"),
        (Paper::Squared, "Squared"),
        (Paper::Blank, "Blank"),
    ]
    .into_iter()
    .enumerate()
    {
        let on = kind == d.paper;
        let r = Rect::new(92 + i as i32 * 304, y, 240, 310);
        let t = if on { 12 } else { 3 };
        block(c, r.grow(t), INK);
        block(c, r, PAPER);
        let area = Area::new(r.x, r.y, r.right(), r.bottom());
        draw_paper_sample(c, kind, area);
        let face = if on { Face::SansBold } else { Face::Sans };
        let cx = r.x as f32 + 120.0;
        text_centre(f, c, face, 32.0, cx, r.bottom() as f32 + 20.0, 60.0, s, INK);
        let all = Rect::new(r.x - 12, r.y - 12, 264, 402);
        hits.add(all, All::Write(Act::Paper(kind)));
    }
    let y = y + 310 + 80 + 34;
    let row = |f: &mut Fonts, c: &mut Canvas, y: i32, label: &str, items: &[&str], on: usize| {
        text(f, c, Face::Sans, 30.0, 80.0, y as f32, 114.0, label, INK);
        block(c, Rect::new(80, y + 114, 1244, 2), kit::RULE);
        let items: Vec<(&str, Face)> = items.iter().map(|s| (*s, Face::Sans)).collect();
        seg(f, c, 316, y + 4, &items, Some(on), false)
    };
    let v = row(f, c, y, "How many", &["1", "2", "3", "4"], d.many - 1);
    for (i, r) in v.into_iter().enumerate() {
        hits.add(r, All::Write(Act::Many(i + 1)));
    }
    let where_ = ["After this page", "At the end"];
    let v = row(f, c, y + 116, "Where", &where_, usize::from(d.at_end));
    for (i, r) in v.into_iter().enumerate() {
        hits.add(r, All::Write(Act::AtEnd(i == 1)));
    }
    let y = y + 232 + 36;
    if d.on_answer {
        let b = Button::new("Remove this page").icon(Icon::Bin);
        hits.add(b.draw(f, c, 80, y), All::Write(Act::RemovePage));
    }
    let s = match d.many {
        1 => "Add 1 page".to_string(),
        n => format!("Add {n} pages"),
    };
    let r = Button::new(&s)
        .icon(Icon::Plus)
        .main()
        .draw_right(f, c, 1324, y);
    hits.add(r, All::Write(Act::AddNow));
    hits.add(
        Button::new("Cancel").draw_right(f, c, r.x - 28, y),
        All::Shut,
    );
    hits
}

/// "Show question" over an answer page.
pub fn show_question(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits) {
    let b = Button::new("Show question").icon(Icon::Split);
    hits.add(
        b.draw_right(f, c, W - 24, BAR + 18),
        All::Write(Act::Split(true)),
    );
}

/// The bar between the question and the answer page.
pub fn between(f: &mut Fonts, c: &mut Canvas, hits: &mut Hits, question: usize, half: usize) {
    let y = BAR + QUESTION;
    block(c, Rect::new(0, y, W, BETWEEN), INK);
    block(c, Rect::new(0, y + 6, W, BETWEEN - 12), PAPER);
    let s = format!("Question {question}");
    let w = text(f, c, Face::SansBold, 28.0, 20.0, y as f32, 92.0, &s, INK);
    let mut x = 20 + w.round() as i32 + 14;
    for (kind, by) in [(Icon::Up, -1), (Icon::Down, 1)] {
        let r = Button::new("").icon(kind).small().draw(f, c, x, y + 10);
        hits.add(r, All::Write(Act::Question(by)));
        x = r.right() + 14;
    }
    let r = Button::new("Hide question").small().draw(f, c, x, y + 10);
    hits.add(r, All::Write(Act::Split(false)));
    let items = [("Top", Face::Sans), ("Bottom", Face::Sans)];
    let mut probe = Canvas::new(1, 1);
    let v = seg(f, &mut probe, 0, 0, &items, None, true);
    let x = W - 20 - v[1].right() - 4;
    for (i, r) in seg(f, c, x, y + 10, &items, Some(half), true)
        .into_iter()
        .enumerate()
    {
        hits.add(r, All::Write(Act::Half(i)));
    }
    let s = "Answer page";
    kit::text::text_right(
        f,
        c,
        Face::Sans,
        28.0,
        x as f32 - 14.0,
        y as f32,
        92.0,
        s,
        INK,
    );
}

/// "Your writing is saved". `counts`: "2 question pages and 1 answer page".
pub fn done(f: &mut Fonts, c: &mut Canvas, counts: &str) -> Hits {
    let mut hits = Hits::new();
    let body =
        format!("{counts}. Export makes one PDF of them, to share or print from your phone.");
    let ls = kit::text::lines(f, Face::Serif, 36.0, &body, 1196.0, 4);
    let top = sheet(c, 8 + 48 + 74 + 14 + ls.len() as i32 * 54 + 40 + 104 + 50) + 48;
    let s = "Your writing is saved";
    text(f, c, Face::SerifBold, 54.0, 104.0, top as f32, 74.0, s, INK);
    for (i, l) in ls.iter().enumerate() {
        let y = (top + 88 + i as i32 * 54) as f32;
        text(f, c, Face::Serif, 36.0, 104.0, y, 54.0, l, INK);
    }
    let y = top + 88 + ls.len() as i32 * 54 + 40;
    let r = Button::new("Keep writing")
        .icon(Icon::Pen)
        .draw(f, c, 104, y);
    hits.add(r, All::Shut);
    let r = Button::new("Export")
        .icon(Icon::Export)
        .main()
        .draw_right(f, c, 1300, y);
    hits.add(r, All::Go(Screen::Export));
    hits.add(
        Button::new("Close").draw_right(f, c, r.x - 28, y),
        All::Write(Act::Close),
    );
    hits
}

#[cfg(test)]
mod tests {
    use super::super::assert_hits;
    use super::*;

    #[test]
    fn the_bar_fills_the_page_and_offers_only_what_works() {
        let mut f = Fonts::new();
        let mut d = Bar {
            pages: 2,
            name: "Question".into(),
            ..Default::default()
        };
        let mut hits = Hits::new();
        bar(&mut f, &mut kit::page(), &mut hits, &d);
        assert_hits(&hits);
        assert_eq!(hits.0.last().map(|h| h.rect.right()), Some(W));
        assert!(hits.of(&All::Write(Act::Undo)).is_none());
        assert!(hits.of(&All::Write(Act::Turn(-1))).is_none());
        d.page = 1;
        d.last_answer = true;
        d.can_undo = true;
        let mut hits = Hits::new();
        bar(&mut f, &mut kit::page(), &mut hits, &d);
        for a in [Act::Undo, Act::Turn(-1), Act::More] {
            assert!(hits.of(&All::Write(a)).is_some());
        }
        assert!(hits.of(&All::Write(Act::Turn(1))).is_none());
    }

    #[test]
    fn the_pen_buttons_show_the_nibs_at_their_real_width() {
        let mut f = Fonts::new();
        let d = Bar::default();
        let mut c = kit::page();
        let mut hits = Hits::new();
        bar(&mut f, &mut c, &mut hits, &d);
        let at = |x: i32, y: i32| c.pixels[(y * W + x) as usize];
        let centre = |i: usize| hits.of(&All::Write(Act::Pen(i))).unwrap().centre();
        // The bold nib (4 px) does not reach as far from its centre as a
        // 9 px one would, and the marker (5 px) is ink two rows up.
        let (x, y) = centre(1);
        assert!(at(x, y) < 128, "the bold stroke is ink");
        assert!(at(x, y - 4) > 200, "and only as wide as its nib");
        let (x, y) = centre(2);
        assert!(at(x, y - 2) < 128, "the marker reaches further");
        // The everyday nib is chosen: paper-coloured on the black button.
        let (x, y) = centre(0);
        assert!(at(x, y) > 200, "the chosen stroke shows on black");
        assert!(at(x, y - 10) < 50, "on its black button");
    }

    #[test]
    fn sheets() {
        let mut f = Fonts::new();
        let mut c = kit::page();
        for on_answer in [false, true] {
            let d = AddPages {
                on_answer,
                ..Default::default()
            };
            assert_hits(&add_pages(&mut f, &mut c, &d));
        }
        assert_hits(&done(&mut f, &mut c, "2 question pages and 1 answer page"));
        let mut hits = Hits::new();
        between(&mut f, &mut c, &mut hits, 2, 0);
        show_question(&mut f, &mut c, &mut hits);
        assert_hits(&hits);
    }
}

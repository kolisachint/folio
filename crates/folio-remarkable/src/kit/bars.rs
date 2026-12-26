//! The bars and frames: the four places at the bottom of the table, the
//! six places of the reader, sheets, and the submenu frame above the bar.

use folio_layout::{Canvas, Face, Fonts};

use super::button::{pager, Button};
use super::icon::{icon, Icon, SIZE};
use super::text::{cut, measure, one, text, text_centre, text_mid};
use super::{block, Rect, H, INK, LIGHT, PAPER, SECOND, W};

/// Top of the bottom bar of the table (its 8 px line included).
pub const TABLE_Y: i32 = H - 136;
/// Height of the reader's bar, its 3 px line included.
pub const BAR_H: i32 = 159;

/// Home, All books, Games, Add books. A black mark hangs over the open one.
pub fn bottom_bar(f: &mut Fonts, c: &mut Canvas, open: Option<usize>) -> [Rect; 4] {
    block(c, Rect::new(0, TABLE_Y, W, 136), PAPER);
    block(c, Rect::new(0, TABLE_Y, W, 8), INK);
    let items = [
        (Icon::Home, "Home"),
        (Icon::Books, "All books"),
        (Icon::Games, "Games"),
        (Icon::Plus, "Add books"),
    ];
    let w = W / 4;
    std::array::from_fn(|i| {
        let r = Rect::new(i as i32 * w, TABLE_Y + 8, w, 128);
        let (kind, label) = items[i];
        let on = open == Some(i);
        let face = if on { Face::SansBold } else { Face::Sans };
        if on {
            block(c, Rect::new(r.x + r.w / 2 - 110, r.y, 220, 12), INK);
        }
        let all = SIZE + 16.0 + measure(f, face, 31.0, label);
        let x = r.x as f32 + (r.w as f32 - all) / 2.0;
        let cy = r.y as f32 + r.h as f32 / 2.0;
        icon(c, kind, x, cy - SIZE / 2.0, SIZE, INK);
        text_mid(f, c, face, 31.0, x + SIZE + 16.0, cy, label, INK);
        r
    })
}

/// Equal places in a row, 156 px high under a line of 3 px at `y`: an
/// icon over its label. Used by the reader's bar and by the sheet of a
/// held book. The place that is `on` is black.
pub fn cells(
    f: &mut Fonts,
    c: &mut Canvas,
    y: i32,
    items: &[(Icon, &str)],
    on: Option<usize>,
    dividers: bool,
) -> Vec<Rect> {
    block(c, Rect::new(0, y, W, BAR_H), PAPER);
    block(c, Rect::new(0, y, W, 3), INK);
    let n = items.len().max(1) as i32;
    let mut out = Vec::with_capacity(items.len());
    for (i, (kind, label)) in items.iter().enumerate() {
        let i_ = i as i32;
        let (x0, x1) = (W * i_ / n, W * (i_ + 1) / n);
        let r = Rect::new(x0, y + 3, x1 - x0, BAR_H - 3);
        let ink = if on == Some(i) {
            block(c, r, INK);
            PAPER
        } else {
            INK
        };
        if dividers && i > 0 {
            block(c, Rect::new(x0, r.y, 2, r.h), LIGHT);
        }
        let cx = r.x as f32 + r.w as f32 / 2.0;
        // Icon 44, gap 12, line 29.7: 85.7 px in the middle of 156.
        let top = r.y as f32 + 35.2;
        icon(c, *kind, cx - SIZE / 2.0, top, SIZE, ink);
        let s = cut(f, Face::SansBold, 27.0, label, r.w as f32 - 12.0);
        text_centre(f, c, Face::SansBold, 27.0, cx, top + 56.0, 29.7, &s, ink);
        out.push(r);
    }
    out
}

/// The reader's bar at the bottom: six places, the open one black.
pub fn bar(
    f: &mut Fonts,
    c: &mut Canvas,
    items: &[(Icon, &str); 6],
    on: Option<usize>,
) -> [Rect; 6] {
    let v = cells(f, c, H - BAR_H, items, on, true);
    std::array::from_fn(|i| v[i])
}

/// A white sheet `h` px high at the bottom, under a black line of 8 px
/// (part of `h`). Returns the top of its inside.
pub fn sheet(c: &mut Canvas, h: i32) -> i32 {
    block(c, Rect::new(0, H - h, W, h), PAPER);
    block(c, Rect::new(0, H - h, W, 8), INK);
    H - h + 8
}

/// What stands beside the title of a submenu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Head<'a> {
    None,
    /// The name of the book, in second ink.
    Sub(&'a str),
    /// Two or more pages of the submenu; the open one is underlined.
    Tabs(&'a [&'a str], usize),
}

/// A submenu above the reader's bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame<'a> {
    pub title: &'a str,
    pub head: Head<'a>,
    /// Height of the body between the head and the pager or bar.
    pub body: i32,
    /// Page and pages; the pager is drawn only when there is more than one.
    pub pages: Option<(usize, usize)>,
}

/// Where the parts of a [`Frame`] are.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameRects {
    pub close: Rect,
    pub tabs: Vec<Rect>,
    /// 1276 px wide: the text column of the submenu.
    pub body: Rect,
    pub previous: Option<Rect>,
    pub next: Option<Rect>,
    /// The whole sheet, bar included.
    pub all: Rect,
}

/// Draws the frame of a submenu (not its bar: see [`bar`]).
pub fn frame(f: &mut Fonts, c: &mut Canvas, d: &Frame) -> FrameRects {
    let paged = d.pages.filter(|p| p.1 > 1);
    let h = 8 + 118 + d.body + if paged.is_some() { 132 } else { 0 } + BAR_H;
    let top = sheet(c, h);
    let t = top as f32;
    let tw = text(
        f,
        c,
        Face::SerifBold,
        44.0,
        64.0,
        t + 22.0,
        70.0,
        d.title,
        INK,
    );
    let x = 64.0 + tw + 40.0;
    let mut tabs = Vec::new();
    match d.head {
        Head::None => {}
        Head::Sub(s) => {
            one(
                f,
                c,
                Face::Sans,
                29.0,
                x,
                t + 1.0,
                112.0,
                1220.0 - x,
                s,
                SECOND,
            );
        }
        Head::Tabs(names, on) => {
            let mut pen = x;
            for (i, s) in names.iter().enumerate() {
                let face = if i == on { Face::SansBold } else { Face::Sans };
                let w = measure(f, face, 33.0, s).max(190.0);
                let r = Rect::new(pen as i32, top + 14, w.round() as i32, 100);
                if i == on {
                    block(c, Rect::new(r.x, r.bottom() - 14, r.w, 14), INK);
                }
                text(f, c, face, 33.0, pen, r.y as f32, 100.0, s, INK);
                tabs.push(r);
                pen += w + 36.0;
            }
        }
    }
    let close = Button::sign(Icon::Close).draw(f, c, 1260, top + 5);
    block(c, Rect::new(0, top + 114, W, 4), INK);
    let body = Rect::new(64, top + 118, W - 128, d.body);
    let (previous, next) = match paged {
        Some((at, n)) => pager(f, c, 64, W - 64, body.bottom() + 14, at, n),
        None => (None, None),
    };
    FrameRects {
        close,
        tabs,
        body,
        previous,
        next,
        all: Rect::new(0, H - h, W, h),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::page;

    #[test]
    fn frames_stand_where_the_prototype_has_them() {
        let mut f = Fonts::new();
        let mut c = page();
        let d = Frame {
            title: "Text",
            head: Head::Tabs(&["Letters and lines", "Page"], 0),
            body: 710,
            pages: None,
        };
        let r = frame(&mut f, &mut c, &d);
        assert_eq!(r.all, Rect::new(0, 877, 1404, 995));
        assert_eq!(r.body, Rect::new(64, 1003, 1276, 710));
        assert_eq!(r.close, Rect::new(1260, 890, 104, 104));
        assert!((r.tabs[0].x - 202).abs() <= 2, "{:?}", r.tabs);
        assert!((r.tabs[1].x - 513).abs() <= 3, "{:?}", r.tabs);
        assert_eq!(r.tabs[1].w, 190);
        let paged = Frame {
            pages: Some((0, 2)),
            ..d
        };
        let r = frame(&mut f, &mut c, &paged);
        assert!(r.previous.is_none() && r.next.is_some());
        assert_eq!(r.all.y, 745);
    }

    #[test]
    fn bars_fill_the_width() {
        let mut f = Fonts::new();
        let mut c = page();
        let b = bottom_bar(&mut f, &mut c, Some(1));
        assert_eq!((b[0].x, b[3].right()), (0, W));
        assert_eq!(c.pixels[(1746 * W + 526) as usize], 0, "the mark");
        assert_eq!(c.pixels[(1746 * W + 175) as usize], 255);
        let six = [(Icon::Home, "Home"); 6];
        let b = bar(&mut f, &mut c, &six, Some(4));
        assert_eq!((b[0].x, b[5].right(), b[0].y), (0, W, 1716));
        assert_eq!(c.pixels[(1720 * W + b[4].x + 20) as usize], 0);
    }
}

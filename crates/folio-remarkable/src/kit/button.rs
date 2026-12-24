//! Buttons, choices side by side, the size stepper and the pager.

use folio_layout::{Canvas, Face, Fonts};

use super::icon::{icon, Icon, SIZE};
use super::path::{fill, stroke, Path, Stroke};
use super::text::{cut, measure, text_centre, text_mid};
use super::{block, Rect, INK, PAPER, RULE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Normal,
    Main,
    Quiet,
    Off,
}

/// A button: outlined, black (the main action), without a frame, or
/// dashed (cannot be used now). Its width follows its label unless set.
///
/// `Button::new("Next").after(Icon::Right).off(last).draw(f, c, x, y)`
#[derive(Debug, Clone)]
pub struct Button<'a> {
    label: &'a str,
    before: Option<Icon>,
    after: Option<Icon>,
    look: Look,
    px: f32,
    h: i32,
    pad: f32,
    gap: f32,
    width: Option<i32>,
    left: bool,
    /// Face and size of the label, when it is not the button's own.
    face: Face,
}

impl<'a> Button<'a> {
    pub fn new(label: &'a str) -> Self {
        Button {
            label,
            before: None,
            after: None,
            look: Look::Normal,
            px: 32.0,
            h: 104,
            pad: 34.0,
            gap: 16.0,
            width: None,
            left: false,
            face: Face::SansBold,
        }
    }
    /// Only an icon, without a frame: the close cross.
    pub fn sign(icon: Icon) -> Self {
        Button::new("").icon(icon).quiet().pad(0.0)
    }
    /// The icon before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.before = Some(icon);
        self
    }
    /// The icon after the label.
    pub fn after(mut self, icon: Icon) -> Self {
        self.after = Some(icon);
        self
    }
    /// Black, white letters.
    pub fn main(self) -> Self {
        self.on(true)
    }
    /// Black when `on`.
    pub fn on(mut self, on: bool) -> Self {
        if on {
            self.look = Look::Main;
        }
        self
    }
    /// No frame.
    pub fn quiet(mut self) -> Self {
        self.look = Look::Quiet;
        self.pad = 18.0;
        self
    }
    /// Dashed and gray when `off`. The screen must not give it a touch
    /// area then.
    pub fn off(mut self, off: bool) -> Self {
        if off {
            self.look = Look::Off;
        }
        self
    }
    /// 72 px high, letters 28 px.
    pub fn small(mut self) -> Self {
        (self.h, self.px, self.pad) = (72, 28.0, 18.0);
        self
    }
    /// A ribbon with a page number in the tools.
    pub fn chip(mut self) -> Self {
        (self.pad, self.gap) = (22.0, 8.0);
        self
    }
    pub fn pad(mut self, pad: f32) -> Self {
        self.pad = pad;
        self
    }
    pub fn high(mut self, h: i32) -> Self {
        self.h = h;
        self
    }
    pub fn px(mut self, px: f32) -> Self {
        self.px = px;
        self
    }
    pub fn face(mut self, face: Face) -> Self {
        self.face = face;
        self
    }
    /// A set width; a longer label is cut with "…".
    pub fn wide(mut self, w: i32) -> Self {
        self.width = Some(w);
        self
    }
    /// The label stands at the left, not in the middle.
    pub fn left(mut self) -> Self {
        self.left = true;
        self
    }

    fn icons_w(&self) -> f32 {
        let n = usize::from(self.before.is_some()) + usize::from(self.after.is_some());
        let gaps = if self.label.is_empty() {
            n.max(1) - 1
        } else {
            n
        };
        n as f32 * SIZE + gaps as f32 * self.gap
    }

    /// Its width in pixels.
    pub fn width(&self, f: &mut Fonts) -> i32 {
        self.width.unwrap_or_else(|| {
            let inner = self.icons_w() + measure(f, self.face, self.px, self.label);
            ((inner + 2.0 * self.pad + 8.0).round() as i32).max(self.h)
        })
    }

    /// The label as it fits `w` pixels: whole in a button of its own width.
    fn shown(&self, f: &mut Fonts, w: i32) -> String {
        let room = w as f32 - 2.0 * self.pad.max(4.0) - 8.0 - self.icons_w();
        // The width was rounded to whole pixels.
        cut(f, self.face, self.px, self.label, room.max(20.0) + 1.0)
    }

    /// Draws it with its corner at `(x, y)`. Returns its place.
    pub fn draw(&self, f: &mut Fonts, c: &mut Canvas, x: i32, y: i32) -> Rect {
        let r = Rect::new(x, y, self.width(f), self.h);
        let ink = match self.look {
            Look::Main => {
                fill(c, &frame_path(r, 0.0), INK);
                PAPER
            }
            Look::Off => RULE,
            _ => INK,
        };
        match self.look {
            Look::Normal => {
                fill(c, &frame_path(r, 0.0), PAPER);
                stroke(c, &frame_path(r, 2.0), Stroke::sharp(4.0), INK);
            }
            Look::Off => {
                fill(c, &frame_path(r, 0.0), PAPER);
                stroke(c, &frame_path(r, 2.0), Stroke::dashed(4.0, 8.0, 6.0), RULE);
            }
            _ => {}
        }
        let label = self.shown(f, r.w);
        let lw = if label.is_empty() {
            0.0
        } else {
            measure(f, self.face, self.px, &label)
        };
        let mut pen = r.x as f32 + self.pad + 4.0;
        if !self.left {
            pen = r.x as f32 + (r.w as f32 - lw - self.icons_w()) / 2.0;
        }
        let cy = r.y as f32 + r.h as f32 / 2.0;
        if let Some(i) = self.before {
            icon(c, i, pen, cy - SIZE / 2.0, SIZE, ink);
            pen += SIZE + self.gap;
        }
        if !label.is_empty() {
            text_mid(f, c, self.face, self.px, pen, cy, &label, ink);
            pen += lw + self.gap;
        }
        if let Some(i) = self.after {
            icon(c, i, pen, cy - SIZE / 2.0, SIZE, ink);
        }
        r
    }

    /// [`Button::draw`] with its right edge at `right`.
    pub fn draw_right(&self, f: &mut Fonts, c: &mut Canvas, right: i32, y: i32) -> Rect {
        let w = self.width(f);
        self.draw(f, c, right - w, y)
    }
}

fn frame_path(r: Rect, inset: f32) -> Path {
    let (w, h) = (r.w as f32 - 2.0 * inset, r.h as f32 - 2.0 * inset);
    Path::rounded(r.x as f32 + inset, r.y as f32 + inset, w, h, 10.0 - inset)
}

/// Choices side by side, 106 px high (72 when `small`); the one that is
/// `on` is black. Labels may have their own face ("Book", "Clear",
/// "Kids"). Returns one place for each.
pub fn seg(
    f: &mut Fonts,
    c: &mut Canvas,
    x: i32,
    y: i32,
    items: &[(&str, Face)],
    on: Option<usize>,
    small: bool,
) -> Vec<Rect> {
    let (h, px) = if small { (72, 28.0) } else { (106, 30.0) };
    let mut out = Vec::with_capacity(items.len());
    let mut pen = x as f32 + 4.0;
    // Bold, where the letters have it.
    let items: Vec<(&str, Face)> = items
        .iter()
        .map(|(s, face)| match face {
            Face::Sans => (*s, Face::SansBold),
            Face::Serif => (*s, Face::SerifBold),
            _ => (*s, *face),
        })
        .collect();
    for (i, (s, face)) in items.iter().enumerate() {
        let line = if i > 0 { 3.0 } else { 0.0 };
        let w = (measure(f, *face, px, s) + 56.0 + line).max(100.0);
        let r = Rect::new(
            pen.round() as i32,
            y + 4,
            (pen + w).round() as i32 - pen.round() as i32,
            h - 8,
        );
        pen += w;
        out.push(r);
    }
    let all = Rect::new(x, y, pen.round() as i32 + 4 - x, h);
    fill(c, &frame_path(all, 0.0), INK);
    fill(
        c,
        &Path::rounded(
            all.x as f32 + 4.0,
            all.y as f32 + 4.0,
            all.w as f32 - 8.0,
            all.h as f32 - 8.0,
            6.0,
        ),
        PAPER,
    );
    for (i, ((s, face), r)) in items.iter().zip(&out).enumerate() {
        let black = on == Some(i);
        if black {
            // The outer corners stay round.
            block(c, Rect::new(r.x, r.y, r.w, r.h), INK);
        } else if i > 0 {
            block(c, Rect::new(r.x, r.y, 3, r.h), INK);
        }
        let ink = if black { PAPER } else { INK };
        let cx = r.x as f32 + r.w as f32 / 2.0 + if i > 0 { 1.5 } else { 0.0 };
        text_centre(f, c, *face, px, cx, r.y as f32, r.h as f32, s, ink);
    }
    // Touch areas run to the outer edge.
    for r in &mut out {
        (r.y, r.h) = (y, h);
    }
    out
}

/// "A −", bars that show the size, "A +". `at` of `n` is chosen; `name`
/// stands after it ("Whole page" in a PDF). Row centre at `cy`. Returns
/// the smaller and larger buttons; a button at the end of its range is
/// dashed and `None`.
pub fn stepper(
    f: &mut Fonts,
    c: &mut Canvas,
    x: i32,
    cy: i32,
    at: usize,
    n: usize,
    name: Option<&str>,
) -> (Option<Rect>, Option<Rect>) {
    let letter = |f: &mut Fonts, c: &mut Canvas, x: i32, px: f32, sign: Icon, off: bool| {
        let w = measure(f, Face::SerifBold, px, "A");
        let r = Button::new("")
            .off(off)
            .wide((w + 136.0).round() as i32)
            .draw(f, c, x, cy - 52);
        let ink = if off { RULE } else { INK };
        text_mid(
            f,
            c,
            Face::SerifBold,
            px,
            x as f32 + 38.0,
            cy as f32,
            "A",
            ink,
        );
        let ix = x as f32 + 38.0 + w + 16.0;
        icon(c, sign, ix, cy as f32 - SIZE / 2.0, SIZE, ink);
        r
    };
    let less = letter(f, c, x, 30.0, Icon::Minus, at == 0);
    let mut pen = less.right() + 30;
    for k in 0..n as i32 {
        let h = 18 + k * 6;
        let r = Rect::new(pen, cy + 30 - h, 26, h);
        block(c, r, INK);
        if k > at as i32 {
            block(c, r.grow(-4), PAPER);
        }
        pen += 38;
    }
    let more = letter(f, c, pen + 18, 48.0, Icon::Plus, at + 1 >= n);
    if let Some(s) = name {
        let x = more.right() as f32 + 30.0;
        text_mid(f, c, Face::Sans, 30.0, x, cy as f32, s, INK);
    }
    ((at > 0).then_some(less), (at + 1 < n).then_some(more))
}

/// Previous, "2 of 5", Next between `x0` and `x1`, 104 px high. A place
/// is `None` when there is no page that way.
#[allow(clippy::too_many_arguments)]
pub fn pager(
    f: &mut Fonts,
    c: &mut Canvas,
    x0: i32,
    x1: i32,
    y: i32,
    page: usize,
    pages: usize,
) -> (Option<Rect>, Option<Rect>) {
    let (first, last) = (page == 0, page + 1 >= pages);
    let prev = Button::new("Previous").icon(Icon::Left).off(first);
    let next = Button::new("Next").after(Icon::Right).off(last);
    let p = prev.draw(f, c, x0, y);
    let n = next.draw_right(f, c, x1, y);
    let cx = (p.right() + n.x) as f32 / 2.0;
    let s = format!("{} of {}", page + 1, pages);
    text_centre(f, c, Face::SansBold, 32.0, cx, y as f32, 104.0, &s, INK);
    ((!first).then_some(p), (!last).then_some(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kit::page;

    #[test]
    fn a_button_of_its_own_width_shows_its_whole_label() {
        let mut f = Fonts::new();
        for label in [
            "Go on",
            "Add books",
            "On",
            "Small",
            "Close Folio",
            "पढ़ना जारी रखें",
        ] {
            for b in [
                Button::new(label),
                Button::new(label).small(),
                Button::new(label).chip().icon(Icon::Mark),
                Button::new(label).icon(Icon::Plus).after(Icon::Right),
            ] {
                let w = b.width(&mut f);
                assert_eq!(b.shown(&mut f, w), label);
                assert!(b.shown(&mut f, w - 30).chars().count() < label.chars().count());
            }
        }
    }

    #[test]
    fn widths_match_the_prototype() {
        let mut f = Fonts::new();
        // Measured in Chromium: 344.4, 281.7, 206.1, 122.3.
        for (b, w) in [
            (Button::new("Home screen").icon(Icon::Home), 344),
            (Button::new("All books").icon(Icon::Books), 282),
            (Button::new("Rest").icon(Icon::Moon), 206),
            (Button::new("8").icon(Icon::MarkOn).chip(), 122),
            (Button::sign(Icon::Close), 104),
        ] {
            assert!(
                (b.width(&mut f) - w).abs() <= 2,
                "{b:?}: {}",
                b.width(&mut f)
            );
        }
        let mut c = page();
        let on = Face::SansBold;
        let l = [
            ("Most on a page", on),
            ("Balanced", on),
            ("Easy to read", on),
        ];
        let r = seg(&mut f, &mut c, 300, 1007, &l, Some(1), false);
        assert!((r[2].right() - 1025).abs() <= 2, "{r:?}");
        assert!((r[1].x - 588).abs() <= 2, "{r:?}");
    }

    #[test]
    fn a_long_label_stays_inside_and_a_button_that_is_off_is_dashed() {
        let mut f = Fonts::new();
        let mut c = page();
        let r = Button::new("मराठी, गोष्टी, आणखी एक फार मोठे नाव")
            .icon(Icon::Books)
            .left()
            .wide(400)
            .draw(&mut f, &mut c, 100, 100);
        assert_eq!(r, Rect::new(100, 100, 400, 104));
        assert!((501..700).all(|x| c.pixels[152 * 1404 + x] == 255));
        let (p, n) = pager(&mut f, &mut c, 64, 1340, 400, 0, 3);
        assert!(p.is_none() && n.is_some());
        let row = &c.pixels[401 * 1404 + 80..401 * 1404 + 240];
        assert!(row.contains(&255) && row.iter().any(|&v| v < 160));
    }

    #[test]
    fn the_stepper_stops_at_its_ends() {
        let mut f = Fonts::new();
        let mut c = page();
        assert!(stepper(&mut f, &mut c, 300, 600, 0, 8, None).0.is_none());
        let (a, b) = stepper(&mut f, &mut c, 300, 600, 7, 8, None);
        assert!(a.is_some() && b.is_none());
        let (a, b) = stepper(&mut f, &mut c, 300, 600, 2, 8, None);
        // 158.6 wide at 300, then 172.2 wide at 810.6.
        assert!((a.unwrap().w - 159).abs() <= 2);
        assert!((b.unwrap().x - 811).abs() <= 2 && (b.unwrap().w - 172).abs() <= 2);
    }
}

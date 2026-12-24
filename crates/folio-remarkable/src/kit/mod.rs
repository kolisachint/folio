//! The drawing kit of version 6: icons, buttons, bars, frames and the
//! small shapes every screen is made of.
//!
//! Everything here is a pure function over a [`Canvas`] of 1404 x 1872
//! ([`W`], [`H`]; the app fits it to other panels). Nothing knows what a
//! tap means: a piece returns the [`Rect`]s it drew, and the screen gives
//! them their action. Numbers come from
//! `remarkable/prototype/folio-rm-v6.html`, measured in a browser.

use folio_layout::Canvas;

pub mod bars;
pub mod button;
pub mod icon;
pub mod path;
pub mod qr;
pub mod shapes;
pub mod text;

pub use bars::{bar, bottom_bar, frame, sheet, Frame, FrameRects, Head, BAR_H};
pub use button::{pager, seg, stepper, Button};
pub use icon::{icon, Icon};

/// The page, in pixels.
pub const W: i32 = 1404;
pub const H: i32 = 1872;

/// Ink, second ink, rules, light rules, marks behind text, paper.
pub const INK: u8 = 0;
pub const SECOND: u8 = 0x44;
pub const RULE: u8 = 0x77;
pub const LIGHT: u8 = 0x99;
pub const MARK: u8 = 0xcc;
pub const PAPER: u8 = 255;

/// A touch area or a place on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const PAGE: Rect = Rect::new(0, 0, W, H);

    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    /// The smallest rectangle around both.
    pub fn union(&self, o: Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }
    /// Grown by `d` on every side.
    pub fn grow(&self, d: i32) -> Rect {
        Rect::new(self.x - d, self.y - d, self.w + 2 * d, self.h + 2 * d)
    }
}

/// A blank page.
pub fn page() -> Canvas {
    Canvas::new(W as u32, H as u32)
}

/// Fills a rectangle.
pub fn block(c: &mut Canvas, r: Rect, v: u8) {
    c.fill_rect(r.x, r.y, r.w.max(0) as u32, r.h.max(0) as u32, v);
}

/// Swaps black and white in a rectangle: a pressed button.
pub fn invert(c: &mut Canvas, r: Rect) {
    let x0 = r.x.clamp(0, c.width as i32) as usize;
    let x1 = r.right().clamp(0, c.width as i32) as usize;
    for y in r.y.max(0)..r.bottom().min(c.height as i32) {
        let row = y as usize * c.width as usize;
        for p in &mut c.pixels[row + x0..row + x1.max(x0)] {
            *p = 255 - *p;
        }
    }
}

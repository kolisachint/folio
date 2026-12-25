//! What answers a finger before the work is done, and the small movements:
//! a pressed button, a cover that opens, a sent book that lands, the sky
//! when Folio starts.
//!
//! None of it may cost time. A step is drawn only when it is due anyway:
//! between messages, or between two pieces of work that go on as fast as
//! without it. A finger ends every movement at once. The last picture of a
//! movement is always a clean one.

use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use folio_layout::Canvas;

use super::{diff_rect, App, Box4, STEP};
use crate::art::moves::{book_lands, cover_opens, union, SKY_STEPS};
use crate::art::store::TILE;
use crate::art::{sky, sky_rect};
use crate::kit::{self, page, Rect, H, PAPER, W};
use crate::link::{rect_union, Link, Recv};
use crate::proto::{Msg, MODE_ANIMATION, MODE_CONTENT, MODE_UI, PRESENTED};
use crate::screens::home::Sky;
use crate::screens::{covers, submenu, Act, Hit};

/// A cover is outlined when a finger rests on it this long, so that a swipe
/// over the covers changes nothing.
const REST: Duration = Duration::from_millis(120);
/// Inside a button's border, and round its corners.
const BORDER: i32 = 4;
const CORNER: i32 = 10;
/// Round a pressed cover or spine.
const OUTLINE: i32 = 8;

enum Moving {
    /// The step shown.
    Sky(Sky, usize),
    /// A spine falls to `place`; the step shown last, if any.
    Lands {
        spine: Canvas,
        place: Rect,
        at: usize,
    },
}

#[derive(Default)]
pub(super) struct Motion {
    /// Only the real run moves and shows pressed buttons.
    pub on: bool,
    moving: Option<Moving>,
    last: Option<Instant>,
    /// The sky rises: it is not drawn whole yet.
    rising: bool,
    /// The place of a pressed button, and the picture without it.
    pressed: Option<(Rect, Canvas)>,
    /// A cover under a finger that has not rested on it for long.
    touched: Option<(Rect, Instant)>,
    /// The cover or spine that was tapped.
    pub from: Option<Rect>,
    /// Messages that came while a book was opened.
    pub later: VecDeque<Msg>,
}

impl Motion {
    /// How much of the sky to draw on Home.
    pub fn sky(&self) -> f32 {
        match &self.moving {
            Some(Moving::Sky(_, n)) => SKY_STEPS[*n],
            _ if self.rising => SKY_STEPS[0],
            _ => 1.0,
        }
    }

    /// When the next step of a movement, or the outline of a resting
    /// cover, is due; `None` when nothing is moving.
    pub(super) fn due_at(&self, now: Instant) -> Option<Instant> {
        let mut due: Option<Instant> = None;
        if self.moving.is_some() {
            due = Some(self.last.map_or(now, |t| t + STEP));
        }
        if let Some((_, at)) = self.touched {
            let t = at + REST;
            due = Some(due.map_or(t, |d| d.min(t)));
        }
        due
    }

    fn due(&self, now: Instant) -> bool {
        self.last
            .is_none_or(|t| now.saturating_duration_since(t) >= STEP)
    }
}

impl<L: Link> App<L> {
    // ------------------------------------------------------ pressed buttons

    /// A finger or the pen came down.
    pub(super) fn press_down(&mut self, x: i32, y: i32) -> io::Result<()> {
        self.end_motion()?;
        if !self.motion.on || self.reading() {
            return Ok(());
        }
        let Some(h) = self.hit(x, y) else {
            return Ok(());
        };
        match h {
            // These move with the finger, or are no button.
            Hit {
                act: Act::Menus(submenu::Act::Scrub) | Act::Mark,
                ..
            } => Ok(()),
            Hit { hold: Some(_), .. } => {
                self.motion.touched = Some((h.rect, self.now()));
                Ok(())
            }
            _ => self.show_pressed(h.rect, false),
        }
    }

    fn show_pressed(&mut self, r: Rect, book: bool) -> io::Result<()> {
        // One copy only, to put the button back: the picture on the
        // panel is changed in place, not cloned again to present it.
        let Some(was) = self.shown.clone() else {
            return Ok(());
        };
        let out = {
            let Some(c) = self.shown.as_mut() else {
                return Ok(());
            };
            if book {
                let o = OUTLINE;
                kit::block(c, Rect::new(r.x - o, r.y - o, r.w + 2 * o, o), 0);
                kit::block(c, Rect::new(r.x - o, r.bottom(), r.w + 2 * o, o), 0);
                kit::block(c, Rect::new(r.x - o, r.y, o, r.h), 0);
                kit::block(c, Rect::new(r.right(), r.y, o, r.h), 0);
                clip(Rect::new(r.x - o, r.y - o, r.w + 2 * o, r.h + 2 * o))
            } else {
                invert_button(c, r);
                clip(r)
            }
        };
        self.turns.end_sweep();
        self.present_shown(out, MODE_UI)?;
        self.motion.pressed = Some((out, was));
        Ok(())
    }

    /// The finger moved on, or its tap did nothing: the button is as it was.
    pub(super) fn unpress(&mut self) -> io::Result<()> {
        self.motion.touched = None;
        match self.motion.pressed.take() {
            Some((r, mut was)) => {
                self.turns.end_sweep();
                // Put the picture back by swapping, not by cloning it
                // into a present.
                let swapped = match self.shown.as_mut() {
                    Some(shown) => {
                        std::mem::swap(shown, &mut was);
                        true
                    }
                    None => false,
                };
                match swapped {
                    true => self.present_shown(r, MODE_UI),
                    false => self.present(was, Some(box4(r)), MODE_UI),
                }
            }
            None => Ok(()),
        }
    }

    /// Any other picture took the place of the pressed button.
    pub(super) fn pressed_is_gone(&mut self) {
        self.motion.pressed = None;
        self.motion.touched = None;
    }

    // ------------------------------------------------------------ movements

    /// A step, when it is time for one.
    pub(super) fn motion_idle(&mut self) -> io::Result<()> {
        let now = self.now();
        if let Some((r, at)) = self.motion.touched {
            if now.saturating_duration_since(at) >= REST {
                self.motion.touched = None;
                self.show_pressed(r, true)?;
            }
        }
        if self.motion.moving.is_none() || !self.motion.due(now) || self.presenter.has_outstanding()
        {
            return Ok(());
        }
        self.motion.last = Some(now);
        self.move_on(false)
    }

    /// The next step of the movement under way; all the rest at once when
    /// `end`.
    fn move_on(&mut self, end: bool) -> io::Result<()> {
        match self.motion.moving.take() {
            None => Ok(()),
            Some(Moving::Sky(s, n)) => {
                let last = SKY_STEPS.len() - 1;
                let n = if end { last } else { n + 1 };
                let (cx, cy, r) = s.disc;
                let part = clip(sky_rect(cx, cy, r));
                if n == last {
                    // The finished sky is drawn whole. The steps below
                    // blit what stands in front of the disc back over
                    // each new step, and its box holds a margin of the
                    // first step's sky round it (the empty card is
                    // inset in its box): those margins would keep the
                    // first sky forever.
                    self.draw_base();
                } else {
                    // Drawn aside: only the disc is new, not what stands there.
                    let mut c = page();
                    sky(&mut c, cx, cy, r, s.part, SKY_STEPS[n]);
                    blit(&mut c, &self.base, s.front);
                    blit(&mut self.base, &c, part);
                    self.motion.moving = Some(Moving::Sky(s, n));
                }
                let c = self.compose();
                let mode = if n < last {
                    MODE_ANIMATION
                } else {
                    MODE_CONTENT
                };
                // `shown` becomes this whole picture, so its rectangle
                // must cover everything in it that the panel has not
                // got: the disc, and anything that arrived while the
                // sky was rising (a title, a cover) outside it.
                let rect = match self.shown.as_ref().and_then(|o| diff_rect(o, &c)) {
                    Some(d) => rect_union(box4(part), d),
                    None => box4(part),
                };
                self.present(c, Some(rect), mode)
            }
            Some(Moving::Lands { spine, place, at }) => {
                let steps = book_lands(place);
                if end || at >= steps.len() {
                    // It lies. Everything it fell past is drawn clean:
                    // the base back over the whole path, in place.
                    let all = steps.iter().map(|s| s.place).fold(place, union);
                    let all = clip(all);
                    let shown = match self.shown.as_mut() {
                        Some(shown) => {
                            blit(shown, &self.base, all);
                            true
                        }
                        None => false,
                    };
                    match shown {
                        true => self.present_shown(all, MODE_CONTENT),
                        false => {
                            let c = self.compose();
                            self.present(c, None, MODE_CONTENT)
                        }
                    }
                } else {
                    let step = steps[at];
                    let part = clip(step.dirty);
                    if self.shown.is_none() {
                        let mut c = self.compose();
                        kit::block(&mut c, place, PAPER);
                        put(&mut c, &spine, step.place.x, step.place.y);
                        self.motion.moving = Some(Moving::Lands {
                            spine,
                            place,
                            at: at + 1,
                        });
                        return self.present(c, None, MODE_ANIMATION);
                    }
                    // The base back where it was, the spine's place
                    // emptied, the spine where it has fallen to: the
                    // picture on the panel changed in place.
                    {
                        let Some(shown) = self.shown.as_mut() else {
                            return Ok(());
                        };
                        blit(shown, &self.base, part);
                        kit::block(shown, place, PAPER);
                        put(shown, &spine, step.place.x, step.place.y);
                    }
                    self.motion.moving = Some(Moving::Lands {
                        spine,
                        place,
                        at: at + 1,
                    });
                    self.present_shown(part, MODE_ANIMATION)
                }
            }
        }
    }

    /// A finger came, or another picture: the movement is over.
    pub(super) fn end_motion(&mut self) -> io::Result<()> {
        self.motion.rising = false;
        self.move_on(true)
    }

    pub(super) fn is_moving(&self) -> bool {
        self.motion.moving.is_some()
    }

    /// Another screen: nothing goes on for the old one.
    pub(super) fn drop_motion(&mut self) {
        self.motion.moving = None;
        self.motion.from = None;
        self.pressed_is_gone();
    }

    /// Home is shown for the first time.
    pub(super) fn start_sky(&mut self) {
        self.motion.rising = self.motion.on;
    }

    /// Home was drawn; `sky` is where its sky is.
    pub(super) fn sky_drawn(&mut self, sky: Sky) {
        if std::mem::take(&mut self.motion.rising) {
            self.motion.moving = Some(Moving::Sky(sky, 0));
            self.motion.last = Some(self.now());
        }
    }

    /// The screen has a new spine in `place`; it falls there. The rest of
    /// the new picture is shown at once.
    pub(super) fn drop_book(&mut self, place: Rect) -> io::Result<()> {
        self.stale = false;
        self.draw_base();
        let mut c = self.compose();
        if !self.motion.on || self.shown.is_none() {
            return self.present_changes(c, MODE_CONTENT);
        }
        let mut spine = Canvas::new(place.w.max(1) as u32, place.h.max(1) as u32);
        scale(&mut spine, Rect::new(0, 0, place.w, place.h), &c, place);
        kit::block(&mut c, place, PAPER);
        self.motion.moving = Some(Moving::Lands {
            spine,
            place,
            at: 0,
        });
        self.motion.last = None;
        let changed = self.shown.as_ref().and_then(|old| diff_rect(old, &c));
        match changed {
            Some(r) => self.present(c, Some(r), MODE_CONTENT),
            None => Ok(()),
        }
    }

    /// A book opens: its cover comes nearer while the book is read. `None`
    /// when it was not opened from its cover.
    pub(super) fn cover_lifts(&mut self, rel: &str) -> io::Result<Option<Lifting>> {
        let Some(from) = self.motion.from.take().filter(|_| self.motion.on) else {
            return Ok(None);
        };
        let Some(i) = self.lib.index(rel) else {
            return Ok(None);
        };
        if self.lib.knows(rel) && self.lib.entries[i].thick() == 0.0 {
            // Empty, damaged or locked: it will not open.
            return Ok(None);
        }
        let (w, h) = (TILE.0 as i32, TILE.1 as i32);
        let mut src = Canvas::new(TILE.0, TILE.1);
        let whole = Rect::new(0, 0, w, h);
        let from = if from.h > from.w {
            // The cover itself, without the words under it.
            let from = Rect::new(from.x, from.y, from.w, from.h.min(from.w * h / w));
            scale(&mut src, whole, &self.base, from);
            from
        } else {
            let face = self.lib.face(i, Some(TILE));
            covers::cover(&mut self.fonts, &mut src, whole, &face);
            Rect::new(from.centre().0 - w / 2, from.centre().1 - h / 2, w, h)
        };
        let mut l = Lifting {
            cover: src,
            places: cover_opens(from, Rect::new(0, 0, W, H)).map(|s| s.place),
            next: 0,
        };
        self.lift(&mut l)?;
        Ok(Some(l))
    }

    /// The next step, if the one before has been seen.
    pub(super) fn lift(&mut self, l: &mut Lifting) -> io::Result<()> {
        // The last step is the page itself.
        if l.next + 1 >= l.places.len() {
            return Ok(());
        }
        self.pump()?;
        let now = self.now();
        if l.next > 0 && !self.motion.due(now) || self.presenter.has_outstanding() {
            return Ok(());
        }
        if self.shown.is_none() {
            return Ok(());
        }
        let to = l.places[l.next];
        self.pressed_is_gone();
        // The cover scaled onto the picture on the panel, in place:
        // presenting it clones nothing, as with the Sweep.
        {
            let Some(c) = self.shown.as_mut() else {
                return Ok(());
            };
            scale(
                c,
                to,
                &l.cover,
                Rect::new(0, 0, TILE.0 as i32, TILE.1 as i32),
            );
        }
        l.next += 1;
        self.motion.last = Some(now);
        self.present_shown(clip(to), MODE_ANIMATION)
    }

    /// Hears that a picture is on the panel, while a handler is still busy.
    /// Everything else is kept for later.
    fn pump(&mut self) -> io::Result<()> {
        while self.presenter.link.poll_ready() {
            match self.presenter.link.recv_msg_timeout(Duration::ZERO)? {
                Recv::Msg(m) if m.ty == PRESENTED => self.on_presented(m.f[0])?,
                Recv::Msg(m) => self.motion.later.push_back(m),
                // The end is still there for the run loop to read.
                Recv::Timeout | Recv::Eof => break,
            }
        }
        Ok(())
    }
}

/// A cover on its way to the whole page.
pub(super) struct Lifting {
    cover: Canvas,
    places: [Rect; 3],
    next: usize,
}

fn box4(r: Rect) -> Box4 {
    (r.x, r.y, r.w, r.h)
}

/// The part of `r` on the page.
fn clip(r: Rect) -> Rect {
    let (x0, y0) = (r.x.clamp(0, W), r.y.clamp(0, H));
    let (x1, y1) = (r.right().clamp(x0, W), r.bottom().clamp(y0, H));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

/// Black and white change places inside the border.
fn invert_button(c: &mut Canvas, r: Rect) {
    let r = Rect::new(
        r.x + BORDER,
        r.y + BORDER,
        r.w - 2 * BORDER,
        r.h - 2 * BORDER,
    );
    for row in 0..r.h {
        // How far the round corner reaches in on this row.
        let d = CORNER - row.min(r.h - 1 - row);
        let cut = if d > 0 {
            CORNER - f64::from(CORNER * CORNER - d * d).sqrt().round() as i32
        } else {
            0
        };
        kit::invert(c, Rect::new(r.x + cut, r.y + row, r.w - 2 * cut, 1));
    }
}

/// Copies `r` from one page to another.
fn blit(to: &mut Canvas, from: &Canvas, r: Rect) {
    let r = clip(r);
    let w = to.width as usize;
    if from.width != to.width || r.w == 0 {
        return;
    }
    for y in r.y..r.bottom().min(to.height as i32) {
        let row = y as usize * w;
        let part = row + r.x as usize..row + r.right() as usize;
        to.pixels[part.clone()].copy_from_slice(&from.pixels[part]);
    }
}

/// Lays a small picture at (`x`, `y`).
fn put(to: &mut Canvas, pic: &Canvas, x: i32, y: i32) {
    let (w, h) = (pic.width as i32, pic.height as i32);
    scale(to, Rect::new(x, y, w, h), pic, Rect::new(0, 0, w, h));
}

/// `part` of a picture stretched over `r`, fast and rough.
fn scale(to: &mut Canvas, r: Rect, pic: &Canvas, part: Rect) {
    if r.w <= 0 || r.h <= 0 || part.w <= 0 || part.h <= 0 {
        return;
    }
    let (tw, th) = (to.width as i32, to.height as i32);
    let (x0, x1) = (r.x.max(0), r.right().min(tw));
    let columns: Vec<usize> = (x0..x1)
        .map(|x| (part.x + (x - r.x) * part.w / r.w).clamp(0, pic.width as i32 - 1) as usize)
        .collect();
    for y in r.y.max(0)..r.bottom().min(th) {
        let sy = (part.y + (y - r.y) * part.h / r.h).clamp(0, pic.height as i32 - 1);
        let src = &pic.pixels[sy as usize * pic.width as usize..][..pic.width as usize];
        let at = (y * tw + x0) as usize;
        for (p, &x) in to.pixels[at..].iter_mut().zip(&columns) {
            *p = src[x];
        }
    }
}

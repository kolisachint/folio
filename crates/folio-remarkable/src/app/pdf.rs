//! Reading a PDF. The page, its zoom and its gestures are in
//! `crate::pdf_reader`; this module connects them to the screen.

use std::io;
use std::time::Instant;

use super::{App, Float, OpenBook, Sheet};
use crate::kit::{self, H, W};
use crate::link::Link;
use crate::pdf_reader::{on_a_page, zoom_label, Pane, TouchEffect};
use crate::proto::{MODE_ANIMATION, MODE_CONTENT, MODE_FULL};
use crate::screens::pdf::{self, Act};
use crate::screens::{read, Drawn, Hits, Screen};
use crate::state::{Fade, Weight};

#[derive(Default)]
pub(super) struct PdfArea {
    /// The zoom last named in a bubble.
    named: f32,
    /// Where the pages lie on the picture the panel has, on the one on its
    /// way there, and on the one that waits for it.
    seen: Option<View>,
    sent: Option<View>,
    waits: Option<Option<View>>,
}

/// Where the pages of a PDF lie on one picture.
#[derive(Debug, Clone, PartialEq)]
struct View {
    rel: String,
    pages: usize,
    panes: Vec<Pane>,
}

/// Run by the thread that draws PDF pages ahead: it gives way to the pen, the
/// screen and the taps.
pub(super) fn give_way() {
    // SAFETY: `setpriority` takes numbers only. On Linux, `who` 0 with
    // `PRIO_PROCESS` is the calling thread alone.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
    }
}

/// The page at a share of the scrub line, on which each page has an equal
/// part.
pub(super) fn page_at(share: f32, pages: usize) -> usize {
    let at = (share.clamp(0.0, 1.0) * pages as f32) as usize;
    at.min(pages.saturating_sub(1))
}

impl<L: Link> App<L> {
    pub(super) fn draw_pdf(&mut self) -> Drawn {
        let mut canvas = kit::page();
        let mut hits = Hits::new();
        let kept = self.bookmark_here().is_some();
        self.set_pdf_look();
        let Some((r, fonts)) = self.pdf_parts() else {
            return Drawn { canvas, hits };
        };
        r.draw(fonts, &mut canvas);
        let (picture, page) = (r.is_picture_book(), r.page());
        if self.write.on {
            self.draw_writing(&mut canvas, &mut hits);
        } else if !picture {
            pdf::around(&mut canvas, self.state.set.pdf_margin, kept);
            if self.write.wrote_on == Some(page) {
                read::undo(&mut self.fonts, &mut canvas, true, &mut hits);
            }
        }
        Drawn { canvas, hits }
    }

    /// Where the pages lie now, if a PDF is on screen.
    fn view_now(&mut self) -> Option<View> {
        if self.screen != Screen::Read {
            return None;
        }
        let (r, _) = self.pdf_parts()?;
        Some(View {
            rel: r.rel.clone(),
            pages: r.page_count(),
            panes: r.panes(),
        })
    }

    /// A picture goes to the panel, or waits until the one before is there.
    pub(super) fn view_presented(&mut self) {
        let view = self.view_now();
        match self.presenter.has_outstanding() {
            true => self.pdf.waits = Some(view),
            false => self.pdf.sent = view,
        }
    }

    /// The picture sent last is on the panel; one that waited is sent.
    pub(super) fn view_seen(&mut self) {
        self.pdf.seen = self.pdf.sent.take();
        if let Some(v) = self.pdf.waits.take() {
            self.pdf.sent = v;
        }
    }

    /// Where the pages lie on the picture in front of the owner. While a new
    /// one is still drawn that is the old one, and the pen writes on that.
    pub(super) fn seen_panes(&mut self) -> Vec<Pane> {
        let Some(now) = self.view_now() else {
            return Vec::new();
        };
        let old = self.pdf.seen.as_ref();
        match old.filter(|v| self.presenter.has_outstanding() && v.rel == now.rel) {
            // Pages come only after the one on screen, but any may have gone.
            Some(v) if v.pages > now.pages => Vec::new(),
            Some(v) => v.panes.clone(),
            None => now.panes,
        }
    }

    pub(super) fn set_pdf_look(&mut self) {
        let set = &self.state.set;
        let look = (
            set.pdf_margin.of_pdf(),
            set.weight == Weight::Dark,
            set.fade == Fade::Gray,
        );
        if let Some((r, _)) = self.pdf_parts() {
            r.set_look(look.0, look.1, look.2);
        }
    }

    pub(super) fn pdf_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Page(p) => self.pdf_go(p, true),
        }
    }

    /// One raw TOUCH message over a page that is read or written on.
    pub(super) fn pdf_touch(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        ms: i64,
    ) -> io::Result<()> {
        let button = self.hit(x, y).is_some();
        let Some((r, _)) = self.pdf_parts() else {
            return Ok(());
        };
        let e = r.on_touch(phase, id, x, y, ms, button);
        self.pdf_effect(e)
    }

    /// A tap that comes from the pen.
    pub(super) fn pdf_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        let e = self.pdf_parts().map(|(r, _)| r.tap(x, y));
        self.pdf_effect(e.unwrap_or(TouchEffect::None))
    }

    pub(super) fn pdf_turn(&mut self, forward: bool) -> io::Result<()> {
        let e = self.pdf_parts().map(|(r, _)| r.turn(forward));
        self.pdf_effect(e.unwrap_or(TouchEffect::None))
    }

    pub(super) fn pdf_effect(&mut self, e: TouchEffect) -> io::Result<()> {
        match e {
            TouchEffect::None => Ok(()),
            TouchEffect::Button(x, y) => self.on_tap(x, y),
            TouchEffect::Tools => self.open_tools(),
            TouchEffect::Mark => self.toggle_mark(),
            TouchEffect::Refresh => self.paper_refresh(),
            TouchEffect::GoHome => self.go(Screen::Home),
            TouchEffect::AtEnd(last) => {
                if last {
                    if let Some(rel) = self.rel() {
                        self.state.book_mut(&rel).finished = true;
                        self.dirty = true;
                    }
                    if self.pdf().is_some_and(|r| r.is_picture_book()) {
                        return self.go(Screen::End);
                    }
                }
                let s = match last {
                    true => "This is the last page",
                    false => "This is the first page",
                };
                self.say(s, 1100)
            }
            // The finger is already further on: drawing this place would only
            // put the page further behind it.
            TouchEffect::Moving if self.presenter.link.poll_ready() => Ok(()),
            // A place the helper is still drawing is shown when it is there.
            TouchEffect::Moving if !self.pdf_parts().is_some_and(|(r, _)| r.move_ready()) => Ok(()),
            TouchEffect::Moving => {
                let c = self.draw_pdf().canvas;
                self.present(c, None, MODE_ANIMATION)
            }
            TouchEffect::Zooming(zoom) => self.say(zoom_label(zoom), 5000),
            TouchEffect::Turned { forward, clean } => {
                self.pdf_moved();
                match (self.write.on, clean) {
                    (false, _) => self.show_turn(forward, clean)?,
                    (true, true) => self.show(MODE_FULL)?,
                    (true, false) => self.show(MODE_CONTENT)?,
                }
                self.save_sometimes();
                Ok(())
            }
            TouchEffect::Show { mode, moved } => {
                self.bubble = None;
                if moved {
                    self.pdf_moved();
                    self.show(mode)?;
                } else {
                    // A cancelled gesture (moved: false is only ever a
                    // cancel): the view is as it was, so present only
                    // what differs -- the zoom label taken away, or the
                    // drag preview put back. A full page would blink.
                    self.update()?;
                }
                self.name_zoom()?;
                self.save_sometimes();
                Ok(())
            }
        }
    }

    /// Another place in the PDF is up.
    fn pdf_moved(&mut self) {
        self.bubble = None;
        let page = self.pdf().map(|r| r.page());
        if self.write.wrote_on != page {
            self.write.wrote_on = None;
        }
        self.note_place();
    }

    /// Shows the zoom for a moment when it changed.
    fn name_zoom(&mut self) -> io::Result<()> {
        let zoom = self.pdf().map_or(1.0, |r| r.zoom());
        if (zoom - self.pdf.named).abs() < 0.01 {
            return Ok(());
        }
        self.pdf.named = zoom;
        self.say(zoom_label(zoom), 900)
    }

    /// The zoom changed in another way than by a hand on the page: it needs
    /// no name.
    pub(super) fn zoom_is_known(&mut self) {
        self.pdf.named = self.pdf().map_or(1.0, |r| r.zoom());
    }

    /// New settings, and a new zoom with them if given; the caller draws.
    pub(super) fn pdf_set(&mut self, zoom: Option<f32>) {
        self.set_pdf_look();
        if let (Some((r, _)), Some(z)) = (self.pdf_parts(), zoom) {
            r.set_zoom_at(z, (W as f32 / 2.0, H as f32 / 2.0));
        }
        self.zoom_is_known();
        self.note_place();
    }

    /// Goes to a page, without showing it: the caller presents the
    /// page, and whatever sheet or float stays over it, in one picture.
    /// Whether the page changed.
    fn pdf_go_to(&mut self, page: usize, back: bool) -> bool {
        let Some((r, _)) = self.pdf_parts() else {
            return false;
        };
        let from = r.page();
        let moved = r.go_to_page(page);
        if !back {
            self.read.back = None;
        } else if moved {
            self.read.back = Some((from, (0, 0)));
        }
        self.write.wrote_on = None;
        self.note_place();
        moved
    }

    /// Goes to a page from a list, a bookmark or the scrub line.
    pub(super) fn pdf_go(&mut self, page: usize, back: bool) -> io::Result<()> {
        let moved = self.pdf_go_to(page, back);
        self.sheet = None;
        self.show(if moved { MODE_FULL } else { MODE_CONTENT })?;
        self.save_sometimes();
        Ok(())
    }

    /// The page at a share of the scrub line, without showing it.
    pub(super) fn pdf_go_share_quiet(&mut self, share: f32) -> bool {
        let page = self.page_at(share);
        self.pdf_go_to(page, true)
    }

    fn page_at(&self, share: f32) -> usize {
        let part = self.pdf().map_or(0..1, |r| r.part());
        part.start + page_at(share, part.len())
    }

    /// The page at a share of the document, for the scrub line.
    pub(super) fn pdf_float(&mut self, share: f32) -> Option<Float> {
        let p = self.page_at(share);
        let (r, fonts) = self.pdf_parts()?;
        let image = r.thumb(fonts, p, W as u32, H as u32)?;
        let name = r.page_name(p);
        Some(Float {
            page: on_a_page(&image),
            title: String::new(),
            number: match name.parse::<usize>() {
                Ok(n) => format!("Page {n}"),
                Err(_) => name,
            },
        })
    }

    /// Between messages: a tap that waited for a second one, and work ahead.
    pub(super) fn pdf_idle(&mut self) -> io::Result<()> {
        // Taken in whatever is on the screen, so that the loop can rest again.
        if let Some((r, _)) = self.pdf_parts() {
            r.take_in();
        }
        if !self.reading() || self.pen_is_near() {
            return Ok(());
        }
        let Some(e) = self.pdf_parts().map(|(r, _)| r.poll(Instant::now())) else {
            return Ok(());
        };
        self.pdf_effect(e)?;
        // A dragged page that was not drawn yet when the finger last moved.
        if self.reading() && self.pdf().is_some_and(|r| r.owes_move()) {
            return self.pdf_effect(TouchEffect::Moving);
        }
        self.pdf_work()
    }

    /// Right after a message: the thread that draws ahead gets its next task.
    pub(super) fn pdf_next(&mut self) -> io::Result<()> {
        let helped = self.pdf().is_some_and(|r| r.has_helper());
        if !helped || self.pen_is_near() {
            return Ok(());
        }
        self.pdf_work()
    }

    /// One slice of work ahead, when the page is at rest. Without a thread for
    /// it, not while the panel is busy.
    fn pdf_work(&mut self) -> io::Result<()> {
        let still = self.pdf().is_some_and(|r| !r.is_touched());
        let free = !self.presenter.has_outstanding() || self.pdf().is_some_and(|r| r.has_helper());
        if still && self.reading() && free {
            let known = self.pdf_parts().is_some_and(|(r, _)| r.work_ahead());
            if known {
                // The margins are found: the page takes its size.
                return self.update();
            }
        }
        Ok(())
    }

    /// STOP or the end of the link: a tap just before it still counts.
    pub(super) fn flush_taps(&mut self) {
        let on_page = self.screen == Screen::Read && !matches!(self.sheet, Some(Sheet::Tools));
        if let Some(OpenBook::Pdf(r)) = self.open.as_mut().filter(|_| on_page) {
            if let TouchEffect::Show { .. } | TouchEffect::Turned { .. } = r.flush_pending() {
                self.note_place();
            }
        }
    }
}

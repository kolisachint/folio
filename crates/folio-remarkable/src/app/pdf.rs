//! Reading a PDF. The page, its zoom and its gestures are in
//! `crate::pdf_reader`; this module connects them to the screen.

use std::io;

use super::{App, Float, OpenBook, Sheet};
use crate::kit::{self, H, W};
use crate::link::Link;
use crate::pdf_reader::{zoom_label, TouchEffect};
use crate::proto::{MODE_CONTENT, MODE_FULL};
use crate::screens::pdf::Act;
use crate::screens::{Drawn, Hits, Screen};

const PAGE: (u32, u32) = (W as u32, H as u32);

#[derive(Default)]
pub(super) struct PdfArea {
    /// The zoom last named in a bubble.
    named: f32,
}

impl<L: Link> App<L> {
    pub(super) fn draw_pdf(&mut self) -> Drawn {
        let kept = self.bookmark_here().is_some();
        let margin = self.state.set.pdf_margin;
        // CALL SITE: `set.weight == Dark` prints the ink of a scan darker,
        // and `set.fade` draws highlights gray or not at all.
        let mut canvas = match self.pdf_parts() {
            Some((r, fonts)) => {
                r.kept = kept;
                r.set_margin(margin, PAGE.0, PAGE.1);
                r.render(fonts, PAGE.0, PAGE.1)
            }
            None => kit::page(),
        };
        let mut hits = Hits::new();
        if self.write.on {
            self.draw_writing(&mut canvas, &mut hits);
        }
        Drawn { canvas, hits }
    }

    pub(super) fn pdf_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Page(p) => self.pdf_go(p, true),
        }
    }

    /// One raw TOUCH message over a page that is read.
    pub(super) fn pdf_touch(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        ms: i64,
    ) -> io::Result<()> {
        let App {
            open: Some(OpenBook::Pdf(r)),
            fonts,
            shown,
            ..
        } = self
        else {
            return Ok(());
        };
        let e = r.on_touch(phase, id, x, y, ms, fonts, PAGE.0, PAGE.1, shown.as_ref());
        self.pdf_effect(e)
    }

    /// A tap that comes from the pen.
    pub(super) fn pdf_tap(&mut self, x: i32, y: i32) -> io::Result<()> {
        let Some((r, fonts)) = self.pdf_parts() else {
            return Ok(());
        };
        let e = r.tap(x, y, fonts, PAGE.0, PAGE.1);
        self.pdf_effect(e)
    }

    pub(super) fn pdf_turn(&mut self, forward: bool) -> io::Result<()> {
        let Some((r, fonts)) = self.pdf_parts() else {
            return Ok(());
        };
        let e = r.turn(forward, fonts, PAGE.0, PAGE.1);
        self.pdf_effect(e)
    }

    fn pdf_effect(&mut self, e: TouchEffect) -> io::Result<()> {
        match e {
            TouchEffect::None => Ok(()),
            TouchEffect::Tools => self.open_tools(),
            TouchEffect::Mark => self.toggle_mark(),
            TouchEffect::GoHome => self.go(Screen::Home),
            TouchEffect::AtEnd(last) => {
                if last {
                    if let Some(rel) = self.rel() {
                        self.state.book_mut(&rel).finished = true;
                        self.dirty = true;
                    }
                }
                let s = match last {
                    true => "This is the last page",
                    false => "This is the first page",
                };
                self.say(s, 1100)
            }
            TouchEffect::Present {
                canvas,
                mode,
                rect,
                place_changed,
            } => {
                if !place_changed {
                    // A preview while the finger moves, or a view put back.
                    return self.present(canvas, rect, mode);
                }
                self.note_place();
                self.save_sometimes();
                // The reader drew the page before it could know whether
                // the new one is bookmarked.
                self.show(mode)?;
                self.name_zoom()
            }
        }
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

    /// New settings, and a new zoom with them if given; the caller draws.
    pub(super) fn pdf_set(&mut self, zoom: Option<f32>) {
        let margin = self.state.set.pdf_margin;
        if let Some((r, _)) = self.pdf_parts() {
            r.set_margin(margin, PAGE.0, PAGE.1);
            if let Some(z) = zoom {
                r.set_zoom_at(z, (0.0, 0.0), PAGE.0, PAGE.1);
            }
            self.pdf.named = self.pdf().map_or(1.0, |r| r.zoom());
        }
        self.note_place();
    }

    /// Goes to a page from a list, a bookmark or the scrub line.
    pub(super) fn pdf_go(&mut self, page: usize, back: bool) -> io::Result<()> {
        let Some((r, _)) = self.pdf_parts() else {
            return Ok(());
        };
        let from = r.page();
        let moved = r.go_to_page(page);
        if !back {
            self.read.back = None;
        } else if moved {
            self.read.back = Some((from, (0, 0)));
        }
        self.note_place();
        self.save_sometimes();
        self.sheet = None;
        self.show(if moved { MODE_FULL } else { MODE_CONTENT })
    }

    fn page_at(&self, share: f32) -> usize {
        // Each page has its own part of the line.
        let all = self.pdf().map_or(1, |r| r.page_count()).max(1);
        ((share.clamp(0.0, 1.0) * all as f32) as usize).min(all - 1)
    }

    pub(super) fn pdf_go_share(&mut self, share: f32) -> io::Result<()> {
        self.pdf_go(self.page_at(share), true)
    }

    /// The page at a share of the document, for the scrub line.
    pub(super) fn pdf_float(&mut self, share: f32) -> Option<Float> {
        let p = self.page_at(share);
        let (r, _) = self.pdf_parts()?;
        let image = r.thumb(p, PAGE.0, PAGE.1)?;
        let mut page = kit::page();
        let at = kit::Rect::new(
            (W - image.w as i32) / 2,
            (H - image.h as i32) / 2,
            image.w as i32,
            image.h as i32,
        );
        crate::pdf_reader::paste(&mut page, &image, at.x.max(0) as u32, at.y.max(0) as u32);
        Some(Float {
            page,
            title: String::new(),
            number: format!("Page {}", p + 1),
        })
    }

    /// Between messages: a tap that waited for a second one, and the next
    /// page drawn ahead.
    pub(super) fn pdf_idle(&mut self) -> io::Result<()> {
        if !self.reading() || self.write.on {
            return Ok(());
        }
        let now = std::time::Instant::now();
        let Some((r, fonts)) = self.pdf_parts() else {
            return Ok(());
        };
        let e = r.poll(fonts, PAGE.0, PAGE.1, now);
        self.pdf_effect(e)?;
        let still = !self.touch.is_active() && !self.presenter.has_outstanding();
        if still && self.reading() {
            if let Some((r, _)) = self.pdf_parts() {
                r.prefetch_next(PAGE.0, PAGE.1);
            }
        }
        Ok(())
    }

    /// STOP or the end of the link: a tap just before it still counts.
    pub(super) fn flush_taps(&mut self) {
        let on_page = self.screen == Screen::Read && !matches!(self.sheet, Some(Sheet::Tools));
        if let Some((r, fonts)) = self.pdf_parts().filter(|_| on_page) {
            if let TouchEffect::Present { .. } = r.flush_pending(fonts, PAGE.0, PAGE.1) {
                self.note_place();
            }
        }
    }
}

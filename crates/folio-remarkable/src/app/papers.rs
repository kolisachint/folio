//! The pages of the open PDF as the submenus list them: their names
//! ("Question 1", "Answer 2"), small pictures with the writing on them, and
//! the strips of its highlights. The pictures are drawn one at a time
//! between messages.

use std::collections::VecDeque;
use std::io;

use folio_layout::{Canvas, GrayImage};
use folio_pdf::PAGE_UNITS;

use super::{App, OpenBook, Sheet};
use crate::ink::{self, Area, InkView};
use crate::link::Link;
use crate::screens::submenu::{self, List, Mine, Thumb};
use crate::worksheet::{draw_paper, Kind, Worksheet};

/// Pictures kept.
const KEPT: usize = 24;
/// Width of a page a strip is cut from, and what is left of the cut.
const STRIP_SCALE: f32 = 1080.0 / 1040.0;
const STRIP_LEFT: f32 = 100.0;
/// The highlight lies this far below the top of its strip.
const STRIP_ABOVE: f32 = 70.0;

/// One picture for a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Small {
    /// A whole page, this wide.
    Page(usize, i32),
    /// Part of a page round a highlight at this height, in page units.
    Strip(usize, i32),
}

#[derive(Default)]
pub(super) struct Papers {
    /// What was written on the PDF, as it was when the menu opened.
    sheet: Option<Worksheet>,
    drawn: VecDeque<(Small, Option<GrayImage>)>,
    of: String,
    wanted: Vec<Small>,
}

impl<L: Link> App<L> {
    /// A submenu opens: what is written on the PDF now.
    pub(super) fn read_papers(&mut self) {
        let Some(r) = self.pdf() else {
            self.papers = Papers::default();
            return;
        };
        let (rel, pages) = (r.rel.clone(), r.page_count());
        let sheet = match Worksheet::exists(&self.root, &rel) {
            true => Worksheet::load(&Worksheet::file_path(&self.root, &rel), pages).ok(),
            false => None,
        };
        let sheet = sheet.map(|(w, _)| w).filter(|w| w.has_work());
        if sheet.is_some() || self.papers.sheet.is_some() || self.papers.of != rel {
            self.papers.drawn.clear();
        }
        self.papers.of = rel;
        self.papers.sheet = sheet;
    }

    /// The pages of the PDF, or none when nothing is written on it.
    fn worksheet(&self) -> Option<&Worksheet> {
        self.papers.sheet.as_ref()
    }

    /// "3"; in a worksheet with answer pages "Question 1" or "Answer 2".
    pub(super) fn paper_name(&self, page: usize) -> String {
        match self.worksheet() {
            Some(w) => w.name(page),
            None => (page + 1).to_string(),
        }
    }

    pub(super) fn pages_data(&mut self) -> List<Thumb> {
        let (page, per) = (self.menu.page, submenu::THUMBS);
        let Some(r) = self.pdf() else {
            return List::default();
        };
        let here = r.page();
        let all = self.worksheet().map_or(r.page_count(), |w| w.len());
        let mut rows = Vec::new();
        for p in (0..all).skip(page * per).take(per) {
            rows.push(Thumb {
                page: p,
                name: self.paper_name(p),
                here: p == here,
                image: self.small(Small::Page(p, submenu::THUMB_W)),
            });
        }
        List {
            book: self.book_name(),
            rows,
            page,
            pages: all.div_ceil(per).max(1),
        }
    }

    /// The highlights in the PDF: `(page, height on it)`.
    pub(super) fn strips(&self) -> Vec<(usize, i32)> {
        let pages = self.worksheet().map_or(&[][..], |w| w.pages());
        let of = |(i, p): (usize, &crate::worksheet::Page)| -> Vec<(usize, i32)> {
            let marks = p.ink.iter().filter(|s| s.kind() == ink::Kind::Highlight);
            marks.map(|s| (i, s.points()[0].1 as i32)).collect()
        };
        pages.iter().enumerate().flat_map(of).collect()
    }

    pub(super) fn strip_rows(&mut self) -> Vec<Mine> {
        let (page, per) = (self.menu.page, submenu::ROWS);
        let l = self.strips();
        let l = l.into_iter().skip(page * per).take(per);
        l.map(|(page, y)| Mine::Strip {
            image: self.small(Small::Strip(page, y)),
            name: self.paper_name(page),
            page,
        })
        .collect()
    }

    /// A picture if it has been drawn; else the idle work draws it.
    pub(super) fn small(&mut self, what: Small) -> Option<GrayImage> {
        if let Some((_, t)) = self.papers.drawn.iter().find(|(k, _)| *k == what) {
            return t.clone();
        }
        if !self.papers.wanted.contains(&what) {
            self.papers.wanted.push(what);
        }
        None
    }

    /// A list is drawn anew: pictures of another page of it can wait.
    pub(super) fn want_none(&mut self) {
        self.papers.wanted.clear();
    }

    /// For the hidden modes: small pages are still to come.
    pub(super) fn thumbs_wanted(&self) -> bool {
        matches!(self.sheet, Some(Sheet::Menu(_))) && !self.papers.wanted.is_empty()
    }

    /// Draws one picture, and shows the list again when all are there.
    pub(super) fn thumbs_idle(&mut self) -> io::Result<()> {
        if !self.thumbs_wanted() || self.touch.is_active() {
            return Ok(());
        }
        let what = self.papers.wanted.remove(0);
        let image = self.draw_small(what);
        if self.papers.drawn.len() >= KEPT {
            self.papers.drawn.pop_front();
        }
        self.papers.drawn.push_back((what, image));
        match self.papers.wanted.is_empty() {
            true => self.update_sheet(),
            false => Ok(()),
        }
    }

    fn draw_small(&mut self, what: Small) -> Option<GrayImage> {
        let (page, width) = match what {
            Small::Page(p, w) => (p, w as u32),
            Small::Strip(p, _) => (p, (PAGE_UNITS * STRIP_SCALE) as u32),
        };
        let title = self.book_name();
        let App {
            open: Some(OpenBook::Pdf(r)),
            fonts,
            papers,
            ..
        } = self
        else {
            return None;
        };
        let sheet = papers.sheet.as_ref();
        let written = sheet.and_then(|w| w.pages().get(page));
        let kind = written.map_or(Kind::Source(page), |p| p.kind);
        let scale = width as f32 / PAGE_UNITS;
        let view = |c: &Canvas| InkView {
            scale,
            x: 0.0,
            y: 0.0,
            clip: Area::of(c),
        };
        let mut c = match kind {
            Kind::Source(s) => {
                let i = r.whole_page(s, width)?;
                let mut c = Canvas::new(i.w, i.h);
                c.pixels = i.pixels;
                c
            }
            Kind::Answer { paper, height, .. } => {
                let mut c = Canvas::new(width, (height * scale).round() as u32);
                let head = sheet.and_then(|w| w.heading(page, &title));
                let v = view(&c);
                draw_paper(&mut c, fonts, paper, head.as_deref(), height, &v);
                c
            }
        };
        if let Some(p) = written {
            let v = view(&c);
            ink::draw_strokes(&mut c, &p.ink, &v);
        }
        let (w, h) = (c.width, c.height);
        let Small::Strip(_, y) = what else {
            return Some(GrayImage {
                w,
                h,
                pixels: c.pixels,
            });
        };
        let (sw, sh) = (submenu::STRIP.0 as u32, submenu::STRIP.1 as u32);
        let left = (STRIP_LEFT * scale) as i64;
        let top = (y as f32 * scale - STRIP_ABOVE) as i64;
        let mut pixels = vec![255; (sw * sh) as usize];
        for (i, p) in pixels.iter_mut().enumerate() {
            let (x, y) = (
                left + i as i64 % i64::from(sw),
                top + i as i64 / i64::from(sw),
            );
            if (0..i64::from(w)).contains(&x) && (0..i64::from(h)).contains(&y) {
                *p = c.pixels[(y * i64::from(w) + x) as usize];
            }
        }
        Some(GrayImage {
            w: sw,
            h: sh,
            pixels,
        })
    }
}

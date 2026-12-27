//! The pages of the open PDF as the submenus list them: their names
//! ("Question 1", "Answer 2"), small pictures with the writing on them, and
//! the strips of its highlights. The pictures are drawn one at a time
//! between messages.

use std::collections::VecDeque;
use std::io;

use folio_layout::GrayImage;

use super::{App, Sheet};
use crate::link::Link;
use crate::screens::submenu::{self, List, Mine, Thumb, STRIP};

/// Pictures kept.
const KEPT: usize = 24;

/// One picture for a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Small {
    /// A whole page, this wide.
    Page(usize, i32),
    /// The highlight with this number.
    Strip(usize),
}

#[derive(Default)]
pub(super) struct Papers {
    drawn: VecDeque<(Small, Option<GrayImage>)>,
    /// The PDF, and how often its pages and its ink had changed.
    of: (String, u64),
    wanted: Vec<Small>,
}

impl<L: Link> App<L> {
    /// "3"; in a worksheet with answer pages "Question 1" or "Answer 2".
    pub(super) fn paper_name(&self, page: usize) -> String {
        self.pdf().map_or(String::new(), |r| r.page_name(page))
    }

    pub(super) fn pages_data(&mut self) -> List<Thumb> {
        let (page, per) = (self.menu.page, submenu::THUMBS);
        let Some(r) = self.pdf() else {
            return List::default();
        };
        let (part, here) = (r.part(), r.page());
        let all = part.len();
        let mut rows = Vec::new();
        for p in part.skip(page * per).take(per) {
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

    pub(super) fn strip_rows(&mut self) -> Vec<Mine> {
        let (page, per) = (self.menu.page, submenu::ROWS);
        let all = self.pdf().map_or(Vec::new(), |r| r.highlights());
        let l = all.into_iter().enumerate().skip(page * per).take(per);
        l.map(|(i, (page, _))| Mine::Strip {
            image: self.small(Small::Strip(i)),
            name: self.paper_name(page),
            page,
        })
        .collect()
    }

    /// A picture if it has been drawn; else the idle work draws it.
    pub(super) fn small(&mut self, what: Small) -> Option<GrayImage> {
        let of = self.pdf().map_or(0, |r| r.revision());
        let of = (self.rel().unwrap_or_default(), of);
        if self.papers.of != of {
            self.papers.drawn.clear();
            self.papers.of = of;
        }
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
        let image = self.pdf_parts().and_then(|(r, fonts)| match what {
            Small::Page(p, w) => r.thumb(fonts, p, w as u32, w as u32 * 2),
            Small::Strip(i) => {
                let at = *r.highlights().get(i)?;
                r.strip(fonts, at, (STRIP.0 as u32, STRIP.1 as u32))
            }
        });
        if self.papers.drawn.len() >= KEPT {
            self.papers.drawn.pop_front();
        }
        self.papers.drawn.push_back((what, image));
        match self.papers.wanted.is_empty() {
            true => self.update_sheet(),
            false => Ok(()),
        }
    }
}

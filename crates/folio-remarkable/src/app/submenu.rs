//! The tools and the submenus: Home, Contents (Pages in a PDF),
//! Bookmarks, Highlights and Text. They are sheets over the page, which
//! stays as it was under them.

use std::collections::VecDeque;
use std::io;

use folio_layout::{Canvas, GrayImage, Pos};

use super::{App, OpenBook, Sheet};
use crate::kit::shapes::Scrub;
use crate::link::Link;
use crate::screens::submenu::{self, Act, Chapter, Kind, List, Mark, Mine, Set, TextData, Thumb};
use crate::screens::submenu::{ToolsData, ZOOMS};
use crate::screens::{Hits, Screen, Tab};
use crate::state::{Bookmark, Face, Settings, Weight};

/// A strip of a page around a highlight.
const STRIP: (i32, i32) = (1076, 140);
/// Small PDF pages kept for the lists.
const THUMBS_KEPT: usize = 24;
/// More chapters than this get no ticks on the scrub line.
const MOST_TICKS: usize = 60;

#[derive(Default)]
pub(super) struct Menu {
    /// Page of the list on screen, and half of Text.
    page: usize,
    text_tab: usize,
    /// First words of the bookmarks on screen, by their place.
    words: Vec<(Bookmark, String)>,
    /// Small pages of the open PDF: `(page, width)`.
    thumbs: VecDeque<((usize, i32), Option<GrayImage>)>,
    /// The PDF, and how often its pages had changed.
    thumbs_of: (String, u64),
    wanted: Vec<(usize, i32)>,
}

impl<L: Link> App<L> {
    /// The tools: from the top or bottom of a page, or its handle.
    pub(super) fn open_tools(&mut self) -> io::Result<()> {
        if self.open.is_none() {
            return Ok(());
        }
        self.read.undo = None;
        self.open_sheet(Sheet::Tools)
    }

    /// A place of the bar; the one that is open goes back to the tools.
    pub(super) fn open_menu(&mut self, tab: Tab) -> io::Result<()> {
        if self.open.is_none() {
            return self.go(Screen::Home);
        }
        if self.sheet == Some(Sheet::Menu(tab)) {
            return self.open_tools();
        }
        if self.screen != Screen::Read {
            // From The End.
            self.go(Screen::Read)?;
        }
        self.menu.page = 0;
        self.menu.text_tab = 0;
        match tab {
            Tab::Home => {
                self.rescan();
                self.lib.want_home_covers(&self.root, &self.state);
            }
            Tab::Contents => self.menu.page = self.page_of_here(),
            _ => {}
        }
        self.open_sheet(Sheet::Menu(tab))
    }

    /// Draws one of this module's sheets over the page.
    pub(super) fn draw_menu(&mut self, c: &mut Canvas, s: &Sheet) -> Hits {
        let kind = self.kind();
        match s {
            Sheet::Tools => {
                let d = self.tools_data();
                submenu::tools(&mut self.fonts, c, &d)
            }
            Sheet::Menu(Tab::Home) => {
                let all = self.lib.others(&self.state);
                let here = self.rel();
                let books: Vec<_> = self
                    .lib
                    .lead(&self.state)
                    .into_iter()
                    .chain(all)
                    .map(|i| self.lib.face(i))
                    .filter(|b| Some(&b.rel) != here.as_ref())
                    .collect();
                submenu::home(&mut self.fonts, c, kind, &books)
            }
            Sheet::Menu(Tab::Contents) if kind == Kind::Text => {
                let (d, all) = self.contents_data();
                submenu::contents(&mut self.fonts, c, &d, all)
            }
            Sheet::Menu(Tab::Contents) => {
                let d = self.pages_data();
                submenu::pages(&mut self.fonts, c, kind, &d)
            }
            Sheet::Menu(Tab::Bookmarks) => {
                let d = self.bookmarks_data();
                let kept = self.bookmark_here().is_some();
                submenu::bookmarks(&mut self.fonts, c, kind, kept, &d)
            }
            Sheet::Menu(Tab::Highlights) => {
                let d = self.highlights_data();
                submenu::highlights(&mut self.fonts, c, kind, &d)
            }
            Sheet::Menu(Tab::Text) => {
                let zoom = self.pdf().map_or(1.0, |r| r.zoom());
                let d = TextData {
                    kind,
                    set: self.state.set.clone(),
                    tab: self.menu.text_tab,
                    zoom,
                    zoom_name: crate::pdf_reader::zoom_label(zoom),
                };
                submenu::text_menu(&mut self.fonts, c, &d)
            }
            Sheet::Highlight(i) => {
                let quote = self
                    .text()
                    .and_then(|r| r.highlights.highlights.get(*i))
                    .map(|h| h.quote.clone())
                    .unwrap_or_default();
                submenu::highlight(&mut self.fonts, c, *i, &quote)
            }
            _ => Hits::new(),
        }
    }

    pub(super) fn menu_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Page(by) => {
                let pages = self.menu_pages();
                let page = self.menu.page.saturating_add_signed(by as isize);
                if page >= pages || page == self.menu.page {
                    return Ok(());
                }
                self.menu.page = page;
                self.update_sheet()
            }
            Act::TextTab(i) => {
                self.menu.text_tab = i;
                self.update_sheet()
            }
            Act::Set(s) => self.set(s),
            Act::GoTo { spine, pos } => self.visit(spine, pos),
            Act::ToBookmark(m) => self.visit(m.spine as usize, (m.block, m.ch)),
            Act::DropBookmark(m) => {
                if let Some(rel) = self.rel() {
                    self.state.remove_bookmark(&rel, &m);
                    self.dirty = true;
                    self.save_now();
                }
                self.menu.page = self.menu.page.min(self.menu_pages().saturating_sub(1));
                self.update()
            }
            Act::Back => match self.read.back {
                Some((spine, pos)) if self.pdf().is_none() => self.jump(spine, pos, false),
                Some((page, _)) => self.pdf_go(page, false),
                None => Ok(()),
            },
            // A tap or a drag on the line comes with its place (`touch`).
            Act::Scrub => Ok(()),
            Act::RemoveHighlight(i) => self.remove_highlight(i),
        }
    }

    /// Goes to a row of a list: a place in a book, a page of a PDF.
    fn visit(&mut self, spine: usize, pos: Pos) -> io::Result<()> {
        match self.pdf().is_some() {
            true => self.pdf_go(spine, true),
            false => self.jump(spine, pos, true),
        }
    }

    // ----------------------------------------------------------------- Text

    /// One setting changed: the page is set anew under the open sheet.
    fn set(&mut self, s: Set) -> io::Result<()> {
        let old = self.state.set.clone();
        let zoom = self.pdf().map(|r| r.zoom());
        let mut to_zoom = None;
        let set = &mut self.state.set;
        match s {
            Set::Quick(q) => match zoom {
                Some(_) => to_zoom = Some(q.apply_pdf(set)),
                None => q.apply(set),
            },
            Set::Size(by) => match zoom {
                Some(z) => {
                    let next = match by > 0 {
                        true => ZOOMS.iter().find(|&&l| l > z + 0.01),
                        false => ZOOMS.iter().rev().find(|&&l| l < z - 0.01),
                    };
                    to_zoom = next.copied();
                }
                None => {
                    self.state.bump_size(by);
                }
            },
            Set::Face(v) => set.face = v,
            Set::Weight(v) => set.weight = v,
            Set::Lines(v) => set.lines = v,
            Set::Margin(v) if zoom.is_some() => set.pdf_margin = v,
            Set::Margin(v) => set.margin = v,
            Set::Para(v) => set.para = v,
            Set::Sides(v) => set.sides = v,
            Set::Turn(v) => set.turn = v,
            Set::Edge(v) => set.edge = v,
            Set::Foot(v) => set.foot = v,
            Set::Fade(v) => set.fade = v,
        }
        if self.state.set == old && to_zoom.is_none() {
            return Ok(());
        }
        self.dirty = true;
        if zoom.is_some() {
            self.pdf_set(to_zoom);
        } else if sets_text(&old, &self.state.set) {
            self.relayout();
        }
        self.save_now();
        self.update()
    }

    // ---------------------------------------------------------------- lists

    fn menu_pages(&mut self) -> usize {
        match (&self.sheet, self.kind()) {
            (Some(Sheet::Menu(Tab::Contents)), Kind::Text) => self.contents_data().0.pages,
            (Some(Sheet::Menu(Tab::Contents)), _) => self.pages_data().pages,
            (Some(Sheet::Menu(Tab::Bookmarks)), _) => self.marks().len().div_ceil(submenu::ROWS),
            (Some(Sheet::Menu(Tab::Highlights)), _) => self.quotes().div_ceil(submenu::ROWS),
            _ => 1,
        }
        .max(1)
    }

    fn marks(&self) -> Vec<Bookmark> {
        self.rel().map_or(Vec::new(), |r| self.state.bookmarks(&r))
    }

    /// How many highlights the open book has.
    fn quotes(&self) -> usize {
        match &self.open {
            Some(OpenBook::Text(r)) => r.highlights.highlights.len(),
            Some(OpenBook::Pdf(r)) => r.highlights().len(),
            None => 0,
        }
    }

    fn book_name(&self) -> String {
        match &self.open {
            Some(OpenBook::Text(r)) => r.book.title.clone(),
            Some(OpenBook::Pdf(r)) => r.title.clone(),
            None => String::new(),
        }
    }

    /// The number of a place's page; empty while pages are counted.
    fn number_of(&self, spine: usize, pos: Pos) -> String {
        match &self.open {
            Some(OpenBook::Text(r)) => r
                .book_page_of(spine, pos)
                .map(|p| p.to_string())
                .unwrap_or_default(),
            Some(OpenBook::Pdf(_)) => (spine + 1).to_string(),
            None => String::new(),
        }
    }

    fn tools_data(&mut self) -> ToolsData {
        let marks = self.marks();
        let back = self.read.back;
        let back = back.map(|(s, p)| (self.number_of(s, p), s, p));
        let mut near: Vec<(Bookmark, String)> = marks
            .iter()
            .map(|m| (*m, self.number_of(m.spine as usize, (m.block, m.ch))))
            .collect();
        let kept = self.bookmark_here().is_some();
        let written = self.rel().is_some_and(|r| self.has_writing(&r));
        let at = self.read.at;
        let (here, where_, number, scrub) = match &mut self.open {
            Some(OpenBook::Text(r)) => {
                let here = Bookmark {
                    spine: r.spine() as u32,
                    block: r.current_pos().0,
                    ch: r.current_pos().1,
                    made_ms: 0,
                };
                let number = r.page_numbers().map(|(p, all)| format!("{p} of {all}"));
                let ticks = r.tick_fractions();
                let scrub = Scrub {
                    at: at.unwrap_or_else(|| r.progress_fraction()),
                    ticks: if ticks.len() > MOST_TICKS {
                        Vec::new()
                    } else {
                        ticks
                    },
                    pages: false,
                    bookmarks: marks
                        .iter()
                        .filter_map(|m| r.share_of(m.spine as usize, (m.block, m.ch)))
                        .collect(),
                    back: back.as_ref().and_then(|&(_, s, p)| r.share_of(s, p)),
                };
                (here, r.chapter_label(), number.unwrap_or_default(), scrub)
            }
            Some(OpenBook::Pdf(r)) => {
                let all = r.page_count().max(1);
                let last = (all - 1).max(1) as f32;
                let share = |p: usize| p as f32 / last;
                let here = Bookmark {
                    spine: r.page() as u32,
                    block: 0,
                    ch: 0,
                    made_ms: 0,
                };
                let scrub = Scrub {
                    at: at.unwrap_or_else(|| share(r.page())),
                    ticks: if all > MOST_TICKS {
                        Vec::new()
                    } else {
                        (0..all).map(share).collect()
                    },
                    pages: true,
                    bookmarks: marks.iter().map(|m| share(m.spine as usize)).collect(),
                    back: back.as_ref().map(|&(_, s, _)| share(s)),
                };
                (
                    here,
                    r.title.clone(),
                    format!("{} of {all}", r.page() + 1),
                    scrub,
                )
            }
            None => return ToolsData::default(),
        };
        // The four bookmarks nearest to this page, in reading order.
        if near.len() > 4 {
            let after = near.partition_point(|(m, _)| m.at() < here.at());
            let from = after.saturating_sub(2).min(near.len() - 4);
            near = near[from..from + 4].to_vec();
        }
        ToolsData {
            kind: self.kind(),
            where_,
            number,
            back: back.map(|(n, ..)| match n.is_empty() {
                true => "Back".to_string(),
                false => format!("Back to page {n}"),
            }),
            export: written,
            kept,
            near,
            scrub,
        }
    }

    /// The page of Contents the chapter on screen is on.
    fn page_of_here(&mut self) -> usize {
        match &mut self.open {
            Some(OpenBook::Text(r)) => {
                let n = r.stops().len();
                r.current_stop() / submenu::chapters_per_page(n)
            }
            Some(OpenBook::Pdf(r)) => r.page() / submenu::THUMBS,
            None => 0,
        }
    }

    fn contents_data(&mut self) -> (List<Chapter>, usize) {
        let marks = self.marks();
        let page = self.menu.page;
        let Some(OpenBook::Text(r)) = &mut self.open else {
            return (List::default(), 0);
        };
        let stops = r.stops();
        let here = r.current_stop();
        let now = r.page_numbers().map(|(p, _)| p);
        let all = r.book_pages();
        let per = submenu::chapters_per_page(stops.len());
        let starts: Vec<Option<usize>> = stops
            .iter()
            .map(|s| r.book_page_of(s.spine, s.pos))
            .collect();
        let rows = stops
            .iter()
            .enumerate()
            .skip(page * per)
            .take(per)
            .map(|(i, s)| {
                let next = stops.get(i + 1);
                let at = |m: &&Bookmark| {
                    let p = (m.spine as usize, (m.block, m.ch));
                    p >= (s.spine, s.pos) && next.is_none_or(|n| p < (n.spine, n.pos))
                };
                let end = match next {
                    Some(_) => starts[i + 1],
                    None => all.map(|a| a + 1),
                };
                let leaves = match (starts[i], end, now) {
                    (Some(a), Some(b), Some(now)) => {
                        let pages = b.saturating_sub(a).max(1);
                        Some((pages, (now + 1).saturating_sub(a).min(pages)))
                    }
                    _ => None,
                };
                Chapter {
                    number: i + 1,
                    title: s.name.clone(),
                    here: i == here,
                    leaves,
                    bookmarks: marks.iter().filter(at).count(),
                    page: starts[i],
                    spine: s.spine,
                    pos: s.pos,
                }
            });
        let d = List {
            book: r.book.title.clone(),
            rows: rows.collect(),
            page,
            pages: stops.len().div_ceil(per).max(1),
        };
        (d, stops.len())
    }

    fn bookmarks_data(&mut self) -> List<Mark> {
        let marks = self.marks();
        let (page, per) = (self.menu.page, submenu::ROWS);
        let pdf = self.pdf().is_some();
        let mut rows = Vec::new();
        let mut words = Vec::new();
        for m in marks.iter().skip(page * per).take(per) {
            let (spine, pos) = (m.spine as usize, (m.block, m.ch));
            let mut row = Mark {
                mark: *m,
                page: self.number_of(spine, pos),
                chapter: String::new(),
                words: String::new(),
                image: None,
            };
            if pdf {
                row.chapter = format!("Page {}", spine + 1);
                row.image = self.thumb(spine, submenu::MARK_W);
            } else {
                // Reading a chapter for its words takes a moment: once.
                let known = self.menu.words.iter().find(|(k, _)| k == m);
                row.words = match known.map(|(_, w)| w.clone()) {
                    Some(w) => w,
                    None => self.words_at(m),
                };
                words.push((*m, row.words.clone()));
                let r = self.text();
                row.chapter = r.and_then(|r| r.stop_name(spine, pos)).unwrap_or_default();
            }
            rows.push(row);
        }
        self.menu.words = words;
        List {
            book: self.book_name(),
            rows,
            page,
            pages: marks.len().div_ceil(per).max(1),
        }
    }

    fn highlights_data(&mut self) -> List<Mine> {
        let (page, per) = (self.menu.page, submenu::ROWS);
        let mut rows = Vec::new();
        if let Some(r) = self.text() {
            let mut all: Vec<_> = r.highlights.highlights.iter().collect();
            all.sort_by_key(|h| (h.spine, h.range().0));
            for h in all.into_iter().skip(page * per).take(per) {
                let (spine, pos) = (h.spine as usize, h.range().0);
                rows.push(Mine::Quote {
                    chapter: r.stop_name(spine, pos).unwrap_or_default(),
                    quote: h.quote.clone(),
                    page: self.number_of(spine, pos),
                    spine,
                    pos,
                });
            }
        }
        if let Some(r) = self.pdf() {
            let all = r.highlights().into_iter().enumerate();
            let on: Vec<_> = all
                .skip(page * per)
                .take(per)
                .map(|(i, (p, _))| (i, p, r.page_name(p)))
                .collect();
            for (i, page, name) in on {
                let image = self.thumb(i, STRIP.0);
                rows.push(Mine::Strip { image, name, page });
            }
        }
        List {
            book: self.book_name(),
            rows,
            page,
            pages: self.quotes().div_ceil(per).max(1),
        }
    }

    // ------------------------------------------------------ small PDF pages

    pub(super) fn pages_data(&mut self) -> List<Thumb> {
        let (page, per) = (self.menu.page, submenu::THUMBS);
        let Some(r) = self.pdf() else {
            return List::default();
        };
        let (all, here) = (r.page_count(), r.page());
        let mut rows = Vec::new();
        for p in (0..all).skip(page * per).take(per) {
            rows.push(Thumb {
                page: p,
                name: self.pdf().map_or(String::new(), |r| r.page_name(p)),
                here: p == here,
                image: self.thumb(p, submenu::THUMB_W),
            });
        }
        List {
            book: self.book_name(),
            rows,
            page,
            pages: all.div_ceil(per).max(1),
        }
    }

    /// A small page if it has been drawn; else the idle work draws it. With
    /// the width of [`STRIP`], `page` is the number of a highlight instead.
    fn thumb(&mut self, page: usize, width: i32) -> Option<GrayImage> {
        let of = self.pdf().map_or(0, |r| r.revision());
        let rel = (self.rel().unwrap_or_default(), of);
        if self.menu.thumbs_of != rel {
            self.menu.thumbs.clear();
            self.menu.wanted.clear();
            self.menu.thumbs_of = rel;
        }
        let key = (page, width);
        if let Some((_, t)) = self.menu.thumbs.iter().find(|(k, _)| *k == key) {
            return t.clone();
        }
        if !self.menu.wanted.contains(&key) {
            self.menu.wanted.push(key);
        }
        None
    }

    /// For the hidden modes: small pages are still to come.
    pub(super) fn thumbs_wanted(&self) -> bool {
        matches!(self.sheet, Some(Sheet::Menu(_))) && !self.menu.wanted.is_empty()
    }

    /// Draws one small page, and shows the list again when all are there.
    pub(super) fn thumbs_idle(&mut self) -> io::Result<()> {
        if !matches!(self.sheet, Some(Sheet::Menu(_))) {
            self.menu.wanted.clear();
            return Ok(());
        }
        if self.menu.wanted.is_empty() || self.touch.is_active() {
            return Ok(());
        }
        let (page, width) = self.menu.wanted.remove(0);
        let size = (STRIP.0 as u32, STRIP.1 as u32);
        let image = self.pdf_parts().and_then(|(r, fonts)| {
            if width == STRIP.0 {
                let at = *r.highlights().get(page)?;
                return r.strip(fonts, at, size);
            }
            r.thumb(fonts, page, width as u32, width as u32 * 2)
        });
        if self.menu.thumbs.len() >= THUMBS_KEPT {
            self.menu.thumbs.pop_front();
        }
        self.menu.thumbs.push_back(((page, width), image));
        match self.menu.wanted.is_empty() {
            true => self.update_sheet(),
            false => Ok(()),
        }
    }
}

/// Whether the text has to be laid out again.
fn sets_text(a: &Settings, b: &Settings) -> bool {
    let of = |s: &Settings| -> (u8, Face, Weight, [u8; 4]) {
        let rest = [s.lines as u8, s.para as u8, s.sides as u8, s.margin as u8];
        (s.size, s.face, s.weight, rest)
    };
    of(a) != of(b) || a.foot != b.foot
}

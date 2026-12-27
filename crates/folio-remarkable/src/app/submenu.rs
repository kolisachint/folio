//! The tools and the submenus: Home, Contents (Pages in a PDF),
//! Bookmarks, Highlights and Text. They are sheets over the page, which
//! stays as it was under them.

use std::io;

use folio_layout::{Canvas, Pos};

use super::papers::Small;
use super::pdf::page_at;
use super::{App, OpenBook, Sheet};
use crate::kit::shapes::Scrub;
use crate::link::Link;
use crate::screens::submenu::{self, Act, Chapter, Kind, List, Mark, Mine, Set, TextData};
use crate::screens::submenu::{ToolsData, ZOOMS};
use crate::screens::{Hits, Screen, Tab};
use crate::state::Bookmark;

/// More chapters than this get no ticks on the scrub line.
const MOST_TICKS: usize = 50;

#[derive(Default)]
pub(super) struct Menu {
    /// Page of the list on screen, and half of Text.
    pub page: usize,
    text_tab: usize,
    /// Whether Contents had the exact places when it was opened, or only
    /// the table of contents.
    exact: bool,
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
        match tab {
            Tab::Home => {
                self.rescan();
                self.lib.want_menu(&self.root, &self.state);
            }
            Tab::Contents => self.menu.page = self.page_of_here(),
            _ => {}
        }
        self.open_sheet(Sheet::Menu(tab))
    }

    /// Draws one of this module's sheets over the page.
    pub(super) fn draw_menu(&mut self, c: &mut Canvas, s: &Sheet) -> Hits {
        let kind = self.kind();
        self.want_none();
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
                    .map(|i| self.lib.face(i, Some(crate::art::store::MENU)))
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
                    set: self.state.set,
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
            Act::GoTo { spine, pos } => {
                let pos = self.exact_place(spine, pos);
                self.visit(spine, pos)
            }
            Act::ToBookmark(m) => {
                let m = self.found(&m);
                self.visit(m.spine as usize, m.pos())
            }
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
        let old = self.state.set;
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
        } else {
            self.relayout(&old);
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

    pub(super) fn marks(&self) -> Vec<Bookmark> {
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

    pub(super) fn book_name(&self) -> String {
        match &self.open {
            Some(OpenBook::Text(r)) => r.book.title.clone(),
            Some(OpenBook::Pdf(r)) => r.title.clone(),
            None => String::new(),
        }
    }

    /// The number of a place's page, in the digits of the book; empty while
    /// pages are counted.
    fn digits_of(&self, spine: usize, pos: Pos) -> String {
        match &self.open {
            Some(OpenBook::Text(r)) => r
                .book_page_of(spine, pos)
                .map(|p| r.lang.digits(p))
                .unwrap_or_default(),
            _ => self.number_of(spine, pos),
        }
    }

    /// The number of a place's page; empty while pages are counted.
    fn number_of(&self, spine: usize, pos: Pos) -> String {
        match &self.open {
            Some(OpenBook::Text(r)) => r
                .book_page_of(spine, pos)
                .map(|p| p.to_string())
                .unwrap_or_default(),
            Some(OpenBook::Pdf(r)) => r.number(spine).to_string(),
            None => String::new(),
        }
    }

    pub(super) fn tools_data(&mut self) -> ToolsData {
        let marks = self.marks();
        let back = self.read.back;
        let back = back.map(|(s, p)| (self.number_of(s, p), s, p));
        let near = self.nearest(&marks);
        let kept = self.bookmark_here().is_some();
        let written = self.rel().is_some_and(|r| self.has_writing(&r));
        let at = self.read.at;
        let (where_, number, scrub) = match &mut self.open {
            Some(OpenBook::Text(r)) => {
                // Under a finger on the line, the place it is at.
                let under = at.and_then(|a| r.place_at(a));
                let page = match under {
                    Some((s, p)) => r.book_page_of(s, p).zip(r.book_pages()),
                    None => r.page_numbers(),
                };
                let number = page.map(|(p, all)| format!("{p} of {all}"));
                let where_ = match under {
                    Some((s, p)) => r.stop_name(s, p).unwrap_or_default(),
                    None => r.where_text(),
                };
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
                        .filter_map(|m| r.share_of(m.spine as usize, m.pos()))
                        .collect(),
                    back: back.as_ref().and_then(|&(_, s, p)| r.share_of(s, p)),
                };
                (where_, number.unwrap_or_default(), scrub)
            }
            Some(OpenBook::Pdf(r)) => {
                let part = r.part();
                let (from, all) = (part.start, part.len().max(1));
                // Each page has its part of the line; a knob is in the middle.
                let share = |p: usize| p as f32 / all as f32;
                let mid = |p: usize| (p.saturating_sub(from) as f32 + 0.5) / all as f32;
                let scrub = Scrub {
                    at: at.unwrap_or_else(|| mid(r.page())),
                    ticks: if all > MOST_TICKS {
                        Vec::new()
                    } else {
                        (0..all).map(share).collect()
                    },
                    pages: true,
                    bookmarks: marks
                        .iter()
                        .map(|m| m.spine as usize)
                        .filter(|p| part.contains(p))
                        .map(mid)
                        .collect(),
                    back: back
                        .as_ref()
                        .map(|&(_, s, _)| s)
                        .filter(|p| part.contains(p))
                        .map(mid),
                };
                // Under a finger on the line, the page it is at.
                let page = at.map_or(r.page(), |a| from + page_at(a, all));
                let mut where_ = r.title.clone();
                if r.is_answer(page) {
                    where_ += &format!(", {}", r.page_name(page).to_lowercase());
                }
                (where_, format!("{} of {all}", r.number(page)), scrub)
            }
            None => return ToolsData::default(),
        };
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

    /// The scrub line's number and line at a share, for the knob that
    /// follows a finger: only what changes with the share, none of the
    /// rest of the tools (its nearest bookmarks, its buttons). The
    /// line's ticks and marks are the same at every share.
    pub(super) fn scrub_line(&mut self, share: f32) -> (String, Scrub) {
        let marks = self.marks();
        let back = self.read.back;
        match &mut self.open {
            Some(OpenBook::Text(r)) => {
                let under = r.place_at(share);
                let number = under
                    .and_then(|(s, p)| r.book_page_of(s, p).zip(r.book_pages()))
                    .map(|(p, all)| format!("{p} of {all}"))
                    .unwrap_or_default();
                let ticks = r.tick_fractions();
                (
                    number,
                    Scrub {
                        at: share,
                        ticks: if ticks.len() > MOST_TICKS {
                            Vec::new()
                        } else {
                            ticks
                        },
                        pages: false,
                        bookmarks: marks
                            .iter()
                            .filter_map(|m| r.share_of(m.spine as usize, m.pos()))
                            .collect(),
                        back: back.and_then(|(s, p)| r.share_of(s, p)),
                    },
                )
            }
            Some(OpenBook::Pdf(r)) => {
                let part = r.part();
                let (from, all) = (part.start, part.len().max(1));
                let share_of = |p: usize| p as f32 / all as f32;
                let mid = |p: usize| (p.saturating_sub(from) as f32 + 0.5) / all as f32;
                (
                    format!("{} of {all}", page_at(share, all) + 1),
                    Scrub {
                        at: share,
                        ticks: if all > MOST_TICKS {
                            Vec::new()
                        } else {
                            (0..all).map(share_of).collect()
                        },
                        pages: true,
                        bookmarks: marks
                            .iter()
                            .map(|m| m.spine as usize)
                            .filter(|p| part.contains(p))
                            .map(mid)
                            .collect(),
                        back: back.map(|(s, _)| s).filter(|p| part.contains(p)).map(mid),
                    },
                )
            }
            None => (String::new(), Scrub::default()),
        }
    }

    /// The tools' number for the page on screen, before a finger moves
    /// the knob from it.
    pub(super) fn scrub_current_number(&self) -> String {
        match &self.open {
            Some(OpenBook::Text(r)) => r
                .page_numbers()
                .map(|(p, all)| format!("{p} of {all}"))
                .unwrap_or_default(),
            Some(OpenBook::Pdf(r)) => {
                format!("{} of {}", r.number(r.page()), r.part().len().max(1))
            }
            None => String::new(),
        }
    }

    /// The four bookmarks nearest to the page on screen, without its own,
    /// in reading order. Nearest by pages, or by letters while pages are
    /// counted.
    fn nearest(&self, marks: &[Bookmark]) -> Vec<(Bookmark, String)> {
        let here = self.bookmark_here();
        let far = |m: &Bookmark| -> f32 {
            let (spine, pos) = (m.spine as usize, m.pos());
            match &self.open {
                Some(OpenBook::Text(r)) => match (r.page_numbers(), r.book_page_of(spine, pos)) {
                    (Some((now, _)), Some(p)) => now.abs_diff(p) as f32,
                    _ => r
                        .share_of(spine, pos)
                        .map_or(spine.abs_diff(r.spine()) as f32, |s| {
                            (s - r.progress_fraction()).abs()
                        }),
                },
                Some(OpenBook::Pdf(r)) => r.page().abs_diff(spine) as f32,
                None => 0.0,
            }
        };
        let mut near: Vec<&Bookmark> = marks.iter().filter(|m| Some(*m) != here.as_ref()).collect();
        near.sort_by(|a, b| far(a).total_cmp(&far(b)));
        near.truncate(4);
        near.sort_by_key(|m| m.at());
        near.into_iter()
            .map(|m| (m.clone(), self.digits_of(m.spine as usize, m.pos())))
            .collect()
    }

    /// Where a chapter of the list on screen starts. Until the whole book
    /// was read the list knows only its file.
    fn exact_place(&mut self, spine: usize, pos: Pos) -> Pos {
        let exact = self.menu.exact;
        match &mut self.open {
            // `pos` is then the place of the row among those of the file.
            Some(OpenBook::Text(r)) if !exact => r.find_stop(spine, pos.1 as usize),
            _ => pos,
        }
    }

    /// The page of Contents the chapter on screen is on.
    fn page_of_here(&mut self) -> usize {
        match &mut self.open {
            Some(OpenBook::Text(r)) => {
                let n = r.stops().0.len();
                r.current_stop() / submenu::chapters_per_page(n)
            }
            Some(OpenBook::Pdf(r)) => (r.page() - r.part().start) / submenu::THUMBS,
            None => 0,
        }
    }

    fn contents_data(&mut self) -> (List<Chapter>, usize) {
        let marks = self.marks();
        let page = self.menu.page;
        let Some(OpenBook::Text(r)) = &mut self.open else {
            return (List::default(), 0);
        };
        let (stops, exact) = r.stops();
        self.menu.exact = exact;
        let here = r.current_stop();
        let now = r.page_numbers().map(|(p, _)| p);
        let all = r.book_pages();
        let per = submenu::chapters_per_page(stops.len());
        let starts: Vec<Option<usize>> = stops
            .iter()
            .map(|s| r.book_page_of(s.spine, s.pos).filter(|_| exact))
            .collect();
        let rows = stops
            .iter()
            .enumerate()
            .skip(page * per)
            .take(per)
            .map(|(i, s)| {
                let next = stops.get(i + 1);
                let at = |m: &&Bookmark| {
                    let p = (m.spine as usize, m.pos());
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
                    bookmarks: match exact {
                        true => marks.iter().filter(at).count(),
                        false => 0,
                    },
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
        for m in marks.iter().skip(page * per).take(per) {
            let spine = m.spine as usize;
            let mut row = Mark {
                mark: m.clone(),
                page: self.digits_of(spine, m.pos()),
                chapter: String::new(),
                words: String::new(),
                image: None,
            };
            if pdf {
                row.chapter = self.paper_name(spine);
                // A bare number says what it is.
                if row.chapter == row.page {
                    row.chapter = format!("Page {}", row.page);
                }
                row.image = self.small(Small::Page(spine, submenu::MARK_W));
            } else {
                // One from an older file: its chapter is read once.
                if m.words.is_empty() {
                    row.mark = self.found(m);
                }
                row.words = format!("{}…", row.mark.words);
                let r = self.text();
                row.chapter = r
                    .and_then(|r| r.stop_name(spine, m.pos()))
                    .unwrap_or_default();
            }
            rows.push(row);
        }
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
                    page: self.digits_of(spine, pos),
                    spine,
                    pos,
                });
            }
        }
        if self.pdf().is_some() {
            rows = self.strip_rows();
        }
        List {
            book: self.book_name(),
            rows,
            page,
            pages: self.quotes().div_ceil(per).max(1),
        }
    }
}

//! Home, All books, Contents and Notes: gathers what `screens` draws from
//! the library, the state and the open book, and acts on their taps.
//!
//! The open book stays in `App::held` while one of these is shown, so
//! going back to the page is instant.

use std::io;

use folio_doc::Block;
use folio_layout::{Canvas, Fonts, GrayImage, ImageSource, Pos, Settings};

use super::{App, Held, Reader, Screen, Stop};
use crate::highlights::{block_text, Highlight};
use crate::library::{self, natural_cmp, LibEntry};
use crate::link::Link;
use crate::proto::{MODE_CONTENT, MODE_FULL};
use crate::screens::home::{BookLine, HomeData, Lead, Paragraph, Quote};
use crate::screens::{add, books, contents, home, home_book, notes, Action, Hit, PAGE_H, PAGE_W};
use crate::ui::Rect;

/// Chars of the current page's text given to the open book on Home; it
/// holds about 1,300.
const LEAD_CHARS: usize = 3000;

/// A row of All books.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    /// Index into `App::shelves`.
    Shelf(usize),
    /// Index into `App::entries`.
    Book(usize),
}

/// What the open book on Home shows.
#[derive(Default)]
struct OpenPages {
    text: Vec<Paragraph>,
    /// Picture of the current page, at the top of the left side.
    picture: Option<GrayImage>,
    /// Paragraph the right side starts with, if that is fixed.
    right_at: Option<usize>,
    /// Picture of the next page, on the right side.
    next: Option<GrayImage>,
}

/// Fewer chars than this on the current page and after it in its chapter
/// (a cover, a title page): the open book goes on with the next chapters.
const SHORT_CHAPTER: usize = 300;
/// Most chapters looked at to find something for it.
const LOOK_AHEAD: usize = 12;

impl<L: Link> App<L> {
    /// Home, with a fresh look at the books folder. Cached titles show at
    /// once; the rest are filled in between messages.
    pub fn show_home(&mut self, mode: i32) -> io::Result<()> {
        self.hold_book();
        self.rescan();
        self.hold_lead();
        self.screen = Screen::Home;
        self.redraw_desk(Some(mode))
    }

    pub(super) fn rescan(&mut self) {
        let (entries, pending) =
            library::scan_cached(&self.books_dir(), &self.state, &self.lib_cache);
        let rels = entries.iter().map(|e| e.rel.clone()).collect();
        self.lib_cache.retain_rels(&rels);
        self.entries = entries;
        self.lib_pending = pending.into();
    }

    /// The book Home leads with: the last one opened, else the first.
    fn lead_index(&self) -> Option<usize> {
        self.state
            .last_opened()
            .and_then(|rel| self.entries.iter().position(|e| e.rel == rel))
            .or(if self.entries.is_empty() {
                None
            } else {
                Some(0)
            })
    }

    /// Opens the lead book, if it is not open already. One that fails to
    /// open leads without its text; a tap then says why.
    fn hold_lead(&mut self) {
        let Some(rel) = self.lead_index().map(|i| self.entries[i].rel.clone()) else {
            self.held = None;
            return;
        };
        if self.held.as_ref().is_some_and(|h| h.rel() == rel) {
            return;
        }
        self.held = self
            .load_book(&rel)
            .map_err(|e| eprintln!("folio-remarkable: {e}"))
            .ok();
    }

    pub(super) fn show_books(&mut self) -> io::Result<()> {
        self.screen = Screen::Books;
        self.books_page = 0;
        self.sort_books();
        self.redraw_desk(Some(MODE_FULL))
    }

    /// Contents of the open book, at the part being read.
    pub(super) fn show_contents(&mut self) -> io::Result<()> {
        self.hold_book();
        let Some(Held::Text(r)) = &mut self.held else {
            return self.show_home(MODE_FULL);
        };
        self.contents_page = contents::page_of(r.current_stop());
        self.screen = Screen::Contents;
        self.redraw_desk(Some(MODE_FULL))
    }

    pub(super) fn show_notes(&mut self) -> io::Result<()> {
        self.hold_book();
        // From a PDF, which has no notes: those of the last book that has.
        if matches!(self.held, Some(Held::Pdf(_))) {
            let with = self.entries.iter().find(|e| e.highlights > 0);
            if let Some(rel) = with.map(|e| e.rel.clone()) {
                self.held = self.load_book(&rel).ok();
            }
        }
        if !matches!(self.held, Some(Held::Text(_))) {
            return self.show_home(MODE_FULL);
        }
        self.notes_page = 0;
        self.screen = Screen::Notes;
        self.redraw_desk(Some(MODE_FULL))
    }

    /// Draws the screen again. With no `mode`, presents only what changed.
    pub(super) fn redraw_desk(&mut self, mode: Option<i32>) -> io::Result<()> {
        self.redraw_desk_as(mode, MODE_CONTENT)
    }

    /// [`Self::redraw_desk`] with the mode for a change alone.
    pub(super) fn redraw_desk_as(&mut self, mode: Option<i32>, change: i32) -> io::Result<()> {
        let (canvas, hits) = match self.screen {
            Screen::Home => {
                let data = self.home_data();
                home::draw(&mut self.fonts, &data)
            }
            Screen::Books => {
                let data = self.books_data();
                books::draw(&mut self.fonts, &data)
            }
            Screen::Contents => match self.contents_data() {
                Some(data) => contents::draw(&mut self.fonts, &data),
                None => return Ok(()),
            },
            Screen::Notes => match self.notes_data() {
                Some(data) => notes::draw(&mut self.fonts, &data),
                None => return Ok(()),
            },
            Screen::Add(_) => match self.add_data() {
                Some(data) => add::draw(&mut self.fonts, &data),
                None => return Ok(()),
            },
            _ => return Ok(()),
        };
        let (canvas, hits) = fit_screen(canvas, hits, self.w, self.h);
        self.hits = hits;
        self.lib_last_present = std::time::Instant::now();
        let r = match mode {
            Some(m) => self.present_canvas(canvas, m),
            None => self.present_changes_in(canvas, change),
        };
        self.sync_ink();
        r
    }

    /// Does what a touch area on one of these screens says.
    pub(super) fn act(&mut self, action: Action) -> io::Result<()> {
        match action {
            Action::Close => {
                self.quit = true;
                Ok(())
            }
            Action::ContinueBook => match self.lead_index() {
                Some(i) => self.open_book(i),
                None => Ok(()),
            },
            Action::OpenBook(i) => self.open_book(i),
            Action::GoTo { spine, block, ch } => self.go_to(spine, (block as u32, ch as u32)),
            Action::AllBooks => self.show_books(),
            Action::AddBooks => self.show_add(),
            Action::AddDone => self.add_done(),
            Action::Retry => self.add_retry(),
            Action::OpenArrived(i) => self.open_arrived(i),
            Action::OpenShelf(i) => match self.shelves.get(i).cloned() {
                Some(path) => self.open_shelf(path),
                None => Ok(()),
            },
            Action::ShelfUp => {
                let up = self.shelf.rsplit_once('/').map_or("", |(up, _)| up);
                self.open_shelf(up.to_string())
            }
            Action::AllNotes | Action::Notes => self.show_notes(),
            Action::Contents => self.show_contents(),
            Action::Home | Action::LookAgain => self.show_home(MODE_FULL),
            Action::BackToPage => match self.held.take() {
                Some(h) => self.read(h, MODE_FULL),
                None => self.show_home(MODE_FULL),
            },
            Action::SortRecent => self.sort_by("recent"),
            Action::SortTitle => self.sort_by("title"),
            Action::SortAuthor => self.sort_by("author"),
            Action::PrevPage => self.turn_list(-1),
            Action::NextPage => self.turn_list(1),
        }
    }

    pub(super) fn open_book(&mut self, i: usize) -> io::Result<()> {
        match self.entries.get(i).map(|e| e.rel.clone()) {
            Some(rel) => self.open_rel(&rel),
            None => Ok(()),
        }
    }

    fn turn_list(&mut self, by: isize) -> io::Result<()> {
        let page = match &mut self.screen {
            Screen::Books => &mut self.books_page,
            Screen::Contents => &mut self.contents_page,
            Screen::Notes => &mut self.notes_page,
            Screen::Add(a) => &mut a.page,
            _ => return Ok(()),
        };
        *page = page.saturating_add_signed(by);
        self.redraw_desk(Some(MODE_CONTENT))
    }

    /// Opens the page of the open book that holds `pos`.
    fn go_to(&mut self, spine: usize, pos: Pos) -> io::Result<()> {
        let settings = self.settings();
        let Some(Held::Text(mut r)) = self.held.take() else {
            return self.show_home(MODE_FULL);
        };
        match r.go_to(&mut self.fonts, &settings, spine, pos) {
            Ok(()) => self.read(Held::Text(r), MODE_FULL),
            Err(e) => self.show_error(e),
        }
    }

    // ------------------------------------------------------------ Home

    fn home_data(&mut self) -> HomeData {
        let settings = self.settings();
        let pages = match &mut self.held {
            Some(Held::Text(r)) => open_pages(r, &mut self.fonts, &settings),
            _ => OpenPages::default(),
        };
        let mut pages = Some(pages);
        let lead_at = self.lead_index();
        let lead_entry = lead_at.map(|i| self.entries[i].clone());
        let mut marked = Vec::new();
        let lead = lead_entry.map(|e| {
            let mut lead = Lead {
                title: e.title,
                author: e.author.unwrap_or_default(),
                chapter: String::new(),
                text: Vec::new(),
                images: Vec::new(),
                picture: None,
                right_at: None,
                next: None,
            };
            match &mut self.held {
                Some(Held::Text(r)) if r.rel == e.rel => {
                    let chapter = r.chapter_label();
                    if chapter != lead.title {
                        lead.chapter = chapter;
                    }
                    let p = pages.take().unwrap_or_default();
                    lead.text = p.text;
                    lead.picture = p.picture;
                    lead.right_at = p.right_at;
                    lead.next = p.next;
                    marked = last_quotes(r, 3);
                }
                Some(Held::Pdf(r)) if r.rel == e.rel => {
                    lead.chapter = lower_first(&r.place_label());
                    lead.images = r.thumbs(home_book::IMAGE_W, home_book::IMAGE_H);
                }
                _ => {}
            }
            if lead.text.is_empty() && lead.picture.is_none() && lead.images.is_empty() {
                // Nothing to show, or it would not open: its title page.
                lead.text = title_page(&lead);
            }
            lead
        });
        let others = |opened: bool| -> Vec<BookLine> {
            self.entries
                .iter()
                .enumerate()
                .filter(|&(i, e)| Some(i) != lead_at && (e.opened > 0) == opened)
                .take(3)
                .map(|(index, e)| BookLine {
                    index,
                    title: e.title.clone(),
                    author: e.author.clone().unwrap_or_default(),
                    progress: self.state.read_fraction(&e.rel),
                })
                .collect()
        };
        let mut also = others(true);
        let also_new = also.is_empty();
        if also_new {
            also = others(false);
        }
        let no_marks = lead_at.is_some_and(|i| is_pdf(&self.entries[i]));
        HomeData {
            date: today(),
            lead,
            marked,
            no_marks,
            other_notes: self.entries.iter().any(|e| e.highlights > 0),
            also_new,
            also,
            total_books: self.entries.len(),
        }
    }

    // ------------------------------------------------------- All books

    fn sort(&self) -> books::Sort {
        match self.state.sort.as_str() {
            "title" => books::Sort::Title,
            "author" => books::Sort::Author,
            _ => books::Sort::Recent,
        }
    }

    fn sort_by(&mut self, how: &str) -> io::Result<()> {
        self.state.sort = how.to_string();
        self.dirty = true;
        self.save_now();
        self.books_page = 0;
        self.sort_books();
        self.redraw_desk(Some(MODE_CONTENT))
    }

    fn open_shelf(&mut self, path: String) -> io::Result<()> {
        self.shelf = path;
        self.show_books()
    }

    /// Works out the rows of the open shelf once; titles that land later
    /// never move a row under a finger. Shelves come first, by name.
    fn sort_books(&mut self) {
        if !self.shelf.is_empty() && !self.books_dir().join(&self.shelf).is_dir() {
            // The folder is gone.
            self.shelf.clear();
        }
        let (_, mut order) = shelf_rows(&self.entries, &self.shelf);
        let mut shelves = self.shelves_in(&self.shelf);
        shelves.sort_by(|a, b| by_text(shelf_name(a), shelf_name(b)));
        // `entries` are already in recent order, and the sort is stable.
        match self.sort() {
            books::Sort::Recent => {}
            books::Sort::Title => {
                order.sort_by(|&a, &b| by_key(&self.entries[a], &self.entries[b], title_key))
            }
            books::Sort::Author => order.sort_by(|&a, &b| {
                let (a, b) = (&self.entries[a], &self.entries[b]);
                by_key(a, b, author_key).then_with(|| by_key(a, b, title_key))
            }),
        }
        self.books_order = (0..shelves.len())
            .map(Row::Shelf)
            .chain(order.into_iter().map(Row::Book))
            .collect();
        self.shelves = shelves;
    }

    /// The shelves right inside `path`, empty folders too.
    fn shelves_in(&self, path: &str) -> Vec<String> {
        let (mut shelves, _) = shelf_rows(&self.entries, path);
        let dirs = std::fs::read_dir(self.books_dir().join(path));
        for e in dirs.into_iter().flatten().filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            let hidden = name.starts_with('.') || name == "__MACOSX";
            if hidden || !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let full = if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            };
            // A folder can also be a book.
            let book = self.entries.iter().any(|e| e.rel == full);
            if !book && !shelves.contains(&full) {
                shelves.push(full);
            }
        }
        shelves
    }

    fn row(&self, row: Row) -> Option<books::BookRow> {
        match row {
            Row::Shelf(index) => {
                let path = self.shelves.get(index)?;
                let under = |e: &&LibEntry| in_shelf(&e.rel, path).is_some();
                let mut inside = self.shelves_in(path);
                inside.sort_by(|a, b| by_text(shelf_name(a), shelf_name(b)));
                let inside: Vec<&str> = inside.iter().map(|p| shelf_name(p)).collect();
                Some(books::BookRow {
                    index,
                    title: shelf_name(path).to_string(),
                    author: inside.join(", "),
                    status: String::new(),
                    shelf: Some(self.entries.iter().filter(under).count()),
                })
            }
            Row::Book(index) => {
                let e = self.entries.get(index)?;
                Some(books::BookRow {
                    index,
                    title: e.title.clone(),
                    author: e.author.clone().unwrap_or_default(),
                    status: self.status(e),
                    shelf: None,
                })
            }
        }
    }

    fn books_data(&mut self) -> books::BooksData {
        let pages = self.books_order.len().div_ceil(books::ROWS_PER_PAGE);
        self.books_page = self.books_page.min(pages.saturating_sub(1));
        let rows = self
            .books_order
            .iter()
            .skip(self.books_page * books::ROWS_PER_PAGE)
            .take(books::ROWS_PER_PAGE)
            .filter_map(|&row| self.row(row))
            .collect();
        books::BooksData {
            title: if self.shelf.is_empty() {
                "All books".to_string()
            } else {
                self.shelf.replace('/', ", ")
            },
            in_shelf: !self.shelf.is_empty(),
            sort: self.sort(),
            rows,
            page: self.books_page,
            pages,
        }
    }

    fn status(&self, e: &LibEntry) -> String {
        if e.opened == 0 {
            "New".to_string()
        } else if is_pdf(e) {
            lower_first(&self.state.place(&e.rel).label)
        } else {
            let read = self.state.read_fraction(&e.rel);
            format!("{}%", (read * 100.0).round() as u32)
        }
    }

    // -------------------------------------------------------- Contents

    fn contents_data(&mut self) -> Option<contents::ContentsData> {
        let Some(Held::Text(r)) = &mut self.held else {
            return None;
        };
        let stops = r.stops();
        let current = r.current_stop();
        let word = r.book_offset();
        let marks = r
            .highlights
            .highlights
            .clone()
            .iter()
            .filter_map(|h| {
                let at = mark_offset(r, h)?;
                let chapter = stop_at(&stops, at);
                let s = stops.get(chapter)?;
                Some(contents::Mark {
                    chapter,
                    t: (at.saturating_sub(s.start)) as f32 / s.len.max(1) as f32,
                })
            })
            .collect();
        let chapters: Vec<contents::Chapter> = stops
            .iter()
            .map(|s| contents::Chapter {
                name: s.name.clone(),
                page: r.book_page_of(s.spine, s.pos).map(|p| p as u32),
                start: s.start,
                words: s.len,
                target: Action::GoTo {
                    spine: s.spine,
                    block: s.pos.0 as usize,
                    ch: s.pos.1 as usize,
                },
            })
            .collect();
        let pages = chapters.len().div_ceil(contents::ROWS_PER_PAGE);
        self.contents_page = self.contents_page.min(pages.saturating_sub(1));
        Some(contents::ContentsData {
            title: r.book.title.clone(),
            chapters,
            current,
            word,
            marks,
            page: self.contents_page,
        })
    }

    // ----------------------------------------------------------- Notes

    fn notes_data(&mut self) -> Option<notes::NotesData> {
        let Some(Held::Text(r)) = &mut self.held else {
            return None;
        };
        let stops = r.stops();
        let mut marks = r.highlights.highlights.clone();
        marks.sort_by_key(|h| (h.spine, start_of(h)));
        let entries: Vec<notes::NoteEntry> = marks
            .iter()
            .map(|h| {
                let at = mark_offset(r, h).unwrap_or(0);
                notes::NoteEntry {
                    chapter: stops
                        .get(stop_at(&stops, at))
                        .map(|s| s.name.clone())
                        .unwrap_or_default(),
                    quote: one_line(&h.quote),
                    note: String::new(),
                    page: r
                        .book_page_of(h.spine as usize, start_of(h))
                        .map(|p| p as u32),
                    target: target_of(h),
                }
            })
            .collect();
        let title = r.book.title.clone();
        let pages = notes::paginate(&mut self.fonts, &entries);
        self.notes_page = self.notes_page.min(pages.len().saturating_sub(1));
        let (a, b) = pages.get(self.notes_page).copied().unwrap_or((0, 0));
        Some(notes::NotesData {
            title,
            total: entries.len(),
            entries: entries[a..b].to_vec(),
            page: self.notes_page,
            pages: pages.len(),
        })
    }
}

// ------------------------------------------------------------- marks

fn start_of(h: &Highlight) -> Pos {
    h.resolved.unwrap_or_else(|| h.range()).0
}

fn target_of(h: &Highlight) -> Action {
    let (block, ch) = start_of(h);
    Action::GoTo {
        spine: h.spine as usize,
        block: block as usize,
        ch: ch as usize,
    }
}

/// Chars of the book before a mark.
fn mark_offset(r: &mut Reader, h: &Highlight) -> Option<u64> {
    r.offset_in(h.spine as usize, start_of(h))
}

/// Index of the chapter that holds char `at` of the book.
fn stop_at(stops: &[Stop], at: u64) -> usize {
    stops.partition_point(|s| s.start <= at).saturating_sub(1)
}

/// The last `n` marks made, newest first.
pub(super) fn last_quotes(r: &Reader, n: usize) -> Vec<Quote> {
    let hs = &r.highlights.highlights;
    let mut order: Vec<usize> = (0..hs.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((hs[i].created_ms, i)));
    order
        .into_iter()
        .take(n)
        .map(|i| Quote {
            text: one_line(&hs[i].quote),
            page_label: r.mark_page_label(i),
            target: target_of(&hs[i]),
        })
        .collect()
}

/// A quote over two paragraphs as one line of text.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn title_page(lead: &Lead) -> Vec<Paragraph> {
    [&lead.title, &lead.author]
        .into_iter()
        .filter(|t| !t.is_empty())
        .map(|t| Paragraph {
            text: t.clone(),
            marks: Vec::new(),
        })
        .collect()
}

/// What the open book shows for the page being read: its text and what
/// follows in the chapter. A page with a picture has it on the left. A
/// cover or title page goes on, on the right, with the next chapter: its
/// picture if it opens with one, else its text.
fn open_pages(r: &mut Reader, fonts: &mut Fonts, settings: &Settings) -> OpenPages {
    let end = r.lay_end(fonts, settings);
    let start = r.current_pos();
    let last = if end.1 > 0 { end.0 + 1 } else { end.0 };
    let on_page = start.0 as usize..(last as usize).min(r.chapter.blocks.len());
    let mut out = OpenPages {
        text: chapter_text(&r.chapter, start, &marks_here(r), LEAD_CHARS),
        ..OpenPages::default()
    };
    let words: usize = r.chapter.blocks[on_page.clone()]
        .iter()
        .filter(|b| !matches!(b, Block::Image { .. }))
        .map(|b| b.text_len())
        .sum();
    // A small picture among much text is not the page.
    if words < 1200 {
        let blocks = r.chapter.blocks[on_page].to_vec();
        out.picture = biggest(r, &blocks);
    }
    if out.picture.is_some() && words == 0 {
        out.right_at = Some(0);
    }
    let chars: usize = out.text.iter().map(|p| p.text.chars().count()).sum();
    if chars >= SHORT_CHAPTER {
        return out;
    }
    let first = r.spine + 1;
    for i in first..r.book.spine_len().min(first + LOOK_AHEAD) {
        let Ok(ch) = r.book.chapter_safe(i) else {
            continue;
        };
        let opens = ch.blocks.iter().take(3).cloned().collect::<Vec<_>>();
        let next = biggest(r, &opens);
        let text = chapter_text(&ch, (0, 0), &[], LEAD_CHARS);
        if next.is_none() && text.is_empty() {
            continue;
        }
        // The right side is free unless the chapter's end is there.
        if out.right_at.is_none() {
            out.right_at = Some(out.text.len());
        }
        if next.is_some() && chars == 0 || next.is_some() && out.picture.is_some() {
            out.next = next;
        } else {
            out.text.extend(text);
        }
        break;
    }
    out
}

/// The largest image in `blocks` that is not a logo.
fn biggest(r: &mut Reader, blocks: &[Block]) -> Option<GrayImage> {
    let mut best: Option<GrayImage> = None;
    for b in blocks {
        if let Block::Image { src, .. } = b {
            if let Some(img) = r.book.images().load(src) {
                let area = |g: &GrayImage| u64::from(g.w) * u64::from(g.h);
                if img.w.max(img.h) > 240 && best.as_ref().is_none_or(|o| area(&img) > area(o)) {
                    best = Some(img);
                }
            }
        }
    }
    best
}

/// Marks in the open chapter.
fn marks_here(r: &Reader) -> Vec<(Pos, Pos)> {
    r.highlights
        .highlights
        .iter()
        .filter(|h| h.spine as usize == r.spine)
        .filter_map(|h| h.resolved)
        .collect()
}

/// A chapter's text from `start` on, about `max` chars, with `ranges`
/// marked.
fn chapter_text(
    ch: &folio_doc::Chapter,
    start: Pos,
    ranges: &[(Pos, Pos)],
    max: usize,
) -> Vec<Paragraph> {
    let (first, skip) = start;
    let mut out = Vec::new();
    let mut taken = 0;
    for (b, block) in ch.blocks.iter().enumerate().skip(first as usize) {
        if taken >= max {
            break;
        }
        if matches!(block, Block::Image { .. } | Block::Rule) || folio_layout::repeats_title(ch, b)
        {
            continue;
        }
        let full = block_text(block);
        let byte = |c: u32| {
            full.char_indices()
                .nth(c as usize)
                .map_or(full.len(), |(i, _)| i)
        };
        let from = if b == first as usize { byte(skip) } else { 0 };
        let text = full[from..].to_string();
        if text.trim().is_empty() {
            continue;
        }
        let b = b as u32;
        let marks = ranges
            .iter()
            .filter(|&&(s, e)| s.0 <= b && e.0 >= b)
            .map(|&(s, e)| {
                let lo = if s.0 < b { 0 } else { byte(s.1) };
                let hi = if e.0 > b { full.len() } else { byte(e.1) };
                (lo.saturating_sub(from), hi.saturating_sub(from))
            })
            .filter(|&(lo, hi)| lo < hi)
            .collect();
        taken += text.chars().count();
        out.push(Paragraph { text, marks });
    }
    out
}

// ----------------------------------------------------------- shelves

/// The part of `rel` below the shelf `path`; `None` when not in it.
fn in_shelf<'a>(rel: &'a str, path: &str) -> Option<&'a str> {
    if path.is_empty() {
        return Some(rel);
    }
    rel.strip_prefix(path)?.strip_prefix('/')
}

fn shelf_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// The shelves right inside `path`, and its own books (as indices).
fn shelf_rows(entries: &[LibEntry], path: &str) -> (Vec<String>, Vec<usize>) {
    let mut shelves: Vec<String> = Vec::new();
    let mut books = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let Some(rest) = in_shelf(&e.rel, path) else {
            continue;
        };
        match rest.split_once('/') {
            None => books.push(i),
            Some((name, _)) => {
                let full = e.rel[..e.rel.len() - rest.len() + name.len()].to_string();
                if !shelves.contains(&full) {
                    shelves.push(full);
                }
            }
        }
    }
    (shelves, books)
}

// ----------------------------------------------------------- sorting

fn title_key(e: &LibEntry) -> String {
    let t = e.title.trim();
    for article in ["the ", "an ", "a "] {
        if let Some(head) = t.get(..article.len()) {
            if head.eq_ignore_ascii_case(article) {
                return t[article.len()..].trim_start().to_string();
            }
        }
    }
    t.to_string()
}

fn author_key(e: &LibEntry) -> String {
    let a = e.author.as_deref().unwrap_or("");
    a.split_whitespace().last().unwrap_or("").to_string()
}

/// Latin before Devanagari, no key last, then natural order.
fn by_key(a: &LibEntry, b: &LibEntry, key: fn(&LibEntry) -> String) -> std::cmp::Ordering {
    by_text(&key(a), &key(b))
}

fn by_text(a: &str, b: &str) -> std::cmp::Ordering {
    let rank = |k: &str| match k.chars().find(|c| c.is_alphanumeric()) {
        None => 2,
        Some(c) if ('\u{0900}'..='\u{097f}').contains(&c) => 1,
        Some(_) => 0,
    };
    rank(a).cmp(&rank(b)).then_with(|| natural_cmp(a, b))
}

// -------------------------------------------------------------- misc

fn is_pdf(e: &LibEntry) -> bool {
    e.rel.to_ascii_lowercase().ends_with(".pdf")
}

/// "Page 3 of 14" as "page 3 of 14".
fn lower_first(s: &str) -> String {
    let mut it = s.chars();
    match it.next() {
        Some(c) => c.to_lowercase().chain(it).collect(),
        None => String::new(),
    }
}

/// Today in local time: "Wednesday, 23 December 2026".
fn today() -> String {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    // SAFETY: `tm` is plain data and both pointers are valid for the call.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return String::new();
        }
        tm
    };
    match (
        DAYS.get(tm.tm_wday as usize),
        MONTHS.get(tm.tm_mon as usize),
    ) {
        (Some(d), Some(m)) => format!("{d}, {} {m} {}", tm.tm_mday, tm.tm_year + 1900),
        _ => String::new(),
    }
}

/// These screens are drawn for the real panel. On any other size (tests)
/// the picture and its touch areas are scaled to it.
fn fit_screen(c: Canvas, hits: Vec<Hit>, w: u32, h: u32) -> (Canvas, Vec<Hit>) {
    if (c.width, c.height) == (w, h) {
        return (c, hits);
    }
    let mut out = Canvas::new(w, h);
    for y in 0..h {
        let sy = y * PAGE_H / h;
        for x in 0..w {
            let sx = x * PAGE_W / w;
            out.pixels[(y * w + x) as usize] = c.pixels[(sy * c.width + sx) as usize];
        }
    }
    let fx = |v: i32| v * w as i32 / PAGE_W as i32;
    let fy = |v: i32| v * h as i32 / PAGE_H as i32;
    let hits = hits
        .into_iter()
        .map(|t| Hit {
            rect: Rect::new(fx(t.rect.x), fy(t.rect.y), fx(t.rect.w), fy(t.rect.h)),
            action: t.action,
        })
        .collect();
    (out, hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, author: &str) -> LibEntry {
        LibEntry {
            rel: format!("{title}.txt"),
            title: title.into(),
            author: (!author.is_empty()).then(|| author.to_string()),
            opened: 0,
            place_label: String::new(),
            highlights: 0,
        }
    }

    #[test]
    fn sort_keys_skip_articles_and_use_the_last_name() {
        let mut v = [
            entry("खिड़की", "फ़ोलियो"),
            entry("The Whale", "Herman Melville"),
            entry("A Room", ""),
            entry("Emma", "Jane Austen"),
        ];
        v.sort_by(|a, b| by_key(a, b, title_key));
        let t: Vec<&str> = v.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(t, ["Emma", "A Room", "The Whale", "खिड़की"]);
        v.sort_by(|a, b| by_key(a, b, author_key));
        let t: Vec<&str> = v.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(t, ["Emma", "The Whale", "खिड़की", "A Room"]);
    }

    #[test]
    fn shelves_are_the_folders_right_inside() {
        let mut v = vec![entry("Top", "")];
        for rel in [
            "Hindi/Stories/a.txt",
            "Hindi/Stories/b.txt",
            "Hindi/c.txt",
            "Hindi Extra/d.txt",
            "मराठी/गोष्टी/e.txt",
        ] {
            v.push(LibEntry {
                rel: rel.into(),
                ..entry("x", "")
            });
        }
        let (s, b) = shelf_rows(&v, "");
        assert_eq!((s.len(), b), (3, vec![0]));
        let (s, b) = shelf_rows(&v, "Hindi");
        assert_eq!((s, b), (vec!["Hindi/Stories".to_string()], vec![3]));
        let (s, b) = shelf_rows(&v, "मराठी/गोष्टी");
        assert_eq!((s.len(), b), (0, vec![5]));
        assert_eq!(shelf_name("मराठी/गोष्टी"), "गोष्टी");
    }

    #[test]
    fn today_reads_like_a_date() {
        let d = today();
        assert_eq!(d.split(' ').count(), 4, "{d}");
        assert!(d.contains("day, "), "{d}");
    }
}

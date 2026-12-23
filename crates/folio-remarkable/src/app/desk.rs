//! Home, All books, Contents and Notes: gathers what `screens` draws from
//! the library, the state and the open book, and acts on their taps.
//!
//! The open book stays in `App::held` while one of these is shown, so
//! going back to the page is instant.

use std::io;

use folio_layout::{Canvas, GrayImage, Pos};

use super::{App, Held, Reader, Screen, Stop};
use crate::highlights::Highlight;
use crate::library::{self, natural_cmp, LibEntry};
use crate::link::Link;
use crate::proto::{MODE_CONTENT, MODE_FULL};
use crate::screens::home::{BookLine, HomeData, Lead};
use crate::screens::{add, books, contents, home, notes, Action, Hit, PAGE_H, PAGE_W};
use crate::ui::Rect;

/// A row of All books.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    /// Index into `App::shelves`.
    Shelf(usize),
    /// Index into `App::entries`.
    Book(usize),
}

impl<L: Link> App<L> {
    /// Home, with a fresh look at the books folder. Cached titles show at
    /// once; the rest are filled in between messages.
    pub fn show_home(&mut self, mode: i32) -> io::Result<()> {
        self.hold_book();
        self.rescan();
        self.hold_lead();
        self.screen = Screen::Home;
        // Covers are filled one at a time from the idle path (see
        // `cover_idle_slice`); Home draws at once with generated
        // covers for anything not loaded yet.
        self.queue_home_covers();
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
        let lead_at = self.lead_index();
        let mut lead = lead_at.map(|i| {
            let e = self.entries[i].clone();
            let mut lead = Lead {
                title: e.title.clone(),
                author: e.author.clone().unwrap_or_default(),
                place: e.place_label.clone(),
                progress: self.state.read_fraction(&e.rel),
                cover: None,
            };
            match &self.held {
                Some(Held::Text(r)) if r.rel == e.rel => {
                    let chapter = r.chapter_label();
                    let (_, page) = r.strip_info_lines();
                    let mut parts: Vec<String> = Vec::new();
                    if chapter != lead.title && !chapter.is_empty() {
                        parts.push(chapter);
                    }
                    if !page.is_empty() {
                        parts.push(page);
                    }
                    if !parts.is_empty() {
                        lead.place = parts.join(", ");
                    }
                    lead.progress = r.progress_fraction();
                }
                Some(Held::Pdf(r)) if r.rel == e.rel => {
                    lead.place = r.place_label();
                    lead.progress = r.progress();
                }
                _ => {}
            }
            lead
        });
        // Up to five other recent books: opened ones first (entries
        // are recent-first), then unopened ones to fill the shelf.
        // Covers come only from what the idle fill already loaded:
        // this draw never opens a book.
        let mut also: Vec<BookLine> = Vec::new();
        for i in self.shelf_indices(lead_at) {
            let e = &self.entries[i];
            also.push(BookLine {
                index: i,
                title: e.title.clone(),
                author: e.author.clone().unwrap_or_default(),
                progress: self.state.read_fraction(&e.rel),
                cover: loaded_cover(&e.rel),
            });
        }
        if let (Some(lead), Some(i)) = (lead.as_mut(), lead_at) {
            lead.cover = loaded_cover(&self.entries[i].rel);
        }
        HomeData {
            morning: is_morning_hour(local_hour()),
            lead,
            also,
            total_books: self.entries.len(),
        }
    }

    /// Indices of the shelf books: up to five others, opened first.
    fn shelf_indices(&self, lead_at: Option<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        for opened in [true, false] {
            for (i, e) in self.entries.iter().enumerate() {
                if Some(i) == lead_at || (e.opened > 0) != opened || out.len() >= 5 {
                    continue;
                }
                out.push(i);
            }
        }
        out
    }

    /// Queues the covers Home needs (lead first, then the shelf).
    /// Books whose cover is already loaded are skipped.
    fn queue_home_covers(&self) {
        let lead_at = self.lead_index();
        let mut rels: Vec<String> = Vec::new();
        if let Some(i) = lead_at {
            rels.push(self.entries[i].rel.clone());
        }
        for i in self.shelf_indices(lead_at) {
            rels.push(self.entries[i].rel.clone());
        }
        COVER_STATE.with(|s| {
            let mut s = s.borrow_mut();
            // Covers already on disk are read now, so Home is complete at
            // its first drawing and needs no second refresh.
            for rel in &rels {
                if !s.loaded.contains_key(rel) {
                    let stamp = stamp_of(&self.books_dir().join(rel));
                    if let Some(c) = read_cover_cache(&self.root.join("state"), rel, stamp) {
                        s.loaded.insert(rel.clone(), c);
                    }
                }
            }
            s.wanted = rels
                .into_iter()
                .filter(|r| !s.loaded.contains_key(r))
                .collect();
            s.filled_any = false;
        });
    }

    /// One idle slice of cover filling: loads at most one cover.
    /// Returns true when the last queued cover just landed, so the
    /// caller can present Home once more. Never while the pen is
    /// down, and only while Home is showing.
    pub(super) fn cover_idle_slice(&mut self) -> bool {
        if !matches!(self.screen, Screen::Home) || self.pen.is_active() {
            return false;
        }
        let rel = COVER_STATE.with(|s| s.borrow_mut().wanted.pop_front());
        let Some(rel) = rel else {
            return false;
        };
        let cover = load_cover(&self.books_dir(), &self.root.join("state"), &rel);
        COVER_STATE.with(|s| {
            let mut s = s.borrow_mut();
            while s.loaded.len() > 64 {
                let Some(k) = s.loaded.keys().next().cloned() else {
                    break;
                };
                s.loaded.remove(&k);
            }
            s.loaded.insert(rel, cover);
            s.filled_any = true;
            let done = s.wanted.is_empty() && s.filled_any;
            if done {
                s.filled_any = false;
            }
            done
        })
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
#[cfg(test)] // Home no longer shows quotes; the app tests pin their order
pub(super) fn last_quotes(r: &Reader, n: usize) -> Vec<crate::screens::home::Quote> {
    let hs = &r.highlights.highlights;
    let mut order: Vec<usize> = (0..hs.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((hs[i].created_ms, i)));
    order
        .into_iter()
        .take(n)
        .map(|i| crate::screens::home::Quote {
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

/// The local hour (0-23), from the same localtime the date used.
fn local_hour() -> u32 {
    // SAFETY: `tm` is plain data and both pointers are valid for the call.
    let tm = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return 12;
        }
        tm
    };
    (tm.tm_hour.max(0) as u32) % 24
}

/// Morning scene hours: 06:00-17:59.
fn is_morning_hour(hour: u32) -> bool {
    home::is_morning_hour(hour)
}

// ------------------------------------------------------------- covers
//
// Scaled grayscale covers, cached on disk in the state folder so
// opening Home on the tablet never opens six books at once. Home
// draws generated covers for anything not loaded yet; the idle
// path (`cover_idle_slice`) fills one cover per slice and Home is
// presented once more when the queue empties.

/// A book's file stamp: length, mtime seconds and nanoseconds.
type Stamp = (u64, u64, u32);

fn stamp_of(path: &std::path::Path) -> Stamp {
    match std::fs::metadata(path) {
        Ok(m) => {
            let (sec, nanos) = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
            (m.len(), sec, nanos)
        }
        Err(_) => (0, 0, 0),
    }
}

/// Total budget for the cover cache directory.
const COVER_CACHE_MAX_BYTES: u64 = 6 * 1024 * 1024;
const COVER_CACHE_MAX_FILES: usize = 32;

#[derive(Default)]
struct CoverState {
    wanted: std::collections::VecDeque<String>,
    loaded: std::collections::HashMap<String, Option<GrayImage>>,
    filled_any: bool,
}

thread_local! {
    static COVER_STATE: std::cell::RefCell<CoverState> = std::cell::RefCell::new(CoverState::default());
}

/// The loaded cover of `rel`, if the idle fill has been to it.
pub(super) fn loaded_cover(rel: &str) -> Option<GrayImage> {
    COVER_STATE.with(|s| s.borrow().loaded.get(rel).cloned().flatten())
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

fn cover_cache_file(state_dir: &std::path::Path, rel: &str) -> std::path::PathBuf {
    state_dir
        .join("covers")
        .join(format!("{:016x}.gray", fnv1a(rel)))
}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// Reads a cached cover. `Some(None)` means the book is known to
/// have no cover; `None` is a miss (no file, corrupt, or the book
/// changed since). Never panics on bad bytes.
fn read_cover_cache(
    state_dir: &std::path::Path,
    rel: &str,
    stamp: Stamp,
) -> Option<Option<GrayImage>> {
    let bytes = std::fs::read(cover_cache_file(state_dir, rel)).ok()?;
    let mut at = 0usize;
    let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
        let s = bytes.get(*at..*at + n)?;
        *at += n;
        Some(s)
    };
    if take(&mut at, 8)? != b"FLCOV001" {
        return None;
    }
    let u32v =
        |at: &mut usize| -> Option<u32> { Some(u32::from_le_bytes(take(at, 4)?.try_into().ok()?)) };
    let u64v =
        |at: &mut usize| -> Option<u64> { Some(u64::from_le_bytes(take(at, 8)?.try_into().ok()?)) };
    let rel_len = u32v(&mut at)? as usize;
    if take(&mut at, rel_len)? != rel.as_bytes() {
        return None;
    }
    if (u64v(&mut at)?, u64v(&mut at)?, u32v(&mut at)?) != stamp {
        return None;
    }
    let (w, h) = (u32v(&mut at)?, u32v(&mut at)?);
    if w == 0 || h == 0 {
        return (w == 0 && h == 0 && at == bytes.len()).then_some(None);
    }
    if w > 2000 || h > 2000 || (w as usize) * (h as usize) != bytes.len() - at {
        return None;
    }
    Some(Some(GrayImage {
        w,
        h,
        pixels: bytes[at..].to_vec(),
    }))
}

/// Writes a cover (or the known-no-cover marker) atomically:
/// a temp file in the same directory, then a rename. Evicts the
/// oldest cache files past the size/count budget.
fn write_cover_cache(
    state_dir: &std::path::Path,
    rel: &str,
    stamp: Stamp,
    cover: &Option<GrayImage>,
) {
    write_cover_cache_limited(
        state_dir,
        rel,
        stamp,
        cover,
        COVER_CACHE_MAX_BYTES,
        COVER_CACHE_MAX_FILES,
    );
}

fn write_cover_cache_limited(
    state_dir: &std::path::Path,
    rel: &str,
    stamp: Stamp,
    cover: &Option<GrayImage>,
    max_bytes: u64,
    max_files: usize,
) {
    let dir = state_dir.join("covers");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut buf = Vec::new();
    buf.extend_from_slice(b"FLCOV001");
    put_u32(&mut buf, rel.len() as u32);
    buf.extend_from_slice(rel.as_bytes());
    put_u64(&mut buf, stamp.0);
    put_u64(&mut buf, stamp.1);
    put_u32(&mut buf, stamp.2);
    match cover {
        Some(g) => {
            put_u32(&mut buf, g.w);
            put_u32(&mut buf, g.h);
            buf.extend_from_slice(&g.pixels);
        }
        None => {
            put_u32(&mut buf, 0);
            put_u32(&mut buf, 0);
        }
    }
    let file = cover_cache_file(state_dir, rel);
    let tmp = dir.join(format!(
        "{}.tmp{}",
        file.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    if std::fs::write(&tmp, &buf).is_err() {
        return;
    }
    if std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    evict_cover_cache(&dir, max_bytes, max_files);
}

fn evict_cover_cache(dir: &std::path::Path, max_bytes: u64, max_files: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().is_some_and(|x| x == "gray") {
            if let Ok(m) = e.metadata() {
                files.push((
                    m.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                    m.len(),
                    path,
                ));
            }
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut kept_bytes: u64 = 0;
    for (i, (_, len, path)) in files.iter().enumerate() {
        kept_bytes += len;
        if i >= max_files || kept_bytes > max_bytes {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// One cover, from the disk cache or by opening the book once.
/// The result (including "no cover") is remembered on disk.
fn load_cover(
    books_dir: &std::path::Path,
    state_dir: &std::path::Path,
    rel: &str,
) -> Option<GrayImage> {
    let stamp = stamp_of(&books_dir.join(rel));
    if let Some(cached) = read_cover_cache(state_dir, rel, stamp) {
        return cached;
    }
    let cover = crate::book::Book::open_safe(books_dir, rel)
        .ok()
        .and_then(|mut b| b.cover_image())
        .map(|g| folio_layout::smooth_image(&g, 560.0, 462.0, 4.0));
    write_cover_cache(state_dir, rel, stamp, &cover);
    cover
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
    fn cover_cache_roundtrip_no_cover_corrupt_and_stale() {
        let d = tempfile::tempdir().unwrap();
        let state = d.path();
        let stamp: Stamp = (1234, 1700000000, 42);
        let img = GrayImage {
            w: 4,
            h: 3,
            pixels: (0..12).map(|i| i as u8 * 9).collect(),
        };
        write_cover_cache(state, "Hindi/story.epub", stamp, &Some(img.clone()));
        assert_eq!(
            read_cover_cache(state, "Hindi/story.epub", stamp),
            Some(Some(img))
        );
        // A known no-cover is remembered, distinctly from a miss.
        write_cover_cache(state, "plain.txt", stamp, &None);
        assert_eq!(read_cover_cache(state, "plain.txt", stamp), Some(None));
        assert_eq!(read_cover_cache(state, "missing.epub", stamp), None);
        // Stale: the book changed size/mtime since.
        assert_eq!(
            read_cover_cache(state, "Hindi/story.epub", (999, stamp.1, stamp.2)),
            None
        );
        // Corrupt: truncated and garbage files are misses, not panics.
        let f = cover_cache_file(state, "Hindi/story.epub");
        let bytes = std::fs::read(&f).unwrap();
        std::fs::write(&f, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(read_cover_cache(state, "Hindi/story.epub", stamp), None);
        std::fs::write(&f, b"garbage!!!").unwrap();
        assert_eq!(read_cover_cache(state, "Hindi/story.epub", stamp), None);
    }

    #[test]
    fn cover_cache_evicts_oldest_past_the_budget() {
        let d = tempfile::tempdir().unwrap();
        let state = d.path();
        let stamp: Stamp = (7, 1700000000, 0);
        let img = GrayImage {
            w: 30,
            h: 30,
            pixels: vec![120; 900],
        };
        for rel in ["a.epub", "b.epub", "c.epub", "d.epub"] {
            write_cover_cache_limited(state, rel, stamp, &Some(img.clone()), 2000, 2);
        }
        let kept: Vec<String> = std::fs::read_dir(state.join("covers"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".gray"))
            .collect();
        assert_eq!(kept.len(), 2, "at most 2 files kept: {kept:?}");
        assert!(read_cover_cache(state, "d.epub", stamp).is_some());
        assert!(read_cover_cache(state, "a.epub", stamp).is_none());
    }

    #[test]
    fn morning_window_matches_home() {
        assert!(is_morning_hour(6) && is_morning_hour(17));
        assert!(!is_morning_hour(5) && !is_morning_hour(18));
        assert!(local_hour() < 24);
    }
}

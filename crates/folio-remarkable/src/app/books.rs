//! All books, and what can be done with one book: the sheet of a held
//! book, Move, Remove, Clear writing, and a file that does not open.

use std::cmp::Ordering;
use std::io;
use std::path::Path;

use folio_layout::Canvas;

use super::{App, Sheet};
use crate::art::store::TILE;
use crate::kept;
use crate::library::{natural_cmp, LibEntry};
use crate::link::Link;
use crate::screens::books::{self, Act, Board, BooksData, HeldData, Tile};
use crate::screens::{Drawn, Hits, Screen};
use crate::state::Sort;

/// More spines than this do not fit on a board.
const ON_BOARD: usize = 40;

#[derive(Default)]
pub(super) struct Books {
    /// Path of the open shelf; "" is All books.
    pub shelf: String,
    pub page: usize,
    /// The shelves and books of the open shelf, worked out once: a title
    /// that lands later never moves a book under a finger. Books are kept
    /// by path.
    shelves: Vec<String>,
    list: Vec<String>,
}

impl Books {
    /// The books on the page on screen, by path.
    pub(super) fn on_page(&self) -> &[String] {
        let (n, all) = (self.shelves.len(), self.list.len());
        &self.list[books::range(n, all, self.page)]
    }
}

impl<L: Link> App<L> {
    pub(super) fn enter_books(&mut self, from: Screen) {
        if from != Screen::Books {
            self.books.shelf.clear();
            self.books.page = 0;
        }
        self.rescan();
        self.list_books();
    }

    pub(super) fn draw_books(&mut self) -> Drawn {
        let d = self.books_data();
        books::draw(&mut self.fonts, &d)
    }

    pub(super) fn books_act(&mut self, a: Act) -> io::Result<()> {
        match a {
            Act::Sort(s) => {
                self.state.sort = s;
                self.dirty = true;
                self.save_now();
                self.books.page = 0;
                self.list_books();
                self.update()
            }
            Act::Shelf(path) => {
                self.books.shelf = path;
                self.books.page = 0;
                self.list_books();
                self.update()
            }
            Act::Turn(by) => {
                let pages = books::pages(self.books.shelves.len(), self.books.list.len());
                let page = self.books.page.saturating_add_signed(by as isize);
                if page >= pages || page == self.books.page {
                    return Ok(());
                }
                self.books.page = page;
                self.want_shelf_covers();
                self.update()
            }
            Act::Hold(rel) => {
                self.lib.want(&self.root, vec![(rel.clone(), TILE)]);
                self.open_sheet(Sheet::Book(rel))
            }
            Act::AskMove(rel) => self.open_sheet(Sheet::Move(rel)),
            Act::MoveTo { rel, shelf } => self.move_book(&rel, &shelf),
            Act::AskRemove(rel) => self.open_sheet(Sheet::Remove(rel)),
            Act::Remove(rel) => self.remove_book(&rel),
            Act::AskClear(rel) => self.open_sheet(Sheet::Clear(rel)),
            Act::Clear(rel) => {
                self.clear_writing(&rel);
                self.sheet = None;
                self.update()?;
                self.say("The worksheet is empty again", 1600)
            }
            Act::Export(rel) => {
                if self.rel().as_deref() != Some(&rel) {
                    if let Err(e) = self.load_book(&rel) {
                        return self.trouble(&rel, &e);
                    }
                }
                self.go(Screen::Export)
            }
        }
    }

    /// Works out what stands on the open shelf, and in which order.
    fn list_books(&mut self) {
        if !self.books.shelf.is_empty() && !self.books_dir().join(&self.books.shelf).is_dir() {
            // The folder is gone.
            self.books.shelf.clear();
        }
        let shelf = self.books.shelf.clone();
        let entries = &self.lib.entries;
        let mut own: Vec<&LibEntry> = shelf_rows(entries, &shelf).1;
        // `entries` are in recent order already, and the sort is stable.
        match self.state.sort {
            Sort::Recent => {}
            Sort::Title => own.sort_by(|a, b| by_text(title_key(&a.title), title_key(&b.title))),
            Sort::Author => own.sort_by(|a, b| {
                by_text(author_key(a), author_key(b))
                    .then_with(|| by_text(title_key(&a.title), title_key(&b.title)))
            }),
        }
        self.books.list = own.into_iter().map(|e| e.rel.clone()).collect();
        self.books.shelves = shelves_in(&self.books_dir(), entries, &shelf);
        let pages = books::pages(self.books.shelves.len(), self.books.list.len());
        self.books.page = self.books.page.min(pages - 1);
        self.want_shelf_covers();
    }

    fn want_shelf_covers(&mut self) {
        let l = self.books.on_page().iter().map(|r| (r.clone(), TILE));
        self.lib.want(&self.root, l.collect());
    }

    fn books_data(&self) -> BooksData {
        let first = self.books.page == 0;
        let dir = self.books_dir();
        let boards = self.books.shelves.iter().filter(|_| first).map(|path| {
            let on: Vec<usize> = (0..self.lib.entries.len())
                .filter(|&i| in_shelf(&self.lib.entries[i].rel, path).is_some())
                .collect();
            let inside = shelves_in(&dir, &self.lib.entries, path);
            let inside: Vec<&str> = inside.iter().map(|p| shelf_name(p)).collect();
            Board {
                path: path.clone(),
                name: shelf_name(path).to_string(),
                inside: inside.join(", "),
                count: on.len(),
                books: on
                    .into_iter()
                    .take(ON_BOARD)
                    .map(|i| self.lib.face(i, None))
                    .collect(),
            }
        });
        BooksData {
            shelf: self.books.shelf.clone(),
            sort: self.state.sort,
            boards: boards.collect(),
            tiles: self
                .books
                .on_page()
                .iter()
                .filter_map(|rel| self.lib.index(rel))
                .map(|i| Tile {
                    book: self.lib.face(i, Some(TILE)),
                    state: self.how_far(&self.lib.entries[i]),
                })
                .collect(),
            page: self.books.page,
            pages: books::pages(self.books.shelves.len(), self.books.list.len()),
        }
    }

    /// "New", "41%", "Finished".
    fn how_far(&self, e: &LibEntry) -> String {
        if self.state.finished(&e.rel) {
            "Finished".into()
        } else if e.opened == 0 {
            "New".into()
        } else {
            let read = (self.state.read_fraction(&e.rel) * 100.0).round();
            format!("{}%", (read as u32).max(1))
        }
    }

    // --------------------------------------------------------------- sheets

    pub(super) fn draw_book_sheet(&mut self, c: &mut Canvas, s: &Sheet) -> Hits {
        let title = |rel: &str| match self.lib.index(rel) {
            Some(i) => self.lib.entries[i].title.clone(),
            None => crate::library::file_title(rel),
        };
        match s {
            Sheet::Book(rel) => {
                let d = self.held_data(rel);
                books::held(&mut self.fonts, c, &d)
            }
            Sheet::Move(rel) => {
                let now = rel.rsplit_once('/').map_or("", |(d, _)| d);
                let mut l = vec![String::new()];
                all_shelves(&self.books_dir(), &self.lib.entries, "", &mut l);
                books::move_to(&mut self.fonts, c, rel, now, &l)
            }
            Sheet::Remove(rel) => {
                let t = title(rel);
                books::ask_remove(&mut self.fonts, c, rel, &t)
            }
            Sheet::Clear(rel) => {
                let t = title(rel);
                books::ask_clear(&mut self.fonts, c, rel, &t)
            }
            Sheet::Trouble { title, body } => books::trouble(&mut self.fonts, c, title, body),
            _ => Hits::new(),
        }
    }

    fn held_data(&self, rel: &str) -> HeldData {
        let i = self.lib.index(rel);
        let marks = self.state.bookmarks(rel).len();
        let quotes = i.map_or(0, |i| self.lib.entries[i].highlights);
        let many = |n: usize, s: &str| match n {
            0 => None,
            1 => Some(format!("1 {s}")),
            n => Some(format!("{n} {s}s")),
        };
        let read = (self.state.read_fraction(rel) * 100.0).round();
        let facts: Vec<String> = many(marks, "bookmark")
            .into_iter()
            .chain(many(quotes, "highlight"))
            .chain([format!("{read}% read")])
            .collect();
        HeldData {
            book: i.map(|i| self.lib.face(i, Some(TILE))).unwrap_or_default(),
            shelf: rel
                .rsplit_once('/')
                .map_or("", |(d, _)| d)
                .replace('/', ", "),
            facts: self
                .writing_counts(rel)
                .unwrap_or_else(|| facts.join(" · ")),
            written: self.has_writing(rel),
        }
    }

    /// Says why a book did not open, over the screen that is there.
    pub(super) fn trouble(&mut self, rel: &str, why: &str) -> io::Result<()> {
        eprintln!("folio-remarkable: {rel}: {why}");
        let name = match self.lib.index(rel) {
            Some(i) => self.lib.entries[i].title.clone(),
            None => crate::library::file_title(rel),
        };
        // What the parsers say is for the log; this is for the reader.
        let has = |s: &str| why.contains(s);
        let body = match why {
            _ if has("damaged") => format!("“{name}” is damaged. Try to send it again."),
            _ if has("is empty") => format!("“{name}” is empty."),
            _ if has("too large") => format!("“{name}” is too big for Folio."),
            _ => why.to_string(),
        };
        let locked = has("password");
        self.open_sheet(if locked {
            Sheet::Trouble {
                title: "This file is locked".into(),
                body: format!("“{name}” needs a password, and Folio cannot ask for one. Save a copy without the password and send it again."),
            }
        } else {
            Sheet::Trouble {
                title: "This file cannot be opened".into(),
                body,
            }
        })
    }

    /// Moves a book's file to another shelf. Its place, bookmarks and
    /// highlights go with it.
    fn move_book(&mut self, rel: &str, shelf: &str) -> io::Result<()> {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let to = match shelf {
            "" => name.to_string(),
            s => format!("{s}/{name}"),
        };
        if to == rel {
            return self.shut();
        }
        let dir = self.books_dir();
        if dir.join(&to).exists() {
            return self.open_sheet(Sheet::Trouble {
                title: "There is one already".into(),
                body: format!("Another file with the name “{name}” is on that shelf."),
            });
        }
        self.save_before_slow();
        self.flush_ink();
        if let Err(e) = std::fs::rename(dir.join(rel), dir.join(&to)) {
            return self.trouble(rel, &format!("It could not be moved: {e}."));
        }
        kept::rename(&self.root, &mut self.state, rel, &to);
        self.ink_follows(rel, &to);
        self.lib.moved(&self.root, rel, Some(&to));
        if self.rel().as_deref() == Some(rel) {
            // It is opened again from its new place.
            self.open = None;
        }
        self.after_file_change()?;
        let s = match shelf {
            "" => "Now on no shelf".to_string(),
            s => format!("Now on {}", s.replace('/', ", ")),
        };
        self.say(s, 1600)
    }

    /// Takes a book's file away. What is kept about it stays, and is there
    /// again if the same file comes back.
    fn remove_book(&mut self, rel: &str) -> io::Result<()> {
        self.save_before_slow();
        self.flush_ink();
        let path = self.books_dir().join(rel);
        let away = kept::away_name(&path);
        // A folder that is one book goes with its pictures.
        let gone = match path.is_dir() {
            true => std::fs::remove_dir_all(&path),
            false => std::fs::remove_file(&path),
        };
        if let Err(e) = gone {
            return self.trouble(rel, &format!("It could not be removed: {e}."));
        }
        // A file that could not be read keeps its notes under its path.
        if let (Ok(away), true) = (away, self.state.opened_seq(rel) > 0) {
            kept::rename(&self.root, &mut self.state, rel, &away);
            self.ink_follows(rel, &away);
        }
        self.lib.moved(&self.root, rel, None);
        if self.rel().as_deref() == Some(rel) {
            self.open = None;
        }
        self.after_file_change()?;
        self.say("Removed", 1600)
    }

    /// The folder changed under the list on screen.
    fn after_file_change(&mut self) -> io::Result<()> {
        self.dirty = true;
        self.save_now();
        self.sheet = None;
        self.rescan();
        match self.screen {
            Screen::Books => self.list_books(),
            _ => self.lib.want_home(&self.root, &self.state),
        }
        self.update()
    }
}

// ----------------------------------------------------------- shelves

/// The part of `rel` below the shelf `path`; `None` when not in it.
fn in_shelf<'a>(rel: &'a str, path: &str) -> Option<&'a str> {
    if path.is_empty() {
        return Some(rel);
    }
    rel.strip_prefix(path)?.strip_prefix('/')
}

pub(super) fn shelf_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// The shelves right inside `path` that hold a book, and its own books.
fn shelf_rows<'a>(entries: &'a [LibEntry], path: &str) -> (Vec<String>, Vec<&'a LibEntry>) {
    let mut shelves: Vec<String> = Vec::new();
    let mut books = Vec::new();
    for e in entries {
        let Some(rest) = in_shelf(&e.rel, path) else {
            continue;
        };
        match rest.split_once('/') {
            None => books.push(e),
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

/// The shelves right inside `path` by name, empty folders too.
fn shelves_in(dir: &Path, entries: &[LibEntry], path: &str) -> Vec<String> {
    let (mut shelves, _) = shelf_rows(entries, path);
    let found = std::fs::read_dir(dir.join(path));
    for e in found.into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let hidden = name.starts_with('.') || name == "__MACOSX";
        if hidden || !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let full = match path {
            "" => name,
            p => format!("{p}/{name}"),
        };
        // A folder can also be a book.
        let book = entries.iter().any(|e| e.rel == full);
        if !book && !shelves.contains(&full) {
            shelves.push(full);
        }
    }
    shelves.sort_by(|a, b| by_text(shelf_name(a), shelf_name(b)));
    shelves
}

/// Every shelf under `path`, each before the ones on it.
fn all_shelves(dir: &Path, entries: &[LibEntry], path: &str, out: &mut Vec<String>) {
    // Books are looked for on shelves this deep only.
    if path.matches('/').count() >= 2 {
        return;
    }
    for s in shelves_in(dir, entries, path) {
        out.push(s.clone());
        all_shelves(dir, entries, &s, out);
    }
}

// ----------------------------------------------------------- sorting

fn title_key(title: &str) -> &str {
    let t = title.trim();
    for article in ["the ", "an ", "a "] {
        if let Some(head) = t.get(..article.len()) {
            if head.eq_ignore_ascii_case(article) {
                return t[article.len()..].trim_start();
            }
        }
    }
    t
}

fn author_key(e: &LibEntry) -> &str {
    let a = e.author.as_deref().unwrap_or("");
    a.split_whitespace().last().unwrap_or("")
}

/// Latin before Devanagari, nothing last, then natural order.
fn by_text(a: &str, b: &str) -> Ordering {
    let rank = |k: &str| match k.chars().find(|c| c.is_alphanumeric()) {
        None => 2,
        Some(c) if ('\u{0900}'..='\u{097f}').contains(&c) => 1,
        Some(_) => 0,
    };
    rank(a).cmp(&rank(b)).then_with(|| natural_cmp(a, b))
}

//! The library in memory: the books in the folder, their titles and their
//! covers. The slow parts (opening a book for its title or its cover) are
//! the [`Librarian`]'s; what has not come yet is drawn from the file's name
//! and with a made cover.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use folio_layout::GrayImage;

use super::{App, Sheet};
use crate::art::store::{self, Found, Size, Stamp};
use crate::art::{home_geo, ArtBook};
use crate::libmeta::LibMetaCache;
use crate::librarian::{Job, Librarian};
use crate::library::{self as folder, LibEntry};
use crate::link::Link;
use crate::screens::covers::BookFace;
use crate::screens::{home, Screen, Tab};
use crate::state::State;

/// Pictures kept in memory: tiles of 60 KB, the largest (Home) 650 KB.
const COVERS: usize = 48;
/// Covers are made ahead for this many books.
const AHEAD: usize = 300;

type Cover = Option<Rc<GrayImage>>;

pub(super) struct Library {
    pub entries: Vec<LibEntry>,
    cache: LibMetaCache,
    librarian: Librarian,
    /// Books not read yet.
    unread: Vec<String>,
    /// Something came that no screen shows yet, and when one last did.
    landed: bool,
    drawn: Instant,
    /// Oldest first.
    covers: Vec<(String, Size, Cover)>,
    /// Books that got their notes back at the last look: where those waited,
    /// and the book.
    back: Vec<(String, String)>,
}

impl Library {
    pub fn load(root: &Path, now: Instant) -> Library {
        Library {
            entries: Vec::new(),
            cache: LibMetaCache::load(root),
            librarian: Librarian::new(root),
            unread: Vec::new(),
            landed: false,
            drawn: now,
            covers: Vec::new(),
            back: Vec::new(),
        }
    }

    pub fn save(&mut self, root: &Path) {
        if let Err(e) = self.cache.save(root) {
            eprintln!("folio-remarkable: saving library cache failed: {e}");
        }
    }

    /// Looks at the folder again. Known titles are there at once. Books
    /// that are new since the last look count as arrived now, and a book
    /// that was removed before gets its notes back. True when `state`
    /// changed.
    pub fn scan(&mut self, root: &Path, state: &mut State) -> bool {
        let dir = folder::books_dir(root);
        let mut changed = false;
        // At the very first look nothing is new.
        if !self.cache.is_empty() || !self.unread.is_empty() {
            let came: Vec<String> = folder::rels(&dir)
                .into_iter()
                .filter(|rel| !self.cache.knows(rel))
                .filter(|rel| state.recent_seq(rel) == 0)
                .collect();
            state.record_came(&came);
            changed = !came.is_empty();
        }
        let (mut entries, mut unread) = folder::scan_cached(&dir, state, &self.cache);
        self.back = crate::kept::come_back(root, state, &entries);
        if !self.back.is_empty() {
            (entries, unread) = folder::scan_cached(&dir, state, &self.cache);
            changed = true;
        }
        let rels = entries.iter().map(|e| e.rel.clone()).collect();
        self.cache.retain_rels(&rels);
        self.unread = unread.into_iter().map(|i| entries[i].rel.clone()).collect();
        self.cache.set_unread(&self.unread);
        self.entries = entries;
        changed
    }

    pub fn index(&self, rel: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.rel == rel)
    }

    /// The title is the book's own, or it has none.
    pub fn knows(&self, rel: &str) -> bool {
        !self.unread.iter().any(|r| r == rel)
    }

    /// Titles or covers are still to come.
    pub fn busy(&self) -> bool {
        self.librarian.busy()
    }

    /// The book's file moved, or went when there is no `to`.
    pub fn moved(&mut self, root: &Path, from: &str, to: Option<&str>) {
        let state = root.join("state");
        self.covers
            .retain(|c| c.0 != from && Some(c.0.as_str()) != to);
        match to {
            Some(to) => {
                store::rename(&state, from, to);
                self.cache.rename(from, to);
            }
            None => store::forget(&state, from),
        }
    }

    /// The book Home leads with: the last one opened, else the first.
    pub fn lead(&self, state: &State) -> Option<usize> {
        state
            .last_opened()
            .and_then(|rel| self.index(&rel))
            .or((!self.entries.is_empty()).then_some(0))
    }

    /// The other books on Home, the latest opened or arrived first.
    pub fn others(&self, state: &State) -> Vec<usize> {
        let lead = self.lead(state);
        (0..self.entries.len())
            .filter(|i| Some(*i) != lead)
            .take(home::OTHERS)
            .collect()
    }

    /// What a cover or spine of a book shows. `size`: the box its cover
    /// goes into, when it shows one.
    pub fn face(&self, i: usize, size: Option<Size>) -> BookFace {
        let Some(e) = self.entries.get(i) else {
            return BookFace::default();
        };
        BookFace {
            rel: e.rel.clone(),
            title: e.title.clone(),
            author: e.byline(),
            thick: e.thick(),
            image: size.and_then(|s| self.cover(&e.rel, s)?.clone()),
        }
    }

    fn cover(&self, rel: &str, size: Size) -> Option<&Cover> {
        let found = self.covers.iter().find(|c| c.0 == rel && c.1 == size)?;
        Some(&found.2)
    }

    fn keep(&mut self, rel: &str, size: Size, c: Option<GrayImage>) {
        self.covers.retain(|c| !(c.0 == rel && c.1 == size));
        if self.covers.len() >= COVERS {
            self.covers.remove(0);
        }
        self.covers.push((rel.to_string(), size, c.map(Rc::new)));
    }

    /// The box of the cover on Home.
    pub fn home_size(&self, state: &State) -> Size {
        let faces: Vec<BookFace> = self
            .others(state)
            .into_iter()
            .map(|i| self.face(i, None))
            .collect();
        let pile: Vec<ArtBook> = faces.iter().map(BookFace::art).collect();
        let r = home_geo(&pile).cover;
        (r.w as u32, r.h as u32)
    }

    /// Asks for these covers, then for the titles still missing. Covers on
    /// the disk are read now, so a screen seen before is complete at its
    /// first drawing.
    pub fn want(&mut self, root: &Path, covers: Vec<(String, Size)>) {
        let (books, state) = (folder::books_dir(root), root.join("state"));
        let mut jobs: Vec<Job> = Vec::new();
        for (rel, size) in covers {
            if self.cover(&rel, size).is_some() {
                continue;
            }
            match store::read(&state, &rel, Stamp::of(&books.join(&rel)), size) {
                Found::Picture(p) => self.keep(&rel, size, Some(p)),
                Found::NoPicture => self.keep(&rel, size, None),
                Found::Unknown => match jobs.iter_mut().find(|j| j.rel == rel) {
                    Some(j) => j.covers.push(size),
                    None => jobs.push(Job {
                        meta: !self.knows(&rel),
                        rel,
                        covers: vec![size],
                        ahead: false,
                    }),
                },
            }
        }
        for rel in &self.unread {
            if !jobs.iter().any(|j| j.rel == *rel) {
                jobs.push(Job {
                    rel: rel.clone(),
                    meta: true,
                    covers: vec![store::TILE],
                    ahead: false,
                });
            }
        }
        // The books of All books, for later.
        for e in self.entries.iter().take(AHEAD) {
            if !jobs.iter().any(|j| j.rel == e.rel) && self.cover(&e.rel, store::TILE).is_none() {
                jobs.push(Job {
                    rel: e.rel.clone(),
                    meta: false,
                    covers: vec![store::TILE],
                    ahead: true,
                });
            }
        }
        self.librarian.ask(jobs);
    }

    pub fn want_home(&mut self, root: &Path, state: &State) {
        let size = self.home_size(state);
        let lead = self
            .lead(state)
            .map(|i| (self.entries[i].rel.clone(), size));
        self.want(root, lead.into_iter().collect());
    }

    /// The covers of the Home menu over a page.
    pub fn want_menu(&mut self, root: &Path, state: &State) {
        let l = self.lead(state).into_iter().chain(self.others(state));
        let l = l
            .map(|i| (self.entries[i].rel.clone(), store::MENU))
            .collect();
        self.want(root, l);
    }

    /// Takes what the librarian has. True when there was something.
    fn collect(&mut self, root: &Path) -> bool {
        let done = self.librarian.take();
        let any = !done.is_empty();
        for d in done {
            if let Some(m) = d.meta {
                self.unread.retain(|r| *r != d.rel);
                if let Some(e) = self.entries.iter_mut().find(|e| e.rel == d.rel) {
                    e.learn(&m);
                    self.cache.put(&d.rel, m);
                }
            }
            for (size, c) in d.covers {
                self.keep(&d.rel, size, c);
            }
        }
        if any && self.unread.is_empty() {
            self.save(root);
        }
        any
    }
}

impl<L: Link> App<L> {
    pub(super) fn books_dir(&self) -> PathBuf {
        folder::books_dir(&self.root)
    }

    pub(super) fn rescan(&mut self) {
        let changed = self.lib.scan(&self.root, &mut self.state);
        for (from, to) in std::mem::take(&mut self.lib.back) {
            self.ink_follows(&from, &to);
        }
        if changed {
            // Files of notes moved with it: the state must not lag behind.
            self.save_now();
        }
    }

    /// The Home menu lies over a page.
    pub(super) fn menu_shows_books(&self) -> bool {
        self.screen == Screen::Read && self.sheet == Some(Sheet::Menu(Tab::Home))
    }

    /// Takes titles and covers that came. The screen is drawn again when
    /// all are there, or once a second.
    pub(super) fn library_idle(&mut self) {
        let shows = matches!(
            self.screen,
            Screen::Home | Screen::Books | Screen::Rest | Screen::Add | Screen::End
        );
        if !(shows || self.menu_shows_books()) || self.pen.is_active() {
            return;
        }
        self.lib.landed |= self.lib.collect(&self.root);
        if !self.lib.landed {
            return;
        }
        let now = self.now();
        let waited = now.saturating_duration_since(self.lib.drawn);
        // Resting, nothing moves until all is there.
        let often = self.screen != Screen::Rest && waited >= Duration::from_secs(1);
        if !self.lib.busy() || often {
            self.lib.landed = false;
            self.lib.drawn = now;
            // Titles make a pile higher, and that the cover beside it lower.
            if self.screen == Screen::Home {
                self.lib.want_home(&self.root, &self.state);
            }
            self.stale = true;
        }
    }
}

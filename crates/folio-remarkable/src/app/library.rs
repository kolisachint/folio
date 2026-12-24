//! The library in memory: the books in the folder, their titles and their
//! covers. The slow parts (opening a book for its title or cover) run in
//! slices between messages; what is not known yet is drawn from the file's
//! name and without a picture.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use folio_layout::GrayImage;

use super::App;
use crate::cover_cache::{self, load_cover};
use crate::library::{self as folder, LibEntry};
use crate::libmeta::{fingerprint, LibMetaCache};
use crate::link::Link;
use crate::screens::covers::BookFace;
use crate::screens::{home, Screen};
use crate::state::State;

/// Covers kept in memory, about 100 KB each.
const COVERS: usize = 64;

pub(super) struct Library {
    pub entries: Vec<LibEntry>,
    cache: LibMetaCache,
    /// Entries whose titles are still to be read.
    pending: VecDeque<usize>,
    /// Titles landed that no screen shows yet, and when one last did.
    landed: bool,
    drawn: Instant,
    covers: HashMap<String, Option<GrayImage>>,
    wanted: VecDeque<String>,
}

impl Library {
    pub fn load(root: &Path, now: Instant) -> Library {
        Library {
            entries: Vec::new(),
            cache: LibMetaCache::load(root),
            pending: VecDeque::new(),
            landed: false,
            drawn: now,
            covers: HashMap::new(),
            wanted: VecDeque::new(),
        }
    }

    pub fn save(&mut self, root: &Path) {
        if let Err(e) = self.cache.save(root) {
            eprintln!("folio-remarkable: saving library cache failed: {e}");
        }
    }

    /// Looks at the folder again. Known titles are there at once.
    pub fn scan(&mut self, root: &Path, state: &State) {
        let (entries, pending) = folder::scan_cached(&folder::books_dir(root), state, &self.cache);
        let rels = entries.iter().map(|e| e.rel.clone()).collect();
        self.cache.retain_rels(&rels);
        self.entries = entries;
        self.pending = pending.into();
    }

    pub fn index(&self, rel: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.rel == rel)
    }

    /// Titles or covers are still to come.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty() || !self.wanted.is_empty()
    }

    /// Reads one book's title and author now, and remembers them.
    pub fn learn(&mut self, root: &Path, i: usize) {
        self.pending.retain(|&p| p != i);
        let books = folder::books_dir(root);
        let Some(e) = self.entries.get_mut(i) else {
            return;
        };
        let (size, time) = fingerprint(&books, &e.rel);
        folder::fill_title(&books, e);
        let (title, author) = (e.title.clone(), e.author.clone());
        self.cache.put(&e.rel, size, time, title, author);
    }

    /// The book Home leads with: the last one opened, else the first.
    pub fn lead(&self, state: &State) -> Option<usize> {
        state
            .last_opened()
            .and_then(|rel| self.index(&rel))
            .or((!self.entries.is_empty()).then_some(0))
    }

    /// The other books on Home: opened ones first, newest first.
    pub fn others(&self, state: &State) -> Vec<usize> {
        let lead = self.lead(state);
        let (open, new): (Vec<usize>, Vec<usize>) = (0..self.entries.len())
            .filter(|i| Some(*i) != lead)
            .partition(|&i| self.entries[i].opened > 0);
        open.into_iter().chain(new).take(home::OTHERS).collect()
    }

    /// What a cover or spine of a book shows.
    pub fn face(&self, i: usize) -> BookFace {
        let Some(e) = self.entries.get(i) else {
            return BookFace::default();
        };
        BookFace {
            rel: e.rel.clone(),
            title: e.title.clone(),
            author: e.author.clone().unwrap_or_default(),
            image: self.covers.get(&e.rel).cloned().flatten(),
        }
    }

    /// Thickness of a book on the pile, 0 to 4.25, from the size of its
    /// file.
    pub fn thick(&self, i: usize) -> f32 {
        let size = self.entries.get(i).map_or(0, |e| e.size);
        (size as f32 / 300_000.0).min(4.25)
    }

    /// Asks for the covers of these books. The ones on disk are read now,
    /// so a screen seen before is complete at its first drawing.
    pub fn want_covers(&mut self, root: &Path, rels: Vec<String>) {
        let mut wanted = VecDeque::new();
        for rel in rels {
            if self.covers.contains_key(&rel) {
                continue;
            }
            match cover_cache::known(root, &rel) {
                Some(c) => self.keep_cover(rel, c),
                None => wanted.push_back(rel),
            }
        }
        self.wanted = wanted;
    }

    pub fn want_home_covers(&mut self, root: &Path, state: &State) {
        let l = self.lead(state).into_iter().chain(self.others(state));
        let rels = l.map(|i| self.entries[i].rel.clone()).collect();
        self.want_covers(root, rels);
    }

    fn keep_cover(&mut self, rel: String, c: Option<GrayImage>) {
        while self.covers.len() >= COVERS {
            let Some(k) = self.covers.keys().next().cloned() else {
                break;
            };
            self.covers.remove(&k);
        }
        self.covers.insert(rel, c);
    }

    /// The file changed or went: its cover is read again.
    pub fn forget_cover(&mut self, rel: &str) {
        self.covers.remove(rel);
    }
}

impl<L: Link> App<L> {
    pub(super) fn books_dir(&self) -> PathBuf {
        folder::books_dir(&self.root)
    }

    pub(super) fn rescan(&mut self) {
        self.lib.scan(&self.root, &self.state);
    }

    /// Titles and covers for up to 20 ms (at least one of them). A screen
    /// is drawn again when all are there, or once a second.
    pub(super) fn library_idle(&mut self) {
        let shows = matches!(self.screen, Screen::Home | Screen::Books | Screen::Rest);
        if !shows || self.pen.is_active() {
            return;
        }
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(20) {
            if let Some(i) = self.lib.pending.pop_front() {
                self.lib.learn(&self.root, i);
            } else if let Some(rel) = self.lib.wanted.pop_front() {
                let c = load_cover(&self.root, &rel);
                self.lib.keep_cover(rel, c);
            } else {
                break;
            }
            self.lib.landed = true;
        }
        if !self.lib.landed {
            return;
        }
        let now = self.now();
        let waited = now.saturating_duration_since(self.lib.drawn);
        // Resting, nothing moves until all is there.
        let often = self.screen != Screen::Rest && waited >= Duration::from_secs(1);
        if !self.lib.busy() || often {
            if self.lib.pending.is_empty() {
                self.lib.save(&self.root);
            }
            self.lib.landed = false;
            self.lib.drawn = now;
            self.stale = true;
        }
    }
}

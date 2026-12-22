//! Home (the library): the tiles and their pictures, the keep-reading card,
//! folders and paging, "move or delete" mode, and the item, move, delete and
//! New folder sheets with the taps that drive them.
//!
//! Book metadata (title, page count) is read only for the tiles on the page
//! and the keep card, and kept in a cache keyed by the file's mtime and size.
//! A book that could not be read is kept as failed until the next scan or a
//! change to the file. A folder's book count and first covers are kept until
//! the next scan. Every scan also syncs the covers (`CoverStore::forget_missing`).

use super::*;

use crate::covers;
use crate::naming::{self, Kind as BookKind};
use crate::scene::{Cover, HomeView, Tile};

/// Cached entry, keyed by path relative to `books/`: a book's metadata, or a
/// folder's summary. A folder entry carries `folder` and a default `meta`.
#[derive(Debug, Clone)]
pub(super) struct CachedMetadata {
    pub(super) meta: book::BookMetadata,
    pub(super) modified: Option<SystemTime>,
    pub(super) size: u64,
    /// True when the book could not be read: `meta` is the fallback. Kept
    /// until the next scan, or until the file changes.
    pub(super) failed: bool,
    /// For a folder: its book count and the first two books inside it.
    pub(super) folder: Option<FolderSummary>,
}

/// What a folder tile shows from its contents.
#[derive(Debug, Clone)]
pub(super) struct FolderSummary {
    pub(super) count: usize,
    /// Paths of the first two books in the folder, for its mini covers.
    pub(super) minis: Vec<String>,
}

/// The deepest a folder may nest (`library::MAX_DEPTH`), in folders.
fn max_depth() -> usize {
    crate::library::MAX_DEPTH
}

/// The last part of a path ("Classics" for "Fiction/Classics").
fn leaf(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    // ----- Drawing -----

    /// Draws Home: the bar, the keep card, the tiles and the pager.
    pub(super) fn draw_library(&mut self, c: &mut Canvas, s: &mut Scene) {
        // The covers asked for from here are this page's: they go first, and
        // the redraw waits for all of them (see `CoverStore::begin_page`).
        self.covers.begin_page();
        let pages = self.page_count();
        self.lib_page = self.lib_page.min(pages - 1);
        let first = self.lib_page * TILES_PER_PAGE;
        let items: Vec<Item> = self
            .listing
            .iter()
            .skip(first)
            .take(TILES_PER_PAGE)
            .cloned()
            .collect();
        let tiles: Vec<Tile> = items.iter().map(|it| self.tile_for(it)).collect();
        let keep = self.keep_tile();
        let root = self.folder.is_empty();
        let title = if root {
            "My Books".to_string()
        } else {
            leaf(&self.folder).to_string()
        };
        let status = self.status();
        let view = HomeView {
            title: &title,
            root,
            toast: self.toast.as_deref(),
            status: &status,
            keep: keep.as_ref(),
            tiles: &tiles,
            first,
            page: self.lib_page,
            pages,
            pick: self.pick,
            kids: self.kids,
        };
        views::home::draw(&mut self.fonts, c, s, &view);
    }

    /// The tile for one listing item: a folder's count and first covers, or a book's cover and progress.
    fn tile_for(&mut self, item: &Item) -> Tile {
        match item {
            Item::Folder { name, rel } => self.folder_tile(name, rel),
            Item::Book { name, rel } => self.book_tile(name, rel),
        }
    }

    fn folder_tile(&mut self, name: &str, rel: &str) -> Tile {
        let summary = self.folder_summary(rel);
        let minis: Vec<Cover> = summary
            .minis
            .iter()
            .map(|book_rel| self.cover_for(book_rel))
            .collect();
        Tile {
            title: name.to_string(),
            cover: Cover::Folder {
                count: summary.count,
                minis,
            },
            pct: 0,
            finished: false,
        }
    }

    /// A folder's book count and first two books. Read from disk once, then
    /// kept until the next scan (see [`refresh_metadata`](Self::refresh_metadata)).
    fn folder_summary(&mut self, rel: &str) -> FolderSummary {
        if let Some(summary) = self.metadata_cache.get(rel).and_then(|c| c.folder.clone()) {
            return summary;
        }
        let count = crate::library::count_books(&self.paths.books, rel);
        let minis: Vec<String> = crate::library::list_folder(&self.paths.books, rel)
            .unwrap_or_default()
            .iter()
            .filter_map(|item| match item {
                Item::Book { rel, .. } => Some(rel.clone()),
                Item::Folder { .. } => None,
            })
            .take(2)
            .collect();
        let summary = FolderSummary { count, minis };
        self.metadata_cache.insert(
            rel.to_string(),
            CachedMetadata {
                meta: book::BookMetadata::default(),
                modified: None,
                size: 0,
                failed: false,
                folder: Some(summary.clone()),
            },
        );
        summary
    }

    fn book_tile(&mut self, name: &str, rel: &str) -> Tile {
        let meta = self.book_metadata(rel);
        let path = self.paths.books.join(rel);
        let len = match fs::metadata(&path) {
            Ok(m) if m.is_file() => m.len(),
            _ => 0,
        };
        let kind = naming::kind_of(name).unwrap_or(BookKind::Md);
        let units = match kind {
            BookKind::Epub => meta.chapters,
            BookKind::Pdf => meta.pages.unwrap_or(0),
            _ => 0,
        };
        let (pct, finished) = match self.lib.books.get(rel) {
            Some(entry) => (
                crate::library::progress_pct(entry, kind, units, len),
                entry.finished,
            ),
            None => (0, false),
        };
        Tile {
            title: meta.title,
            cover: self.cover_for(rel),
            pct,
            finished,
        }
    }

    /// A real cover when one is made, else one of the four drawn covers.
    fn cover_for(&mut self, rel: &str) -> Cover {
        match self.covers.get(rel) {
            Some(pic) => Cover::Image(pic),
            None => Cover::Art(covers::art_for(rel)),
        }
    }

    /// The keep-reading card: the book last opened, in the root folder or in
    /// landscape, unless "move or delete" mode is on.
    fn keep_tile(&mut self) -> Option<Tile> {
        if self.pick || !(self.folder.is_empty() || self.landscape()) {
            return None;
        }
        let rel = self.lib.last_opened()?.to_string();
        if !self.paths.books.join(&rel).exists() || self.lib.books.get(&rel)?.finished {
            return None;
        }
        let name = leaf(&rel).to_string();
        Some(self.book_tile(&name, &rel))
    }

    // ----- Metadata -----

    /// Run after every scan. Drops cached entries of books that are gone, all
    /// folder summaries and all failed reads, so the next draw reads them
    /// again. Then syncs the covers with the library. Nothing is read here:
    /// each book is read when its tile is drawn.
    pub(super) fn refresh_metadata(&mut self) {
        let books = &self.lib.books;
        self.metadata_cache
            .retain(|rel, c| c.folder.is_none() && !c.failed && books.contains_key(rel));
        let present: Vec<String> = self.lib.books.keys().cloned().collect();
        self.covers.forget_missing(&present);
    }

    /// Title, author and page counts for `rel`, from the cache when the file
    /// has not changed (same mtime and size), else read again. A failed read
    /// is cached as failed, so a redraw does not open the book again; it is
    /// tried again after the next scan or once the file changes.
    pub(super) fn book_metadata(&mut self, rel: &str) -> book::BookMetadata {
        let path = self.paths.books.join(rel);
        let (modified, size) = Self::cache_key(&path);
        if let Some(cached) = self.metadata_cache.get(rel) {
            if cached.folder.is_none() && cached.modified == modified && cached.size == size {
                return cached.meta.clone();
            }
        }
        let (meta, failed) = match book::metadata_checked(&self.paths.books, rel) {
            Ok(meta) => (meta, false),
            Err(fallback) => (fallback, true),
        };
        self.metadata_cache.insert(
            rel.to_string(),
            CachedMetadata {
                meta: meta.clone(),
                modified,
                size,
                failed,
                folder: None,
            },
        );
        meta
    }

    /// Cache key for `path`: its mtime and size, or for a folder book
    /// (a directory) the newest mtime and total size of its direct files.
    /// A directory's own mtime/size do not change when a file inside it
    /// is edited, so the folder entries must be summed instead.
    fn cache_key(path: &Path) -> (Option<SystemTime>, u64) {
        let Ok(meta) = fs::metadata(path) else {
            return (None, 0);
        };
        if !meta.is_dir() {
            return (meta.modified().ok(), meta.len());
        }
        let mut newest: Option<SystemTime> = None;
        let mut total: u64 = 0;
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else { continue };
                if !ft.is_file() {
                    continue;
                }
                let Ok(m) = entry.metadata() else {
                    continue;
                };
                total += m.len();
                if let Ok(modified) = m.modified() {
                    newest = Some(newest.map_or(modified, |n| n.max(modified)));
                }
            }
        }
        (newest, total)
    }

    // ----- Folders and paging -----

    /// Opens a folder on Home: its first page, pick mode and the sheet off.
    pub(super) fn enter_folder(&mut self, rel: String) {
        self.pick = false;
        self.go_folder(rel);
    }

    /// Shows the folder `rel` on its first page. Pick mode is left as it is:
    /// only a folder opened on purpose ends it (`enter_folder`).
    fn go_folder(&mut self, rel: String) {
        self.refresh_listing(&rel);
        self.folder = rel;
        self.lib_page = 0;
        self.sheet = None;
        self.present();
    }

    /// Shows Home at `folder` and `page` with `toast` (no redraw here).
    pub(super) fn set_home(&mut self, folder: String, page: usize, toast: Option<String>) {
        // Building Home consumes the pending upload toast: an explicit message is
        // newer and wins, otherwise the pending one is shown once.
        let pending = self.pending_toast.take();
        let toast = toast.or(pending);
        let (folder, toast) = if self.refresh_listing(&folder) {
            (folder, toast)
        } else {
            self.refresh_listing("");
            (
                String::new(),
                toast.or_else(|| Some("That folder is gone.".to_string())),
            )
        };
        self.folder = folder;
        self.screen = Screen::Home;
        // Book close: a deferred reading position is written before the
        // book is dropped, so leaving a book never loses the place, and
        // the perf summary for the book goes to the log.
        self.flush_position();
        self.flush_perf();
        self.reader = None;
        self.menu = false;
        self.sheet = None;
        self.pick = false;
        self.bubble = None;
        self.toast = toast;
        self.lib_page = page.min(self.page_count() - 1);
    }

    /// The Books button of the reader's menu: back to the root, first page.
    pub(super) fn go_home_root(&mut self) {
        self.set_home(String::new(), 0, None);
        self.present_full();
    }

    /// Up: the folder above the current one (page 0). Move or delete mode
    /// stays on, as in the prototype.
    pub(super) fn up_folder(&mut self) {
        if self.folder.is_empty() {
            return;
        }
        let parent = self
            .folder
            .rsplit_once('/')
            .map_or(String::new(), |(p, _)| p.to_string());
        self.go_folder(parent);
    }

    /// Previous (-1) or next (+1) library page.
    pub(super) fn lib_page_by(&mut self, delta: i32) {
        let pages = self.page_count() as i64;
        let page = (self.lib_page as i64 + delta as i64).clamp(0, pages - 1) as usize;
        self.lib_page = page;
        self.present();
    }

    // ----- Taps on Home -----

    /// A tile tap: in "move or delete" mode its sheet opens, else it opens
    /// (a folder is entered, a book is read).
    pub(super) fn tile_tap(&mut self, i: usize) {
        let Some(item) = self.listing.get(i).cloned() else {
            return;
        };
        if self.pick {
            self.sheet = Some(Sheet::Item {
                rel: item.rel().to_string(),
            });
            self.present();
            return;
        }
        match item {
            Item::Folder { rel, .. } => self.enter_folder(rel),
            Item::Book { rel, .. } => self.open_book(&rel),
        }
    }

    /// The keep card: opens the book it shows.
    pub(super) fn open_keep_reading(&mut self) {
        if let Some(rel) = self.lib.last_opened().map(str::to_string) {
            self.open_book(&rel);
        }
    }

    pub(super) fn pick_on(&mut self) {
        if self.kids {
            return;
        }
        self.pick = true;
        self.sheet = None;
        self.toast = None;
        self.present();
    }

    pub(super) fn pick_off(&mut self) {
        self.pick = false;
        self.present();
    }

    /// The Kids lock is confirmed: locked, with a toast.
    pub(super) fn kids_on(&mut self) {
        self.kids = true;
        self.lock_taps = 0;
        self.lock_tap_at = None;
        // Move or delete mode would still open its sheet on a tap: it ends here.
        self.pick = false;
        self.sheet = None;
        self.toast = Some("✓ Locked".to_string());
        self.present();
    }

    /// Opens the New folder sheet, or says why it cannot.
    pub(super) fn open_new_folder(&mut self) {
        if crate::library::depth_of(&self.folder) + 1 > max_depth() {
            self.sheet = None;
            self.toast = Some("No more levels".to_string());
            self.present();
            return;
        }
        self.sheet = Some(Sheet::NewFolder {
            name: String::new(),
            numeric: false,
            upper: true,
            error: None,
        });
        self.present();
    }

    /// Makes the folder named in the New folder sheet.
    pub(super) fn make_folder(&mut self) {
        let Some(Sheet::NewFolder { name, .. }) = self.sheet.clone() else {
            return;
        };
        match storage::create_folder(&self.paths, &self.folder, &name) {
            Ok(_rel) => {
                self.sheet = None;
                self.refresh_listing(&self.folder.clone());
                self.toast = Some("✓ Made".to_string());
            }
            Err(e) => {
                if let Some(Sheet::NewFolder { error, .. }) = &mut self.sheet {
                    *error = Some(e.to_string());
                }
            }
        }
        self.present();
    }

    /// A key on the New folder sheet: types, switches case or the number page.
    pub(super) fn press_key(&mut self, key: Key) {
        match key {
            Key::Create => return self.make_folder(),
            Key::Cancel => return self.close_sheet(),
            _ => {}
        }
        let Some(Sheet::NewFolder {
            name,
            numeric,
            upper,
            error,
        }) = &mut self.sheet
        else {
            return;
        };
        match key {
            Key::Toggle => {
                *numeric = !*numeric;
                // The case follows the name, as in the prototype: a capital
                // when the name is empty.
                *error = keyboard::press(name, upper, Key::Toggle)
                    .err()
                    .map(|e| e.to_string());
            }
            other => {
                *error = keyboard::press(name, upper, other)
                    .err()
                    .map(|e| e.to_string());
            }
        }
        self.present();
    }

    // ----- The item sheet and its moves -----

    /// Opens the item of the Item sheet: a folder is entered, a book is read.
    pub(super) fn item_open(&mut self) {
        let Some(Sheet::Item { rel }) = self.sheet.clone() else {
            return;
        };
        self.sheet = None;
        let is_folder = self
            .listing
            .iter()
            .find(|i| i.rel() == rel)
            .is_some_and(Item::is_folder)
            || self.paths.books.join(&rel).is_dir()
                && crate::library::is_plain_folder(&self.paths.books.join(&rel));
        if is_folder {
            self.enter_folder(rel);
        } else {
            self.open_book(&rel);
        }
    }

    pub(super) fn item_move(&mut self) {
        if let Some(Sheet::Item { rel }) = self.sheet.clone() {
            self.sheet = Some(Sheet::Move { rel, page: 0 });
            self.present();
        }
    }

    pub(super) fn item_delete(&mut self) {
        if let Some(Sheet::Item { rel }) = self.sheet.clone() {
            self.sheet = Some(Sheet::Delete { rel });
            self.present();
        }
    }

    /// Deletes the item of the Delete sheet and its reading positions.
    pub(super) fn delete_confirmed(&mut self) {
        // Landing the place on disk before the library entry is touched:
        // reached from Home (book already closed, so usually a no-op),
        // but the flush keeps it true on any path.
        self.flush_position();
        let Some(Sheet::Delete { rel }) = self.sheet.clone() else {
            return;
        };
        let toast = match storage::delete_book(&self.paths, &mut self.lib, &rel) {
            Ok(()) => "✓ Deleted".to_string(),
            Err(e) => format!("Delete failed: {e}"),
        };
        self.after_change();
        let folder = self.folder.clone();
        let page = self.lib_page;
        self.set_home(folder, page, Some(toast));
        self.present();
    }

    /// Moves the item of the Move sheet to destination `i` of the whole list.
    pub(super) fn move_to(&mut self, i: usize) {
        self.flush_position();
        let Some(Sheet::Move { rel, .. }) = self.sheet.clone() else {
            return;
        };
        let Some(dest) = self
            .move_targets(&self.folder.clone(), &rel)
            .get(i)
            .cloned()
        else {
            return;
        };
        let toast = match storage::move_item(&self.paths, &mut self.lib, &rel, &dest) {
            Ok(_new_rel) => {
                self.after_change();
                "✓ Moved".to_string()
            }
            Err(e) => format!("Move failed: {e}"),
        };
        // The same page again, clamped if the move emptied the last one.
        let folder = self.folder.clone();
        let page = self.lib_page;
        self.set_home(folder, page, Some(toast));
        self.present();
    }

    /// Previous (-1) or next (+1) page of the list sheet (move destinations or chapters).
    pub(super) fn sheet_page_by(&mut self, delta: i32) {
        let landscape = self.landscape();
        let pages = match self.sheet.clone() {
            Some(Sheet::Move { rel, .. }) => {
                let n = self.move_targets(&self.folder.clone(), &rel).len();
                crate::views::sheets::list_pages(n, landscape)
            }
            Some(Sheet::Toc { .. }) => {
                let n = self.toc_titles().len();
                crate::views::sheets::list_pages(n, landscape)
            }
            _ => return,
        };
        let step = |page: usize| (page as i64 + delta as i64).clamp(0, pages as i64 - 1) as usize;
        match &mut self.sheet {
            Some(Sheet::Move { page, .. }) | Some(Sheet::Toc { page }) => *page = step(*page),
            _ => return,
        }
        self.present();
    }

    /// The name of an item for a sheet: the book's title, or a folder's name.
    pub(super) fn item_title(&mut self, rel: &str) -> String {
        let is_folder = self
            .listing
            .iter()
            .find(|i| i.rel() == rel)
            .is_some_and(Item::is_folder);
        if is_folder {
            leaf(rel).to_string()
        } else {
            self.book_metadata(rel).title
        }
    }

    /// Books inside a folder, for the delete question (0 for a book).
    pub(super) fn books_inside(&self, rel: &str) -> usize {
        if crate::library::is_plain_folder(&self.paths.books.join(rel)) {
            crate::library::count_books(&self.paths.books, rel)
        } else {
            0
        }
    }

    /// Folders an item can move to, Home first. Excludes the folder the item
    /// is in, and for a folder, itself and everything inside it.
    pub(super) fn move_targets(&self, folder: &str, rel: &str) -> Vec<String> {
        let mut out = vec![String::new()];
        let is_folder = crate::library::is_plain_folder(&self.paths.books.join(rel));
        let height = if is_folder {
            crate::library::subtree_height(&self.paths.books, rel)
        } else {
            0
        };
        for dir in crate::library::all_folders(&self.paths.books) {
            if dir == folder || dir == rel || dir.starts_with(&format!("{rel}/")) {
                continue;
            }
            if is_folder && crate::library::depth_of(&dir) + 1 + height > max_depth() {
                continue;
            }
            out.push(dir);
        }
        out.retain(|d| d != folder);
        out
    }
}

//! The Library screen: the folder listing and book metadata, the tiles and rows, the
//! Delete, Move and New folder modals, and the taps that drive them.

use super::*;

/// Cached library metadata, keyed by path relative to `books/`.
#[derive(Debug, Clone)]
pub(super) struct CachedMetadata {
    pub(super) meta: book::BookMetadata,
    pub(super) modified: Option<SystemTime>,
    pub(super) size: u64,
}

/// "Home", or the folder path with " › " between levels ("Fiction › Classics").
fn folder_title(folder: &str) -> String {
    if folder.is_empty() {
        "Home".to_string()
    } else {
        format!("Home › {}", folder.replace('/', " › "))
    }
}

/// Size for the meta line: "320 KB", "1.8 MB".
fn human_size(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", (bytes / 1024).max(1))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    pub(super) fn page_count(&self) -> usize {
        self.listing.len().div_ceil(self.geom().lib_rows()).max(1)
    }

    /// Draws the library, then the modal (if any) over it.
    pub(super) fn draw_library_screen(
        &mut self,
        c: &mut Canvas,
        folder: &str,
        page: usize,
        selected: Option<&str>,
        message: Option<&str>,
        modal: Option<&Modal>,
    ) {
        let pages = self.page_count();
        let page = page.min(pages - 1);
        let rows_per_page = self.geom().lib_rows();
        let start = page * rows_per_page;
        let rows: Vec<LibraryRow> = self
            .listing
            .iter()
            .skip(start)
            .take(rows_per_page)
            .map(|item| self.library_row(item, selected))
            .collect();
        let title = folder_title(folder);
        let actions = [
            !folder.is_empty(),
            true,
            selected.is_some(),
            selected.is_some(),
        ];
        let view = LibraryView {
            title: &title,
            rows: &rows,
            actions,
            page,
            pages,
            toast: message,
            empty: self.listing.is_empty(),
        };
        ui::draw_library(&mut self.fonts, c, &view);

        match modal {
            None => {}
            Some(Modal::Delete { rel }) => {
                let body = self.delete_question(rel);
                ui::draw_delete_confirm(&mut self.fonts, c, &body);
            }
            Some(Modal::Move { rel, page }) => {
                let dests = self.move_targets(folder, rel);
                let per_page = self.geom().move_rows();
                let mpages = dests.len().div_ceil(per_page).max(1);
                let mpage = (*page).min(mpages - 1);
                let labels: Vec<String> = dests
                    .iter()
                    .skip(mpage * per_page)
                    .take(per_page)
                    .map(|d| folder_title(d))
                    .collect();
                ui::draw_move_picker(&mut self.fonts, c, &labels, mpage, mpages);
            }
            Some(Modal::NewFolder {
                name,
                numeric,
                error,
                ..
            }) => {
                ui::draw_new_folder(&mut self.fonts, c, name, *numeric, error.as_deref());
            }
        }
    }

    /// One row for the library list.
    fn library_row(&self, item: &Item, selected: Option<&str>) -> LibraryRow {
        let is_selected = selected == Some(item.rel());
        match item {
            Item::Folder { name, rel } => {
                let n = crate::library::direct_count(&self.paths.books, rel);
                LibraryRow {
                    name: name.clone(),
                    meta: format!("Folder · {n} {}", if n == 1 { "item" } else { "items" }),
                    is_folder: true,
                    selected: is_selected,
                }
            }
            Item::Book { rel, .. } => {
                let meta = self.book_metadata(rel);
                LibraryRow {
                    name: meta.title.clone(),
                    meta: self.book_meta_line(rel, &meta),
                    is_folder: false,
                    selected: is_selected,
                }
            }
        }
    }

    /// "EPUB · 1.8 MB · 42%" for a book. "Not started" replaces the percentage
    /// until the book is first opened.
    fn book_meta_line(&self, rel: &str, meta: &book::BookMetadata) -> String {
        let path = self.paths.books.join(rel);
        let lower = rel.to_ascii_lowercase();
        let kind = if fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            "MD"
        } else if lower.ends_with(".epub") {
            "EPUB"
        } else if lower.ends_with(".pdf") {
            "PDF"
        } else if lower.ends_with(".md") {
            "MD"
        } else {
            "TXT"
        };
        let size = match fs::metadata(&path) {
            Ok(m) if m.is_file() => Some(human_size(m.len())),
            _ => None,
        };
        let progress = match self.lib.books.get(rel).filter(|e| e.opened.is_some()) {
            None => "Not started".to_string(),
            Some(e) => {
                let pct = if kind == "EPUB" || kind == "PDF" {
                    let n = meta.chapters.max(1) as u64;
                    (e.pos.spine as u64 * 100 / n).min(100)
                } else {
                    let len = fs::metadata(&path).map_or(0, |m| m.len());
                    e.pos
                        .byte
                        .saturating_mul(100)
                        .checked_div(len)
                        .unwrap_or(0)
                        .min(100)
                };
                format!("{pct}%")
            }
        };
        match size {
            Some(size) => format!("{kind} · {size} · {progress}"),
            None => format!("{kind} · {progress}"),
        }
    }

    /// Question for the delete dialog.
    fn delete_question(&self, rel: &str) -> String {
        let path = self.paths.books.join(rel);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        if fs::metadata(&path).is_ok_and(|m| m.is_dir()) && crate::library::is_plain_folder(&path) {
            let n = crate::library::count_books(&self.paths.books, rel);
            format!(
                "Delete folder “{name}” and its {n} {}?",
                if n == 1 { "book" } else { "books" }
            )
        } else {
            let title = self.book_metadata(rel).title;
            format!("Delete “{title}”?")
        }
    }

    /// Folders a selected item can move to, Home first. Excludes the folder
    /// the item is in, and for a folder, itself and everything inside it.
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
            if is_folder && crate::library::depth_of(&dir) + 1 + height > crate::library::MAX_DEPTH
            {
                continue;
            }
            out.push(dir);
        }
        out.retain(|d| d != folder);
        out
    }

    pub(super) fn save_library(&self) {
        if !self.writes_allowed() {
            return;
        }
        if let Err(e) = self.lib.save(&self.paths.library) {
            self.log(&format!("save library: {e}"));
        }
    }

    /// Reload the folder listing. Returns false if the folder is not there.
    pub(super) fn refresh_listing(&mut self, folder: &str) -> bool {
        match crate::library::list_folder(&self.paths.books, folder) {
            Ok(items) => {
                self.listing = items;
                true
            }
            Err(_) => {
                self.listing.clear();
                false
            }
        }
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

    /// Metadata for `rel`, or `None` when the book cannot be opened, so a
    /// failed read is never cached and is retried on the next refresh.
    /// (Same fields as `book::metadata`, from the one open.)
    fn try_metadata(books_dir: &Path, rel: &str) -> Option<book::BookMetadata> {
        let b = book::Book::open(books_dir, rel).ok()?;
        Some(book::BookMetadata {
            pages: (b.format == Format::Pdf).then(|| b.spine_len()),
            chapters: b.spine_len(),
            title: b.title,
            author: b.author,
        })
    }

    /// Rebuild the in-memory metadata cache from the current library.
    /// Called after any scan/upload/delete that changes the set of books.
    pub(super) fn refresh_metadata(&mut self) {
        let books_dir = &self.paths.books;
        let rels: Vec<String> = self.lib.books.keys().cloned().collect();
        let books = &self.lib.books;
        self.metadata_cache.retain(|rel, _| books.contains_key(rel));
        for rel in rels {
            let path = books_dir.join(&rel);
            let (modified, size) = Self::cache_key(&path);
            let unchanged = self
                .metadata_cache
                .get(&rel)
                .is_some_and(|c| c.modified == modified && c.size == size);
            if unchanged {
                continue;
            }
            // A failed open is not cached: drop any stale entry and retry
            // on the next refresh.
            match Self::try_metadata(books_dir, &rel) {
                Some(meta) => {
                    self.metadata_cache.insert(
                        rel,
                        CachedMetadata {
                            meta,
                            modified,
                            size,
                        },
                    );
                }
                None => {
                    self.metadata_cache.remove(&rel);
                }
            }
        }
    }

    /// Title/author/page-count for `rel`, preferring the cache and falling back
    /// to a fresh read when the file has changed since the cache was built.
    pub(super) fn book_metadata(&self, rel: &str) -> book::BookMetadata {
        let path = self.paths.books.join(rel);
        if let Some(cached) = self.metadata_cache.get(rel) {
            let (modified, size) = Self::cache_key(&path);
            if modified == cached.modified && size == cached.size {
                return cached.meta.clone();
            }
        }
        book::metadata(&self.paths.books, rel)
    }

    /// The folder on screen, or Home when another screen is shown.
    pub(super) fn library_folder(&self) -> String {
        match &self.screen {
            Screen::Library { folder, .. } => folder.clone(),
            _ => String::new(),
        }
    }

    /// Clears the Library toast (and any pending upload toast, so a tap
    /// cannot resurrect one). Returns true when a toast was visible. The
    /// caller decides on a redraw: see `present_if_toast_cleared`.
    pub(super) fn clear_library_toast(&mut self) -> bool {
        self.pending_toast = None;
        if let Screen::Library { message, .. } = &mut self.screen {
            message.take().is_some()
        } else {
            false
        }
    }

    /// After a tap cleared a visible toast, redraws once only when nothing
    /// in that tap redrew already. A tap that produced a new toast replaced
    /// the cleared one through its own present, so it never lands here with
    /// the old toast still counted as visible.
    fn present_if_toast_cleared(&mut self, was_visible: bool, presents_before: u64) {
        if was_visible && self.presents == presents_before {
            self.present();
        }
    }

    /// Show the library at `folder`, page `page`. Falls back to Home if the
    /// folder has gone, and drops a selection that is no longer listed.
    pub(super) fn go_library(
        &mut self,
        folder: String,
        page: usize,
        selected: Option<String>,
        message: Option<String>,
    ) {
        // Building a Library screen always consumes the pending upload
        // toast: an explicit message is newer and wins (the pending one is
        // dropped), otherwise the pending toast is the one shown. It must
        // never resurface on a later, unrelated visit.
        let pending = self.pending_toast.take();
        let message = message.or(pending);
        let (folder, message) = if self.refresh_listing(&folder) {
            (folder, message)
        } else {
            self.refresh_listing("");
            // A failed listing does not discard the toast: it is shown at
            // Home instead of the folder notice.
            (
                String::new(),
                message.or_else(|| Some("That folder is gone.".to_string())),
            )
        };
        let selected = selected.filter(|rel| self.listing.iter().any(|i| i.rel() == rel));
        let page = page.min(self.page_count() - 1);
        self.screen = Screen::Library {
            folder,
            page,
            selected,
            message,
            modal: None,
        };
        self.present();
    }

    /// Replace the open modal on the library screen. Does nothing elsewhere.
    fn set_modal(&mut self, modal: Option<Modal>) {
        if let Screen::Library { modal: m, .. } = &mut self.screen {
            *m = modal;
        }
        self.present();
    }

    /// Stores the library after a change and rebuilds the metadata cache.
    fn after_change(&mut self) {
        self.save_library();
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
    }

    /// Delete the item at `rel` and its reading positions. Shows the result.
    fn delete_item(&mut self, rel: &str, folder: &str, page: usize) {
        let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
        let message = match storage::delete_book(&self.paths, &mut self.lib, rel) {
            Ok(()) => format!("Deleted “{name}”"),
            Err(e) => format!("Delete failed: {e}"),
        };
        self.after_change();
        self.go_library(folder.to_string(), page, None, Some(message));
    }

    /// Move the item at `rel` into `dest` and show where it went.
    pub(super) fn move_item(&mut self, rel: &str, dest: &str, folder: &str) {
        let message = match storage::move_item(&self.paths, &mut self.lib, rel, dest) {
            Ok(_new_rel) => {
                self.after_change();
                let label = if dest.is_empty() {
                    "Home".to_string()
                } else {
                    dest.rsplit('/').next().unwrap_or(dest).to_string()
                };
                format!("Moved to {label}")
            }
            Err(e) => format!("Move failed: {e}"),
        };
        self.go_library(folder.to_string(), 0, None, Some(message));
    }

    /// Adds any new files to the library, refreshes cached metadata and saves it.
    pub(super) fn scan_books(&mut self) {
        #[cfg(test)]
        {
            self.scan_count += 1;
        }
        if let Err(e) = self.lib.scan(&self.paths.books) {
            self.log(&format!("scan: {e}"));
        }
        self.refresh_metadata();
        self.scanned_upload_total = self.upload_total();
        self.save_library();
    }

    // ----- Gesture dispatch per screen -----

    pub(super) fn on_library(
        &mut self,
        x: i32,
        y: i32,
        long: bool,
        folder: &str,
        page: usize,
        selected: Option<String>,
    ) -> Outcome {
        // Any tap on the Library clears its toast (owner decision: toasts
        // stay until the next tap, no timers). A tap that produces a new
        // toast replaces it through that path's own present.
        let toast_visible = self.clear_library_toast();
        let presents_before = self.presents;
        let total = self.listing.len();
        let page = page.min(self.page_count() - 1);
        let g = self.geom();
        let rows_per_page = g.lib_rows();
        let start = page * rows_per_page;
        let on_page = total.saturating_sub(start).min(rows_per_page);
        let has_prev = page > 0;
        let has_next = start + on_page < total;
        let hit = zones::library_hit(g, x, y, on_page, has_prev, has_next);
        let rel_at = |i: usize| self.listing.get(start + i).map(|it| it.rel().to_string());
        match hit {
            Hit::Sleep => self.do_sleep(),
            Hit::Rotate => self.toggle_orientation(folder, page, selected),
            Hit::BarButton(0) => self.enter_upload(),
            Hit::BarButton(1) => {
                self.shutdown();
                return Outcome::Exit;
            }
            Hit::LibAction(0) => {
                if let Some((parent, _)) = folder.rsplit_once('/') {
                    self.go_library(parent.to_string(), 0, None, None);
                } else if !folder.is_empty() {
                    self.go_library(String::new(), 0, None, None);
                }
            }
            Hit::LibAction(1) => {
                if crate::library::depth_of(folder) + 1 > crate::library::MAX_DEPTH {
                    // No modal: the deepest folder says why.
                    self.go_library(
                        folder.to_string(),
                        page,
                        selected,
                        Some("Folders nest 3 levels deep at most".to_string()),
                    );
                } else {
                    self.set_modal(Some(Modal::NewFolder {
                        name: DEFAULT_FOLDER_NAME.to_string(),
                        numeric: false,
                        fresh: true,
                        error: None,
                    }));
                }
            }
            Hit::LibAction(2) => {
                if let Some(rel) = selected {
                    self.set_modal(Some(Modal::Move { rel, page: 0 }));
                }
            }
            Hit::LibAction(3) => {
                if let Some(rel) = selected {
                    self.set_modal(Some(Modal::Delete { rel }));
                }
            }
            Hit::LibSelect(i) => {
                if let Some(rel) = rel_at(i) {
                    self.toggle_selection(folder, page, selected, rel);
                }
            }
            Hit::LibRowBody(i) => {
                if let Some(rel) = rel_at(i) {
                    if long {
                        self.toggle_selection(folder, page, selected, rel);
                    } else if self.listing.get(start + i).is_some_and(|it| it.is_folder()) {
                        self.go_library(rel, 0, None, None);
                    } else {
                        self.open_book(&rel);
                    }
                }
            }
            Hit::LibraryPrevPage => self.go_library(folder.to_string(), page - 1, selected, None),
            Hit::LibraryNextPage => self.go_library(folder.to_string(), page + 1, selected, None),
            _ => {}
        }
        self.present_if_toast_cleared(toast_visible, presents_before);
        Outcome::Continue
    }

    /// Select `rel`, or clear the selection if it was already selected.
    fn toggle_selection(
        &mut self,
        folder: &str,
        page: usize,
        selected: Option<String>,
        rel: String,
    ) {
        let next = if selected.as_deref() == Some(rel.as_str()) {
            None
        } else {
            Some(rel)
        };
        self.go_library(folder.to_string(), page, next, None);
    }

    /// Taps on a modal. A tap outside the dialog cancels it.
    pub(super) fn on_modal(&mut self, x: i32, y: i32, modal: Modal) -> Outcome {
        // A tap on the Library's modal is a Library tap: it clears the toast
        // too, so the toast cannot reappear when the modal is cancelled.
        // (Opening the modal already cleared it; this covers a toast that
        // appeared while the modal was up.)
        let toast_visible = self.clear_library_toast();
        let presents_before = self.presents;
        let g = self.geom();
        let folder = self.library_folder();
        let page = match &self.screen {
            Screen::Library { page, .. } => *page,
            _ => 0,
        };
        match modal {
            Modal::Delete { rel } => {
                // The dialog grows with its message, so the hit boxes need its line count.
                let body = self.delete_question(&rel);
                let lines = ui::delete_message_lines(&mut self.fonts, &body);
                match zones::dialog_hit(g, x, y, lines) {
                    Hit::DialogOk => self.delete_item(&rel, &folder, page),
                    Hit::DialogCancel => self.set_modal(None),
                    Hit::Sleep => self.do_sleep(),
                    _ => {}
                }
            }
            Modal::Move { rel, page: mpage } => {
                let dests = self.move_targets(&folder, &rel);
                let per_page = g.move_rows();
                let mpages = dests.len().div_ceil(per_page).max(1);
                let mpage = mpage.min(mpages - 1);
                let start = mpage * per_page;
                let on_page = dests.len().saturating_sub(start).min(per_page);
                let has_prev = mpage > 0;
                let has_next = mpage + 1 < mpages;
                match zones::move_hit(g, x, y, on_page, has_prev, has_next) {
                    Hit::MoveRow(i) => {
                        if let Some(dest) = dests.get(start + i) {
                            self.move_item(&rel, dest, &folder);
                        }
                    }
                    Hit::MovePrev => self.set_move_page(rel, mpage - 1),
                    Hit::MoveNext => self.set_move_page(rel, mpage + 1),
                    Hit::DialogCancel => self.set_modal(None),
                    Hit::Sleep => self.do_sleep(),
                    _ => {}
                }
            }
            Modal::NewFolder {
                mut name,
                mut numeric,
                mut fresh,
                error: _,
            } => match zones::newfolder_hit(g, x, y, numeric) {
                Hit::Key(Key::Toggle) => {
                    numeric = !numeric;
                    self.set_modal(Some(Modal::NewFolder {
                        name,
                        numeric,
                        fresh,
                        error: None,
                    }));
                }
                Hit::Key(Key::Cancel) => self.set_modal(None),
                Hit::Key(Key::Create) => {
                    match storage::create_folder(&self.paths, &folder, &name) {
                        Ok(rel) => {
                            let leaf = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                            self.go_library(folder, page, None, Some(format!("Created “{leaf}”")));
                        }
                        Err(e) => self.set_modal(Some(Modal::NewFolder {
                            name,
                            numeric,
                            fresh,
                            error: Some(e.to_string()),
                        })),
                    }
                }
                Hit::Key(key) => {
                    let key_error = keyboard::press(&mut name, &mut fresh, key).err();
                    self.set_modal(Some(Modal::NewFolder {
                        name,
                        numeric,
                        fresh,
                        error: key_error.map(|e| e.to_string()),
                    }));
                }
                Hit::Sleep => self.do_sleep(),
                _ => {}
            },
        }
        self.present_if_toast_cleared(toast_visible, presents_before);
        Outcome::Continue
    }

    /// Move-picker page change: the selected item and modal stay the same.
    fn set_move_page(&mut self, rel: String, page: usize) {
        if let Screen::Library { modal, .. } = &mut self.screen {
            *modal = Some(Modal::Move { rel, page });
        }
        self.present();
    }
}

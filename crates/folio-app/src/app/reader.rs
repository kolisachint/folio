//! The reader: opening and loading a book, saved positions, page turns, chapter,
//! text size and spacing, the PDF view, page counting, and the reader's taps and
//! drawing.
//!
//! This is the basic v6 behaviour: page turns, the menu, sheets, books, sleep and
//! turn. The entry points the v6 detail is added to are `on_read_action`,
//! `on_read_touch`, `on_read_swipe`, `on_read_pinch` and `draw_reader`. Places
//! that are not built yet are marked `// F2:`.

use super::*;

use folio_doc::Chapter;

use crate::book::Format;
use crate::library::Position;
use crate::pagecount::{self, Counts};
use crate::pdf_view;
use crate::scene::{Action, FooterView, ReadMenuView, Scene, READ_LEFT_PCT, READ_TOP_ZONE};

/// Reading speed for "minutes left" in the footer, in words a minute.
const WORDS_PER_MINUTE: usize = 230;

/// Landscape PDF scroll: a forward tap moves the page up by the view height
/// less this overlap, so the line at the fold shows on both screens.
pub(super) const PDF_SCROLL_OVERLAP: i32 = 48;

/// The font step nearest to a configured size in pixels.
pub(super) fn nearest_step(px: f32) -> usize {
    (0..FONT_STEPS.len())
        .min_by(|&a, &b| {
            (FONT_STEPS[a] - px)
                .abs()
                .total_cmp(&(FONT_STEPS[b] - px).abs())
        })
        .unwrap_or(DEFAULT_FONT_STEP)
}

/// The open book and where it is.
pub(super) struct ReaderState {
    /// Library-relative path of the open book.
    pub(super) rel: String,
    pub(super) book: Book,
    pub(super) chapter_idx: usize,
    pub(super) chapter: Chapter,
    pub(super) starts: Vec<Pos>,
    pub(super) page: usize,
    /// PDF only: index into `pdf_view::ZOOMS`. 0 is Fit (100%).
    pub(super) zoom: usize,
    /// PDF only: where the page's top-left corner sits in the view. `None` is centred.
    pub(super) pan: Option<(i32, i32)>,
    /// EPUB only: pages per chapter, counted one chapter per tick. See `pagecount`.
    pub(super) counts: Option<Counts>,
}

/// PDF page geometry in the view. Portrait fits the whole page; landscape
/// fits the page's width to the view (it scrolls down, see `page_next`).
fn pdf_fit(landscape: bool, src_w: u32, src_h: u32, vw: u32, vh: u32, zoom: u32) -> pdf_view::Fit {
    if !landscape {
        return pdf_view::fit(src_w, src_h, vw, vh, zoom);
    }
    let (sw, sh) = (src_w.max(1) as f32, src_h.max(1) as f32);
    let scale = vw as f32 / sw * zoom as f32 / 100.0;
    pdf_view::Fit {
        scale,
        w: sw * scale,
        h: sh * scale,
    }
}

/// View height to render a PDF page for. Landscape fits the width only, so
/// the page is rendered for an unbounded height: 1:1 at the 800 px width.
fn pdf_render_h(landscape: bool, vh: u32) -> u32 {
    if landscape {
        u32::from(u16::MAX)
    } else {
        vh
    }
}

/// The pan to draw with. A landscape page with no pan starts at its top,
/// not centred.
fn pdf_pan(landscape: bool, pan: Option<(i32, i32)>) -> Option<(i32, i32)> {
    if landscape {
        Some(pan.unwrap_or((0, 0)))
    } else {
        pan
    }
}

/// The page-count cache key for `book` laid out with `settings`.
pub(super) fn count_key(
    settings: &Settings,
    book: &Book,
    reader: &crate::config::Reader,
) -> pagecount::Key {
    pagecount::Key::new(
        settings.size_px,
        settings.margin_px,
        book.spine_len(),
        book.file_size(),
    )
    .with_landscape(settings.width > settings.height)
    .with_typography(
        reader.font.index(),
        reader.spacing == crate::config::Spacing::Wide,
    )
}

/// Lay out chapter `idx` into `r`. Returns false if the chapter cannot be read.
fn load_chapter(fonts: &mut Fonts, settings: &Settings, r: &mut ReaderState, idx: usize) -> bool {
    let Ok(ch) = r.book.chapter(idx) else {
        return false;
    };
    let mut starts = page_starts(fonts, settings, &ch, &mut r.book.images());
    if starts.is_empty() {
        starts.push((0, 0));
    }
    r.starts = starts;
    r.chapter = ch;
    r.chapter_idx = idx;
    true
}

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    // ----- Drawing -----

    /// Draws the reader: the page, then the footer or the reading menu, the
    /// first-time tip, and the sheet (Chapters or Text size) over all.
    pub(super) fn draw_reader(&mut self, c: &mut Canvas, s: &mut Scene) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        let pdf = r.book.format == Format::Pdf;
        if pdf {
            self.draw_pdf_page(c);
        } else if let Some(r) = self.reader.as_mut() {
            let start = r.starts[r.page.min(r.starts.len() - 1)];
            let page = paginate_from(
                &mut self.fonts,
                &self.settings,
                &r.chapter,
                start,
                &mut r.book.images(),
            );
            render(&mut self.fonts, &page, c);
        }
        let status = self.status();
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        let place = self.place_text();
        let (fraction, minutes) = self.progress();
        if self.menu {
            let (page, _) = self.page_and_pages();
            let view = ReadMenuView {
                status: &status,
                place: &place,
                fraction,
                many: r.book.spine_len() > 1,
                chapter_prev: r.chapter_idx > 0,
                chapter_next: r.chapter_idx + 1 < r.book.spine_len(),
                page_prev: page > 0 || r.chapter_idx > 0,
                pdf,
                smaller: if pdf { r.zoom > 0 } else { self.font_step > 0 },
                bigger: if pdf {
                    r.zoom + 1 < pdf_view::ZOOMS.len()
                } else {
                    self.font_step + 1 < FONT_STEPS.len()
                },
                back: None,
                fit: pdf && r.zoom > 0,
                map: None,
            };
            views::reader::draw_menu(&mut self.fonts, c, s, &view);
        } else {
            let view = FooterView {
                minutes,
                place: &place,
                battery_low: self.battery_low(),
            };
            views::reader::draw_footer(&mut self.fonts, c, &view);
        }
        if self.tip {
            views::reader::draw_tip(&mut self.fonts, c, s);
        }
        self.draw_sheet(c, s);
    }

    /// The battery percentage to show in the footer when it is low and not charging.
    fn battery_low(&self) -> Option<u8> {
        match self.battery {
            Some(pct) if pct <= 10 && !self.charging => Some(pct),
            _ => None,
        }
    }

    /// "Page 12 of 240" style place: the page within the chapter.
    pub(super) fn place_text(&self) -> String {
        let (page, pages) = self.page_and_pages();
        format!("{} / {}", page + 1, pages)
    }

    /// The page index and page count of the open chapter (PDF: its page).
    pub(super) fn page_and_pages(&self) -> (usize, usize) {
        match self.reader.as_ref() {
            Some(r) if r.book.format == Format::Pdf => (r.chapter_idx, r.book.spine_len().max(1)),
            Some(r) => (r.page, r.starts.len().max(1)),
            None => (0, 1),
        }
    }

    /// Fraction read of the book (for the menu's bar) and minutes left in the chapter.
    fn progress(&self) -> (f32, u32) {
        let Some(r) = self.reader.as_ref() else {
            return (0.0, 0);
        };
        let spine = r.book.spine_len().max(1) as f32;
        let (page, pages) = self.page_and_pages();
        let within = (page as f32 + 1.0) / pages.max(1) as f32;
        let fraction = ((r.chapter_idx as f32 + within) / spine).clamp(0.0, 1.0);
        if r.book.format == Format::Pdf {
            return (fraction, 0);
        }
        let start = r.starts[r.page.min(r.starts.len() - 1)];
        let words = Book::words_after(&r.chapter, start.0 as usize, start.1 as usize, None);
        (fraction, words.div_ceil(WORDS_PER_MINUTE) as u32)
    }

    /// The PDF page at the current zoom and pan, in the content area.
    fn draw_pdf_page(&mut self, c: &mut Canvas) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.landscape();
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let (idx, zoom, pan) = (r.chapter_idx, pdf_view::ZOOMS[r.zoom], r.pan);
        // Rendered for this view and zoom, so `draw` copies it 1:1.
        let Some(img) = r
            .book
            .pdf_view_image(idx, vw, pdf_render_h(landscape, vh), zoom)
        else {
            return;
        };
        let f = pdf_fit(landscape, img.w, img.h, vw, vh, zoom);
        let off = pdf_view::offset(f, vw, vh, pdf_pan(landscape, pan));
        pdf_view::draw(img, f, off, vw, vh, PDF_VIEW_TOP, c);
    }

    /// The PDF content area: the full width, between the top and bottom margins.
    pub(super) fn pdf_view_size(&self) -> (u32, u32) {
        let (w, h) = self.screen_size();
        (w, h.saturating_sub(PDF_VIEW_TOP + PDF_VIEW_BOTTOM))
    }

    /// Landscape PDF at Fit: the page's top offset in the view, the lowest
    /// it may go (its bottom edge on the view's bottom), and the scroll step.
    /// `None` in portrait, when zoomed, or without a page image.
    pub(super) fn pdf_scroll_state(&mut self) -> Option<(i32, i32, i32)> {
        if !self.landscape() {
            return None;
        }
        let (vw, vh) = self.pdf_view_size();
        let r = self.reader.as_mut()?;
        if r.book.format != Format::Pdf || r.zoom != 0 {
            return None;
        }
        let zoom = pdf_view::ZOOMS[0];
        let img = r
            .book
            .pdf_view_image(r.chapter_idx, vw, pdf_render_h(true, vh), zoom)?;
        let f = pdf_fit(true, img.w, img.h, vw, vh, zoom);
        let (_, y) = pdf_view::offset(f, vw, vh, pdf_pan(true, r.pan));
        let lo = (vh as f32 - f.h).floor().min(0.0) as i32;
        let step = (vh as i32 - PDF_SCROLL_OVERLAP).max(1);
        Some((y, lo, step))
    }

    // ----- Opening and leaving books -----

    /// Opens `rel` at its saved place, or from the start if it was finished.
    pub(super) fn open_book(&mut self, rel: &str) {
        let mut canvas = self.new_canvas();
        views::screens::draw_message(&mut self.fonts, &mut canvas, "Opening…", "");
        self.push(&canvas, Kind::Full);
        if self.lib.books.get(rel).is_some_and(|e| e.finished) {
            self.lib.restart(rel);
        }
        match self.load_book(rel) {
            Ok(r) => {
                self.reader = Some(r);
                self.screen = Screen::Reader;
                self.sheet = None;
                self.menu = false;
                self.pick = false;
                self.save_position();
                self.present_full();
            }
            Err(msg) => {
                let folder = self.folder.clone();
                let page = self.lib_page;
                self.set_home(folder, page, Some(msg));
                self.present_full();
            }
        }
    }

    fn load_book(&mut self, rel: &str) -> Result<ReaderState, String> {
        let mut book = Book::open(&self.paths.books, rel).map_err(|e| e.to_string())?;
        self.lib.record_open(rel);
        let Some(pos) = self.lib.books.get(rel).map(|e| e.pos) else {
            return Err("Book not in library".to_string());
        };
        let spine_len = book.spine_len().max(1);
        let idx = (pos.spine as usize).min(spine_len - 1);
        let chapter = book.chapter(idx).map_err(|e| e.to_string())?;
        let mut starts = page_starts(
            &mut self.fonts,
            &self.settings,
            &chapter,
            &mut book.images(),
        );
        if starts.is_empty() {
            starts.push((0, 0));
        }
        let page = page_index_for(&starts, (pos.block, pos.char));
        let counts = (book.format == Format::Epub).then(|| {
            let key = count_key(&self.settings, &book, &self.config.reader);
            self.lib
                .books
                .get(rel)
                .and_then(|e| e.pages.as_ref())
                .and_then(|cached| Counts::from_cache(cached, key))
                .unwrap_or_else(|| {
                    let mut c = Counts::new(key);
                    c.set(idx, starts.len() as u32);
                    c
                })
        });
        Ok(ReaderState {
            rel: rel.to_string(),
            book,
            chapter_idx: idx,
            chapter,
            starts,
            page,
            zoom: 0,
            pan: None,
            counts,
        })
    }

    pub(super) fn save_position(&mut self) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        if !self.writes_allowed() {
            return;
        }
        let (block, ch) = r.starts[r.page];
        let pos = Position {
            spine: r.chapter_idx as u32,
            block,
            char: ch,
            byte: r.chapter.byte_of(block as usize).unwrap_or(0) as u64,
        };
        self.lib.set_position(&r.rel, pos);
        if let Err(e) = self.lib.save(&self.paths.library) {
            log_line(&self.paths.log, &format!("save library: {e}"));
        }
    }

    /// The Read again button of the end of a book: from the start.
    pub(super) fn read_again(&mut self) {
        // The end screen keeps its book open in `reader`.
        let Some(rel) = self.reader.as_ref().map(|r| r.rel.clone()) else {
            self.go_home_root();
            return;
        };
        self.reader = None;
        self.open_book(&rel);
    }

    // ----- Page turns -----

    fn page_next(&mut self) {
        // Landscape PDF at Fit: scroll down one screen before the next page.
        if let Some((y, lo, step)) = self.pdf_scroll_state() {
            if y > lo {
                if let Some(r) = self.reader.as_mut() {
                    r.pan = Some((0, (y - step).max(lo)));
                }
                self.present_page_turn();
                return;
            }
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        // Turning a page while zoomed keeps the zoom but goes back to the
        // top-left of the new page (v2 `turn`); Fit has no pan to reset.
        let zoomed_pdf = r.book.format == Format::Pdf && r.zoom > 0;
        if r.page + 1 < r.starts.len() {
            r.page += 1;
            r.pan = zoomed_pdf.then_some((0, 0));
        } else if r.chapter_idx + 1 < r.book.spine_len() {
            let next = r.chapter_idx + 1;
            if !load_chapter(&mut self.fonts, &self.settings, r, next) {
                return;
            }
            r.page = 0;
            r.pan = zoomed_pdf.then_some((0, 0));
        } else {
            // The last page: the book is finished, and The End is shown.
            let rel = r.rel.clone();
            self.lib.mark_finished(&rel);
            self.screen = Screen::EndOfBook;
            self.reader_menu_off();
            self.save_position();
            self.present_full();
            return;
        }
        self.save_position();
        self.present_page_turn();
    }

    fn page_prev(&mut self) {
        // Landscape PDF at Fit: scroll up one screen, then the previous page
        // opens at its bottom.
        let scroll = self.pdf_scroll_state();
        if let Some((y, _, step)) = scroll {
            if y < 0 {
                if let Some(r) = self.reader.as_mut() {
                    r.pan = Some((0, (y + step).min(0)));
                }
                self.present_page_turn();
                return;
            }
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let zoomed_pdf = r.book.format == Format::Pdf && r.zoom > 0;
        if r.page > 0 {
            r.page -= 1;
            r.pan = zoomed_pdf.then_some((0, 0));
        } else if r.chapter_idx > 0 {
            let prev = r.chapter_idx - 1;
            if !load_chapter(&mut self.fonts, &self.settings, r, prev) {
                return;
            }
            r.page = r.starts.len() - 1;
            r.pan = if scroll.is_some() {
                Some((0, PDF_PAN_BOTTOM))
            } else {
                zoomed_pdf.then_some((0, 0))
            };
        } else {
            return;
        }
        self.save_position();
        self.present_page_turn();
    }

    /// Closes the reading menu (the end of a book has none).
    fn reader_menu_off(&mut self) {
        self.menu = false;
    }

    /// A page turn is a partial refresh, with a full one every `full_every` turns.
    fn present_page_turn(&mut self) {
        self.present_turn();
    }

    /// Lays out one more EPUB chapter to count its pages (spec: Reader footer).
    /// One chapter per tick keeps input responsive. When the whole book is
    /// counted, the counts are cached in `library.json`.
    pub(super) fn count_next_chapter(&mut self) {
        if !matches!(self.screen, Screen::Reader | Screen::EndOfBook) {
            return;
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let Some(counts) = r.counts.as_mut() else {
            return;
        };
        let Some(idx) = counts.next_unknown() else {
            return;
        };
        let (pages, failed) = match r.book.chapter(idx) {
            Ok(ch) => (
                page_starts(&mut self.fonts, &self.settings, &ch, &mut r.book.images()).len()
                    as u32,
                false,
            ),
            Err(_) => (1, true),
        };
        counts.set(idx, pages);
        let done = counts.to_cached();
        let rel = r.rel.clone();
        if failed {
            self.log(&format!(
                "page count: chapter {idx} of {rel} cannot be read"
            ));
        }
        if let Some(cached) = done {
            self.lib.books.entry(rel).or_default().pages = Some(cached);
            self.save_library();
        }
    }

    // ----- Taps, swipes and pinches on the reader -----

    /// A tap on a bare page (no hot area): closes the menu, opens it from the
    /// top band, or turns the page (left part back, the rest forward).
    pub fn on_read_touch(&mut self, x: i32, y: i32) {
        if !self.reader_free() {
            return;
        }
        if self.menu {
            self.menu = false;
            self.present();
            return;
        }
        if y < READ_TOP_ZONE {
            self.menu = true;
            self.present();
            return;
        }
        let width = self.screen_size().0 as i32;
        if x * 100 < width * READ_LEFT_PCT {
            self.page_prev();
        } else {
            self.page_next();
        }
    }

    /// A swipe on a bare page: a flick turns the page (left is forward).
    /// F2: a zoomed PDF pans by (dx, dy) instead.
    pub fn on_read_swipe(&mut self, x: i32, y: i32, dx: i32, dy: i32) {
        let _ = (x, y);
        if !self.reader_free() || !is_flick(dx, dy) {
            return;
        }
        if dx < 0 {
            self.page_next();
        } else {
            self.page_prev();
        }
    }

    /// A pinch on the page. F2: the size bubble ("Aa 4 / 8" or "1.75×") and
    /// applying it on `end`. `ratio` is the finger distance over its start.
    pub fn on_read_pinch(&mut self, ratio: f32, cx: i32, cy: i32, end: bool) {
        let _ = (ratio, cx, cy, end);
    }

    /// An action of the reader's own hot areas: page turns, the menu's buttons,
    /// the sheets, sleep and turn are handled; the rest are F2.
    pub fn on_read_action(&mut self, a: Action, rect: folio_hal::Rect, x: i32) {
        let _ = (rect, x);
        match a {
            Action::ChapterPrev => self.chapter_step(-1),
            Action::ChapterNext => self.chapter_step(1),
            Action::ReadPrev => self.page_prev(),
            Action::ReadNext => self.page_next(),
            Action::Smaller => self.reader_smaller(),
            Action::Bigger => self.reader_larger(),
            Action::Fit => self.pdf_fit(),
            Action::Letters => self.open_sheet(Sheet::Letters),
            Action::Toc => self.open_sheet(Sheet::Toc { page: 0 }),
            Action::TipOff => self.tip_off(),
            // F2: the slider, the map and "Back to page N" (JumpBack).
            Action::Slide | Action::JumpBack | Action::Map => {}
            _ => {}
        }
    }

    /// The first-time tip is dismissed and remembered in config.toml.
    fn tip_off(&mut self) {
        self.tip = false;
        self.config.ui.tip_seen = true;
        if self.writes_allowed() {
            if let Err(e) = Config::save_tip_seen(&self.paths.config, true) {
                self.log(&format!("save tip: {e}"));
            }
        }
        self.present();
    }

    /// Aa-: the next smaller font step, or the next smaller PDF zoom.
    fn reader_smaller(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom_by(-1);
        } else {
            self.resize_text(self.font_step.saturating_sub(1));
        }
    }

    /// Aa+: the next larger font step, or the next larger PDF zoom.
    fn reader_larger(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom_by(1);
        } else {
            self.resize_text((self.font_step + 1).min(FONT_STEPS.len() - 1));
        }
    }

    fn is_pdf(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|r| r.book.format == Format::Pdf)
    }

    /// Changes the text size to `step`: lays the chapter out again so the same
    /// text stays on screen, drops the page counts, and saves the size.
    pub(super) fn resize_text(&mut self, step: usize) {
        if step == self.font_step {
            return;
        }
        self.set_font_step(step);
        if let Some(r) = self.reader.as_mut() {
            if r.counts.is_some() {
                let key = count_key(&self.settings, &r.book, &self.config.reader);
                let mut counts = Counts::new(key);
                counts.set(r.chapter_idx, r.starts.len() as u32);
                r.counts = Some(counts);
                if let Some(entry) = self.lib.books.get_mut(&r.rel) {
                    entry.pages = None;
                }
            }
        }
        self.relayout_reader();
        self.save_position();
        self.present();
    }

    /// Letters sheet: 0 book, 1 clear, 2 kids. Applied and saved at once.
    pub(super) fn set_font(&mut self, i: usize) {
        let font = match i {
            1 => FontFamily::Clear,
            2 => FontFamily::Kids,
            _ => FontFamily::Book,
        };
        self.config.reader.font = font;
        self.settings.family = family_of(font);
        self.save_typography();
        self.relayout_reader();
        self.present();
    }

    /// Letters sheet: line spacing, wide (true) or close.
    pub(super) fn set_roomy(&mut self, wide: bool) {
        self.config.reader.spacing = if wide { Spacing::Wide } else { Spacing::Close };
        self.settings.roomy = wide;
        self.save_typography();
        self.relayout_reader();
        self.present();
    }

    /// Saves the typeface and spacing to config.toml (never while the drive is out).
    fn save_typography(&mut self) {
        if self.writes_allowed() {
            if let Err(e) = Config::save_font_and_spacing(
                &self.paths.config,
                self.config.reader.font,
                self.config.reader.spacing,
            ) {
                self.log(&format!("save font: {e}"));
            }
        }
    }

    /// Chapter list: the chapter at `i` opens at its first page.
    pub(super) fn goto_chapter(&mut self, i: usize) {
        self.sheet = None;
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if i >= r.book.spine_len() || !load_chapter(&mut self.fonts, &self.settings, r, i) {
            self.present();
            return;
        }
        r.page = 0;
        r.pan = None;
        self.save_position();
        self.present();
    }

    /// The chapter titles, for the Chapters sheet (one per chapter).
    pub(super) fn chapter_titles(&mut self) -> Vec<String> {
        let Some(r) = self.reader.as_ref() else {
            return Vec::new();
        };
        let n = r.book.spine_len();
        let current = r.chapter_idx;
        (0..n)
            .map(|i| {
                if i == current {
                    return self.current_name();
                }
                self.reader
                    .as_ref()
                    .and_then(|r| r.book.chapter_title(i))
                    .unwrap_or_else(|| format!("Chapter {}", i + 1))
            })
            .collect()
    }

    /// The open chapter's name, by the same chain the footer used: its TOC
    /// label, else its first heading (EPUB); the last heading before the page
    /// (Markdown); else the book title.
    pub(super) fn current_name(&self) -> String {
        let Some(r) = self.reader.as_ref() else {
            return String::new();
        };
        match r.book.format {
            Format::Pdf | Format::Txt => r.book.title.clone(),
            Format::Epub => r
                .book
                .chapter_title(r.chapter_idx)
                .or_else(|| r.chapter.first_heading())
                .unwrap_or_else(|| r.book.title.clone()),
            Format::Md => {
                let start = r.starts[r.page.min(r.starts.len() - 1)];
                r.chapter
                    .heading_at_or_before(start.0 as usize)
                    .unwrap_or_else(|| r.book.title.clone())
            }
        }
    }

    /// The chapter being read, for the Chapters sheet's mark.
    pub(super) fn current_chapter(&self) -> Option<usize> {
        self.reader.as_ref().map(|r| r.chapter_idx)
    }

    /// Previous or next chapter (EPUB) or page (PDF). Text files have one chapter.
    pub(super) fn chapter_step(&mut self, delta: i32) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let n = r.book.spine_len() as i64;
        let next = r.chapter_idx as i64 + delta as i64;
        if !(0..n).contains(&next) || r.book.format == Format::Md || r.book.format == Format::Txt {
            return;
        }
        if !load_chapter(&mut self.fonts, &self.settings, r, next as usize) {
            return;
        }
        r.page = 0;
        // A PDF chapter step is a page turn: same pan reset as `page_next`.
        r.pan = (r.book.format == Format::Pdf && r.zoom > 0).then_some((0, 0));
        self.save_position();
        self.present_page_turn();
    }

    /// Zoom- or Zoom+ on a PDF. The pan scales with the zoom, clamped to
    /// the page edges at the new zoom, so Zoom+ does not jump back to the
    /// top-left once panned. Back at Fit the pan is `None` again.
    fn pdf_zoom_by(&mut self, delta: i32) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.landscape();
        if let Some(r) = self.reader.as_mut() {
            let old = r.zoom;
            let next = (old as i32 + delta).clamp(0, pdf_view::ZOOMS.len() as i32 - 1) as usize;
            if next != old {
                r.zoom = next;
                if next == 0 {
                    r.pan = None;
                } else {
                    let pan = r.pan;
                    let page = r.book.pdf_view_image(
                        r.chapter_idx,
                        vw,
                        pdf_render_h(landscape, vh),
                        pdf_view::ZOOMS[next],
                    );
                    r.pan = Some(match page {
                        Some(img) => {
                            let f = pdf_fit(landscape, img.w, img.h, vw, vh, pdf_view::ZOOMS[next]);
                            pdf_view::zoomed_pan(
                                f,
                                vw,
                                vh,
                                pan,
                                pdf_view::ZOOMS[old],
                                pdf_view::ZOOMS[next],
                            )
                        }
                        None => (0, 0),
                    });
                }
            }
        }
        self.present();
    }

    /// Fit: back to 100% zoom on a PDF.
    fn pdf_fit(&mut self) {
        if !self.is_pdf() {
            return;
        }
        if let Some(r) = self.reader.as_mut() {
            r.zoom = 0;
            r.pan = None;
        }
        self.present();
    }
}

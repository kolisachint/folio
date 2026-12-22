//! The reader: opening and loading a book, saved positions, page turns, the
//! text size and spacing, the PDF view (zoom, pan, the page map), the progress
//! slider, the Back button, the contents list, page counting, and the reader's
//! taps, swipes, pinches and drawing.
//!
//! A text place is a chapter and a page start ([`Pos`]); a PDF place is a page,
//! which is the "chapter" here, with the view kept in [`PdfGeom`]. Places that
//! are remembered (the Back button, the contents) are [`Spot`]s: they do not
//! depend on the layout, so they still mean the same words after a size change.
//!
//! Landscape with the menu or a side sheet open lays the text out narrower, so
//! no line runs under the panel. The page keeps its first word, and closing the
//! panel lays it out at full width from that word again: the page does not drift.

use super::*;

use folio_doc::Chapter;
use folio_layout::layout::{
    page_index_for, page_starts, paginate_from, render_clipped, ImageSource,
};

use crate::book::{Format, TocEntry};
use crate::library::Position;
use crate::pagecount::{self, Counts};
use crate::pdf_geom::{self, Panel, PdfGeom};
use crate::place::{self, JumpBack, SliderTarget};
use crate::scene::{
    Action, FooterView, MapView, ReadMenuView, Scene, RAIL_W, READ_LEFT_PCT, READ_TOP_ZONE, SHEET_W,
};
use crate::views::sheets::rows_per_page;

/// Widest raster the PDF page is drawn from, in pixels. Zoom 3 in landscape
/// is about 2 400 px wide; this bounds the bitmap no matter the zoom.
const PDF_RASTER_MAX_W: u32 = 2400;

/// The portrait menu moves the text down this far, from the top margin to
/// just under the top bar (`.pan` at y 66).
const MENU_TEXT_DY: i32 = 60;

/// A place that does not depend on the layout: (chapter, (block, char)). A PDF
/// place is (page, (0, 0)).
pub(super) type Spot = (usize, Pos);

/// What the Back button goes back to: the place and its page number, as the
/// reader showed it when the jump started.
pub(super) type Mark = (Spot, usize);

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
    /// Text: the chapter. PDF: the page.
    pub(super) chapter_idx: usize,
    pub(super) chapter: Chapter,
    /// Text: where each page of the chapter starts, at the current width.
    pub(super) starts: Vec<Pos>,
    pub(super) page: usize,
    /// PDF only: zoom, pan and where the page sits on the screen.
    pub(super) geom: PdfGeom,
    /// PDF only: the corner map is drawn big (after a pan, a pinch, a zoom or a tap on it).
    pub(super) map_big: bool,
    /// Where the Back button returns to.
    pub(super) back: JumpBack<Mark>,
    /// EPUB only: pages per chapter, counted one chapter per tick. See `pagecount`.
    pub(super) counts: Option<Counts>,
}

/// The contents of the open book, as the menu and the Contents sheet need them.
struct TocState {
    /// Number of entries (the book has a list when there is more than one).
    len: usize,
    /// The entry the place is in, if it is past the first one.
    current: Option<usize>,
}

/// Lays `ch` out from `from` on, `from` first. Each page starts where the one
/// before it ends, as `page_starts` does.
fn starts_from(
    fonts: &mut Fonts,
    s: &Settings,
    ch: &Chapter,
    from: Pos,
    images: &mut dyn ImageSource,
) -> Vec<Pos> {
    let mut starts = vec![from];
    loop {
        let p = paginate_from(fonts, s, ch, *starts.last().unwrap_or(&from), images);
        if p.at_chapter_end || p.end <= p.start {
            return starts;
        }
        starts.push(p.end);
    }
}

/// The page-count cache key for `book` laid out with `settings`.
pub(super) fn count_key(
    settings: &Settings,
    book: &Book,
    reader: &crate::config::Reader,
    landscape: bool,
) -> pagecount::Key {
    pagecount::Key::new(
        settings.size_px,
        settings.margin_px,
        book.spine_len(),
        book.file_size(),
    )
    .with_landscape(landscape)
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

/// Shows PDF page `idx`: its size sets the page's shape, the view is kept
/// within it, and the pan goes to the top-left (or the bottom-right, going back).
fn enter_pdf_page(r: &mut ReaderState, idx: usize, from_end: bool) {
    r.chapter_idx = idx;
    if let Some((w, h)) = r.book.pdf_page_ratio(idx) {
        r.geom.set_page(w, h);
    }
    // Keep the zoom of the old page: the sync moves the pan by the scale change
    // first, so the pan set below is the one that stays.
    r.geom.sync();
    r.geom.enter_page(from_end);
}

impl<D: Display, P: Power, W: Wifi, U: Usb> App<D, P, W, U> {
    // ----- Drawing -----

    /// Draws the reader: the page, then the corner map or the reading menu and
    /// the footer, the first-time tip, and the sheet (the contents or the
    /// letters) over all.
    pub(super) fn draw_reader(&mut self, c: &mut Canvas, s: &mut Scene) {
        if self.reader.is_none() {
            return;
        }
        self.fit_text_width();
        let panel = self.reader_panel();
        let land = self.landscape();
        let pdf = self.is_pdf();
        if pdf {
            if let Some(r) = self.reader.as_mut() {
                r.geom.set_screen(land, panel);
            }
            self.draw_pdf_page(c);
        } else {
            self.draw_text_page(c);
        }
        self.draw_reader_layers(c, s);
        if self.tip {
            views::reader::draw_tip(&mut self.fonts, c, s);
        }
        self.draw_sheet(c, s);
    }

    /// The menu, its map, the corner map and the footer, over the page.
    fn draw_reader_layers(&mut self, c: &mut Canvas, s: &mut Scene) {
        let status = self.status();
        let place = self.place_text();
        let (fraction, minutes) = self.progress();
        let toc = self.toc_state();
        let back = self.back_label();
        let pdf = self.is_pdf();
        // The previous-chapter button is off at the start of the list. In a text
        // it is on inside the first entry, once the page is past its start.
        let chapter_prev_ok = match toc.current {
            Some(c) if c > 0 => true,
            Some(_) if !pdf => matches!(
                (self.mark_here(), self.toc_spot(0)),
                (Some((here, _)), Some(first)) if here > first
            ),
            _ => false,
        };
        // The menu's panel is hidden under the letters sheet, as in the prototype.
        let menu_up = self.menu && !matches!(self.sheet, Some(Sheet::Letters));
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let page = r.chapter_idx;
        let page_prev_ok = if pdf {
            page > 0
        } else {
            r.page > 0 || r.chapter_idx > 0
        };
        let chapter_next_ok = toc.current.map_or(0, |c| c + 1) < toc.len;
        let thumb = if pdf {
            r.book.pdf_thumb(page).cloned()
        } else {
            None
        };
        let view_rect = r.geom.map_view();
        let zoomed_pan = pdf && r.geom.zoomed() && {
            let (mx, my) = r.geom.lim();
            mx > 0.0 || my > 0.0
        };
        if menu_up {
            let map = thumb.as_ref().map(|page| MapView {
                page,
                view: view_rect,
            });
            let view = ReadMenuView {
                status: &status,
                place: &place,
                fraction,
                many: toc.len > 1,
                chapter_prev: chapter_prev_ok,
                chapter_next: chapter_next_ok,
                page_prev: page_prev_ok,
                pdf,
                smaller: if pdf {
                    r.geom.can_zoom_out()
                } else {
                    self.font_step > 0
                },
                bigger: if pdf {
                    r.geom.can_zoom_in()
                } else {
                    self.font_step + 1 < FONT_STEPS.len()
                },
                back: back.as_deref(),
                fit: pdf && r.geom.can_fit(),
                map,
            };
            views::reader::draw_menu(&mut self.fonts, c, s, &view);
        } else if zoomed_pan {
            if let Some(page) = thumb.as_ref() {
                let view = MapView {
                    page,
                    view: view_rect,
                };
                views::reader::draw_corner_map(c, s, &view, r.map_big);
            }
        }
        if !pdf && !self.menu {
            let view = FooterView {
                minutes,
                place: &place,
                battery_low: self.battery_low(),
            };
            views::reader::draw_footer(&mut self.fonts, c, &view);
        }
    }

    /// The battery percentage to show in the footer when it is low and not charging.
    fn battery_low(&self) -> Option<u8> {
        match self.battery {
            Some(pct) if pct <= 10 && !self.charging => Some(pct),
            _ => None,
        }
    }

    /// The place of the open book, for the footer, the menu and the slider:
    /// `(known, chapter, chapters, page, pages)`. `known` is the position in the
    /// whole book (`Counts::position`) once every chapter of an EPUB is counted.
    /// A PDF is its pages; a TXT or Markdown file is one chapter of pages.
    /// Without a book, the place is the first page of nothing.
    fn place_numbers(&self) -> (Option<(u64, u64)>, usize, usize, usize, usize) {
        let Some(r) = self.reader.as_ref() else {
            return (None, 0, 1, 0, 1);
        };
        let chapters = r.book.spine_len().max(1);
        if r.book.format == Format::Pdf {
            let known = Some(((r.chapter_idx + 1) as u64, chapters as u64));
            return (known, r.chapter_idx, chapters, 0, 1);
        }
        let pages = r.starts.len().max(1);
        let page = r.page.min(pages - 1);
        let known = match r.book.format {
            Format::Epub => r
                .counts
                .as_ref()
                .and_then(|c| c.position(r.chapter_idx, page)),
            _ => Some(((page + 1) as u64, pages as u64)),
        };
        (known, r.chapter_idx, chapters, page, pages)
    }

    /// The place label: "12 / 240" for the whole book, or "Ch 3/12 · 2/18"
    /// while an EPUB's chapters are still being counted.
    pub(super) fn place_text(&self) -> String {
        let (known, chapter, chapters, page, pages) = self.place_numbers();
        place::place_label(known, chapter, chapters, page, pages)
    }

    /// The page index and page count of the open chapter (PDF: its page).
    /// Tests read it; the screen shows `place_text` instead.
    #[cfg(test)]
    pub(super) fn page_and_pages(&self) -> (usize, usize) {
        match self.reader.as_ref() {
            Some(r) if r.book.format == Format::Pdf => (r.chapter_idx, r.book.spine_len().max(1)),
            Some(r) => (r.page, r.starts.len().max(1)),
            None => (0, 1),
        }
    }

    /// Fraction read of the book (for the menu's bar) and the minutes left in
    /// the chapter. The minutes are `None` for a PDF and for a page with no
    /// words, so the footer never says "0 min".
    pub(super) fn progress(&self) -> (f32, Option<u32>) {
        let Some(r) = self.reader.as_ref() else {
            return (0.0, None);
        };
        let (known, chapter, chapters, page, pages) = self.place_numbers();
        // The same numbers as the label, so the bar and the label agree.
        let fraction = pagecount::fraction(known, chapter, chapters, page, pages);
        if r.book.format == Format::Pdf {
            return (fraction, None);
        }
        let start = r.starts[r.page.min(r.starts.len() - 1)];
        let words = Book::words_after(&r.chapter, start.0 as usize, start.1 as usize, None);
        let minutes = (words > 0).then(|| place::minutes(u32::try_from(words).unwrap_or(u32::MAX)));
        (fraction, minutes)
    }

    /// Draws the text page: the page's own start, laid out at the width the
    /// open panel leaves. In portrait with the menu up, the page moves below
    /// the top bar, and whole lines only are drawn above the panel or sheet.
    fn draw_text_page(&mut self, c: &mut Canvas) {
        let (w, h) = (c.width, c.height);
        let menu_up = self.menu && !matches!(self.sheet, Some(Sheet::Letters));
        let sheet_top = self.sheet_top(w, h);
        let (dy, max_y) = if self.landscape() {
            (0, h as i32)
        } else {
            let limit = sheet_top.unwrap_or(if menu_up {
                views::reader::panel_top(h)
            } else {
                h as i32
            });
            (if menu_up { MENU_TEXT_DY } else { 0 }, limit)
        };
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let start = r.starts[r.page.min(r.starts.len() - 1)];
        let page = paginate_from(
            &mut self.fonts,
            &self.settings,
            &r.chapter,
            start,
            &mut r.book.images(),
        );
        render_clipped(&mut self.fonts, &page, c, dy, max_y);
    }

    /// Where the top edge of the open sheet is, in portrait (`None` without a
    /// sheet, or in landscape where the sheet is a side panel).
    fn sheet_top(&mut self, w: u32, h: u32) -> Option<i32> {
        if self.landscape() {
            return None;
        }
        let font = self.letters_font();
        let roomy = self.config.reader.spacing == Spacing::Wide;
        match self.sheet.clone() {
            Some(Sheet::Letters) => Some(views::sheets::top(
                &mut self.fonts,
                w,
                h,
                &SheetView::Letters { font, roomy },
            )),
            Some(Sheet::Toc { page }) => {
                let titles = self.toc_titles();
                let current = self.toc_state().current;
                Some(views::sheets::top(
                    &mut self.fonts,
                    w,
                    h,
                    &SheetView::Toc {
                        chapters: &titles,
                        current,
                        page,
                    },
                ))
            }
            _ => None,
        }
    }

    /// The panel on the reader: the contents or letters sheet, the menu, or none.
    pub(super) fn reader_panel(&self) -> Panel {
        if !matches!(self.screen, Screen::Reader) {
            return Panel::None;
        }
        match self.sheet {
            Some(Sheet::Letters) => Panel::Letters,
            Some(_) => Panel::Sheet,
            None if self.menu => Panel::Menu,
            None => Panel::None,
        }
    }

    /// The width text is laid out at: the screen's, or narrower in landscape
    /// while the menu (or a side sheet) takes the right of the screen.
    fn text_width(&self) -> u32 {
        let (w, _) = self.screen_size();
        let side = match self.reader_panel() {
            Panel::Menu | Panel::Letters if self.landscape() => RAIL_W as u32,
            Panel::Sheet if self.landscape() => SHEET_W as u32,
            _ => 0,
        };
        w.saturating_sub(side)
    }

    /// True when the text is laid out at the full screen width (no side panel),
    /// so its page counts are the book's counts.
    fn full_width(&self) -> bool {
        self.text_width() == self.screen_size().0
    }

    /// Lays the text out at the width the open panel leaves, keeping the page's
    /// first word. A no-op for a PDF and when the width is already right.
    fn fit_text_width(&mut self) {
        let want = self.text_width();
        if self.settings.width != want {
            self.settings.width = want;
            self.relayout_reader();
        }
    }

    /// The PDF page at the current zoom and pan, in the view.
    fn draw_pdf_page(&mut self, c: &mut Canvas) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let dest = r.geom.dest();
        let clip = r.geom.view();
        let w = (dest.2.round().max(1.0) as u32).min(PDF_RASTER_MAX_W);
        let idx = r.chapter_idx;
        let Some(img) = r.book.pdf_page_at(idx, w) else {
            return;
        };
        pdf_geom::draw(img, dest, clip, c);
    }

    // ----- Contents, places and the Back button -----

    /// The contents' length and the entry the place is in.
    fn toc_state(&mut self) -> TocState {
        let Some(r) = self.reader.as_mut() else {
            return TocState {
                len: 0,
                current: None,
            };
        };
        let len = r.book.toc().len();
        let current = {
            let block = if r.book.format == Format::Pdf {
                0
            } else {
                let start = r.starts[r.page.min(r.starts.len() - 1)];
                start.0 as usize
            };
            r.book.toc_index(r.chapter_idx, &r.chapter, block)
        };
        TocState { len, current }
    }

    /// The entry the place is in, for the Contents sheet's mark.
    pub(super) fn toc_state_current(&mut self) -> Option<usize> {
        self.toc_state().current
    }

    /// The titles of the contents, for the Contents sheet.
    pub(super) fn toc_titles(&mut self) -> Vec<String> {
        let Some(r) = self.reader.as_mut() else {
            return Vec::new();
        };
        r.book.toc().iter().map(|e| e.title.clone()).collect()
    }

    /// The place the reader is at, as a spot, with its page number as the
    /// label shows it (the whole book's page once it is counted). The number
    /// is fixed when the Back target is set.
    fn mark_here(&self) -> Option<Mark> {
        let r = self.reader.as_ref()?;
        let (known, _, _, page, _) = self.place_numbers();
        let number = known.map_or(page + 1, |(p, _)| p as usize);
        if r.book.format == Format::Pdf {
            return Some(((r.chapter_idx, (0, 0)), number));
        }
        let page = r.page.min(r.starts.len() - 1);
        Some(((r.chapter_idx, r.starts[page]), number))
    }

    /// The spot a contents entry starts at. `None` for an entry that cannot be read.
    fn toc_spot(&mut self, i: usize) -> Option<Spot> {
        let r = self.reader.as_mut()?;
        let e: TocEntry = r.book.toc().get(i)?.clone();
        if r.book.format == Format::Pdf {
            return Some((e.spine, (0, 0)));
        }
        let block = if e.spine == r.chapter_idx {
            Book::toc_block(&r.chapter, &e)
        } else {
            let ch = r.book.chapter(e.spine).ok()?;
            Book::toc_block(&ch, &e)
        };
        Some((e.spine, (block as u32, 0)))
    }

    /// Moves to `spot` without a Back record: loads its chapter, or shows its
    /// page. `false` when the spot is not in the book.
    fn go_spot(&mut self, spot: Spot) -> bool {
        let (fonts, settings) = (&mut self.fonts, &self.settings);
        let Some(r) = self.reader.as_mut() else {
            return false;
        };
        if r.book.format == Format::Pdf {
            if spot.0 >= r.book.spine_len() {
                return false;
            }
            enter_pdf_page(r, spot.0, false);
            return true;
        }
        if spot.0 != r.chapter_idx && !load_chapter(fonts, settings, r, spot.0) {
            return false;
        }
        r.page = page_index_for(&r.starts, spot.1);
        true
    }

    /// A jump from the place now to `spot` (a contents entry, a chapter step,
    /// the slider): the Back button is set to return here.
    fn jump_to(&mut self, spot: Spot) {
        let Some(from) = self.mark_here() else {
            return;
        };
        if self.go_spot(spot) {
            if let Some(to) = self.mark_here() {
                if let Some(r) = self.reader.as_mut() {
                    r.back.jump(from, to);
                }
            }
            self.save_position();
        }
        self.present();
    }

    /// The Back button's label, "Back to page 12" (the book's page), while there is a place to go back to.
    fn back_label(&self) -> Option<String> {
        let r = self.reader.as_ref()?;
        r.back
            .target()
            .map(|(_, page)| format!("Back to page {page}"))
    }

    /// The Back button: back to the place the last jump started from.
    fn jump_back(&mut self) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if let Some((spot, _)) = r.back.take() {
            self.go_spot(spot);
            self.save_position();
        }
        self.present();
    }

    /// The Contents sheet: a contents entry (its index in `Book::toc`) goes there.
    pub(super) fn goto_chapter(&mut self, i: usize) {
        self.sheet = None;
        if let Some(spot) = self.toc_spot(i) {
            self.jump_to(spot);
        } else {
            self.present();
        }
    }

    /// The chapter before (or the start of this one): like a music player, the
    /// first press goes to the start of this chapter, the next to the one before.
    fn chapter_prev(&mut self) {
        let state = self.toc_state();
        let Some(here) = self.mark_here() else {
            return;
        };
        match state.current {
            None => {
                if let Some(spot) = self.toc_spot(0) {
                    self.jump_to(spot);
                }
            }
            Some(cur) => {
                let start = self.toc_spot(cur);
                let target = match start {
                    Some(s) if here.0 > s => Some(s),
                    _ if cur > 0 => self.toc_spot(cur - 1),
                    _ => start,
                };
                if let Some(spot) = target {
                    self.jump_to(spot);
                }
            }
        }
    }

    /// The next chapter of the contents.
    fn chapter_next(&mut self) {
        let state = self.toc_state();
        let next = state.current.map_or(0, |c| c + 1);
        if next < state.len {
            if let Some(spot) = self.toc_spot(next) {
                self.jump_to(spot);
            }
        }
    }

    /// The progress slider: a press at `x` in `rect` goes to that part of the book.
    fn slide(&mut self, rect: folio_hal::Rect, x: i32) {
        let fraction = if rect.w == 0 {
            0.0
        } else {
            (x - rect.x) as f32 / rect.w as f32
        };
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        if r.book.format == Format::Pdf {
            let n = r.book.spine_len() as u64;
            let page = place::slider_index(fraction, n.max(1)) as usize;
            self.jump_to((page, (0, 0)));
            return;
        }
        let counts = r.counts.as_ref();
        let chapters = r.book.spine_len();
        match place::slider_target(fraction, counts, chapters) {
            Some(SliderTarget::Page { chapter, page }) => {
                self.slide_to_page(chapter, Some(page), 0.0)
            }
            Some(SliderTarget::Share { chapter, share }) => {
                self.slide_to_page(chapter, None, share)
            }
            None => self.present(),
        }
    }

    /// The slider's text target: the chapter, then its page (or the share of its pages).
    fn slide_to_page(&mut self, chapter: usize, page: Option<usize>, share: f32) {
        let Some(from) = self.mark_here() else {
            return;
        };
        let loaded = {
            let (fonts, settings) = (&mut self.fonts, &self.settings);
            match self.reader.as_mut() {
                Some(r) if chapter != r.chapter_idx => load_chapter(fonts, settings, r, chapter),
                Some(_) => true,
                None => false,
            }
        };
        if !loaded {
            self.present();
            return;
        }
        if let Some(r) = self.reader.as_mut() {
            let n = r.starts.len().max(1);
            r.page = match page {
                Some(p) => p.min(n - 1),
                None => ((share.clamp(0.0, 1.0) * n as f32).floor() as usize).min(n - 1),
            };
        }
        if let Some(to) = self.mark_here() {
            if let Some(r) = self.reader.as_mut() {
                r.back.jump(from, to);
            }
        }
        self.save_position();
        self.present();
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
                // The first book ever opened shows the tip (`[ui] tip_seen`).
                self.tip = !self.config.ui.tip_seen;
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
        let landscape = self.landscape();
        let counts = (book.format == Format::Epub).then(|| {
            let key = count_key(&self.settings, &book, &self.config.reader, landscape);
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
        let mut r = ReaderState {
            rel: rel.to_string(),
            book,
            chapter_idx: idx,
            chapter,
            starts,
            page,
            geom: PdfGeom::new(),
            map_big: false,
            back: JumpBack::default(),
            counts,
        };
        if r.book.format == Format::Pdf {
            enter_pdf_page(&mut r, idx, false);
        }
        Ok(r)
    }

    pub(super) fn save_position(&mut self) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        if !self.writes_allowed() {
            return;
        }
        let (block, ch) = r.starts[r.page.min(r.starts.len() - 1)];
        let pos = Position {
            spine: r.chapter_idx as u32,
            block,
            char: ch,
            byte: r.chapter.byte_of(block as usize).unwrap_or(0) as u64,
        };
        let rel = r.rel.clone();
        self.lib.set_position(&rel, pos);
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

    /// A whole page forward (`true`) or back: the menu's arrows, and a tap past
    /// the edge of a zoomed PDF. A PDF keeps its zoom; the pan goes to the
    /// top-left, or to the bottom-right going back. The last page ends the book.
    fn page_turn(&mut self, forward: bool) {
        let menu = self.menu;
        let outcome = {
            let (fonts, settings) = (&mut self.fonts, &self.settings);
            let Some(r) = self.reader.as_mut() else {
                return;
            };
            if r.book.format == Format::Pdf {
                if forward {
                    if r.chapter_idx + 1 < r.book.spine_len() {
                        enter_pdf_page(r, r.chapter_idx + 1, false);
                        PageTurn::Moved
                    } else {
                        PageTurn::Finished
                    }
                } else if r.chapter_idx > 0 {
                    enter_pdf_page(r, r.chapter_idx - 1, true);
                    PageTurn::Moved
                } else {
                    PageTurn::None
                }
            } else if forward {
                if r.page + 1 < r.starts.len() {
                    r.page += 1;
                    PageTurn::Moved
                } else if r.chapter_idx + 1 < r.book.spine_len() {
                    let next = r.chapter_idx + 1;
                    if load_chapter(fonts, settings, r, next) {
                        r.page = 0;
                        PageTurn::Moved
                    } else {
                        PageTurn::None
                    }
                } else {
                    PageTurn::Finished
                }
            } else if r.page > 0 {
                r.page -= 1;
                PageTurn::Moved
            } else if r.chapter_idx > 0 {
                let prev = r.chapter_idx - 1;
                if load_chapter(fonts, settings, r, prev) {
                    r.page = r.starts.len() - 1;
                    PageTurn::Moved
                } else {
                    PageTurn::None
                }
            } else {
                PageTurn::None
            }
        };
        match outcome {
            PageTurn::Moved => {
                if let Some(r) = self.reader.as_mut() {
                    r.back.page_turn(menu);
                }
                self.save_position();
                self.present_turn();
            }
            PageTurn::Finished => self.finish_book(),
            PageTurn::None => {}
        }
    }

    /// The last page: the book is finished, and The End is shown.
    fn finish_book(&mut self) {
        let Some(rel) = self.reader.as_ref().map(|r| r.rel.clone()) else {
            return;
        };
        self.lib.mark_finished(&rel);
        self.screen = Screen::EndOfBook;
        self.menu = false;
        self.save_position();
        self.present_full();
    }

    /// A tap on the page, forward or back: a zoomed PDF first pans to its next
    /// part (as the prototype's `step`), and only then turns the page.
    fn tap_page(&mut self, forward: bool) {
        if let Some(r) = self.reader.as_mut() {
            if r.book.format == Format::Pdf {
                r.map_big = false;
                if r.geom.step(forward) {
                    self.present();
                    return;
                }
            }
        }
        self.page_turn(forward);
    }

    /// Lays one more EPUB chapter out to count its pages (spec: Reader footer).
    /// One chapter per tick keeps input responsive. When the whole book is
    /// counted, the counts are cached in `library.json`. Not while a side panel
    /// narrows the lines: those counts are not the book's.
    pub(super) fn count_next_chapter(&mut self) {
        if !matches!(self.screen, Screen::Reader | Screen::EndOfBook) || !self.full_width() {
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
        self.tap_page(x * 100 >= width * READ_LEFT_PCT);
    }

    /// A swipe on a bare page. On a PDF with room to pan, the page follows the
    /// finger; a flick with no sideways room turns the page. Text turns on a flick.
    /// A swipe that starts on the corner map moves the view to that point.
    pub fn on_read_swipe(&mut self, x: i32, y: i32, dx: i32, dy: i32) {
        if !self.reader_free() {
            return;
        }
        let flick = is_flick(dx, dy);
        if !self.is_pdf() {
            if flick {
                self.page_turn(dx < 0);
            }
            return;
        }
        if let Some(hot) = self.scene.at(x, y).cloned() {
            if hot.action == Action::Map && hot.enabled {
                self.map_to_point(hot.rect, x, y);
                return;
            }
        }
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let (mx, my) = r.geom.lim();
        if mx > 0.0 || my > 0.0 {
            r.geom.pan_by(dx as f32, dy as f32);
            r.map_big = true;
            let (mx_after, _) = r.geom.lim();
            if flick && mx_after <= 0.0 {
                self.tap_page(dx < 0);
            } else {
                self.present();
            }
        } else if flick {
            self.tap_page(dx < 0);
        }
    }

    /// A tap or drag on the corner or menu map at (x, y): the view moves to that
    /// point of the page.
    fn map_to_point(&mut self, rect: folio_hal::Rect, x: i32, y: i32) {
        let fx = (x - rect.x) as f32 / rect.w.max(1) as f32;
        let fy = (y - rect.y) as f32 / rect.h.max(1) as f32;
        if let Some(r) = self.reader.as_mut() {
            r.geom.map_to(fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0));
            r.map_big = true;
        }
        self.present();
    }

    /// A pinch on the page. A PDF shows its zoom ("1.75×") and applies it at
    /// the end, about the fingers. Text shows its size step ("Aa 4 / 8") and
    /// applies it at the end. `ratio` is the finger distance over its start.
    pub fn on_read_pinch(&mut self, ratio: f32, cx: i32, cy: i32, end: bool) {
        if !self.reader_free() {
            return;
        }
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            1.0
        };
        if self.is_pdf() {
            let permille = (ratio * 1000.0).round().min(u32::MAX as f32) as u32;
            let Some(r) = self.reader.as_mut() else {
                return;
            };
            if end {
                r.geom.pinch(permille, cx as f32, cy as f32);
                r.map_big = r.geom.zoomed();
                self.bubble = None;
                self.present();
                return;
            }
            let text = format!("{:.2}×", r.geom.pinch_zoom(permille));
            self.pinch_bubble(text);
            return;
        }
        let step = (self.font_step as i64 + (ratio.ln() / 1.22f32.ln()).round() as i64)
            .clamp(0, FONT_STEPS.len() as i64 - 1) as usize;
        if end {
            // A step that does not change (the ends, or a pinch that rounds to
            // the same size) still has to redraw, or the bubble stays on the panel.
            let shown = self.bubble.take().is_some();
            if step != self.font_step {
                self.resize_text(step);
            } else if shown {
                self.present();
            }
            return;
        }
        self.pinch_bubble(format!("Aa {} / {}", step + 1, FONT_STEPS.len()));
    }

    /// Shows the pinch bubble, redrawn only when its text changes.
    fn pinch_bubble(&mut self, text: String) {
        if self.bubble.as_deref() != Some(text.as_str()) {
            self.bubble = Some(text);
            self.present();
        }
    }

    /// An action of the reader's own hot areas: page turns, the menu's buttons,
    /// the slider, the map, the Back button, the sheets, and the tip.
    pub fn on_read_action(&mut self, a: Action, rect: folio_hal::Rect, x: i32, y: i32) {
        match a {
            Action::ChapterPrev => self.chapter_prev(),
            Action::ChapterNext => self.chapter_next(),
            Action::ReadPrev => self.page_turn(false),
            Action::ReadNext => self.page_turn(true),
            Action::Smaller => self.reader_smaller(),
            Action::Bigger => self.reader_larger(),
            Action::Fit => self.pdf_fit(),
            Action::Letters => self.open_sheet(Sheet::Letters),
            Action::Toc => {
                let land = self.landscape();
                let state = self.toc_state();
                let page = state.current.map_or(0, |c| c / rows_per_page(land).max(1));
                self.open_sheet(Sheet::Toc { page });
            }
            Action::TipOff => self.tip_off(),
            Action::Slide => self.slide(rect, x),
            Action::JumpBack => self.jump_back(),
            Action::Map => self.map_to_point(rect, x, y),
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
            self.pdf_zoom(false);
        } else {
            self.resize_text(self.font_step.saturating_sub(1));
        }
    }

    /// Aa+: the next larger font step, or the next larger PDF zoom.
    fn reader_larger(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom(true);
        } else {
            self.resize_text((self.font_step + 1).min(FONT_STEPS.len() - 1));
        }
    }

    /// The open book's page (chapter index) and the PDF pan down it, for
    /// checks and the screenshots. `None` when no book is open.
    pub fn reader_page_and_pan(&self) -> Option<(usize, f32)> {
        self.reader.as_ref().map(|r| (r.chapter_idx, r.geom.py))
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
        self.relayout_reader();
        let full = self.full_width();
        let key = self.reader.as_ref().map(|r| {
            count_key(
                &self.settings,
                &r.book,
                &self.config.reader,
                self.landscape(),
            )
        });
        if let (Some(r), Some(key)) = (self.reader.as_mut(), key) {
            if r.counts.is_some() {
                let mut counts = Counts::new(key);
                if full {
                    counts.set(r.chapter_idx, r.starts.len() as u32);
                }
                r.counts = Some(counts);
                if let Some(entry) = self.lib.books.get_mut(&r.rel) {
                    entry.pages = None;
                }
            }
        }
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

    /// The text is laid out again with the current settings and width, from the
    /// page's first word (see the module docs). A PDF has nothing to lay out.
    pub(super) fn relayout_reader(&mut self) {
        let (fonts, settings) = (&mut self.fonts, &self.settings);
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.book.format == Format::Pdf {
            return;
        }
        let old = r.starts[r.page.min(r.starts.len() - 1)];
        let all = page_starts(fonts, settings, &r.chapter, &mut r.book.images());
        let head = page_index_for(&all, old);
        let mut starts: Vec<Pos> = all[..head].to_vec();
        starts.extend(starts_from(
            fonts,
            settings,
            &r.chapter,
            old,
            &mut r.book.images(),
        ));
        r.starts = starts;
        r.page = head;
    }

    /// Zooms a PDF one step in or out, about the middle of the view.
    fn pdf_zoom(&mut self, up: bool) {
        if let Some(r) = self.reader.as_mut() {
            r.geom.zoom_step(up);
            r.map_big = r.geom.zoomed();
        }
        self.present();
    }

    /// Fit: the page's whole width (or the whole page), as the prototype's Full page.
    fn pdf_fit(&mut self) {
        if let Some(r) = self.reader.as_mut() {
            if r.book.format == Format::Pdf {
                r.geom.fit();
                r.map_big = r.geom.zoomed();
            }
        }
        self.present();
    }
}

/// The result of a whole-page turn.
enum PageTurn {
    Moved,
    Finished,
    None,
}

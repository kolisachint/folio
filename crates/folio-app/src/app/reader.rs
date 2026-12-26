//! The reader: opening and loading a book, saved positions, page turns, the
//! text size and spacing, the PDF view (zoom, pan, the page map), the progress
//! slider, the Back button, the contents list, page counting, and the reader's
//! taps, swipes, pinches and drawing.
//!
//! A text chapter has one layout: where each page starts at the full screen
//! width with the current typography ([`ReaderState::starts`]). It is always
//! complete and contiguous. The reading place is an anchor word
//! ([`ReaderState::anchor`]), and the page shown is the one that holds it. Only
//! navigation moves the anchor (a page turn, a jump, the slider, a chapter).
//! A change of size, face, spacing or rotation lays the chapter out again
//! around the same word, so ten changes and back show the same page.
//!
//! Landscape with the menu or a side sheet open draws the one page again,
//! narrower, from its first word, so no line runs under the panel. Nothing else
//! is narrowed: the page numbers, the slider and the page counts always use the
//! full width.
//!
//! A PDF place is a page, which is the "chapter" here, with the view kept in
//! [`PdfGeom`]. Places that are remembered (the Back button, the contents) are
//! [`Spot`]s: they do not depend on the layout, so they still mean the same
//! words after a size change.

use super::*;

use std::collections::HashMap;

use folio_doc::Chapter;
use folio_layout::layout::{
    measure_cached, page_index_for, page_starts, paginate_cached, render_clipped, ImageSource,
    Page, PageCache,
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

/// The portrait menu moves the text down this far, from the top margin to
/// just under the top bar (`.pan` at y 66).
const MENU_TEXT_DY: i32 = 60;

/// Time slice for page counting per tick. A chapter layout is resumed
/// across ticks, so input waits at most about this long for counting.
pub(super) const COUNT_BUDGET: Duration = Duration::from_millis(30);

/// The next page is laid out ahead only this long after the last input: it may
/// decode a picture, which must not sit between two quick taps.
pub(super) const READY_REST: Duration = Duration::from_millis(400);

/// Work the reader does, counted on each thread so that a test can pin what a
/// step costs. Reading them costs nothing the screen can see.
pub(super) mod work {
    use std::cell::Cell;

    thread_local! {
        /// Pages laid out by the reader. A whole chapter counts all its pages.
        pub static PAGES: Cell<usize> = const { Cell::new(0) };
        /// Chapters read from the book only to find a contents entry's place.
        pub static CHAPTERS: Cell<usize> = const { Cell::new(0) };
    }
}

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
    /// Text: where each page of the chapter starts, at the full screen width
    /// with the current typography. Never narrowed, never partial.
    pub(super) starts: Vec<Pos>,
    /// Text: the reading place, a word of the chapter. Saved as the position.
    pub(super) anchor: Pos,
    /// Text: the page of `starts` that holds `anchor`.
    pub(super) page: usize,
    /// PDF only: zoom, pan and where the page sits on the screen.
    pub(super) geom: PdfGeom,
    /// PDF only: the corner map is drawn big (after a pan, a pinch, a zoom or a tap on it).
    pub(super) map_big: bool,
    /// Where the Back button returns to.
    pub(super) back: JumpBack<Mark>,
    /// EPUB only: pages per chapter, counted one chapter per tick. See `pagecount`.
    pub(super) counts: Option<Counts>,
    /// Text: the block lines of the chapter for the page draw at the full width.
    /// Cleared with the chapter; a long paragraph is laid out once, not per draw.
    pub(super) cache: PageCache,
    /// Text: the same for the narrow page beside an open landscape panel.
    pub(super) narrow_cache: PageCache,
    /// PDF: idle-tick prefetch of the next page, as (page, stage). Stages
    /// warm the trim boxes of target-1/target/target+1 one per tick, then
    /// rasterise the target as the forward turn would show it. At most
    /// one page ahead, only while awake and idle (see `prefetch_pdf_next`).
    pub(super) prefetch: Option<(usize, usize)>,
    /// EPUB page counting in progress, resumed across ticks in bounded
    /// slices so a tap never waits for a whole chapter layout.
    pub(super) counting: Option<Counting>,
    /// Text: the page starts of the chapters laid out under the current
    /// layout, so a turn into one of them lays nothing out. An empty list is a
    /// chapter that cannot be read.
    pub(super) kept: HashMap<usize, Vec<Pos>>,
    /// The next chapter, parsed, once it has been laid out ahead.
    pub(super) parsed: Option<(usize, Chapter)>,
    /// The page a forward turn would show, laid out on an idle tick.
    pub(super) ready: Option<Ready>,
    /// Block lines for `ready`, and the chapter they are of.
    ready_cache: (usize, PageCache),
}

/// A page laid out ahead at the full width.
pub(super) struct Ready {
    pub(super) chapter: usize,
    pub(super) start: Pos,
    settings: Settings,
    page: Page,
}

/// One chapter being counted page by page (see `count_next_chapter`).
pub(super) struct Counting {
    chapter: usize,
    /// The chapter being laid out.
    text: Chapter,
    /// Where each page found so far starts; the last is the next to lay out.
    starts: Vec<Pos>,
    /// Line memo across the pages of this count, as `page_starts` keeps.
    cache: PageCache,
}

impl ReaderState {
    /// The chapter to lay out next for its page starts: the one after this,
    /// then the one before, then the first not counted. EPUB only.
    fn counting_target(&self) -> Option<usize> {
        let counts = self.counts.as_ref()?;
        let after = Some(self.chapter_idx + 1).filter(|&i| i < self.book.spine_len());
        let before = self.chapter_idx.checked_sub(1);
        [after, before]
            .into_iter()
            .flatten()
            .find(|i| !self.kept.contains_key(i))
            .or_else(|| counts.next_unknown())
    }

    /// The first word of the page shown.
    fn page_start(&self) -> Pos {
        self.starts[self.page.min(self.starts.len() - 1)]
    }

    /// Puts the reading place at the word `at` and shows the page that holds it.
    fn seat(&mut self, at: Pos) {
        self.anchor = at;
        self.page = page_index_for(&self.starts, at);
    }

    /// Shows page `i` of the chapter: the reading place becomes its first word.
    fn show_page(&mut self, i: usize) {
        self.page = i.min(self.starts.len() - 1);
        self.anchor = self.starts[self.page];
    }
}

/// The contents of the open book, as the Contents sheet needs them.
struct TocState {
    /// Number of entries (the book has a list when there is more than one).
    len: usize,
    /// The entry the place is in, if it is past the first one.
    current: Option<usize>,
}

/// What the reading menu shows of the contents. Read only while the menu is
/// open, so a closed reader never reads another chapter for it.
struct MenuContents {
    /// The book has a list to open (more than one entry).
    many: bool,
    chapter_prev: bool,
    chapter_next: bool,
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

/// Stores finished counts in the library and saves it, when every chapter
/// has been counted (the tail of the old one-chapter-per-tick counting).
fn finish_counts<D: Display, P: Power, W: Wifi, U: Usb>(
    app: &mut App<D, P, W, U>,
    done: Option<pagecount::Cached>,
    rel: &str,
) {
    if let Some(cached) = done {
        app.lib.books.entry(rel.to_string()).or_default().pages = Some(cached);
        app.save_library();
    }
}

/// Lays out a chapter's pages at `settings`: where each page starts. Always at
/// least one page, as `page_starts` begins at the chapter's first word.
fn layout_chapter(
    fonts: &mut Fonts,
    settings: &Settings,
    ch: &Chapter,
    images: &mut dyn ImageSource,
) -> Vec<Pos> {
    let starts = page_starts(fonts, settings, ch, images);
    work::PAGES.with(|c| c.set(c.get() + starts.len()));
    starts
}

/// The settings for the page beside an open panel: the same type at a
/// narrower width, with ragged right edges, as the lines are short.
fn narrow_settings(s: &Settings, width: u32) -> Settings {
    Settings {
        width,
        justify: false,
        ..s.clone()
    }
}

/// Loads chapter `idx` into `r`, laid out at `settings`, and puts the reading
/// place at its first word. Returns false if the chapter cannot be read.
fn load_chapter(fonts: &mut Fonts, settings: &Settings, r: &mut ReaderState, idx: usize) -> bool {
    let ch = match r.parsed.take() {
        Some((i, ch)) if i == idx => ch,
        other => {
            let Ok(ch) = r.book.chapter(idx) else {
                r.parsed = other;
                return false;
            };
            // Kept only while it is still the next chapter.
            r.parsed = other.filter(|(i, _)| *i == idx + 1);
            ch
        }
    };
    r.starts = match r.kept.get(&idx).filter(|s| !s.is_empty()) {
        Some(starts) => starts.clone(),
        None => {
            let starts = layout_chapter(fonts, settings, &ch, &mut r.book.images());
            r.kept.insert(idx, starts.clone());
            starts
        }
    };
    r.chapter = ch;
    r.chapter_idx = idx;
    r.cache.clear();
    r.narrow_cache.clear();
    r.seat((0, 0));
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

/// The block where the next contents entry of this chapter's file starts,
/// after `from`. `None` when no later entry is in the same file, so the
/// minutes left run to the end of the file.
fn next_entry_block(r: &mut ReaderState, from: Pos) -> Option<usize> {
    let idx = r.chapter_idx;
    let here = from.0 as usize;
    let chapter = &r.chapter;
    r.book
        .toc()
        .iter()
        .filter(|e| e.spine == idx)
        .map(|e| Book::toc_block(chapter, e))
        .filter(|&block| block > here)
        .min()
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
        let back = self.back_label();
        let pdf = self.is_pdf();
        // The menu's panel is hidden under the letters sheet, as in the prototype.
        let menu_up = self.menu && !matches!(self.sheet, Some(Sheet::Letters));
        let contents = menu_up.then(|| self.menu_contents());
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let page = r.chapter_idx;
        let page_prev_ok = if pdf {
            page > 0
        } else {
            r.page > 0 || r.chapter_idx > 0
        };
        // Borrowed, not cloned: the draws below only read it, alongside
        // `self.fonts` (a disjoint field), so no copy is needed per draw.
        let thumb = if pdf { r.book.pdf_thumb(page) } else { None };
        let view_rect = r.geom.map_view();
        let zoomed_pan = pdf && r.geom.zoomed() && {
            let (mx, my) = r.geom.lim();
            mx > 0.0 || my > 0.0
        };
        if let Some(contents) = contents {
            let map = thumb.as_ref().map(|page| MapView {
                page,
                view: view_rect,
            });
            let view = ReadMenuView {
                status: &status,
                place: &place,
                fraction,
                many: contents.many,
                chapter_prev: contents.chapter_prev,
                chapter_next: contents.chapter_next,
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
    /// the page's chapter, up to the next contents entry of the same file. The
    /// minutes are `None` for a PDF and for a page with no words, so the footer
    /// never says "0 min".
    pub(super) fn progress(&mut self) -> (f32, Option<u32>) {
        if self.reader.is_none() {
            return (0.0, None);
        }
        let (known, chapter, chapters, page, pages) = self.place_numbers();
        // The same numbers as the label, so the bar and the label agree.
        let fraction = pagecount::fraction(known, chapter, chapters, page, pages);
        let Some(r) = self.reader.as_mut() else {
            return (fraction, None);
        };
        if r.book.format == Format::Pdf {
            return (fraction, None);
        }
        let start = r.page_start();
        let until = next_entry_block(r, start);
        let words = Book::words_after(&r.chapter, start.0 as usize, start.1 as usize, until);
        let minutes = (words > 0).then(|| place::minutes(u32::try_from(words).unwrap_or(u32::MAX)));
        (fraction, minutes)
    }

    /// Draws the text page: the page the reading place is on. In landscape with
    /// a panel open, the same first word is laid out once more, narrower. In
    /// portrait with the menu up, the page moves below the top bar, and whole
    /// lines only are drawn above the panel or sheet.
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
        let width = self.text_width();
        let narrow = (width != self.settings.width).then(|| narrow_settings(&self.settings, width));
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let start = r.page_start();
        let (settings, cache) = match narrow.as_ref() {
            Some(n) => (n, &mut r.narrow_cache),
            None => (&self.settings, &mut r.cache),
        };
        let at = Instant::now();
        let ready = r
            .ready
            .as_ref()
            .filter(|p| p.chapter == r.chapter_idx && p.start == start && p.settings == *settings);
        let laid;
        let page = match ready {
            Some(p) => &p.page,
            None => {
                laid = paginate_cached(
                    &mut self.fonts,
                    settings,
                    &r.chapter,
                    start,
                    &mut r.book.images(),
                    cache,
                );
                work::PAGES.with(|c| c.set(c.get() + 1));
                &laid
            }
        };
        if r.book.take_misjudged() {
            // Drawn otherwise than measured: no line may be lost between two
            // pages. Each picture can fail only once, so this ends.
            self.layout_changed();
            return self.draw_text_page(c);
        }
        render_clipped(&mut self.fonts, page, c, dy, max_y);
        self.perf_render_ms = at.elapsed().as_millis() as u64;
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

    /// The width the text is drawn at: the screen's, or narrower in landscape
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

    /// The PDF page at the current zoom and pan, in the view. Zoomed in,
    /// only the visible region is rasterised (`Book::pdf_view_at`): at
    /// zoom 3 that is a screenful instead of a 2400 px-wide page.
    fn draw_pdf_page(&mut self, c: &mut Canvas) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let dest = r.geom.dest();
        let clip = r.geom.view();
        let idx = r.chapter_idx;
        let at = Instant::now();
        let view = r.book.pdf_view_at(idx, dest, clip);
        let render_ms = at.elapsed().as_millis() as u64;
        let Some((img, place)) = view else {
            self.perf_render_ms = render_ms;
            return;
        };
        pdf_geom::draw(img, place, clip, c);
        self.perf_render_ms = render_ms;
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
                r.page_start().0 as usize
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

    /// What the reading menu shows of the contents: whether there is a list,
    /// and whether the previous and next chapter buttons are on. The
    /// previous-chapter button is off at the start of the list. In a text it is
    /// on inside the first entry, once the place is past its start.
    fn menu_contents(&mut self) -> MenuContents {
        let state = self.toc_state();
        let pdf = self.is_pdf();
        let chapter_prev = match state.current {
            Some(c) if c > 0 => true,
            Some(_) if !pdf => matches!(
                (self.mark_here(), self.toc_spot(0)),
                (Some((here, _)), Some(first)) if here > first
            ),
            _ => false,
        };
        MenuContents {
            many: state.len > 1,
            chapter_prev,
            chapter_next: state.current.map_or(0, |c| c + 1) < state.len,
        }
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
        Some(((r.chapter_idx, r.anchor), number))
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
            work::CHAPTERS.with(|c| c.set(c.get() + 1));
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
        r.seat(spot.1);
        true
    }

    /// A jump from the place now to `spot` (a contents entry, a chapter step,
    /// the slider): the Back button is set to return here.
    fn jump_to(&mut self, spot: Spot) {
        let Some(from) = self.mark_here() else {
            return;
        };
        let at = self.perf_begin();
        let kind = if self.is_pdf() {
            "jump pdf"
        } else {
            "jump text"
        };
        if self.go_spot(spot) {
            if let Some(to) = self.mark_here() {
                if let Some(r) = self.reader.as_mut() {
                    r.back.jump(from, to);
                }
            }
            self.defer_position();
        }
        self.present();
        self.perf_done(kind, at);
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
        let at = self.perf_begin();
        let kind = if self.is_pdf() {
            "jump pdf"
        } else {
            "jump text"
        };
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if let Some((spot, _)) = r.back.take() {
            self.go_spot(spot);
            self.defer_position();
        }
        self.present();
        self.perf_done(kind, at);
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
        let at = self.perf_begin();
        let kind = if self.is_pdf() {
            "jump pdf"
        } else {
            "jump text"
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
            self.perf_done(kind, at);
            return;
        }
        if let Some(r) = self.reader.as_mut() {
            let n = r.starts.len().max(1);
            let i = match page {
                Some(p) => p.min(n - 1),
                None => ((share.clamp(0.0, 1.0) * n as f32).floor() as usize).min(n - 1),
            };
            r.show_page(i);
        }
        if let Some(to) = self.mark_here() {
            if let Some(r) = self.reader.as_mut() {
                r.back.jump(from, to);
            }
        }
        self.defer_position();
        self.present();
        self.perf_done(kind, at);
    }

    // ----- Opening and leaving books -----

    /// Opens `rel` at its saved place, or from the start if it was finished.
    /// A finished book's mark is cleared only once the book has loaded.
    pub(super) fn open_book(&mut self, rel: &str) {
        // The previous book's perf summary goes to the log now.
        self.flush_perf();
        let mut canvas = self.new_canvas();
        views::screens::draw_message(&mut self.fonts, &mut canvas, "Opening…", "");
        self.push(&canvas, Kind::Full);
        let finished = self.lib.books.get(rel).is_some_and(|e| e.finished);
        match self.load_book(rel, finished) {
            Ok(r) => {
                if finished {
                    self.lib.restart(rel);
                }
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

    /// Reads `rel` at its saved place, or at its start when `from_start`.
    fn load_book(&mut self, rel: &str, from_start: bool) -> Result<ReaderState, String> {
        let mut book = Book::open(&self.paths.books, rel).map_err(|e| e.to_string())?;
        self.lib.record_open(rel);
        let Some(saved) = self.lib.books.get(rel).map(|e| e.pos) else {
            return Err("Book not in library".to_string());
        };
        let pos = if from_start {
            Position::default()
        } else {
            saved
        };
        let spine_len = book.spine_len().max(1);
        let idx = (pos.spine as usize).min(spine_len - 1);
        let chapter = book.chapter(idx).map_err(|e| e.to_string())?;
        let starts = layout_chapter(
            &mut self.fonts,
            &self.settings,
            &chapter,
            &mut book.images(),
        );
        let anchor = (pos.block, pos.char);
        let page = page_index_for(&starts, anchor);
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
        let kept = HashMap::from([(idx, starts.clone())]);
        let mut r = ReaderState {
            rel: rel.to_string(),
            book,
            chapter_idx: idx,
            chapter,
            starts,
            anchor,
            page,
            geom: PdfGeom::new(),
            map_big: false,
            back: JumpBack::default(),
            counts,
            cache: PageCache::new(),
            narrow_cache: PageCache::new(),
            prefetch: None,
            counting: None,
            kept,
            parsed: None,
            ready: None,
            ready_cache: (idx, PageCache::new()),
        };
        if r.book.format == Format::Pdf {
            enter_pdf_page(&mut r, idx, false);
        }
        Ok(r)
    }

    /// Applies the reading place to the in-memory library. False when no
    /// book is open or writes are not allowed (the Mac has the drive).
    fn apply_position(&mut self) -> bool {
        let Some(r) = self.reader.as_ref() else {
            return false;
        };
        if !self.writes_allowed() {
            return false;
        }
        let (block, ch) = r.anchor;
        let pos = Position {
            spine: r.chapter_idx as u32,
            block,
            char: ch,
            byte: r.chapter.byte_of(block as usize).unwrap_or(0) as u64,
        };
        let rel = r.rel.clone();
        self.lib.set_position(&rel, pos);
        true
    }

    /// Writes the library now (serialise, fsync, rename). True on success;
    /// a failure is logged and the position stays dirty for a later retry.
    fn write_library(&mut self) -> bool {
        if !self.writes_allowed() {
            return false;
        }
        let at = Instant::now();
        match self.lib.save(&self.paths.library) {
            Ok(()) => {
                self.perf_save_ms = at.elapsed().as_millis() as u64;
                self.pos_dirty = false;
                self.pos_dirty_at = None;
                true
            }
            Err(e) => {
                log_line(&self.paths.log, &format!("save library: {e}"));
                // Stay dirty, but retry at a bounded rate: the next
                // tick flush is a full flush interval away, not next tick.
                if self.pos_dirty {
                    self.pos_dirty_at = Some(Instant::now());
                }
                false
            }
        }
    }

    /// Saves the reading position to `library.json` now. For the once-per-
    /// book moments (open, finish, sleep, exit); page turns use
    /// [`Self::defer_position`] so the flash write never delays the page.
    pub(super) fn save_position(&mut self) {
        if self.apply_position() {
            self.write_library();
        }
    }

    /// Applies the reading position in memory and marks it for a deferred
    /// write. The write is flushed by the next tick once
    /// `POSITION_FLUSH_AFTER` has passed, and at once on soft sleep, exit,
    /// book close and USB export (see `flush_position`), so a place is
    /// never more than a few seconds from disk.
    pub(super) fn defer_position(&mut self) {
        if self.apply_position() {
            // The flush deadline counts from the FIRST unsaved turn, so
            // continuous fast turning still saves within the interval:
            // later turns update the place in memory, not the deadline.
            if !self.pos_dirty {
                self.pos_dirty_at = Some(Instant::now());
            }
            self.pos_dirty = true;
        }
    }

    /// Writes a deferred position now, if any. No-op while the Mac has the
    /// drive (`writes_allowed`); the in-memory place is kept and written on
    /// the next allowed flush.
    pub(super) fn flush_position(&mut self) {
        if self.pos_dirty {
            self.write_library();
        }
    }

    /// A deferred position at least `POSITION_FLUSH_AFTER` old is flushed.
    /// Called from `on_tick` while awake, so the write lands between page
    /// turns instead of delaying one.
    pub(super) fn flush_position_if_due(&mut self) {
        let due = self.pos_dirty
            && self
                .pos_dirty_at
                .is_some_and(|at| at.elapsed() >= POSITION_FLUSH_AFTER);
        if due {
            self.flush_position();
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

    /// A whole page forward (`true`) or back. A PDF keeps its zoom, and its pan
    /// goes to the top-left, or, going back with `tail` set, to the bottom-right.
    /// The menu's arrows do not set `tail` (as the prototype's `page(d)`); a tap
    /// or flick on the page does (its `step`). The last page ends the book.
    fn page_turn(&mut self, forward: bool, tail: bool) {
        let at = self.perf_begin();
        let kind = if self.is_pdf() {
            "turn pdf"
        } else {
            "turn text"
        };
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
                    enter_pdf_page(r, r.chapter_idx - 1, tail);
                    PageTurn::Moved
                } else {
                    PageTurn::None
                }
            } else if forward {
                if r.page + 1 < r.starts.len() {
                    r.show_page(r.page + 1);
                    PageTurn::Moved
                } else if r.chapter_idx + 1 < r.book.spine_len() {
                    let next = r.chapter_idx + 1;
                    if load_chapter(fonts, settings, r, next) {
                        PageTurn::Moved
                    } else {
                        PageTurn::None
                    }
                } else {
                    PageTurn::Finished
                }
            } else if r.page > 0 {
                r.show_page(r.page - 1);
                PageTurn::Moved
            } else if r.chapter_idx > 0 {
                let prev = r.chapter_idx - 1;
                if load_chapter(fonts, settings, r, prev) {
                    let last = r.starts.len() - 1;
                    r.show_page(last);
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
                // The page is shown first; the position is only applied in
                // memory here and written by a tick flush a few seconds
                // later, so the library serialise + fsync never delays it.
                self.present_turn();
                self.defer_position();
                self.perf_done(kind, at);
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
        self.flush_perf();
    }

    /// A tap on the page, forward or back: a zoomed PDF first pans to its next
    /// part (as the prototype's `step`), and only then turns the page.
    fn tap_page(&mut self, forward: bool) {
        let at = self.perf_begin();
        if let Some(r) = self.reader.as_mut() {
            if r.book.format == Format::Pdf {
                r.map_big = false;
                if r.geom.step(forward) {
                    self.present();
                    self.perf_done("pan pdf", at);
                    return;
                }
            }
        }
        self.page_turn(forward, !forward);
    }

    /// Lays out EPUB chapters to count their pages (spec: Reader footer) and
    /// keep where they start (`counting_target` gives the order),
    /// resuming across ticks in slices of at most `COUNT_BUDGET`, so a tap
    /// never waits for a whole chapter layout. One chapter finishes per
    /// tick at most, as before. When the whole book is counted, the counts
    /// are cached in `library.json`; a chapter laid out again for its starts
    /// only never writes it. A layout change drops the count in
    /// progress (`restart_counts`), so pages laid out under the old
    /// settings are never recorded under the new key.
    pub(super) fn count_next_chapter(&mut self) {
        if !matches!(self.screen, Screen::Reader | Screen::EndOfBook) || self.finger_down {
            return;
        }
        // Start on the wanted chapter, unless it is already under way.
        // An unreadable chapter counts as one page, as before.
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let Some(idx) = r.counting_target() else {
            r.counting = None;
            return;
        };
        if r.counting.as_ref().is_none_or(|c| c.chapter != idx) {
            r.counting = None;
            // Laid out by hand already: only its count is missing.
            if let Some(pages) = r.kept.get(&idx).map(|s| s.len() as u32) {
                self.record_count(idx, pages);
                return;
            }
            match r.book.chapter(idx) {
                Ok(text) => {
                    r.counting = Some(Counting {
                        chapter: idx,
                        text,
                        starts: vec![(0, 0)],
                        cache: PageCache::new(),
                    });
                }
                Err(_) => {
                    r.kept.insert(idx, Vec::new());
                    let rel = r.rel.clone();
                    self.log(&format!(
                        "page count: chapter {idx} of {rel} cannot be read"
                    ));
                    self.record_count(idx, 1);
                    return;
                }
            }
        }
        // Take the count out so fonts, settings and the book's images can
        // be borrowed alongside it, lay pages out until the slice is
        // spent, then put it back unless the chapter finished.
        let mut counting = {
            let r = self.reader.as_mut().expect("reader checked");
            r.counting.take().expect("counting started above")
        };
        let deadline = Instant::now() + self.count_budget;
        let (fonts, settings) = (&mut self.fonts, &self.settings);
        loop {
            let r = self.reader.as_mut().expect("reader checked");
            let next = counting.starts.last().copied().unwrap_or((0, 0));
            let page = measure_cached(
                fonts,
                settings,
                &counting.text,
                next,
                &mut r.book.images(),
                &mut counting.cache,
            );
            work::PAGES.with(|c| c.set(c.get() + 1));
            if page.at_chapter_end || page.end <= page.start {
                break;
            }
            counting.starts.push(page.end);
            if Instant::now() >= deadline {
                let r = self.reader.as_mut().expect("reader checked");
                r.counting = Some(counting);
                return;
            }
        }
        let r = self.reader.as_mut().expect("reader checked");
        let idx = counting.chapter;
        let pages = counting.starts.len() as u32;
        if idx == r.chapter_idx + 1 {
            r.parsed = Some((idx, counting.text));
        }
        r.kept.insert(idx, counting.starts);
        self.record_count(idx, pages);
    }

    /// Records a chapter's page count, if it was not known.
    fn record_count(&mut self, idx: usize, pages: u32) {
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let Some(counts) = r.counts.as_mut() else {
            return;
        };
        if counts.chapter_len(idx).is_some() {
            return;
        }
        counts.set(idx, pages);
        let (done, rel) = (counts.to_cached(), r.rel.clone());
        finish_counts(self, done, &rel);
    }

    /// The page a forward turn would show, as (chapter, start), if it should
    /// be laid out and is not yet. Only for the full-width text page.
    fn ready_target(&self) -> Option<(usize, Pos)> {
        if !matches!(self.screen, Screen::Reader)
            || self.finger_down
            || self.text_width() != self.settings.width
        {
            return None;
        }
        let r = self.reader.as_ref()?;
        if r.book.format == Format::Pdf {
            return None;
        }
        let target = match r.starts.get(r.page + 1) {
            Some(&start) => (r.chapter_idx, start),
            None => {
                let next = r.chapter_idx + 1;
                (next, *r.kept.get(&next)?.first()?)
            }
        };
        let done = r
            .ready
            .as_ref()
            .is_some_and(|p| (p.chapter, p.start) == target && p.settings == self.settings);
        (!done).then_some(target)
    }

    /// Lays out the next page's text and picture once, on an idle tick.
    pub(super) fn ready_next_page(&mut self) {
        if self.last_input.elapsed() < self.ready_rest {
            return;
        }
        let Some((chapter, start)) = self.ready_target() else {
            return;
        };
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        r.ready = None;
        if chapter != r.chapter_idx && r.parsed.as_ref().is_none_or(|p| p.0 != chapter) {
            let Ok(text) = r.book.chapter(chapter) else {
                r.kept.insert(chapter, Vec::new());
                return;
            };
            r.parsed = Some((chapter, text));
        }
        let text = match r.parsed.as_ref() {
            Some((i, text)) if *i == chapter => text,
            _ => &r.chapter,
        };
        if r.ready_cache.0 != chapter {
            r.ready_cache = (chapter, PageCache::new());
        }
        let page = paginate_cached(
            &mut self.fonts,
            &self.settings,
            text,
            start,
            &mut r.book.images(),
            &mut r.ready_cache.1,
        );
        work::PAGES.with(|c| c.set(c.get() + 1));
        if r.book.take_misjudged() {
            // As in `draw_text_page`; the page is laid out on a later tick.
            self.layout_changed();
            return;
        }
        r.ready = Some(Ready {
            chapter,
            start,
            settings: self.settings.clone(),
            page,
        });
    }

    /// True while idle ticks on the reader still have text work to do, so
    /// the run loop waits less between them.
    pub fn text_work_pending(&self) -> bool {
        if self.sleeping
            || self.usb_exported
            || self.touch_down
            || self.finger_down
            || !matches!(self.screen, Screen::Reader)
        {
            return false;
        }
        self.reader
            .as_ref()
            .is_some_and(|r| r.counting_target().is_some())
            || self.ready_target().is_some()
    }

    /// One idle-tick slice of PDF prefetch: warm one trim box of the next
    /// page, or (last stage) rasterise it as a forward turn would show
    /// it. At most one page ahead, only while awake with no finger down;
    /// a touch between ticks always finds the prefetch paused, and the
    /// step in progress is a single bounded render. No-op for text books.
    pub(super) fn prefetch_pdf_next(&mut self) {
        if self.finger_down || !matches!(self.screen, Screen::Reader) {
            return;
        }
        let (land, panel) = (self.landscape(), self.reader_panel());
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.book.format != Format::Pdf {
            return;
        };
        let target = r.chapter_idx + 1;
        if target >= r.book.spine_len() {
            return;
        }
        // Done for this target: idle ticks do no more work (battery).
        if matches!(r.prefetch, Some((p, 4)) if p == target) {
            return;
        }
        let (page, stage) = match r.prefetch {
            Some((p, s)) if p == target => (p, s),
            _ => (target, 0),
        };
        // Trim boxes to warm, one per tick: previous, target, next.
        let mut warm = [None, None, None];
        let mut slots = 0;
        if target > 0 {
            warm[slots] = Some(target - 1);
            slots += 1;
        }
        warm[slots] = Some(target);
        slots += 1;
        if target + 1 < r.book.spine_len() {
            warm[slots] = Some(target + 1);
        }
        if stage < 3 {
            if let Some(p) = warm[stage] {
                r.book.pdf_warm_box(p);
            }
            r.prefetch = Some((page, stage + 1));
            return;
        }
        if stage == 3 {
            // Rasterise as the forward turn will draw it: same zoom and
            // screen, pan at the top-left. A hit if already cached.
            if let Some((w, h)) = r.book.pdf_page_ratio(target) {
                let mut g = r.geom.clone();
                g.set_page(w, h);
                g.set_screen(land, panel);
                g.sync();
                g.enter_page(false);
                let (dest, clip) = (g.dest(), g.view());
                // The guarded form: if the on-screen raster plus this one
                // would exceed the cache cap, the prefetch is skipped
                // rather than evicting what is being read. Either way the
                // stage is done until the page changes.
                r.book.pdf_prefetch_view(target, dest, clip);
            }
            r.prefetch = Some((page, 4));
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

    /// A swipe on a bare page. A drag that starts on a control, the bar, the
    /// panel or the rail never turns the page: on the slider it goes to where
    /// the drag ends, on the map it moves the view there, and on anything else
    /// it does nothing. On a PDF with room to pan, the page follows the finger;
    /// a flick with no sideways room turns the page. Text turns on a flick.
    pub fn on_read_swipe(&mut self, x: i32, y: i32, dx: i32, dy: i32) {
        if !self.reader_free() {
            return;
        }
        if let Some(hot) = self.scene.at(x, y).cloned() {
            if hot.enabled {
                match hot.action {
                    Action::Slide => self.slide(hot.rect, x + dx),
                    // A drag on the map moves the view to where the finger lifts.
                    Action::Map => {
                        self.map_to_point(self.map_picture().unwrap_or(hot.rect), x + dx, y + dy)
                    }
                    _ => {}
                }
            }
            return;
        }
        let flick = is_flick(dx, dy);
        if !self.is_pdf() {
            if flick {
                self.page_turn(dx < 0, dx >= 0);
            }
            return;
        }
        let at = self.perf_begin();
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
                self.perf_done("pan pdf", at);
            }
        } else if flick {
            self.tap_page(dx < 0);
        }
    }

    /// The picture of the map in the frame on screen: the last map area drawn,
    /// which sits inside the box around it (see `views::reader::draw_corner_map`).
    /// A touch on the box's padding maps against the picture, not the box.
    fn map_picture(&self) -> Option<folio_hal::Rect> {
        self.scene
            .hots
            .iter()
            .rev()
            .find(|h| h.action == Action::Map)
            .map(|h| h.rect)
    }

    /// A tap or drag on the map at (x, y). On the menu's map, or on a corner map
    /// that is already big, the view moves to that point of the page. On a small
    /// corner map a touch only makes it big (as the prototype's `map`). `rect` is
    /// the map's picture.
    fn map_to_point(&mut self, rect: folio_hal::Rect, x: i32, y: i32) {
        let at = self.perf_begin();
        let fx = (x - rect.x) as f32 / rect.w.max(1) as f32;
        let fy = (y - rect.y) as f32 / rect.h.max(1) as f32;
        let menu = self.menu;
        if let Some(r) = self.reader.as_mut() {
            if menu || r.map_big {
                r.geom.map_to(fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0));
            }
            r.map_big = true;
        }
        self.present();
        self.perf_done("pan pdf", at);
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
            let at = end.then(|| self.perf_begin());
            let Some(r) = self.reader.as_mut() else {
                return;
            };
            if end {
                r.geom.pinch(permille, cx as f32, cy as f32);
                r.map_big = r.geom.zoomed();
                self.bubble = None;
                self.present();
                if let Some(at) = at {
                    self.perf_done("pinch pdf", at);
                }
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
                let at = self.perf_begin();
                self.present();
                self.perf_done("pinch bubble", at);
            }
            return;
        }
        self.pinch_bubble(format!("Aa {} / {}", step + 1, FONT_STEPS.len()));
    }

    /// Shows the pinch bubble, redrawn only when its text changes.
    fn pinch_bubble(&mut self, text: String) {
        if self.bubble.as_deref() != Some(text.as_str()) {
            let at = self.perf_begin();
            self.bubble = Some(text);
            self.present();
            self.perf_done("pinch bubble", at);
        }
    }

    /// An action of the reader's own hot areas: page turns, the menu's buttons,
    /// the slider, the map, the Back button, the sheets, and the tip.
    pub fn on_read_action(&mut self, a: Action, rect: folio_hal::Rect, x: i32, y: i32) {
        match a {
            Action::ChapterPrev => self.chapter_prev(),
            Action::ChapterNext => self.chapter_next(),
            Action::ReadPrev => self.page_turn(false, false),
            Action::ReadNext => self.page_turn(true, false),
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
            Action::Map => self.map_to_point(self.map_picture().unwrap_or(rect), x, y),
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

    /// Changes the text size to `step`, keeping the reading place, and saves it.
    pub(super) fn resize_text(&mut self, step: usize) {
        if step == self.font_step {
            return;
        }
        let at = self.perf_begin();
        self.set_font_step(step);
        self.layout_changed();
        self.defer_position();
        self.present();
        self.perf_done("resize text", at);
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
        self.layout_changed();
        // A face change is rare and already writes config: land the place
        // on disk with it, so a reload always sees the same page.
        self.flush_position();
        self.present();
    }

    /// Letters sheet: line spacing, wide (true) or close.
    pub(super) fn set_roomy(&mut self, wide: bool) {
        self.config.reader.spacing = if wide { Spacing::Wide } else { Spacing::Close };
        self.settings.roomy = wide;
        self.save_typography();
        self.layout_changed();
        self.flush_position();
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

    /// Every change of the text's layout (size, face, spacing, rotation) goes
    /// through here: the chapter is laid out again at the full width from the
    /// same reading place, and the page counts start again under the new key.
    /// The caller saves and redraws.
    pub(super) fn layout_changed(&mut self) {
        self.relayout_reader();
        self.restart_counts();
    }

    /// Lays the open text chapter out again at the current settings, keeping
    /// the reading place. A PDF has nothing to lay out.
    fn relayout_reader(&mut self) {
        let (fonts, settings) = (&mut self.fonts, &self.settings);
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.book.format == Format::Pdf {
            return;
        }
        r.starts = layout_chapter(fonts, settings, &r.chapter, &mut r.book.images());
        r.kept = HashMap::from([(r.chapter_idx, r.starts.clone())]);
        r.parsed = None;
        r.ready = None;
        r.ready_cache.1.clear();
        let at = r.anchor;
        r.seat(at);
    }

    /// Starts the page counts of the open EPUB again under the current layout's
    /// key: the counts hold only the chapter on screen until the ticks count
    /// the rest, and the cached counts of the book are dropped. A count made
    /// before this call is never kept under the new key.
    fn restart_counts(&mut self) {
        let landscape = self.landscape();
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        if r.counts.is_none() {
            return;
        }
        let key = count_key(&self.settings, &r.book, &self.config.reader, landscape);
        let mut counts = Counts::new(key);
        counts.set(r.chapter_idx, r.starts.len() as u32);
        r.counts = Some(counts);
        // Pages counted under the old layout are dropped with the counts.
        r.counting = None;
        if let Some(entry) = self.lib.books.get_mut(&r.rel) {
            entry.pages = None;
        }
    }

    /// Zooms a PDF one step in or out, about the middle of the view.
    fn pdf_zoom(&mut self, up: bool) {
        let at = self.perf_begin();
        if let Some(r) = self.reader.as_mut() {
            r.geom.zoom_step(up);
            r.map_big = r.geom.zoomed();
        }
        self.present();
        self.perf_done("zoom pdf", at);
    }

    /// Fit: the page's whole width (or the whole page), as the prototype's Full page.
    fn pdf_fit(&mut self) {
        let at = self.perf_begin();
        if let Some(r) = self.reader.as_mut() {
            if r.book.format == Format::Pdf {
                r.geom.fit();
                r.map_big = r.geom.zoomed();
            }
        }
        self.present();
        self.perf_done("zoom pdf", at);
    }
}

/// The result of a whole-page turn.
enum PageTurn {
    Moved,
    Finished,
    None,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_narrow_page_is_ragged_and_keeps_the_rest_of_the_type() {
        let full = Settings {
            width: 800,
            ..Settings::default()
        };
        assert!(full.justify, "the full page is justified");
        let narrow = narrow_settings(&full, 536);
        assert_eq!(narrow.width, 536);
        assert!(!narrow.justify, "the narrow page is ragged right");
        assert_eq!(narrow.size_px, full.size_px);
        assert_eq!(narrow.margin_px, full.margin_px);
        assert_eq!(narrow.family, full.family);
        assert_eq!(narrow.roomy, full.roomy);
    }
}

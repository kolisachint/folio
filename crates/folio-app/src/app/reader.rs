//! The reader: opening and loading a book, saved positions, page turns, chapter, font and
//! zoom steps, the PDF view, page counting, the reader's taps, the end of a book, and the
//! drawing of the reader screen.

use super::*;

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

/// Strings and state the reader menu and footer need.
pub(super) struct ReaderInfo {
    /// The book title, for the menu's title strip.
    pub(super) title: String,
    /// The footer's left label: the current chapter's title, or the book title.
    pub(super) footer_left: String,
    /// "Size 4/8" or "Zoom 150%".
    pub(super) status: String,
    pub(super) pdf: bool,
    pub(super) zoom: usize,
    /// "Page 12 of 240 · 5%", for the menu's bottom panel.
    pub(super) panel: String,
    /// "12 / 240", or "Ch 3/12 · 2/18" until the EPUB counts are known, for the footer.
    pub(super) footer_right: String,
    pub(super) fraction: f32,
    pub(super) prev_on: bool,
    pub(super) next_on: bool,
    /// Aa- or Zoom- is available.
    pub(super) minus_on: bool,
    /// Aa+ or Zoom+ is available.
    pub(super) plus_on: bool,
}

pub(super) fn reader_info(r: &ReaderState, font_step: usize) -> ReaderInfo {
    let pdf = r.book.format == Format::Pdf;
    let txt = matches!(r.book.format, Format::Md | Format::Txt);
    let pages = r.starts.len().max(1);
    let page = r.page.min(pages - 1);
    let chapters = r.book.spine_len();
    // The book's page number, once every chapter of an EPUB is counted.
    let known = r
        .counts
        .as_ref()
        .and_then(|c| c.position(r.chapter_idx, page));
    let (fraction, place, footer_right) = if txt {
        let len = r.book.file_size().max(1);
        let byte = r.chapter.byte_of(r.starts[page].0 as usize).unwrap_or(0) as u64;
        let frac = (byte as f32 / len as f32).clamp(0.0, 1.0);
        (
            frac,
            format!("Page {} of {pages}", page + 1),
            format!("{} / {pages}", page + 1),
        )
    } else if pdf {
        let n = r.book.spine_len().max(1);
        let frac = (r.chapter_idx + 1) as f32 / n as f32;
        (
            frac,
            format!("Page {} of {n}", r.chapter_idx + 1),
            format!("{} / {n}", r.chapter_idx + 1),
        )
    } else {
        let n = chapters.max(1);
        (
            pagecount::fraction(known, r.chapter_idx, n, page, pages),
            pagecount::panel_text(known, r.chapter_idx, n, page, pages),
            pagecount::footer_text(known, r.chapter_idx, n, page, pages),
        )
    };
    let pct = (fraction * 100.0).round() as u32;
    let (prev_on, next_on) = if txt {
        (false, false)
    } else {
        (r.chapter_idx > 0, r.chapter_idx + 1 < chapters)
    };
    let status = if pdf {
        format!("Zoom {}%", pdf_view::ZOOMS[r.zoom])
    } else {
        format!("Size {}/{}", font_step + 1, FONT_STEPS.len())
    };
    // The footer names where you are: the chapter's TOC label, else its first
    // heading (EPUB); the last heading before the page (Markdown); the book
    // title when there is nothing better (TXT, PDF, or a chapter with no title).
    let footer_left = match r.book.format {
        Format::Pdf | Format::Txt => r.book.title.clone(),
        Format::Epub => r
            .book
            .chapter_title(r.chapter_idx)
            .or_else(|| r.chapter.first_heading())
            .unwrap_or_else(|| r.book.title.clone()),
        Format::Md => r
            .chapter
            .heading_at_or_before(r.starts[page].0 as usize)
            .unwrap_or_else(|| r.book.title.clone()),
    };
    ReaderInfo {
        title: r.book.title.clone(),
        footer_left,
        status,
        pdf,
        zoom: r.zoom,
        panel: format!("{place} · {pct}%"),
        footer_right,
        fraction,
        prev_on,
        next_on,
        minus_on: if pdf { r.zoom > 0 } else { font_step > 0 },
        plus_on: if pdf {
            r.zoom + 1 < pdf_view::ZOOMS.len()
        } else {
            font_step + 1 < FONT_STEPS.len()
        },
    }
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
    /// The reader: the page, then the menu or the footer over it.
    pub(super) fn draw_reader(&mut self, c: &mut Canvas, menu: bool) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        let info = reader_info(r, self.font_step);
        // The first page line that the menu's title strip does not cut.
        let mut text_top = 0;
        if r.book.format == Format::Pdf {
            self.draw_pdf_page(c);
        } else if let Some(r) = self.reader.as_mut() {
            let start = r.starts[r.page];
            let page = paginate_from(
                &mut self.fonts,
                &self.settings,
                &r.chapter,
                start,
                &mut r.book.images(),
            );
            render(&mut self.fonts, &page, c);
            // No line starts below the strip: the rest of the band is empty.
            text_top = first_line_top_below(&page, ui::MENU_BAR_BOTTOM).unwrap_or(c.height);
        }
        if menu {
            let m = ui::ReaderMenu {
                title: &info.title,
                status: &info.status,
                pdf: info.pdf,
                pad: info.pdf && info.zoom > 0,
                progress: &info.panel,
                fraction: info.fraction,
                prev_on: info.prev_on,
                next_on: info.next_on,
                minus_on: info.minus_on,
                plus_on: info.plus_on,
                text_top,
            };
            ui::draw_reader_menu(&mut self.fonts, c, &m);
        } else {
            draw_footer(
                &mut self.fonts,
                c,
                &self.settings,
                &info.footer_left,
                &info.footer_right,
                info.fraction,
            );
        }
    }

    /// The PDF page at the current zoom and pan, in the content area.
    fn draw_pdf_page(&mut self, c: &mut Canvas) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.geom().landscape();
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
        if !self.geom().landscape() {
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

    pub(super) fn reader_title(&self) -> String {
        self.reader
            .as_ref()
            .map(|r| self.book_metadata(&r.rel).title)
            .unwrap_or_default()
    }

    // ----- Opening and leaving books -----

    pub(super) fn open_book(&mut self, rel: &str) {
        let mut canvas = self.new_canvas();
        ui::draw_message(&mut self.fonts, &mut canvas, "Opening…");
        self.push(&canvas);
        match self.load_book(rel) {
            Ok(r) => {
                self.reader = Some(r);
                self.screen = Screen::Reader { bar: false };
                self.save_position();
                self.present();
            }
            Err(msg) => {
                let folder = self.library_folder();
                self.go_library(folder, 0, None, Some(msg));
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

    /// Back to the library, in the folder the book is in, with the book selected.
    pub(super) fn return_to_library(&mut self) {
        let Some(rel) = self.reader.as_ref().map(|r| r.rel.clone()) else {
            self.go_library(String::new(), 0, None, None);
            return;
        };
        let folder = rel
            .rsplit_once('/')
            .map_or(String::new(), |(f, _)| f.to_string());
        self.refresh_listing(&folder);
        let index = self
            .listing
            .iter()
            .position(|i| i.rel() == rel)
            .unwrap_or(0);
        let rows_per_page = self.geom().lib_rows();
        self.go_library(folder, index / rows_per_page, Some(rel), None);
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

    // ----- Page turns -----

    fn page_next(&mut self) {
        // Landscape PDF at Fit: scroll down one screen before the next page.
        if let Some((y, lo, step)) = self.pdf_scroll_state() {
            if y > lo {
                if let Some(r) = self.reader.as_mut() {
                    r.pan = Some((0, (y - step).max(lo)));
                }
                self.present();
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
            self.screen = Screen::EndOfBook;
        }
        self.save_position();
        self.present();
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
                self.present();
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
        self.present();
    }

    fn set_bar(&mut self, on: bool) {
        self.screen = Screen::Reader { bar: on };
        self.present();
    }

    /// Lays out one more EPUB chapter to count its pages (spec: Reader footer).
    /// One chapter per tick keeps input responsive. When the whole book is
    /// counted, the counts are cached in `library.json`.
    pub(super) fn count_next_chapter(&mut self) {
        if !matches!(self.screen, Screen::Reader { .. } | Screen::EndOfBook) {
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

    pub(super) fn on_reader(&mut self, x: i32, y: i32, menu: bool) -> Outcome {
        let zoomed = self.pdf_zoomed();
        match zones::reader_hit(self.geom(), x, y, menu, zoomed) {
            Hit::Sleep => self.do_sleep(),
            Hit::ReaderNext => self.page_next(),
            Hit::ReaderPrev => self.page_prev(),
            Hit::ReaderCentre => self.set_bar(true),
            Hit::BarButton(0) if menu => self.return_to_library(),
            Hit::BarButton(1) if menu => self.enter_upload(),
            Hit::BarButton(2) if menu => self.reader_smaller(),
            Hit::BarButton(3) if menu => self.reader_larger(),
            Hit::BarButton(4) if menu => self.chapter_step(-1),
            Hit::BarButton(5) if menu => self.chapter_step(1),
            Hit::PdfPan(dx, dy) if menu => self.pdf_pan(dx, dy),
            Hit::PdfFit if menu => self.pdf_fit(),
            Hit::OutsideBar if menu => self.set_bar(false),
            _ => {}
        }
        Outcome::Continue
    }

    /// True while a PDF is open at more than 100% zoom.
    fn pdf_zoomed(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|r| r.book.format == Format::Pdf && r.zoom > 0)
    }

    /// Aa-: the next smaller font step. Reflows and keeps the position.
    fn reader_smaller(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom_by(-1);
        } else {
            self.set_font_step(self.font_step.saturating_sub(1));
        }
    }

    /// Aa+: the next larger font step. Reflows and keeps the position.
    fn reader_larger(&mut self) {
        if self.is_pdf() {
            self.pdf_zoom_by(1);
        } else {
            self.set_font_step((self.font_step + 1).min(FONT_STEPS.len() - 1));
        }
    }

    fn is_pdf(&self) -> bool {
        self.reader
            .as_ref()
            .is_some_and(|r| r.book.format == Format::Pdf)
    }

    /// Change the font size, re-lay out the chapter so the same text stays
    /// on screen, and save the size to config.toml.
    pub(super) fn set_font_step(&mut self, step: usize) {
        if step == self.font_step {
            return;
        }
        self.font_step = step;
        self.settings.size_px = FONT_STEPS[step];
        if let Some(r) = self.reader.as_mut() {
            let old = r.starts[r.page];
            let mut starts = page_starts(
                &mut self.fonts,
                &self.settings,
                &r.chapter,
                &mut r.book.images(),
            );
            if starts.is_empty() {
                starts.push((0, 0));
            }
            r.page = page_index_for(&starts, old).min(starts.len() - 1);
            r.starts = starts;
            // Page counts are for the old size: count again, lazily, and drop the cache.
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
        self.config.reader.size = FONT_STEPS[step];
        if self.writes_allowed() {
            if let Err(e) = Config::save_reader_size(&self.paths.config, FONT_STEPS[step]) {
                self.log(&format!("save font size: {e}"));
            }
        }
        self.save_position();
        self.present();
    }

    /// Zoom- or Zoom+ on a PDF. The pan scales with the zoom, clamped to
    /// the page edges at the new zoom (v2 `zoomStep`), so Zoom+ no longer
    /// jumps back to the top-left once panned. From Fit (centred) the first
    /// zoom starts at the top-left, and back at Fit the pan is `None` again.
    fn pdf_zoom_by(&mut self, delta: i32) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.geom().landscape();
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

    /// The centre pad cell: back to Fit (100%).
    fn pdf_fit(&mut self) {
        if let Some(r) = self.reader.as_mut() {
            r.zoom = 0;
            r.pan = None;
        }
        self.present();
    }

    /// One pad cell: move the view by a third of its size in that direction.
    fn pdf_pan(&mut self, dx: i32, dy: i32) {
        let (vw, vh) = self.pdf_view_size();
        let landscape = self.geom().landscape();
        let Some(r) = self.reader.as_mut() else {
            return;
        };
        let zoom = pdf_view::ZOOMS[r.zoom];
        let Some(img) = r
            .book
            .pdf_view_image(r.chapter_idx, vw, pdf_render_h(landscape, vh), zoom)
        else {
            return;
        };
        let f = pdf_fit(landscape, img.w, img.h, vw, vh, zoom);
        r.pan = Some(pdf_view::panned(f, vw, vh, r.pan, dx, dy));
        self.present();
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
        self.present();
    }

    pub(super) fn on_end_of_book(&mut self, x: i32, y: i32) -> Outcome {
        let g = self.geom();
        match zones::end_hit(g, x, y) {
            Hit::BarButton(0) => self.return_to_library(),
            Hit::Sleep => self.do_sleep(),
            _ => match zones::reader_hit(g, x, y, false, false) {
                Hit::Sleep => self.do_sleep(),
                Hit::ReaderNext => self.return_to_library(),
                Hit::ReaderPrev => {
                    if let Some(r) = self.reader.as_mut() {
                        r.page = r.starts.len().saturating_sub(1);
                    }
                    self.screen = Screen::Reader { bar: false };
                    self.save_position();
                    self.present();
                }
                _ => {}
            },
        }
        Outcome::Continue
    }
}

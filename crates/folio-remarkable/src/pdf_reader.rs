//! Reading PDFs: page position, zoom steps and rendering.
//!
//! Logic and drawing are kept apart on purpose (the UI is about to
//! be redrawn): this module owns the reading state — current page,
//! zoom level, view position in zoomed pixels — and asks `folio-pdf`
//! for gray rasters. Nothing here knows about
//! taps, the socket, or highlights (pen is off for PDFs).
//!
//! The view is the page above the bottom strip (1404x1724); the strip
//! is always there. Fit leaves 28 px free on each side of the page, and
//! zoom levels are multiples of that fit. Every `w`/`h` passed in is the
//! whole screen.
//!
//! Reading order at zoom: a step moves down by one view less 160 px,
//! then right (back at the top), and finally to the next page.
//! Previous is the exact reverse. At fit (zoom 1) a step is a page.

use folio_layout::{Canvas, Fonts, GrayImage};
use folio_pdf::{PageBox, Pdf, Point, SCREEN_H, SCREEN_W};

use crate::book::Book;
use crate::proto::MODE_CONTENT;
use crate::state::Place;

/// Zoom levels stepped by the bar's - / + buttons.
pub const ZOOMS: [f32; 4] = [1.0, 1.5, 2.0, 3.0];
/// Overlap of two zoomed steps, and the free edge around a fitted
/// page, in px at full size.
const STEP_OVERLAP: f32 = 160.0;
const FIT_EDGE: f32 = 28.0;
/// Full clean refresh every this many page changes.
pub const FULL_EVERY_PAGES: u64 = 6;
/// Raster cache budget (the whole PDF memory cap in this version).
pub const PDF_CACHE_BYTES: usize = folio_pdf::DEFAULT_CACHE_BYTES;

/// Height of the view: the screen above the bottom strip.
pub fn view_h(w: u32, h: u32) -> u32 {
    crate::reader_view::strip_top(w, h).max(1) as u32
}

/// Free edge around a fitted page on a `w` wide screen.
fn edge(w: u32) -> u32 {
    (FIT_EDGE * w as f32 / 1404.0).round() as u32
}

/// One zoomed step along an axis `len` px long.
fn step(len: u32, w: u32) -> f32 {
    (len as f32 - STEP_OVERLAP * w as f32 / 1404.0)
        .round()
        .max(1.0)
}

pub struct PdfReader {
    pdf: Pdf,
    pub rel: String,
    pub title: String,
    page: usize,
    zoom_idx: usize,
    /// View top-left in zoomed pixels from the shown box's corner
    /// (the coordinates `folio_pdf::render_region` takes).
    x: f32,
    y: f32,
    /// Page changes so far (for the periodic full clean).
    turns: u64,
    /// Trim page margins (the strip's Show/Trim toggle).
    pub trimmed: bool,
}

impl PdfReader {
    /// Opens the PDF carried by `book` at the saved `place`.
    pub fn open(book: Book, place: &Place, w: u32, h: u32) -> Result<PdfReader, String> {
        let rel = book.rel.clone();
        let title = book.title.clone();
        let pdf = book
            .into_pdf()
            .ok_or_else(|| "not a PDF book".to_string())?;
        let pages = pdf.page_count().max(1);
        let page = (place.spine as usize).min(pages - 1);
        let zoom_idx = snap_zoom(place.pdf_zoom);
        let mut r = PdfReader {
            pdf,
            rel,
            title,
            page,
            zoom_idx,
            x: place.pdf_x as f32,
            y: place.pdf_y as f32,
            turns: 0,
            trimmed: true,
        };
        if r.zoom_idx == 0 {
            r.x = 0.0;
            r.y = 0.0;
        } else {
            r.clamp_pos(w, h);
        }
        Ok(r)
    }

    pub fn page(&self) -> usize {
        self.page
    }

    pub fn page_count(&self) -> usize {
        self.pdf.page_count()
    }

    pub fn zoom(&self) -> f32 {
        ZOOMS[self.zoom_idx]
    }

    pub fn zoom_idx(&self) -> usize {
        self.zoom_idx
    }

    pub fn pos(&self) -> (f32, f32) {
        (self.x, self.y)
    }

    pub fn cache_len(&self) -> usize {
        self.pdf.cache_len()
    }

    pub fn cache_bytes(&self) -> usize {
        self.pdf.cache_bytes()
    }

    /// Place for state: spine = page, blocks/chars carry the view
    /// position, pdf_* the zoom and position properly.
    pub fn place(&self) -> Place {
        Place {
            spine: self.page as u32,
            block: self.x.round().max(0.0) as u32,
            ch: self.y.round().max(0.0) as u32,
            label: format!("Page {} of {}", self.page + 1, self.page_count()),
            pdf_zoom: (self.zoom() * 100.0).round() as u32,
            pdf_x: self.x.round().max(0.0) as u32,
            pdf_y: self.y.round().max(0.0) as u32,
            two_pages: false,
            read: Some((self.progress() * 1000.0).round() as u32),
        }
    }

    pub fn place_label(&self) -> String {
        format!("Page {} of {}", self.page + 1, self.page_count())
    }

    pub fn progress(&self) -> f32 {
        ((self.page + 1) as f32 / self.page_count().max(1) as f32).clamp(0.0, 1.0)
    }

    /// Mode for the present after a move: full clean on every
    /// [`FULL_EVERY_PAGES`]-th page change, content otherwise.
    /// (Opening is always full; the caller presents it that way.)
    pub fn turn_mode(&self) -> i32 {
        if self.turns > 0 && self.turns.is_multiple_of(FULL_EVERY_PAGES) {
            crate::proto::MODE_FULL
        } else {
            MODE_CONTENT
        }
    }

    /// Shown box size in points for `page` (as rendered).
    fn box_pt(&mut self, page: usize) -> Result<(f32, f32), folio_pdf::Error> {
        let (pw, ph) = self.pdf.page_size(page)?;
        let b: PageBox = self.pdf.trim_box(page, self.trimmed)?;
        Ok(b.size_pt(pw, ph))
    }

    /// Pixels per point at `zoom_idx` for `page`, and the same as a
    /// multiple of folio-pdf's own zoom-1 scale (what `render_region`
    /// takes). A page folio-pdf refuses gives 1.0 for both.
    fn eff_scale(&mut self, page: usize, zoom_idx: usize, w: u32, h: u32) -> (f32, f32) {
        match self.box_pt(page) {
            Ok((bw, bh)) if bw > 0.0 && bh > 0.0 => {
                let free = 2.0 * edge(w) as f32;
                let fit = ((w as f32 - free) / bw).min((view_h(w, h) as f32 - free) / bh);
                let scale = (fit * ZOOMS[zoom_idx]).max(0.01);
                let screen = (SCREEN_W as f32 / bw).min(SCREEN_H as f32 / bh);
                (scale, (scale / screen).min(folio_pdf::MAX_ZOOM))
            }
            _ => (1.0, 1.0),
        }
    }

    /// Largest view offsets (zoomed px) for `page` at `zoom_idx`.
    fn max_pos(&mut self, page: usize, zoom_idx: usize, w: u32, h: u32) -> (f32, f32) {
        if zoom_idx == 0 {
            return (0.0, 0.0);
        }
        let Ok((bw, bh)) = self.box_pt(page) else {
            return (0.0, 0.0);
        };
        let (s, _) = self.eff_scale(page, zoom_idx, w, h);
        (
            (bw * s - w as f32).max(0.0).floor(),
            (bh * s - view_h(w, h) as f32).max(0.0).floor(),
        )
    }

    fn clamp_pos(&mut self, w: u32, h: u32) {
        let (mx, my) = self.max_pos(self.page, self.zoom_idx, w, h);
        self.x = self.x.clamp(0.0, mx);
        self.y = self.y.clamp(0.0, my);
    }

    /// Where one forward step lands: (page, x, y), or None at the end.
    pub fn next_target(&mut self, w: u32, h: u32) -> Option<(usize, f32, f32)> {
        if self.zoom_idx == 0 {
            return (self.page + 1 < self.page_count()).then_some((self.page + 1, 0.0, 0.0));
        }
        let (mx, my) = self.max_pos(self.page, self.zoom_idx, w, h);
        if self.y < my - 0.5 {
            let y = (self.y + step(view_h(w, h), w)).min(my);
            return Some((self.page, self.x, y));
        }
        if self.x < mx - 0.5 {
            return Some((self.page, (self.x + step(w, w)).min(mx), 0.0));
        }
        (self.page + 1 < self.page_count()).then_some((self.page + 1, 0.0, 0.0))
    }

    /// Where one backward step lands: the exact reverse of
    /// [`PdfReader::next_target`]. None at the very start.
    pub fn prev_target(&mut self, w: u32, h: u32) -> Option<(usize, f32, f32)> {
        if self.zoom_idx == 0 {
            return self.page.checked_sub(1).map(|p| (p, 0.0, 0.0));
        }
        if self.y > 0.5 {
            let y = grid_prev(self.y, step(view_h(w, h), w));
            return Some((self.page, self.x, y));
        }
        if self.x > 0.5 {
            let (_, my) = self.max_pos(self.page, self.zoom_idx, w, h);
            return Some((self.page, grid_prev(self.x, step(w, w)), my));
        }
        let prev = self.page.checked_sub(1)?;
        let (mx, my) = self.max_pos(prev, self.zoom_idx, w, h);
        Some((prev, mx, my))
    }

    /// One step forward (pan or page). True when anything moved.
    pub fn next(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.next_target(w, h) else {
            return false;
        };
        if page != self.page {
            self.turns += 1;
        }
        self.page = page;
        self.x = x;
        self.y = y;
        true
    }

    /// One step backward (pan or page). True when anything moved.
    pub fn prev(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.prev_target(w, h) else {
            return false;
        };
        if page != self.page {
            self.turns += 1;
        }
        self.page = page;
        self.x = x;
        self.y = y;
        true
    }

    /// Steps the zoom level by `delta` (-1/+1), keeping the view's
    /// top-left page point fixed. Returns true when the zoom changed.
    pub fn zoom_step(&mut self, delta: i32, w: u32, h: u32) -> bool {
        let next = (self.zoom_idx as i32 + delta).clamp(0, ZOOMS.len() as i32 - 1) as usize;
        if next == self.zoom_idx {
            return false;
        }
        // Page point at the view's top-left, in box-relative points.
        let (old_scale, _) = self.eff_scale(self.page, self.zoom_idx, w, h);
        let (pt_x, pt_y) = (self.x / old_scale, self.y / old_scale);
        self.zoom_idx = next;
        if next == 0 {
            self.x = 0.0;
            self.y = 0.0;
        } else {
            let (s, _) = self.eff_scale(self.page, next, w, h);
            self.x = (pt_x * s).round();
            self.y = (pt_y * s).round();
            self.clamp_pos(w, h);
        }
        true
    }

    /// Warms the cache with the next view (idle work between
    /// messages; the tap handler never waits on this). Returns what
    /// folio-pdf decided (false = would have evicted the page on
    /// screen, or nothing to prefetch).
    pub fn prefetch_next(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.next_target(w, h) else {
            return false;
        };
        let (vh, e) = (view_h(w, h), 2 * edge(w));
        let done = if self.zoom_idx == 0 {
            self.pdf.prefetch_fit(
                page,
                w.saturating_sub(e).max(1),
                vh.saturating_sub(e).max(1),
                self.trimmed,
            )
        } else {
            let (_, zoom) = self.eff_scale(page, self.zoom_idx, w, h);
            self.pdf
                .prefetch_region(page, zoom, x, y, w, vh, self.trimmed)
        };
        done.unwrap_or(false)
    }

    /// Flip the trim-margins toggle.
    pub fn toggle_trim(&mut self, w: u32, h: u32) {
        self.trimmed = !self.trimmed;
        if self.zoom_idx == 0 {
            self.x = 0.0;
            self.y = 0.0;
        } else {
            self.clamp_pos(w, h);
        }
    }

    pub fn level_label(&self) -> String {
        if self.zoom_idx == 0 {
            "Fit".to_string()
        } else {
            format!("{}×", self.zoom())
        }
    }

    /// The current page and the next one, each fitted into `w` x `h`,
    /// for the open book on Home. A page that fails is left out.
    pub fn thumbs(&mut self, w: u32, h: u32) -> Vec<GrayImage> {
        let mut out = Vec::new();
        for p in self.page..self.page_count().min(self.page + 2) {
            if let Ok(v) = self.pdf.render_fit(p, w, h, true) {
                out.push(v.image.clone());
            }
        }
        out
    }

    /// Renders the current view and the bottom strip onto a full canvas.
    pub fn render(
        &mut self,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
    ) -> (Canvas, crate::reader_view::PdfToolsHits) {
        let vh = view_h(w, h);
        let mut canvas = Canvas::new(w, h);
        let (view, off) = if self.zoom_idx == 0 {
            let e = edge(w);
            let (fw, fh) = (
                w.saturating_sub(2 * e).max(1),
                vh.saturating_sub(2 * e).max(1),
            );
            (self.pdf.render_fit(self.page, fw, fh, self.trimmed), e)
        } else {
            let (_, zoom) = self.eff_scale(self.page, self.zoom_idx, w, h);
            let view = self
                .pdf
                .render_region(self.page, zoom, self.x, self.y, w, vh, self.trimmed);
            (view, 0)
        };
        match view {
            Ok(v) => paste(&mut canvas, &v.image, off, off),
            Err(e) => eprintln!("folio-remarkable: PDF render failed: {e}"),
        }
        let hits = crate::reader_view::draw_pdf_tools(
            fonts,
            &mut canvas,
            w,
            h,
            self.trimmed,
            &self.place_label(),
            &self.level_label(),
            self.zoom_idx > 0,
            self.zoom_idx + 1 < ZOOMS.len(),
        );
        (canvas, hits)
    }
}

/// Copies `img` onto `canvas` at `(x, y)`, clipped.
fn paste(canvas: &mut Canvas, img: &GrayImage, x: u32, y: u32) {
    let cw = img.w.min(canvas.width.saturating_sub(x)) as usize;
    for row in 0..img.h.min(canvas.height.saturating_sub(y)) {
        let from = (row * img.w) as usize;
        let to = ((y + row) * canvas.width + x) as usize;
        if let (Some(d), Some(s)) = (
            canvas.pixels.get_mut(to..to + cw),
            img.pixels.get(from..from + cw),
        ) {
            d.copy_from_slice(s);
        }
    }
}

/// Previous stop along one axis: one step back, but when the
/// current stop is the clamped partial step at the far edge
/// (forward stopped at the maximum, short of a full step), land
/// on the last full step stop instead of a step short of the edge
/// — so prev retraces the forward stops exactly.
fn grid_prev(pos: f32, step: f32) -> f32 {
    if pos <= 0.5 || step <= 0.0 {
        return 0.0;
    }
    let below = ((pos - 0.5) / step).floor() * step;
    (pos - step).max(below).max(0.0)
}

/// Saved zoom (times 100) -> nearest level index; 0/garbage = fit.
fn snap_zoom(saved: u32) -> usize {
    if saved == 0 {
        return 0;
    }
    let z = saved as f32 / 100.0;
    ZOOMS
        .iter()
        .enumerate()
        .min_by_key(|&(_, &l)| ((l - z).abs() * 1000.0) as i64)
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// The page point under a view pixel (for later pen work: stored
/// strokes are page points, never pixels).
pub fn view_point_to_page(transform: &folio_pdf::Transform, x: f32, y: f32) -> Option<Point> {
    transform.screen_to_page(Point::new(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::book::Book;
    use std::path::{Path, PathBuf};
    use tempfile::tempdir;

    fn fixture_pdf(dir: &Path) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../folio-app/tests/fixtures/three-page.pdf");
        let dst = dir.join("doc.pdf");
        std::fs::copy(&src, &dst).unwrap();
        dst
    }

    fn open_fixture(place: &Place) -> (PdfReader, tempfile::TempDir) {
        let d = tempdir().unwrap();
        fixture_pdf(d.path());
        let book = Book::open_safe(d.path(), "doc.pdf").unwrap();
        let r = PdfReader::open(book, place, 700, 900).unwrap();
        (r, d)
    }

    #[test]
    fn opens_fit_turns_pages_and_labels() {
        let (mut r, _d) = open_fixture(&Place::default());
        assert_eq!(r.page_count(), 3);
        assert_eq!(r.title, "Folio PDF fixture");
        assert_eq!(r.zoom(), 1.0);
        assert_eq!(r.place_label(), "Page 1 of 3");
        assert!(r.next(700, 900));
        assert_eq!(r.page(), 1);
        assert_eq!(r.place().label, "Page 2 of 3");
        assert!(r.next(700, 900));
        assert!(!r.next(700, 900), "last page");
        assert!(r.prev(700, 900));
        assert_eq!(r.page(), 1);
        assert!(r.prev(700, 900));
        assert!(!r.prev(700, 900), "first page");
    }

    #[test]
    fn zoom_path_forward_and_back_across_pages() {
        let (mut r, _d) = open_fixture(&Place::default());
        assert!(r.zoom_step(1, 700, 900));
        assert_eq!(r.zoom(), 1.5);
        assert!(r.zoom_step(1, 700, 900));
        assert_eq!(r.zoom(), 2.0);
        assert!(!r.zoom_step(0, 700, 900));
        // Walk forward collecting every stop until the end.
        let mut forward = vec![(r.page(), r.pos())];
        while r.next(700, 900) {
            forward.push((r.page(), r.pos()));
        }
        assert!(forward.len() > 6, "zoomed path has pans: {forward:?}");
        assert_eq!(forward.last().unwrap().0, 2, "ended on the last page");
        assert!(
            forward.iter().any(|&(p, _)| p == 1),
            "crossed page 2 in zoom: {forward:?}"
        );
        // Within a page: down first, then right from the top.
        let on_page0: Vec<(f32, f32)> = forward
            .iter()
            .filter(|&&(p, _)| p == 0)
            .map(|&(_, pos)| pos)
            .collect();
        assert!(on_page0.len() > 2, "pans on page 1: {on_page0:?}");
        for pair in on_page0.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            assert!(
                (y1 > y0 && x1 == x0) || (y1 == 0.0 && x1 > x0),
                "reading order step {pair:?}"
            );
        }
        // Backwards retraces the forward path exactly (reverse order).
        let mut backward = vec![(r.page(), r.pos())];
        while r.prev(700, 900) {
            backward.push((r.page(), r.pos()));
        }
        backward.reverse();
        assert_eq!(backward, forward, "prev is the exact reverse of next");
        assert!(!r.prev(700, 900));
        // Zooming back to fit resets the position.
        assert!(r.zoom_step(1, 700, 900));
        assert_eq!(r.zoom(), 3.0);
        assert!(
            r.zoom_step(-1, 700, 900) && r.zoom_step(-1, 700, 900) && r.zoom_step(-1, 700, 900)
        );
        assert_eq!(r.zoom(), 1.0);
        assert_eq!(r.pos(), (0.0, 0.0));
    }

    #[test]
    fn place_saves_page_zoom_and_position_and_restores() {
        let (mut r, _d) = open_fixture(&Place::default());
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900); // 2x
        r.next(700, 900);
        r.next(700, 900);
        let saved = r.place();
        assert_eq!(saved.label, format!("Page {} of 3", r.page() + 1));
        assert_eq!(saved.pdf_zoom, 200);
        assert!(saved.pdf_x > 0 || saved.pdf_y > 0);
        let (r2, _d2) = open_fixture(&saved);
        assert_eq!(r2.page(), r.page());
        assert_eq!(r2.zoom(), 2.0);
        assert_eq!(r2.pos(), r.pos());
        // A corrupt/oversized saved place clamps instead of panicking.
        let wild = Place {
            spine: 9999,
            block: 0,
            ch: 0,
            label: String::new(),
            pdf_zoom: 9999,
            pdf_x: 4_000_000,
            pdf_y: 4_000_000,
            two_pages: false,
            read: None,
        };
        let (mut r3, _d3) = open_fixture(&wild);
        assert_eq!(r3.page(), 2, "clamped to the last page");
        assert_eq!(r3.zoom(), 3.0, "snapped to the nearest level");
        let (mx, my) = r3.max_pos(2, r3.zoom_idx(), 700, 900);
        assert!(r3.pos().0 <= mx && r3.pos().1 <= my, "position clamped");
    }

    #[test]
    fn prefetch_warms_the_next_page_without_moving() {
        let (mut r, _d) = open_fixture(&Place::default());
        assert_eq!(r.cache_len(), 0);
        assert!(r.prefetch_next(700, 900), "page 2 fit prefetched");
        assert!(r.cache_len() >= 1);
        assert!(r.cache_bytes() <= PDF_CACHE_BYTES);
        assert_eq!(r.page(), 0, "prefetch does not turn the page");
        // The turn itself then hits the cache: same page, no surprise.
        assert!(r.next(700, 900));
        assert_eq!(r.page(), 1);
        // Prefetch at the last page has nowhere to go.
        assert!(r.next(700, 900));
        assert!(!r.prefetch_next(700, 900));
    }

    #[test]
    fn turn_mode_full_every_sixth_page_change() {
        let (mut r, _d) = open_fixture(&Place::default());
        // Page changes across 3 pages only reach turn 2 here; drive
        // the counter through prev/next cycles.
        let mut modes = Vec::new();
        for _ in 0..3 {
            assert!(r.next(700, 900));
            modes.push(r.turn_mode());
            assert!(r.prev(700, 900));
            modes.push(r.turn_mode());
        }
        assert_eq!(modes[0], MODE_CONTENT);
        assert_eq!(modes[4], MODE_CONTENT, "5th page change is content");
        assert_eq!(modes[5], crate::proto::MODE_FULL, "6th page change is full");
    }

    #[test]
    fn renders_fit_and_zoomed_views_with_ink() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        let (canvas, hits) = r.render(&mut fonts, 700, 900);
        assert_eq!((canvas.width, canvas.height), (700, 900));
        assert!(canvas.pixels.iter().any(|&v| v < 128), "fit page has ink");
        // The page ends above the strip, whose top line is ink.
        let top = view_h(700, 900) as usize;
        assert!(canvas.pixels[(top - 10) * 700..top * 700]
            .iter()
            .all(|&v| v == 255));
        assert!(canvas.pixels[top * 700..(top + 1) * 700]
            .iter()
            .all(|&v| v == 0));
        assert!(
            canvas.pixels[(900 - 74) * 700..].contains(&0),
            "tools strip ink along the bottom"
        );
        assert!(
            hits.home.w >= 40 && hits.plus.w >= 40,
            "strip buttons sized"
        );
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        let (canvas, _) = r.render(&mut fonts, 700, 900);
        assert!(
            canvas.pixels.iter().any(|&v| v < 128),
            "zoomed view has ink"
        );
    }

    #[test]
    fn snap_zoom_rounds_to_levels() {
        assert_eq!(snap_zoom(0), 0);
        assert_eq!(snap_zoom(100), 0);
        assert_eq!(snap_zoom(150), 1);
        assert_eq!(snap_zoom(190), 2);
        assert_eq!(snap_zoom(260), 3);
        assert_eq!(snap_zoom(u32::MAX), 3);
    }
}

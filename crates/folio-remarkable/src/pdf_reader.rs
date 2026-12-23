//! Reading PDFs: page position, zoom, gestures and rendering.
//!
//! Logic and drawing are kept apart on purpose (the UI is about to
//! be redrawn): this module owns the reading state — current page,
//! continuous zoom, view position in zoomed pixels, the gesture
//! recognizer, drag previews and the page map — and asks
//! `folio-pdf` for gray rasters. Nothing here knows about the
//! socket or highlights (pen is off for PDFs).
//!
//! The view is the page above the bottom strip (1404x1724); the strip
//! is always there. Fit leaves 28 px free on each side of the page.
//! Zoom is a continuous multiple of that fit (1 = fit, up to 4);
//! the strip's - / + step between the named levels
//! ([`ZOOMS`]), pinch sets any value, and below 1.1 a pinch snaps
//! back to fit. Every `w`/`h` passed in is the whole screen;
//! positions are zoomed pixels from the shown box's corner.
//!
//! Reading order steps (tap right / left): down by one view less
//! 160 px, then right (back at the top), then the next page.
//! Previous is the exact reverse. At fit a step is a page.
//!
//! Touch: [`PdfReader::on_touch`] turns raw TOUCH messages (via
//! `gesture::GestureRecognizer`) into at most one present per call.
//! Drag previews shift an overscan region rendered in advance (at
//! most ~6/s, mode 2); the clean render happens once on release.
//! Pinch shows only a zoom bubble during the gesture (at most
//! 4/s, mode 2) and renders once on release. A single tap on the
//! page waits [`DOUBLE_TAP_MS`] so a double tap can mean zoom —
//! that delay is unavoidable: acting on the first tap at once
//! would turn the page before the second tap could arrive.
//! Strip-button taps and page-map taps act immediately.

use std::time::{Duration, Instant};

use folio_layout::{Canvas, Fonts, GrayImage};
use folio_pdf::{PageBox, Pdf, Point, SCREEN_H, SCREEN_W};

use crate::book::Book;
use crate::gesture::{Gesture, GestureRecognizer, PhaseKind, SwipeDir};
use crate::minimap::{self, MinimapState};
use crate::proto::{MODE_CONTENT, MODE_UI};
use crate::reader_view::PdfToolsHits;
use crate::state::Place;
use crate::ui::Rect;

/// Named zoom levels the strip's - / + step between.
pub const ZOOMS: [f32; 4] = [1.0, 1.5, 2.0, 3.0];
/// Highest zoom (pinch and + both stop here).
pub const MAX_ZOOM: f32 = 4.0;
/// A pinch ending below this zoom snaps back to fit.
pub const SNAP_FIT_BELOW: f32 = 1.1;
/// Overlap of two zoomed steps, and the free edge around a fitted
/// page, in px at full size.
const STEP_OVERLAP: f32 = 160.0;
const FIT_EDGE: f32 = 28.0;
/// Full clean refresh every this many page changes.
pub const FULL_EVERY_PAGES: u64 = 6;
/// Raster cache budget (the whole PDF memory cap in this version).
pub const PDF_CACHE_BYTES: usize = folio_pdf::DEFAULT_CACHE_BYTES;
/// Two taps this close in time/space are a double tap. A single
/// page tap is held for exactly this long (see module docs).
pub const DOUBLE_TAP_MS: i64 = 300;
/// Drag preview presents at most this often (message clock).
pub const PREVIEW_INTERVAL_MS: i64 = 167;
/// Pinch bubble presents at most this often (message clock).
pub const BUBBLE_INTERVAL_MS: i64 = 250;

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

/// What one touch/poll call wants the app to do.
#[derive(Debug)]
pub enum TouchEffect {
    None,
    /// Present `canvas` (full if `rect` is None), saving the place
    /// first when `place_changed`.
    Present {
        canvas: Canvas,
        mode: i32,
        rect: Option<(i32, i32, i32, i32)>,
        place_changed: bool,
    },
    /// The strip's Home button.
    GoHome,
}

#[derive(Clone, Copy)]
struct PendingTap {
    x: i32,
    y: i32,
    at_ms: i64,
    deadline: Instant,
}

#[derive(Clone, Copy)]
struct PinchStart {
    zoom: f32,
    pos: (f32, f32),
    centre: (f32, f32),
}

/// An overscan region rendered ahead for cheap drag previews.
struct PreviewCache {
    img: GrayImage,
    /// Zoomed-px origin of `img` (the view pos it was rendered at).
    origin: (f32, f32),
    page: usize,
    zoom: f32,
}

pub struct PdfReader {
    pdf: Pdf,
    pub rel: String,
    pub title: String,
    page: usize,
    /// Continuous zoom, multiple of fit: 1.0 (fit) ..= 4.0.
    zoom: f32,
    /// View top-left in zoomed pixels from the shown box's corner
    /// (the coordinates `folio_pdf::render_region` takes, scaled).
    x: f32,
    y: f32,
    /// Page changes so far (for the periodic full clean).
    turns: u64,
    /// Trim page margins (the strip's Show/Trim toggle).
    pub trimmed: bool,
    // --- touch state (reset on screen change) ---
    gesture: GestureRecognizer,
    last_hits: Option<PdfToolsHits>,
    pending_tap: Option<PendingTap>,
    drag_start_pos: Option<(f32, f32)>,
    pinch_start: Option<PinchStart>,
    last_preview_ms: Option<i64>,
    last_bubble_ms: Option<i64>,
    preview: Option<PreviewCache>,
    /// A gesture began inside the page map.
    minimap_candidate: bool,
    minimap_dragging: bool,
    // --- page map ---
    minimap: MinimapState,
    /// Strip toggle button rect (drawn by `render`).
    map_button: Option<Rect>,
    /// Last drawn map cell/thumb (for hit tests and repaint rects).
    map_cell: Option<Rect>,
    map_thumb: Option<Rect>,
    /// Whether the map is on the panel right now.
    map_shown: bool,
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
        let zoom = if place.pdf_zoom == 0 {
            1.0
        } else {
            (place.pdf_zoom as f32 / 100.0).clamp(1.0, MAX_ZOOM)
        };
        let mut r = PdfReader {
            pdf,
            rel,
            title,
            page,
            zoom,
            x: place.pdf_x as f32,
            y: place.pdf_y as f32,
            turns: 0,
            trimmed: true,
            gesture: GestureRecognizer::new(),
            last_hits: None,
            pending_tap: None,
            drag_start_pos: None,
            pinch_start: None,
            last_preview_ms: None,
            last_bubble_ms: None,
            preview: None,
            minimap_candidate: false,
            minimap_dragging: false,
            minimap: MinimapState::new(place.pdf_map.unwrap_or(true)),
            map_button: None,
            map_cell: None,
            map_thumb: None,
            map_shown: false,
        };
        if r.zoom <= 1.0 {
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
        self.zoom
    }

    /// Nearest named level index (strip `can_shrink`/screens compat).
    pub fn zoom_idx(&self) -> usize {
        snap_zoom((self.zoom * 100.0).round() as u32)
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

    /// Strip hits from the last render (the app mirrors these).
    pub fn last_hits(&self) -> Option<PdfToolsHits> {
        self.last_hits
    }

    pub fn reset_gesture(&mut self) {
        self.gesture.reset();
        self.pending_tap = None;
        self.drag_start_pos = None;
        self.pinch_start = None;
        self.minimap_candidate = false;
        self.minimap_dragging = false;
        self.minimap.dragging = false;
    }

    fn note_move(&mut self) {
        self.minimap.note_movement(crate::state::now_ms());
    }

    /// Place for state: spine = page, pdf_* the zoom/position/map.
    pub fn place(&self) -> Place {
        Place {
            spine: self.page as u32,
            block: self.x.round().max(0.0) as u32,
            ch: self.y.round().max(0.0) as u32,
            label: format!("Page {} of {}", self.page + 1, self.page_count()),
            pdf_zoom: (self.zoom * 100.0).round() as u32,
            pdf_x: self.x.round().max(0.0) as u32,
            pdf_y: self.y.round().max(0.0) as u32,
            pdf_map: Some(self.minimap.enabled),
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

    /// Box size in points of the current page (for the map/tests).
    pub fn box_pt_current(&mut self) -> (f32, f32) {
        self.box_pt(self.page).unwrap_or((612.0, 792.0))
    }

    /// Pixels per point at `zoom` for `page`, and the same scale as
    /// a multiple of folio-pdf's own zoom-1 scale (what
    /// `render_region` takes, itself capped at folio-pdf's 4).
    /// A page folio-pdf refuses gives 1.0 for both.
    fn eff_scale_for(&mut self, page: usize, zoom: f32, w: u32, h: u32) -> (f32, f32) {
        match self.box_pt(page) {
            Ok((bw, bh)) if bw > 0.0 && bh > 0.0 => {
                let free = 2.0 * edge(w) as f32;
                let fit = ((w as f32 - free) / bw).min((view_h(w, h) as f32 - free) / bh);
                let scale = (fit * zoom).max(0.01);
                let screen = (SCREEN_W as f32 / bw).min(SCREEN_H as f32 / bh);
                (scale, (scale / screen).min(folio_pdf::MAX_ZOOM))
            }
            _ => (1.0, 1.0),
        }
    }

    /// Largest view offsets (zoomed px) for `page` at `zoom`.
    fn max_pos(&mut self, page: usize, zoom: f32, w: u32, h: u32) -> (f32, f32) {
        if zoom <= 1.0 {
            return (0.0, 0.0);
        }
        let Ok((bw, bh)) = self.box_pt(page) else {
            return (0.0, 0.0);
        };
        let (s, _) = self.eff_scale_for(page, zoom, w, h);
        (
            (bw * s - w as f32).max(0.0).floor(),
            (bh * s - view_h(w, h) as f32).max(0.0).floor(),
        )
    }

    fn clamp_pos(&mut self, w: u32, h: u32) {
        let (mx, my) = self.max_pos(self.page, self.zoom, w, h);
        self.x = self.x.clamp(0.0, mx);
        self.y = self.y.clamp(0.0, my);
    }

    /// Where one forward step lands: (page, x, y), or None at the end.
    pub fn next_target(&mut self, w: u32, h: u32) -> Option<(usize, f32, f32)> {
        if self.zoom <= 1.0 {
            return (self.page + 1 < self.page_count()).then_some((self.page + 1, 0.0, 0.0));
        }
        let (mx, my) = self.max_pos(self.page, self.zoom, w, h);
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
        if self.zoom <= 1.0 {
            return self.page.checked_sub(1).map(|p| (p, 0.0, 0.0));
        }
        if self.y > 0.5 {
            let y = grid_prev(self.y, step(view_h(w, h), w));
            return Some((self.page, self.x, y));
        }
        if self.x > 0.5 {
            let (_, my) = self.max_pos(self.page, self.zoom, w, h);
            return Some((self.page, grid_prev(self.x, step(w, w)), my));
        }
        let prev = self.page.checked_sub(1)?;
        let (mx, my) = self.max_pos(prev, self.zoom, w, h);
        Some((prev, mx, my))
    }

    /// One step forward (pan or page). True when anything moved.
    pub fn next(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.next_target(w, h) else {
            return false;
        };
        self.goto(page, x, y);
        true
    }

    /// One step backward (pan or page). True when anything moved.
    pub fn prev(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.prev_target(w, h) else {
            return false;
        };
        self.goto(page, x, y);
        true
    }

    fn goto(&mut self, page: usize, x: f32, y: f32) {
        if page != self.page {
            self.turns += 1;
        }
        self.page = page;
        self.x = x;
        self.y = y;
        self.preview = None;
        self.note_move();
    }

    /// Sets the zoom to the next/previous named level, keeping the
    /// view's top-left page point fixed. True when the zoom changed.
    pub fn zoom_step(&mut self, delta: i32, w: u32, h: u32) -> bool {
        let target = if delta > 0 {
            ZOOMS.iter().copied().find(|&l| l > self.zoom + 0.01)
        } else if delta < 0 {
            ZOOMS.iter().copied().rev().find(|&l| l < self.zoom - 0.01)
        } else {
            None
        };
        let Some(target) = target else {
            return false;
        };
        self.set_zoom_keep_top_left(target, w, h);
        true
    }

    fn set_zoom_keep_top_left(&mut self, target: f32, w: u32, h: u32) {
        let (old_scale, _) = self.eff_scale_for(self.page, self.zoom, w, h);
        let (pt_x, pt_y) = (self.x / old_scale, self.y / old_scale);
        self.zoom = target;
        if target <= 1.0 {
            self.x = 0.0;
            self.y = 0.0;
        } else {
            let (s, _) = self.eff_scale_for(self.page, target, w, h);
            self.x = (pt_x * s).round();
            self.y = (pt_y * s).round();
            self.clamp_pos(w, h);
        }
        self.preview = None;
        self.note_move();
    }

    /// Sets zoom keeping the page point under screen point `centre`
    /// (view coords: x right, y down from the view's top-left)
    /// fixed. Below [`SNAP_FIT_BELOW`] this snaps to fit. Used by
    /// double tap and by pinch release.
    pub fn set_zoom_at(&mut self, target: f32, centre: (f32, f32), w: u32, h: u32) {
        let (old_scale, _) = self.eff_scale_for(self.page, self.zoom, w, h);
        let pt = (
            (self.x + centre.0) / old_scale,
            (self.y + centre.1) / old_scale,
        );
        self.apply_zoom_at(target, pt, centre, w, h);
    }

    fn apply_zoom_at(
        &mut self,
        target: f32,
        pt_box: (f32, f32),
        centre: (f32, f32),
        w: u32,
        h: u32,
    ) {
        let target = target.clamp(1.0, MAX_ZOOM);
        if target < SNAP_FIT_BELOW {
            self.zoom = 1.0;
            self.x = 0.0;
            self.y = 0.0;
        } else {
            self.zoom = target;
            let (s, _) = self.eff_scale_for(self.page, target, w, h);
            self.x = pt_box.0 * s - centre.0;
            self.y = pt_box.1 * s - centre.1;
            self.clamp_pos(w, h);
        }
        self.preview = None;
        self.note_move();
    }

    /// The zoom a pinch at `scale` (from the pinch start) would
    /// settle at: clamped to [1, 4], snapped to fit below 1.1.
    /// Pure preview value for the bubble; does not move the view.
    pub fn pinch_zoom(&self, scale: f32) -> f32 {
        match self.pinch_start {
            Some(s) => {
                let z = (s.zoom * scale).clamp(1.0, MAX_ZOOM);
                if z < SNAP_FIT_BELOW {
                    1.0
                } else {
                    z
                }
            }
            None => self.zoom,
        }
    }

    /// Moves the view for a drag: the page follows the finger, so a
    /// cumulative `delta` (finger movement from the gesture start)
    /// subtracts from the position where the drag began. Clamped;
    /// reaching an edge never turns the page.
    pub fn drag_to(&mut self, start_pos: (f32, f32), delta: (i32, i32), w: u32, h: u32) {
        if self.zoom <= 1.0 {
            return;
        }
        self.x = start_pos.0 - delta.0 as f32;
        self.y = start_pos.1 - delta.1 as f32;
        self.clamp_pos(w, h);
        self.note_move();
    }

    /// Warms the cache with the next view (idle work between
    /// messages; the tap handler never waits on this).
    pub fn prefetch_next(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.next_target(w, h) else {
            return false;
        };
        let (vh, e) = (view_h(w, h), 2 * edge(w));
        let done = if self.zoom <= 1.0 {
            self.pdf.prefetch_fit(
                page,
                w.saturating_sub(e).max(1),
                vh.saturating_sub(e).max(1),
                self.trimmed,
            )
        } else {
            let (_, zoom) = self.eff_scale_for(page, self.zoom, w, h);
            self.pdf
                .prefetch_region(page, zoom, x, y, w, vh, self.trimmed)
        };
        done.unwrap_or(false)
    }

    /// Flip the trim-margins toggle.
    pub fn toggle_trim(&mut self, w: u32, h: u32) {
        self.trimmed = !self.trimmed;
        self.preview = None;
        if self.zoom <= 1.0 {
            self.x = 0.0;
            self.y = 0.0;
        } else {
            self.clamp_pos(w, h);
        }
    }

    pub fn level_label(&self) -> String {
        if self.zoom <= 1.001 {
            "Fit".to_string()
        } else {
            zoom_label(self.zoom)
        }
    }

    /// Current page and the next one, fitted, for Home thumbs.
    pub fn thumbs(&mut self, w: u32, h: u32) -> Vec<GrayImage> {
        let mut out = Vec::new();
        for p in self.page..self.page_count().min(self.page + 2) {
            if let Ok(v) = self.pdf.render_fit(p, w, h, true) {
                out.push(v.image.clone());
            }
        }
        out
    }

    // ------------------------------------------------------------ touch

    /// One raw TOUCH message. `base` is the canvas currently on the
    /// panel (for bubble/minimap partials). Returns at most one
    /// present; `None` effects cost no present at all.
    #[allow(clippy::too_many_arguments)]
    pub fn on_touch(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        time_ms: i64,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
        base: Option<&Canvas>,
    ) -> TouchEffect {
        // A first finger landing in the visible map starts a map
        // gesture (recognizer still tracks it for pinch takeover).
        if phase == crate::proto::PHASE_DOWN
            && !self.gesture.is_active()
            && self.in_minimap_thumb(x, y)
        {
            self.minimap_candidate = true;
        }
        let events = self.gesture.feed(phase, id, x, y, time_ms);
        let mut effect = TouchEffect::None;
        for ev in events {
            // Pinch takeover cancels a map drag (final render of the
            // map move, then pinch bookkeeping below).
            if matches!(
                ev,
                Gesture::Pinch {
                    phase: PhaseKind::Begin,
                    ..
                }
            ) && self.minimap_candidate
            {
                self.minimap_candidate = false;
                if self.minimap_dragging {
                    self.minimap_dragging = false;
                    self.minimap.dragging = false;
                    effect = self.final_present(fonts, w, h, MODE_CONTENT, true);
                }
                // Fall through: the pinch itself is handled below
                // (Pinch Begin records its start state).
            }
            if self.minimap_candidate {
                match &ev {
                    Gesture::Drag { phase, .. } => {
                        if let Some(e) = self.on_minimap_drag(x, y, *phase, fonts, w, h, time_ms) {
                            effect = e;
                        }
                        continue;
                    }
                    Gesture::Tap { .. } => {
                        // Immediate (handled by tap() below).
                        self.minimap_candidate = false;
                    }
                    _ => {}
                }
            }
            match ev {
                Gesture::Tap {
                    x: tx,
                    y: ty,
                    at_ms,
                } => {
                    if let Some(e) = self.on_tap_gesture(tx, ty, at_ms, fonts, w, h) {
                        effect = e;
                    }
                }
                Gesture::Drag { delta, phase, .. } => {
                    if let Some(e) = self.on_drag(delta, phase, time_ms, fonts, w, h) {
                        effect = e;
                    }
                }
                Gesture::Pinch {
                    centre,
                    scale,
                    phase,
                } => {
                    if let Some(e) = self.on_pinch(centre, scale, phase, time_ms, fonts, w, h, base)
                    {
                        effect = e;
                    }
                }
                Gesture::Swipe { dir, dx, dy } => {
                    let start = self.drag_start_pos.take();
                    if self.zoom <= 1.0 {
                        let moved = match dir {
                            SwipeDir::Left => self.next(w, h),
                            SwipeDir::Right => self.prev(w, h),
                            _ => false,
                        };
                        if moved {
                            effect = self.final_present(fonts, w, h, self.turn_mode(), true);
                        }
                    } else if let Some(start) = start {
                        // A fast flick while zoomed is a drag, not a
                        // page turn: land on the release point and
                        // render sharply once.
                        self.drag_to(start, (dx, dy), w, h);
                        effect = self.final_present(fonts, w, h, MODE_CONTENT, true);
                    }
                }
                Gesture::Cancelled => {
                    self.cancel_gesture_state();
                    effect = self.final_present(fonts, w, h, MODE_CONTENT, false);
                }
            }
        }
        if !self.gesture.is_active() {
            self.minimap_candidate = false;
            self.minimap_dragging = false;
            self.minimap.dragging = false;
        }
        effect
    }

    fn cancel_gesture_state(&mut self) {
        if let Some(start) = self.drag_start_pos.take() {
            self.x = start.0;
            self.y = start.1;
        }
        if let Some(p) = self.pinch_start.take() {
            self.zoom = p.zoom;
            self.x = p.pos.0;
            self.y = p.pos.1;
        }
        self.pending_tap = None;
        self.minimap_candidate = false;
        self.minimap_dragging = false;
        self.minimap.dragging = false;
    }

    /// A recognizer tap: strip/map taps act now; page taps wait for
    /// the double-tap window (see module docs for the delay).
    fn on_tap_gesture(
        &mut self,
        x: i32,
        y: i32,
        at_ms: i64,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
    ) -> Option<TouchEffect> {
        let in_strip = y >= view_h(w, h) as i32;
        if in_strip || self.in_minimap_thumb(x, y) {
            return Some(self.tap(x, y, fonts, w, h));
        }
        if let Some(p) = self.pending_tap {
            let near = (x - p.x).abs() <= 48 && (y - p.y).abs() <= 48;
            if near && at_ms.saturating_sub(p.at_ms) <= DOUBLE_TAP_MS && at_ms >= p.at_ms {
                self.pending_tap = None;
                return Some(self.double_tap(x, y, fonts, w, h));
            }
        }
        self.pending_tap = Some(PendingTap {
            x,
            y,
            at_ms,
            deadline: Instant::now() + Duration::from_millis(DOUBLE_TAP_MS as u64),
        });
        None
    }

    /// Fires a held single tap now (STOP/EOF flush: a tap made
    /// just before exit still counts).
    pub fn flush_pending(&mut self, fonts: &mut Fonts, w: u32, h: u32) -> TouchEffect {
        match self.pending_tap.take() {
            Some(p) => self.tap(p.x, p.y, fonts, w, h),
            None => TouchEffect::None,
        }
    }

    /// Idle-time expiry: a held single tap fires, and a page map
    /// that aged out is repainted away. Called between messages.
    pub fn poll(&mut self, fonts: &mut Fonts, w: u32, h: u32, now: Instant) -> TouchEffect {
        if let Some(p) = self.pending_tap {
            if now >= p.deadline {
                self.pending_tap = None;
                return self.tap(p.x, p.y, fonts, w, h);
            }
        }
        let now_ms = crate::state::now_ms();
        if self.map_shown && !self.minimap_visible_at(now_ms) {
            let cell = self.map_cell;
            let (canvas, _) = self.render(fonts, w, h);
            let rect = cell.map(|c| (c.x, c.y, c.w, c.h));
            return TouchEffect::Present {
                canvas,
                mode: MODE_CONTENT,
                rect,
                place_changed: false,
            };
        }
        TouchEffect::None
    }

    fn on_drag(
        &mut self,
        delta: (i32, i32),
        phase: PhaseKind,
        time_ms: i64,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
    ) -> Option<TouchEffect> {
        match phase {
            PhaseKind::Begin => {
                self.drag_start_pos = Some((self.x, self.y));
                self.pending_tap = None;
                self.last_preview_ms = None;
                if self.zoom > 1.0 {
                    self.ensure_preview(w, h);
                    self.minimap.dragging = true;
                }
                self.on_drag_move(delta, time_ms, fonts, w, h, true)
            }
            PhaseKind::Move => self.on_drag_move(delta, time_ms, fonts, w, h, false),
            PhaseKind::End => {
                let start = self.drag_start_pos.take();
                self.minimap.dragging = false;
                if self.zoom <= 1.0 {
                    None // a fit drag that was not a swipe changes nothing
                } else {
                    // Land exactly on the release point (the up
                    // message can carry movement past the last
                    // move), then render sharply once.
                    if let Some(start) = start {
                        self.drag_to(start, delta, w, h);
                    }
                    Some(self.final_present(fonts, w, h, MODE_CONTENT, true))
                }
            }
        }
    }

    fn on_drag_move(
        &mut self,
        delta: (i32, i32),
        time_ms: i64,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
        first: bool,
    ) -> Option<TouchEffect> {
        if self.zoom <= 1.0 {
            return None; // at fit a drag is a swipe candidate only
        }
        let start = self.drag_start_pos?;
        self.drag_to(start, delta, w, h);
        let due = first
            || self
                .last_preview_ms
                .is_none_or(|t| time_ms.saturating_sub(t) >= PREVIEW_INTERVAL_MS);
        if !due {
            return None;
        }
        self.last_preview_ms = Some(time_ms);
        let canvas = self.preview_canvas(fonts, w, h);
        Some(TouchEffect::Present {
            canvas,
            mode: MODE_UI,
            rect: Some((0, 0, w as i32, view_h(w, h) as i32)),
            place_changed: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn on_pinch(
        &mut self,
        centre: (f32, f32),
        scale: f32,
        phase: PhaseKind,
        time_ms: i64,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
        base: Option<&Canvas>,
    ) -> Option<TouchEffect> {
        match phase {
            PhaseKind::Begin => {
                // A pinch supersedes any drag: restore its start.
                if let Some(start) = self.drag_start_pos.take() {
                    self.x = start.0;
                    self.y = start.1;
                }
                self.pending_tap = None;
                self.pinch_start = Some(PinchStart {
                    zoom: self.zoom,
                    pos: (self.x, self.y),
                    centre,
                });
                self.last_bubble_ms = None;
                self.minimap.dragging = true;
                None
            }
            PhaseKind::Move => {
                let target = self.pinch_zoom(scale);
                let due = self
                    .last_bubble_ms
                    .is_none_or(|t| time_ms.saturating_sub(t) >= BUBBLE_INTERVAL_MS);
                if !due {
                    return None;
                }
                self.last_bubble_ms = Some(time_ms);
                let base = base?;
                let mut canvas = base.clone();
                let rect = draw_zoom_bubble(fonts, &mut canvas, w, h, target);
                Some(TouchEffect::Present {
                    canvas,
                    mode: MODE_UI,
                    rect: Some((rect.x, rect.y, rect.w, rect.h)),
                    place_changed: false,
                })
            }
            PhaseKind::End => {
                let start = self.pinch_start.take()?;
                self.minimap.dragging = false;
                // Restore the start, then settle at the final zoom
                // keeping the start-centre page point under the
                // lifting centre.
                self.zoom = start.zoom;
                self.x = start.pos.0;
                self.y = start.pos.1;
                let (old_scale, _) = self.eff_scale_for(self.page, start.zoom, w, h);
                let pt = (
                    (start.pos.0 + start.centre.0) / old_scale,
                    (start.pos.1 + start.centre.1) / old_scale,
                );
                let target = {
                    let z = (start.zoom * scale).clamp(1.0, MAX_ZOOM);
                    if z < SNAP_FIT_BELOW {
                        1.0
                    } else {
                        z
                    }
                };
                self.apply_zoom_at(target, pt, centre, w, h);
                Some(self.final_present(fonts, w, h, MODE_CONTENT, true))
            }
        }
    }

    /// Builds the final canvas for the current state and wraps it
    /// as a present effect.
    fn final_present(
        &mut self,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
        mode: i32,
        place_changed: bool,
    ) -> TouchEffect {
        // Sharp redraw after a drag: when the overscan rendered at
        // drag start still covers this exact view (same page and
        // zoom, integer-aligned), cropping it is pixel-identical to
        // re-rendering the region (preview_canvas redraws the strip
        // and page map over the crop). Otherwise render normally.
        let canvas = if self.zoom > 1.0 && self.preview_covers(w, h) {
            self.preview_canvas(fonts, w, h)
        } else {
            self.render(fonts, w, h).0
        };
        TouchEffect::Present {
            canvas,
            mode,
            rect: None,
            place_changed,
        }
    }

    /// A single tap's action (also the app's direct `on_tap` path):
    /// strip buttons, map button, map tap, else step left/right.
    pub fn tap(&mut self, x: i32, y: i32, fonts: &mut Fonts, w: u32, h: u32) -> TouchEffect {
        if self.map_button_contains(x, y) {
            self.minimap.enabled = !self.minimap.enabled;
            return self.final_present(fonts, w, h, MODE_UI, true);
        }
        if let Some(hits) = self.last_hits {
            if hits.strip.contains(x, y) {
                if hits.home.contains(x, y) {
                    return TouchEffect::GoHome;
                }
                let changed = if hits.trim.contains(x, y) {
                    self.toggle_trim(w, h);
                    true
                } else if hits.minus.contains(x, y) {
                    self.zoom_step(-1, w, h)
                } else if hits.plus.contains(x, y) {
                    self.zoom_step(1, w, h)
                } else {
                    false
                };
                return if changed {
                    self.final_present(fonts, w, h, MODE_UI, true)
                } else {
                    TouchEffect::None
                };
            }
        }
        if self.in_minimap_thumb(x, y) {
            self.move_view_to_minimap_point(x, y, w, h);
            return self.final_present(fonts, w, h, MODE_CONTENT, true);
        }
        let moved = if x < w as i32 / 3 {
            self.prev(w, h)
        } else {
            self.next(w, h)
        };
        if moved {
            self.final_present(fonts, w, h, self.turn_mode(), true)
        } else {
            TouchEffect::None
        }
    }

    /// Double tap: fit → 2× at the point; zoomed → back to fit.
    pub fn double_tap(&mut self, x: i32, y: i32, fonts: &mut Fonts, w: u32, h: u32) -> TouchEffect {
        if self.zoom <= 1.0 {
            self.set_zoom_at(2.0, (x as f32, y as f32), w, h);
        } else {
            self.set_zoom_at(1.0, (x as f32, y as f32), w, h);
        }
        self.final_present(fonts, w, h, MODE_CONTENT, true)
    }

    // ------------------------------------------------------------ map

    pub fn minimap_visible_at(&self, now_ms: u64) -> bool {
        self.zoom > 1.0 && self.minimap.visible_at(now_ms)
    }

    fn minimap_visible_now(&self) -> bool {
        self.minimap_visible_at(crate::state::now_ms())
    }

    /// The strip Map button rect as last drawn.
    pub fn map_button_rect(&self) -> Option<Rect> {
        self.map_button
    }

    pub fn map_button_contains(&self, x: i32, y: i32) -> bool {
        self.map_button.is_some_and(|r| r.contains(x, y))
    }

    /// Toggles the map for good (strip button); remembered in the
    /// place. Returns the new enabled state.
    pub fn toggle_minimap(&mut self) -> bool {
        self.minimap.enabled = !self.minimap.enabled;
        self.minimap.enabled
    }

    /// Thumb rect for the current page/screen. None unless zoomed.
    pub fn minimap_thumb(&mut self, w: u32, h: u32) -> Option<Rect> {
        if self.zoom <= 1.0 {
            return None;
        }
        let (bw, bh) = self.box_pt_current();
        let top = crate::reader_view::strip_top(w, h);
        Some(minimap::layout(w, h, top, bw / bh.max(1.0)).1)
    }

    fn in_minimap_thumb(&self, x: i32, y: i32) -> bool {
        self.minimap_visible_now() && self.map_thumb.is_some_and(|r| r.contains(x, y))
    }

    /// Centres the view on a map point (tap or drag position).
    pub fn move_view_to_minimap_point(&mut self, x: i32, y: i32, w: u32, h: u32) {
        let Some(thumb) = self.minimap_thumb(w, h) else {
            return;
        };
        let Ok((bw, bh)) = self.box_pt(self.page) else {
            return;
        };
        let (s, _) = self.eff_scale_for(self.page, self.zoom, w, h);
        let pos = minimap::pos_for_point(
            thumb,
            (bw * s, bh * s),
            (w as f32, view_h(w, h) as f32),
            x,
            y,
        );
        self.x = pos.0;
        self.y = pos.1;
        self.preview = None;
        self.note_move();
    }

    /// Map drag: reposition the view on the finger, show cheap
    /// previews while moving (throttled), and render sharply
    /// once on release.
    #[allow(clippy::too_many_arguments)]
    fn on_minimap_drag(
        &mut self,
        x: i32,
        y: i32,
        phase: PhaseKind,
        fonts: &mut Fonts,
        w: u32,
        h: u32,
        time_ms: i64,
    ) -> Option<TouchEffect> {
        self.minimap_dragging = true;
        self.minimap.dragging = true;
        self.move_view_to_minimap_point(x, y, w, h);
        if phase == PhaseKind::End {
            self.minimap_dragging = false;
            self.minimap.dragging = false;
            return Some(self.final_present(fonts, w, h, MODE_CONTENT, true));
        }
        let due = self
            .last_preview_ms
            .is_none_or(|t| time_ms.saturating_sub(t) >= PREVIEW_INTERVAL_MS);
        if !due {
            return None;
        }
        self.last_preview_ms = Some(time_ms);
        self.ensure_preview(w, h);
        let canvas = self.preview_canvas(fonts, w, h);
        Some(TouchEffect::Present {
            canvas,
            mode: MODE_UI,
            rect: Some((0, 0, w as i32, view_h(w, h) as i32)),
            place_changed: false,
        })
    }

    // ------------------------------------------------------------ preview

    /// True when the cached overscan fully covers the current
    /// view (so a preview crop needs no fallback render).
    /// Crop offset of the current view inside the overscan, on the
    /// same integer pixel grid `render_region` rounds to (so a crop
    /// is pixel-identical to rendering the view directly).
    fn preview_offset(&self) -> Option<(i32, i32)> {
        let p = self.preview.as_ref()?;
        if p.page != self.page || (p.zoom - self.zoom).abs() >= 0.001 {
            return None;
        }
        Some((
            self.x.round() as i32 - p.origin.0.round() as i32,
            self.y.round() as i32 - p.origin.1.round() as i32,
        ))
    }

    fn preview_covers(&self, w: u32, h: u32) -> bool {
        let Some((sx, sy)) = self.preview_offset() else {
            return false;
        };
        let Some(p) = &self.preview else {
            return false;
        };
        sx >= 0
            && sy >= 0
            && sx + w as i32 <= p.img.w as i32
            && sy + view_h(w, h) as i32 <= p.img.h as i32
    }

    /// Renders (once per page/zoom, and again when the view moves
    /// out of the cached overscan) a region around the view so
    /// drag previews are pixel shifts, not re-renders.
    fn ensure_preview(&mut self, w: u32, h: u32) {
        if self.zoom <= 1.0 {
            return;
        }
        if self.preview_covers(w, h) {
            return;
        }
        let vh = view_h(w, h);
        let (mx, my) = (w as f32 / 4.0, vh as f32 / 4.0);
        let (pw, ph) = (
            (w as f32 + 2.0 * mx).round() as u32,
            (vh as f32 + 2.0 * my).round() as u32,
        );
        if pw > folio_pdf::MAX_DIM || ph > folio_pdf::MAX_DIM {
            return;
        }
        let origin = (self.x - mx, self.y - my);
        let (_, zoom) = self.eff_scale_for(self.page, self.zoom, w, h);
        if let Ok(v) =
            self.pdf
                .render_region(self.page, zoom, origin.0, origin.1, pw, ph, self.trimmed)
        {
            self.preview = Some(PreviewCache {
                img: v.image.clone(),
                origin,
                page: self.page,
                zoom: self.zoom,
            });
        }
    }

    /// Cheap drag preview: crop the overscan image at the current
    /// position, redraw the strip. Falls back to the fit/region
    /// render when no overscan is cached.
    pub fn preview_canvas(&mut self, fonts: &mut Fonts, w: u32, h: u32) -> Canvas {
        let vh = view_h(w, h);
        let mut canvas = Canvas::new(w, h);
        let drawn = match (&self.preview, self.preview_offset()) {
            (Some(p), Some((sx, sy))) if self.preview_covers(w, h) => {
                paste_crop(&mut canvas, &p.img, sx, sy, 0, 0, w, vh)
            }
            _ => false,
        };
        if !drawn {
            // No usable overscan: present the real render instead.
            let (c, _) = self.render(fonts, w, h);
            return c;
        }
        let hits = crate::reader_view::draw_pdf_tools(
            fonts,
            &mut canvas,
            w,
            h,
            self.trimmed,
            self.minimap.enabled,
            &self.place_label(),
            &self.level_label(),
            self.zoom > 1.0,
            self.zoom < MAX_ZOOM - 0.001,
        );
        self.map_button = Some(hits.map);
        self.last_hits = Some(hits);
        self.draw_minimap_on(&mut canvas, fonts, w, h);
        canvas
    }

    // ------------------------------------------------------------ render

    /// Renders the current view and the bottom strip onto a full
    /// canvas, plus the page map (when visible) and its strip
    /// toggle button.
    pub fn render(&mut self, fonts: &mut Fonts, w: u32, h: u32) -> (Canvas, PdfToolsHits) {
        let vh = view_h(w, h);
        let mut canvas = Canvas::new(w, h);
        let (view, off) = if self.zoom <= 1.0 {
            let e = edge(w);
            let (fw, fh) = (
                w.saturating_sub(2 * e).max(1),
                vh.saturating_sub(2 * e).max(1),
            );
            (self.pdf.render_fit(self.page, fw, fh, self.trimmed), e)
        } else {
            let (_, zoom) = self.eff_scale_for(self.page, self.zoom, w, h);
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
            self.minimap.enabled,
            &self.place_label(),
            &self.level_label(),
            self.zoom > 1.0,
            self.zoom < MAX_ZOOM - 0.001,
        );
        self.map_button = Some(hits.map);
        self.last_hits = Some(hits);
        self.draw_minimap_on(&mut canvas, fonts, w, h);
        (canvas, hits)
    }

    /// Draws the page map (thumbnail + view frame) when visible.
    /// When hidden it draws nothing: callers pass a canvas that
    /// already carries the page under the cell (the full render
    /// and the preview both draw the page first), so the cell
    /// area correctly shows the page again.
    pub fn draw_minimap_on(&mut self, canvas: &mut Canvas, fonts: &mut Fonts, w: u32, h: u32) {
        let _ = fonts;
        let (bw, bh) = self.box_pt_current();
        let top = crate::reader_view::strip_top(w, h);
        let (footprint, thumb) = minimap::layout(w, h, top, bw / bh.max(1.0));
        self.map_cell = Some(footprint);
        self.map_thumb = Some(thumb);
        if !self.minimap_visible_at(crate::state::now_ms()) {
            self.map_shown = false;
            return;
        }
        self.map_shown = true;
        // White halo around the outside, then the full 4 px black
        // outline. The thumbnail is pasted only inside the
        // outline (its rect is already inset), so it can never
        // paint over the border.
        canvas.fill_rect(
            footprint.x,
            footprint.y,
            footprint.w as u32,
            footprint.h as u32,
            255,
        );
        let outline = minimap::inset(footprint, minimap::halo_px(w));
        for t in 0..minimap::outline_px(w) {
            canvas.fill_rect(outline.x, outline.y + t, outline.w as u32, 1, 0);
            canvas.fill_rect(
                outline.x,
                outline.y + outline.h - 1 - t,
                outline.w as u32,
                1,
                0,
            );
            canvas.fill_rect(outline.x + t, outline.y, 1, outline.h as u32, 0);
            canvas.fill_rect(
                outline.x + outline.w - 1 - t,
                outline.y,
                1,
                outline.h as u32,
                0,
            );
        }
        // Thumbnail (folio-pdf fit keeps the page shape inside).
        if let Ok(v) = self.pdf.render_fit(
            self.page,
            thumb.w.max(1) as u32,
            thumb.h.max(1) as u32,
            self.trimmed,
        ) {
            paste(canvas, &v.image, thumb.x as u32, thumb.y as u32);
        }
        // View frame (5px at full size).
        let (s, _) = self.eff_scale_for(self.page, self.zoom, w, h);
        let frame = minimap::view_frame(
            thumb,
            (bw * s, bh * s),
            (self.x, self.y),
            (w as f32, view_h(w, h) as f32),
        );
        let t = ((5.0 * w as f32 / 1404.0).round() as i32).clamp(1, 8);
        for k in 0..t {
            canvas.fill_rect(
                frame.x + k,
                frame.y + k,
                (frame.w - 2 * k).max(0) as u32,
                1,
                0,
            );
            canvas.fill_rect(
                frame.x + k,
                frame.y + frame.h - 1 - k,
                (frame.w - 2 * k).max(0) as u32,
                1,
                0,
            );
            canvas.fill_rect(
                frame.x + k,
                frame.y + k,
                1,
                (frame.h - 2 * k).max(0) as u32,
                0,
            );
            canvas.fill_rect(
                frame.x + frame.w - 1 - k,
                frame.y + k,
                1,
                (frame.h - 2 * k).max(0) as u32,
                0,
            );
        }
    }
}

/// "2×" / "1.8×" — integers without a decimal point.
fn zoom_label(zoom: f32) -> String {
    if (zoom - zoom.round()).abs() < 0.001 {
        format!("{}×", zoom.round() as i32)
    } else {
        format!("{zoom:.1}×")
    }
}

/// The pinch bubble: a small black lozenge at screen centre with
/// the zoom level ("1.8×"). Returns its rect.
pub fn draw_zoom_bubble(fonts: &mut Fonts, canvas: &mut Canvas, w: u32, h: u32, zoom: f32) -> Rect {
    let s = (w as f32 / 1404.0).clamp(0.25, 1.25);
    let bw = (330.0 * s).round() as i32;
    let bh = (104.0 * s).round() as i32;
    let size = (56.0 * s).max(20.0);
    let label = zoom_label(zoom);
    let tw = fonts.measure_text(folio_layout::Face::SansBold, size, &label);
    let bw = (tw as i32 + (56.0 * s).round() as i32).max(bw.min(400));
    let rect = Rect::new(
        (w as i32 - bw) / 2,
        (view_h(w, h) as i32 - bh) / 2,
        bw,
        bh.max(40),
    );
    // Pill: a middle band with a filled disc at each end.
    let r = rect.h / 2;
    canvas.fill_rect(
        rect.x + r,
        rect.y,
        (rect.w - 2 * r).max(0) as u32,
        rect.h as u32,
        0,
    );
    let mid_y = rect.y as f32 + rect.h as f32 / 2.0;
    crate::draw::circle_fill(canvas, rect.x as f32 + r as f32, mid_y, r as f32, 0);
    crate::draw::circle_fill(
        canvas,
        rect.x as f32 + (rect.w - r) as f32,
        mid_y,
        r as f32,
        0,
    );
    let (cx, cy) = rect.centre();
    fonts.draw_text_ink(
        canvas,
        folio_layout::Face::SansBold,
        size,
        cx as f32 - tw / 2.0,
        cy as f32 + size * 0.35,
        &label,
        255,
    );
    rect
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

/// Copies the `w`x`h` window of `img` starting at (`sx`, `sy`) onto
/// `canvas` at (`dx`, `dy`). False when the source window is empty.
#[allow(clippy::too_many_arguments)]
fn paste_crop(
    canvas: &mut Canvas,
    img: &GrayImage,
    sx: i32,
    sy: i32,
    dx: i32,
    dy: i32,
    w: u32,
    h: u32,
) -> bool {
    let mut drawn = false;
    for row in 0..h as i32 {
        let src_y = sy + row;
        if src_y < 0 || src_y >= img.h as i32 {
            continue;
        }
        let dst_y = dy + row;
        if dst_y < 0 || dst_y >= canvas.height as i32 {
            continue;
        }
        let src_x0 = sx.max(0);
        let dst_x0 = dx + (src_x0 - sx);
        if dst_x0 < 0 {
            continue;
        }
        let n = ((w as i32 - (src_x0 - sx).max(0))
            .min(img.w as i32 - src_x0)
            .min(canvas.width as i32 - dst_x0))
        .max(0) as usize;
        if n == 0 {
            continue;
        }
        let from = (src_y as usize * img.w as usize) + src_x0 as usize;
        let to = (dst_y as usize * canvas.width as usize) + dst_x0 as usize;
        if let (Some(d), Some(s)) = (
            canvas.pixels.get_mut(to..to + n),
            img.pixels.get(from..from + n),
        ) {
            d.copy_from_slice(s);
            drawn = true;
        }
    }
    drawn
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

/// Saved zoom (times 100) -> nearest named level index; 0 = fit.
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
    use crate::proto::{PHASE_DOWN as D, PHASE_MOVE as M, PHASE_UP as U};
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
        let mut backward = vec![(r.page(), r.pos())];
        while r.prev(700, 900) {
            backward.push((r.page(), r.pos()));
        }
        backward.reverse();
        assert_eq!(backward, forward, "prev is the exact reverse of next");
        assert!(!r.prev(700, 900));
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
        r.zoom_step(1, 700, 900);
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
        // Continuous zoom round-trips through the place.
        let mut r4_far = {
            let (mut rr, dd) = open_fixture(&Place::default());
            rr.set_zoom_at(1.8, (200.0, 200.0), 700, 900);
            let p = rr.place();
            assert_eq!(p.pdf_zoom, 180);
            let (rr2, dd2) = open_fixture(&p);
            assert!((rr2.zoom() - 1.8).abs() < 0.011, "{}", rr2.zoom());
            (rr, dd, dd2)
        };
        let _ = &mut r4_far;
        // A corrupt/oversized saved place clamps instead of panicking.
        let wild = Place {
            spine: 9999,
            block: 0,
            ch: 0,
            label: String::new(),
            pdf_zoom: 9999,
            pdf_x: 4_000_000,
            pdf_y: 4_000_000,
            pdf_map: None,
            two_pages: false,
            read: None,
        };
        let (mut r3, _d3) = open_fixture(&wild);
        assert_eq!(r3.page(), 2, "clamped to the last page");
        assert_eq!(r3.zoom(), 4.0, "clamped to the max zoom");
        let (mx, my) = r3.max_pos(2, r3.zoom(), 700, 900);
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
        assert!(r.next(700, 900));
        assert_eq!(r.page(), 1);
        assert!(r.next(700, 900));
        assert!(!r.prefetch_next(700, 900));
    }

    #[test]
    fn turn_mode_full_every_sixth_page_change() {
        let (mut r, _d) = open_fixture(&Place::default());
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
        assert!(r.map_button_contains(
            r.map_button_rect().unwrap().centre().0,
            r.map_button_rect().unwrap().centre().1
        ));
        // The Map button must not cover the + or − icons.
        let (px, py) = hits.plus.centre();
        let (mx, my) = hits.minus.centre();
        assert!(!r.map_button_contains(px, py), "+ centre inside Map button");
        assert!(!r.map_button_contains(mx, my), "- centre inside Map button");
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

    #[test]
    fn pinch_zoom_keeps_the_point_under_the_centre() {
        let (mut r, _d) = open_fixture(&Place::default());
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900); // 2x, pos (0,0)
        let centre = (250.0, 300.0);
        let (s_old, _) = r.eff_scale_for(0, r.zoom(), 700, 900);
        let before = (
            (r.pos().0 + centre.0) / s_old,
            (r.pos().1 + centre.1) / s_old,
        );
        r.set_zoom_at(3.0, centre, 700, 900);
        let (s_new, _) = r.eff_scale_for(0, r.zoom(), 700, 900);
        let after = (
            (r.pos().0 + centre.0) / s_new,
            (r.pos().1 + centre.1) / s_new,
        );
        assert!((after.0 - before.0).abs() < 0.6, "{before:?} -> {after:?}");
        assert!((after.1 - before.1).abs() < 0.6);
        // Below 1.1 snaps to fit wherever the fingers were.
        r.set_zoom_at(1.05, centre, 700, 900);
        assert_eq!(r.zoom(), 1.0);
        assert_eq!(r.pos(), (0.0, 0.0));
        // And the bubble value clamps at 4.
        r.set_zoom_at(2.0, centre, 700, 900);
        assert_eq!(r.zoom(), 2.0);
    }

    #[test]
    fn drag_follows_the_finger_and_clamps_at_edges() {
        let (mut r, _d) = open_fixture(&Place::default());
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        let start = r.pos();
        r.drag_to(start, (-120, 40), 700, 900); // finger left+down: page follows
        let (x1, y1) = r.pos();
        assert!(
            x1 >= start.0 + 100.0 && y1 <= start.1,
            "moved {start:?} -> ({x1}, {y1})"
        );
        // Huge drags clamp inside the page, never turn it.
        r.drag_to(start, (9000, 9000), 700, 900);
        assert_eq!(r.pos(), (0.0, 0.0));
        r.drag_to(start, (-9000, -9000), 700, 900);
        let (mx, my) = r.max_pos(0, r.zoom(), 700, 900);
        assert_eq!(r.pos(), (mx, my));
        assert_eq!(r.page(), 0, "dragging past an edge does not turn");
    }

    #[allow(clippy::too_many_arguments)]
    fn touch(
        r: &mut PdfReader,
        fonts: &mut Fonts,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        t: i64,
        base: Option<&Canvas>,
    ) -> TouchEffect {
        r.on_touch(phase, id, x, y, t, fonts, 700, 900, base)
    }

    fn tap_msgs(
        r: &mut PdfReader,
        fonts: &mut Fonts,
        x: i32,
        y: i32,
        t: i64,
        base: Option<&Canvas>,
    ) -> TouchEffect {
        let e1 = touch(r, fonts, D, 1, x, y, t, base);
        assert!(
            matches!(e1, TouchEffect::None),
            "down alone presents nothing"
        );
        touch(r, fonts, U, 1, x, y, t + 80, base)
    }

    #[test]
    fn swipe_at_fit_turns_pages_vertical_does_nothing() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        // Fast flick left (slow enough to cross drag threshold,
        // fast enough to be a swipe).
        touch(&mut r, &mut fonts, D, 1, 600, 400, 0, None);
        touch(&mut r, &mut fonts, M, 1, 400, 405, 60, None);
        let e = touch(&mut r, &mut fonts, U, 1, 350, 405, 120, None);
        assert!(matches!(
            e,
            TouchEffect::Present {
                place_changed: true,
                ..
            }
        ));
        assert_eq!(r.page(), 1);
        // Vertical flick: nothing, no present.
        touch(&mut r, &mut fonts, D, 1, 350, 300, 1000, None);
        touch(&mut r, &mut fonts, M, 1, 355, 550, 1060, None);
        let e = touch(&mut r, &mut fonts, U, 1, 355, 650, 1120, None);
        assert!(matches!(e, TouchEffect::None));
        assert_eq!(r.page(), 1);
    }

    #[test]
    fn single_tap_waits_for_the_double_tap_window() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        // One tap: held, nothing presents, page unchanged...
        let e = tap_msgs(&mut r, &mut fonts, 600, 500, 0, None);
        assert!(matches!(e, TouchEffect::None));
        assert_eq!(r.page(), 0);
        // ...until the 300 ms window expires via poll().
        let e = r.poll(
            &mut fonts,
            700,
            900,
            Instant::now() + Duration::from_millis(400),
        );
        assert!(matches!(
            e,
            TouchEffect::Present {
                place_changed: true,
                ..
            }
        ));
        assert_eq!(r.page(), 1, "single tap turned the page after the delay");
        // Two taps inside the window: double tap zooms, no turn.
        let e = tap_msgs(&mut r, &mut fonts, 600, 500, 10_000, None);
        assert!(matches!(e, TouchEffect::None));
        let e = tap_msgs(&mut r, &mut fonts, 610, 505, 10_150, None);
        assert!(matches!(e, TouchEffect::Present { .. }));
        assert_eq!(r.page(), 1, "double tap did not turn");
        assert!(
            (r.zoom() - 2.0).abs() < 0.01,
            "zoomed to 2x at fit: {}",
            r.zoom()
        );
        // Double tap again (zoomed): back to fit.
        tap_msgs(&mut r, &mut fonts, 300, 400, 20_000, None);
        let e = tap_msgs(&mut r, &mut fonts, 300, 400, 20_150, None);
        assert!(matches!(e, TouchEffect::Present { .. }));
        assert_eq!(r.zoom(), 1.0);
    }

    #[test]
    fn pinch_bubble_is_throttled_to_four_per_second() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        let (base, _) = r.render(&mut fonts, 700, 900);
        touch(&mut r, &mut fonts, D, 1, 250, 400, 0, Some(&base));
        touch(&mut r, &mut fonts, D, 2, 450, 400, 10, Some(&base)); // pinch begin
        let mut bubbles = 0;
        let mut last_t = 10;
        for (t, x2) in [(60, 500), (160, 550), (300, 600), (420, 650), (700, 700)] {
            let e = touch(&mut r, &mut fonts, M, 2, x2, 400, t, Some(&base));
            if matches!(e, TouchEffect::Present { mode: MODE_UI, .. }) {
                bubbles += 1;
                assert!(
                    t - last_t >= 250 || bubbles == 1,
                    "bubble at {t} too soon after {last_t}"
                );
                last_t = t;
            }
        }
        assert!((2..=3).contains(&bubbles), "throttled bubbles: {bubbles}");
        // Release: one clean render, zoom applied (start dist 200,
        // final dist 450 -> 2.25x, snapped/clamped as fitted).
        let e = touch(&mut r, &mut fonts, U, 2, 700, 400, 800, Some(&base));
        assert!(matches!(
            e,
            TouchEffect::Present {
                mode: MODE_CONTENT,
                place_changed: true,
                ..
            }
        ));
        assert!(r.zoom() > 1.8, "pinch zoomed: {}", r.zoom());
        touch(&mut r, &mut fonts, U, 1, 250, 400, 850, Some(&base));
    }

    #[test]
    fn drag_preview_is_cheap_and_final_render_matches() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        r.ensure_preview(700, 900);
        assert!(r.preview.is_some(), "overscan rendered");
        let t = Instant::now();
        let preview = r.preview_canvas(&mut fonts, 700, 900);
        let preview_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let (full, _) = r.render(&mut fonts, 700, 900);
        let render_ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!(
            "drag preview {preview_ms:.2} ms vs final render {render_ms:.2} ms (700x900, debug)"
        );
        // At the same position the preview crop equals the full
        // render over the page area, except inside the page map
        // cell (previews do not redraw the map; finals do).
        let vh = view_h(700, 900) as usize;
        let cell = r.map_cell;
        let mut diff = 0u64;
        let mut compared = 0u64;
        for y in 0..vh {
            for x in 0..700u32 {
                if let Some(c) = cell {
                    if x >= c.x.max(0) as u32
                        && x < (c.x + c.w).max(0) as u32
                        && (y as i32) >= c.y
                        && (y as i32) < c.y + c.h
                    {
                        continue;
                    }
                }
                let i = y * 700 + x as usize;
                diff += (preview.pixels[i] as i64 - full.pixels[i] as i64).unsigned_abs();
                compared += 1;
            }
        }
        assert!(
            diff <= compared,
            "preview differs from render by {diff} over {compared} px"
        );
        assert!(
            r.cache_bytes() <= PDF_CACHE_BYTES,
            "cap holds: {}",
            r.cache_bytes()
        );
    }

    #[test]
    fn sharp_redraw_after_drag_reuses_overscan_pixel_identically() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        r.next(700, 900); // movement: page map up, overscan state fresh
        r.ensure_preview(700, 900);
        assert!(r.preview.is_some(), "overscan rendered");
        // A fractional drag ending inside the overscan.
        r.x += 37.6;
        r.y += 21.3;
        assert!(r.preview_covers(700, 900), "overscan still covers");
        let sharp = match r.final_present(&mut fonts, 700, 900, MODE_CONTENT, true) {
            TouchEffect::Present { canvas, .. } => canvas,
            other => panic!("expected present, got {other:?}"),
        };
        let (full, _) = r.render(&mut fonts, 700, 900);
        let vh = view_h(700, 900) as usize;
        let cell = r.map_cell;
        for y in 0..vh {
            for x in 0..700u32 {
                if let Some(c) = cell {
                    if x >= c.x.max(0) as u32
                        && x < (c.x + c.w).max(0) as u32
                        && (y as i32) >= c.y
                        && (y as i32) < c.y + c.h
                    {
                        continue;
                    }
                }
                let i = y * 700 + x as usize;
                assert_eq!(
                    sharp.pixels[i], full.pixels[i],
                    "overscan crop differs from sharp render at ({x},{y})"
                );
            }
        }
    }

    #[test]
    fn map_button_sits_between_trim_and_page_number() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        for (w, h) in [(1404u32, 1872u32), (700, 900)] {
            let (canvas, hits) = r.render(&mut fonts, w, h);
            let map = r.map_button_rect().expect("map button drawn");
            // One source: the reader's tap area is the strip's.
            assert_eq!(map, hits.map, "one tap area for drawing and hits");
            let (mcx, _) = map.centre();
            // Order in the row: Home, Margins, Map, page number,
            // then − level + together at the right.
            assert!(
                hits.trim.x + hits.trim.w <= map.x,
                "Map after Margins: {map:?}"
            );
            assert!(
                map.x + map.w <= hits.minus.x,
                "Map before the zoom control: {map:?}"
            );
            assert_eq!(map.y, hits.trim.y);
            assert_eq!(map.h, hits.trim.h);
            // It covers no other control.
            for (name, hit) in [
                ("home", hits.home),
                ("trim", hits.trim),
                ("minus", hits.minus),
                ("plus", hits.plus),
            ] {
                let (x, y) = hit.centre();
                assert!(!map.contains(x, y), "{name} centre inside Map button");
            }
            // The whole row fits the strip in every state.
            assert!(
                hits.home.x >= 0 && hits.plus.x + hits.plus.w <= w as i32,
                "{hits:?}"
            );
            assert!(mcx > hits.trim.centre().0 && mcx < hits.minus.x);
            // Selected while the map is on (the default): a thick bar
            // under the label, inside the button's lower half.
            let bar_y = map.y + map.h * 3 / 4;
            let bar = (map.x..map.x + map.w)
                .any(|x| canvas.pixels[(bar_y.max(0) as u32 * w + x.max(0) as u32) as usize] == 0);
            assert!(bar, "selected bar under Map at {w}x{h}");
        }
        // Toggled off: same rect, no bar (Normal style).
        r.toggle_minimap();
        let (canvas, hits) = r.render(&mut fonts, 1404, 1872);
        let map = hits.map;
        let bar_y = map.y + map.h * 3 / 4;
        let ink_row = (map.x..map.x + map.w)
            .filter(|x| canvas.pixels[(bar_y as u32 * 1404 + *x as u32) as usize] == 0)
            .count();
        assert!(
            (ink_row as i32) < map.w / 4,
            "no selected bar when off: {ink_row}"
        );
    }

    #[test]
    fn minimap_outline_is_complete_black_with_white_halo() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 1404, 1872);
        r.zoom_step(1, 1404, 1872);
        r.next(1404, 1872); // movement: the map is up
        let (canvas, _) = r.render(&mut fonts, 1404, 1872);
        let footprint = r.map_cell.expect("map footprint");
        let thumb = r.map_thumb.expect("map thumb");
        let halo = minimap::halo_px(1404);
        let t = minimap::outline_px(1404);
        assert_eq!((halo, t), (8, 4));
        let outline = minimap::inset(footprint, halo);
        let px = |x: i32, y: i32| canvas.pixels[y as usize * 1404 + x as usize];
        // Every pixel of the 4 px outline band is black — the
        // thumbnail must not paint over any side of it.
        for y in outline.y..outline.y + outline.h {
            for x in outline.x..outline.x + outline.w {
                let band = x - outline.x < t
                    || outline.x + outline.w - 1 - x < t
                    || y - outline.y < t
                    || outline.y + outline.h - 1 - y < t;
                if band {
                    assert_eq!(px(x, y), 0, "outline pixel ({x},{y}) not black");
                }
            }
        }
        // The halo outside the outline is pure white, so the map
        // reads clearly over page text.
        for y in footprint.y..footprint.y + footprint.h {
            for x in footprint.x..footprint.x + footprint.w {
                let inside_outline = x >= outline.x
                    && x < outline.x + outline.w
                    && y >= outline.y
                    && y < outline.y + outline.h;
                if !inside_outline {
                    assert_eq!(px(x, y), 255, "halo pixel ({x},{y}) not white");
                }
            }
        }
        // Thumbnail and view frame stay inside the outline.
        assert!(thumb.x >= outline.x + t && thumb.y >= outline.y + t);
        assert!(thumb.x + thumb.w <= outline.x + outline.w - t);
        assert!(thumb.y + thumb.h <= outline.y + outline.h - t);
        let (bw, bh) = r.box_pt_current();
        let (s, _) = r.eff_scale_for(r.page(), r.zoom(), 1404, 1872);
        let (posx, posy) = r.pos();
        let frame = minimap::view_frame(
            thumb,
            (bw * s, bh * s),
            (posx, posy),
            (1404.0, view_h(1404, 1872) as f32),
        );
        assert!(frame.x >= outline.x && frame.y >= outline.y);
        assert!(frame.x + frame.w <= outline.x + outline.w);
        assert!(frame.y + frame.h <= outline.y + outline.h);
    }

    #[test]
    fn minimap_toggle_tap_moves_view_and_hides() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        r.next(700, 900); // a movement: map becomes visible
        assert!(r.minimap_visible_at(crate::state::now_ms()));
        let (canvas, _) = r.render(&mut fonts, 700, 900);
        let thumb = r.minimap_thumb(700, 900).expect("thumb while zoomed");
        // The thumbnail region of the rendered canvas is not blank.
        let cell = r.map_cell.unwrap();
        assert!(canvas.pixels.iter().any(|&v| v < 128));
        assert!(cell.contains(thumb.x, thumb.y));
        // Tap the map's top-left corner: view jumps to the start.
        let e = r.tap(thumb.x + 2, thumb.y + 2, &mut fonts, 700, 900);
        assert!(matches!(e, TouchEffect::Present { .. }));
        assert_eq!(r.pos().0, 0.0, "view at page start x");
        // Toggle button hides it for good (and remembers in place).
        let b = r.map_button_rect().unwrap();
        let e = r.tap(b.centre().0, b.centre().1, &mut fonts, 700, 900);
        assert!(matches!(
            e,
            TouchEffect::Present {
                place_changed: true,
                ..
            }
        ));
        assert!(!r.minimap_visible_at(crate::state::now_ms()));
        assert_eq!(r.place().pdf_map, Some(false));
        // Toggling back shows it again on the next movement.
        let e = r.tap(b.centre().0, b.centre().1, &mut fonts, 700, 900);
        assert!(matches!(e, TouchEffect::Present { .. }));
        assert!(r.minimap_visible_at(crate::state::now_ms()));
    }

    #[test]
    fn long_gesture_session_leaves_panel_equal_to_canvas() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        let (mut panel, _) = r.render(&mut fonts, 700, 900);
        let apply = |panel: &mut Canvas, e: &TouchEffect| {
            if let TouchEffect::Present { canvas, rect, .. } = e {
                match rect {
                    Some(rect) => {
                        let (x, y, rw, rh) = *rect;
                        for row in 0..rh.max(0) as u32 {
                            let (px, py) = (x, y + row as i32);
                            if px < 0
                                || py < 0
                                || px + rw > canvas.width as i32
                                || py >= canvas.height as i32
                            {
                                continue;
                            }
                            let from = (py as usize * canvas.width as usize) + px as usize;
                            panel.pixels[from..from + rw as usize]
                                .copy_from_slice(&canvas.pixels[from..from + rw as usize]);
                        }
                    }
                    None => panel.pixels.copy_from_slice(&canvas.pixels),
                }
            }
        };
        // Tap right (held), expire -> page 2 final.
        let e = tap_msgs(&mut r, &mut fonts, 600, 500, 0, Some(&panel.clone()));
        apply(&mut panel, &e);
        let e = r.poll(
            &mut fonts,
            700,
            900,
            Instant::now() + Duration::from_millis(400),
        );
        apply(&mut panel, &e);
        assert_eq!(r.page(), 1);
        // Double tap -> 2x.
        let base = panel.clone();
        let e = tap_msgs(&mut r, &mut fonts, 300, 400, 10_000, Some(&base));
        apply(&mut panel, &e);
        let base = panel.clone();
        let e = tap_msgs(&mut r, &mut fonts, 300, 400, 10_150, Some(&base));
        apply(&mut panel, &e);
        // Drag with previews.
        let mut base = panel.clone();
        let mut t = 20_000;
        let e = touch(&mut r, &mut fonts, D, 1, 400, 400, t, Some(&base));
        apply(&mut panel, &e);
        for (x, y) in [(350, 420), (300, 440), (250, 460), (220, 470)] {
            t += 200;
            base = panel.clone();
            let e = touch(&mut r, &mut fonts, M, 1, x, y, t, Some(&base));
            apply(&mut panel, &e);
        }
        t += 200;
        base = panel.clone();
        let e = touch(&mut r, &mut fonts, U, 1, 220, 470, t, Some(&base));
        apply(&mut panel, &e);
        // Pinch out to ~1.2x then back in.
        base = panel.clone();
        touch(&mut r, &mut fonts, D, 1, 250, 400, t + 1000, Some(&base));
        let e = touch(&mut r, &mut fonts, D, 2, 450, 400, t + 1010, Some(&base));
        apply(&mut panel, &e);
        base = panel.clone();
        let e = touch(&mut r, &mut fonts, M, 2, 400, 400, t + 1300, Some(&base));
        apply(&mut panel, &e);
        base = panel.clone();
        let e = touch(&mut r, &mut fonts, U, 2, 400, 400, t + 1400, Some(&base));
        apply(&mut panel, &e);
        base = panel.clone();
        let e = touch(&mut r, &mut fonts, U, 1, 250, 400, t + 1450, Some(&base));
        apply(&mut panel, &e);
        // Minimap tap (visible: last movement is fresh).
        if let Some(thumb) = r.minimap_thumb(700, 900) {
            let base = panel.clone();
            let e = tap_msgs(
                &mut r,
                &mut fonts,
                thumb.x + thumb.w / 3,
                thumb.y + thumb.h / 3,
                t + 5000,
                Some(&base),
            );
            apply(&mut panel, &e);
        }
        // One more tap-turn through the held-tap path.
        let base = panel.clone();
        let e = tap_msgs(&mut r, &mut fonts, 600, 500, t + 9000, Some(&base));
        apply(&mut panel, &e);
        let e = r.poll(
            &mut fonts,
            700,
            900,
            Instant::now() + Duration::from_millis(400),
        );
        apply(&mut panel, &e);
        let (expected, _) = r.render(&mut fonts, 700, 900);
        assert_eq!(
            panel.pixels, expected.pixels,
            "panel (all partials applied) equals the final canvas"
        );
        assert!(r.cache_bytes() <= PDF_CACHE_BYTES);
    }

    #[test]
    fn fast_flick_while_zoomed_renders_final_at_release_point() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900); // 2x at (0,0)
        let (base, _) = r.render(&mut fonts, 700, 900);
        touch(&mut r, &mut fonts, D, 1, 500, 400, 0, Some(&base));
        touch(&mut r, &mut fonts, M, 1, 400, 405, 50, Some(&base));
        touch(&mut r, &mut fonts, M, 1, 300, 405, 90, Some(&base));
        // Fast release: the recognizer calls this a swipe, but at
        // zoom it is a drag end — one sharp render, place saved.
        let e = touch(&mut r, &mut fonts, U, 1, 280, 405, 120, Some(&base));
        assert!(matches!(
            e,
            TouchEffect::Present {
                rect: None,
                place_changed: true,
                ..
            }
        ));
        assert_eq!(r.page(), 0, "zoomed flick must not turn the page");
        assert_eq!(r.pos(), (220.0, 0.0), "landed on the release delta");
    }

    #[test]
    fn drag_end_lands_on_release_point_not_last_move() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        touch(&mut r, &mut fonts, D, 1, 400, 400, 0, None);
        touch(&mut r, &mut fonts, M, 1, 350, 400, 100, None); // last move: -50
        let e = touch(&mut r, &mut fonts, U, 1, 300, 400, 1000, None); // up: -100, slow
        assert!(matches!(
            e,
            TouchEffect::Present {
                rect: None,
                place_changed: true,
                ..
            }
        ));
        assert_eq!(r.pos(), (100.0, 0.0));
    }

    #[test]
    fn drag_renders_are_bounded_and_track_the_newest_position() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        let (base, _) = r.render(&mut fonts, 700, 900);
        touch(&mut r, &mut fonts, D, 1, 400, 400, 0, Some(&base));
        let mut presents = 0u32;
        let mut last_x = 400;
        for i in 1..=120i64 {
            last_x = if i <= 100 {
                400 - i
            } else {
                300 + (i - 100) * 4
            };
            let e = touch(
                &mut r,
                &mut fonts,
                M,
                1,
                last_x as i32,
                400,
                i * 16,
                Some(&base),
            );
            if let TouchEffect::Present { place_changed, .. } = e {
                presents += 1;
                assert!(!place_changed, "previews never save the place");
            }
        }
        let e = touch(
            &mut r,
            &mut fonts,
            U,
            1,
            last_x as i32,
            400,
            120 * 16 + 500,
            Some(&base),
        );
        assert!(matches!(
            e,
            TouchEffect::Present {
                rect: None,
                place_changed: true,
                ..
            }
        ));
        // 120 moves over ~1.9 s of gesture time: previews at most
        // one per PREVIEW_INTERVAL_MS, plus the final render.
        assert!(
            presents <= 1 + 1920 / PREVIEW_INTERVAL_MS as u32 + 1,
            "drag queued {presents} preview renders"
        );
        // Position follows the newest cumulative delta from the
        // down point, not a sum of replayed increments.
        assert_eq!(r.pos().0, (400 - last_x) as f32);
    }

    #[test]
    fn minimap_drag_moves_view_and_renders_final_on_release() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        r.next(700, 900); // movement: map visible
        let (base, _) = r.render(&mut fonts, 700, 900);
        let thumb = r.map_thumb.expect("map drawn");
        let (bw, bh) = r.box_pt_current();
        let (s, _) = r.eff_scale_for(0, r.zoom(), 700, 900);
        // Drag inside the thumb: down near its centre, move to
        // its top-left corner area, release slowly.
        let (sx, sy) = (thumb.x + thumb.w / 2, thumb.y + thumb.h / 2);
        let (ex, ey) = (thumb.x + 4, thumb.y + 4);
        touch(&mut r, &mut fonts, D, 1, sx, sy, 0, Some(&base));
        touch(
            &mut r,
            &mut fonts,
            M,
            1,
            (sx + ex) / 2,
            sy,
            100,
            Some(&base),
        );
        touch(&mut r, &mut fonts, M, 1, ex, ey, 200, Some(&base));
        let expected = minimap::pos_for_point(
            thumb,
            (bw * s, bh * s),
            (700.0, view_h(700, 900) as f32),
            ex,
            ey,
        );
        let e = touch(&mut r, &mut fonts, U, 1, ex, ey, 1200, Some(&base));
        assert!(
            matches!(
                e,
                TouchEffect::Present {
                    rect: None,
                    place_changed: true,
                    ..
                }
            ),
            "release inside the map renders the page sharply: {e:?}"
        );
        assert_eq!(r.pos(), expected, "view centred where the finger ended");
    }

    #[test]
    fn minimap_expiry_repaints_the_page_not_a_white_patch() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900);
        let (mx, my) = r.max_pos(0, r.zoom(), 700, 900);
        r.drag_to((mx / 2.0, my / 2.0), (0, 0), 700, 900);
        r.minimap.note_movement(crate::state::now_ms());
        let (mut panel, _) = r.render(&mut fonts, 700, 900);
        assert!(panel.pixels.iter().any(|&v| v < 128));
        let cell = r.map_cell.expect("map cell");
        // Age the map out; poll must repaint the cell with the
        // page that was underneath, not blank it.
        r.minimap
            .note_movement(crate::state::now_ms().saturating_sub(10_000));
        let e = r.poll(&mut fonts, 700, 900, Instant::now());
        let rect = match e {
            TouchEffect::Present {
                canvas,
                rect: Some(rc),
                ..
            } => {
                for row in 0..rc.3.max(0) as u32 {
                    let py = rc.1 + row as i32;
                    if py < 0 || py >= canvas.height as i32 {
                        continue;
                    }
                    let from = (py as usize * canvas.width as usize) + rc.0 as usize;
                    panel.pixels[from..from + rc.2 as usize]
                        .copy_from_slice(&canvas.pixels[from..from + rc.2 as usize]);
                }
                rc
            }
            other => panic!("expiry presents the cell: {other:?}"),
        };
        assert_eq!(
            (rect.0, rect.1, rect.2, rect.3),
            (cell.x, cell.y, cell.w, cell.h)
        );
        let (expected, _) = r.render(&mut fonts, 700, 900);
        for row in 0..cell.h {
            let y = (cell.y + row) as usize;
            let from = y * 700 + cell.x as usize;
            assert_eq!(
                &panel.pixels[from..from + cell.w as usize],
                &expected.pixels[from..from + cell.w as usize],
                "cell row {row} after expiry"
            );
        }
    }

    #[test]
    fn pinch_release_clamps_zoom_and_snaps_to_fit() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900); // 2x
        let (base, _) = r.render(&mut fonts, 700, 900);
        // Pinch in to 0.4x of the start distance: 2 * 0.4 = 0.8,
        // below the snap threshold, so it settles at Fit.
        touch(&mut r, &mut fonts, D, 1, 250, 400, 0, Some(&base));
        touch(&mut r, &mut fonts, D, 2, 450, 400, 10, Some(&base));
        touch(&mut r, &mut fonts, M, 2, 330, 400, 100, Some(&base));
        let e = touch(&mut r, &mut fonts, U, 2, 330, 400, 200, Some(&base));
        assert!(matches!(
            e,
            TouchEffect::Present {
                place_changed: true,
                ..
            }
        ));
        assert_eq!(r.zoom(), 1.0, "snapped to fit");
        assert_eq!(r.pos(), (0.0, 0.0));
        touch(&mut r, &mut fonts, U, 1, 250, 400, 210, Some(&base));
        // Pinch out hard from Fit: clamps at MAX_ZOOM.
        touch(&mut r, &mut fonts, D, 1, 150, 400, 1000, Some(&base));
        touch(&mut r, &mut fonts, D, 2, 250, 400, 1010, Some(&base));
        touch(&mut r, &mut fonts, M, 2, 650, 400, 1100, Some(&base));
        touch(&mut r, &mut fonts, U, 2, 650, 400, 1200, Some(&base));
        assert_eq!(r.zoom(), MAX_ZOOM);
        touch(&mut r, &mut fonts, U, 1, 150, 400, 1210, Some(&base));
    }

    #[test]
    fn finger_lost_mid_pinch_restores_view_and_recovers() {
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        r.zoom_step(1, 700, 900);
        r.zoom_step(1, 700, 900); // 2x at (0,0)
        let (base, _) = r.render(&mut fonts, 700, 900);
        touch(&mut r, &mut fonts, D, 1, 250, 400, 0, Some(&base));
        touch(&mut r, &mut fonts, D, 2, 450, 400, 10, Some(&base));
        touch(&mut r, &mut fonts, M, 2, 550, 400, 100, Some(&base));
        // Finger 2 is lost: a cancel phase, no up ever arrives.
        let e = touch(
            &mut r,
            &mut fonts,
            crate::proto::PHASE_CANCEL,
            2,
            550,
            400,
            200,
            Some(&base),
        );
        assert!(matches!(
            e,
            TouchEffect::Present {
                rect: None,
                place_changed: false,
                ..
            }
        ));
        assert_eq!(r.zoom(), 2.0, "zoom restored to pinch start");
        assert_eq!(r.pos(), (0.0, 0.0));
        assert_eq!(r.page(), 0);
        // A fresh tap still turns the page afterwards.
        tap_msgs(&mut r, &mut fonts, 600, 500, 10_000, Some(&base));
        let e = r.poll(
            &mut fonts,
            700,
            900,
            Instant::now() + Duration::from_millis(400),
        );
        assert!(matches!(e, TouchEffect::Present { .. }));
        assert_eq!(r.page(), 0, "tap steps within the zoomed page first");
        assert!(r.pos().1 > 0.0 || r.pos().0 > 0.0, "stepped: {:?}", r.pos());
    }

    #[test]
    fn gesture_shots_when_asked() {
        // Image harvest for a human: FOLIO_PDF_GESTURE_SHOTS=/tmp/dir
        let Ok(dir) = std::env::var("FOLIO_PDF_GESTURE_SHOTS") else {
            return;
        };
        let (mut r, _d) = open_fixture(&Place::default());
        let mut fonts = Fonts::new();
        std::fs::create_dir_all(&dir).unwrap();
        let save = |canvas: &Canvas, name: &str| {
            std::fs::write(format!("{dir}/{name}.pgm"), canvas.to_pgm()).unwrap();
        };
        let (c, _) = r.render(&mut fonts, 1404, 1872);
        save(&c, "01-fit");
        r.zoom_step(1, 1404, 1872);
        r.zoom_step(1, 1404, 1872);
        r.next(1404, 1872);
        let (c, _) = r.render(&mut fonts, 1404, 1872);
        save(&c, "02-zoomed-minimap");
        let (c, _) = r.render(&mut fonts, 1404, 1872);
        save(&c, "03-zoomed-minimap2");
    }
}

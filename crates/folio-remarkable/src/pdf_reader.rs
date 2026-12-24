//! Reading PDFs: page position, zoom, gestures and rendering.
//!
//! This module owns the reading state (page, zoom, view position in zoomed
//! pixels, the gesture recognizer, drag previews and the page map) and asks
//! `folio-pdf` for gray rasters. It knows nothing of the socket, the menus
//! or writing: what is not a change of the view comes back to the app as a
//! [`TouchEffect`].
//!
//! The view is the whole screen. A fitted page stands free of the edges by
//! the PDF margin setting; "as printed" shows the page untrimmed. Zoom is a
//! multiple of that fit (1 = whole page, up to 4); Text and its - / + step
//! between [`ZOOMS`], a pinch sets any value and snaps to the whole page
//! below [`SNAP_FIT_BELOW`]. Every `w`/`h` passed in is the screen;
//! positions are zoomed pixels from the shown box's corner.
//!
//! Reading order steps (tap right / left): down by one view less 220 px,
//! then right (back at the top), then the next page. Previous is the exact
//! reverse. On a whole page a step is a page.
//!
//! Touch: [`PdfReader::on_touch`] turns raw TOUCH messages into at most one
//! effect per call. Drag previews shift a region rendered in advance (at
//! most ~6/s, mode 2); the clean render happens once on release. A pinch
//! shows only the zoom in a bubble (at most 4/s) and renders once. A tap
//! that turns waits [`DOUBLE_TAP_MS`], so a double tap can mean zoom; taps
//! on the tools' places, the ribbon and the page map act at once.

use std::time::{Duration, Instant};

use folio_layout::{Canvas, Fonts, GrayImage};
use folio_pdf::{PageBox, Pdf, Point, SCREEN_H, SCREEN_W};

use crate::book::Book;
use crate::gesture::{Gesture, GestureRecognizer, PhaseKind};
use crate::app::zones::{move_of, zone, Move, Zone};
use crate::kit::{self, Rect};
use crate::minimap;
use crate::proto::{MODE_CONTENT, MODE_UI};
use crate::screens;
pub use crate::screens::submenu::ZOOMS;
use crate::state::{Margin, Place};

/// Highest zoom (pinch and + both stop here).
pub const MAX_ZOOM: f32 = 4.0;
/// A pinch ending below this zoom snaps back to fit.
pub const SNAP_FIT_BELOW: f32 = 1.05;
/// Overlap of two zoomed steps, in px at full size.
const STEP_OVERLAP: f32 = 220.0;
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
    /// The tools are called.
    Tools,
    /// The ribbon was tapped.
    Mark,
    /// A finger drawn down from the top.
    GoHome,
    /// There is no page further on (`true`) or back.
    AtEnd(bool),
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
    /// The free edge around a whole page; "as printed" is untrimmed.
    margin: Margin,
    /// The page on screen is bookmarked: draws the ribbon full.
    pub kept: bool,
    // --- touch state (reset on screen change) ---
    gesture: GestureRecognizer,
    pending_tap: Option<PendingTap>,
    drag_start_pos: Option<(f32, f32)>,
    pinch_start: Option<PinchStart>,
    last_preview_ms: Option<i64>,
    last_bubble_ms: Option<i64>,
    preview: Option<PreviewCache>,
    /// A gesture began inside the page map.
    minimap_candidate: bool,
    minimap_dragging: bool,
    /// The page in the map as last drawn, for touches. None: no map.
    map_thumb: Option<Rect>,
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
            margin: Margin::Normal,
            kept: false,
            gesture: GestureRecognizer::new(),
            pending_tap: None,
            drag_start_pos: None,
            pinch_start: None,
            last_preview_ms: None,
            last_bubble_ms: None,
            preview: None,
            minimap_candidate: false,
            minimap_dragging: false,
            map_thumb: None,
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

    pub fn pos(&self) -> (f32, f32) {
        (self.x, self.y)
    }

    pub fn cache_len(&self) -> usize {
        self.pdf.cache_len()
    }

    pub fn cache_bytes(&self) -> usize {
        self.pdf.cache_bytes()
    }

    pub fn reset_gesture(&mut self) {
        self.gesture.reset();
        self.pending_tap = None;
        self.drag_start_pos = None;
        self.pinch_start = None;
        self.minimap_candidate = false;
        self.minimap_dragging = false;
    }

    /// Place for state: spine = page, pdf_* the zoom and position.
    pub fn place(&self) -> Place {
        Place {
            spine: self.page as u32,
            block: self.x.round().max(0.0) as u32,
            ch: self.y.round().max(0.0) as u32,
            label: format!("Page {} of {}", self.page + 1, self.page_count()),
            pdf_zoom: (self.zoom * 100.0).round() as u32,
            pdf_x: self.x.round().max(0.0) as u32,
            pdf_y: self.y.round().max(0.0) as u32,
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

    pub fn trimmed(&self) -> bool {
        self.margin != Margin::Wide
    }

    /// Free edge around a whole page on a `w` wide screen.
    fn edge(&self, w: u32) -> u32 {
        let e = match self.margin {
            Margin::Thin => 14.0,
            Margin::Normal => 56.0,
            Margin::Wide => 0.0,
        };
        (e * w as f32 / 1404.0).round() as u32
    }

    /// Sets the margin. A zoomed view stays where it was, as far as the
    /// page still reaches.
    pub fn set_margin(&mut self, m: Margin, w: u32, h: u32) {
        if self.margin != m {
            self.margin = m;
            self.preview = None;
            self.clamp_pos(w, h);
        }
    }

    /// Goes to the top of a page. True when it is another one.
    pub fn go_to_page(&mut self, page: usize) -> bool {
        let page = page.min(self.page_count().saturating_sub(1));
        let moved = page != self.page;
        self.goto(page, 0.0, 0.0);
        moved
    }

    /// Shown box size in points for `page` (as rendered).
    fn box_pt(&mut self, page: usize) -> Result<(f32, f32), folio_pdf::Error> {
        let (pw, ph) = self.pdf.page_size(page)?;
        let b: PageBox = self.pdf.trim_box(page, self.trimmed())?;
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
                let free = 2.0 * self.edge(w) as f32;
                let fit = ((w as f32 - free) / bw).min((h as f32 - free) / bh);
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
            (bh * s - h as f32).max(0.0).floor(),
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
            let y = (self.y + step(h, w)).min(my);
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
            let y = grid_prev(self.y, step(h, w));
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
    }

    /// Warms the cache with the next view (idle work between
    /// messages; the tap handler never waits on this).
    pub fn prefetch_next(&mut self, w: u32, h: u32) -> bool {
        let Some((page, x, y)) = self.next_target(w, h) else {
            return false;
        };
        let e = 2 * self.edge(w);
        let done = if self.zoom <= 1.0 {
            self.pdf.prefetch_fit(
                page,
                w.saturating_sub(e).max(1),
                h.saturating_sub(e).max(1),
                self.trimmed(),
            )
        } else {
            let (_, zoom) = self.eff_scale_for(page, self.zoom, w, h);
            self.pdf
                .prefetch_region(page, zoom, x, y, w, h, self.trimmed())
        };
        done.unwrap_or(false)
    }

    pub fn level_label(&self) -> String {
        zoom_label(self.zoom)
    }

    /// Any page, whole, at most `w` x `h`, for lists.
    pub fn thumb(&mut self, page: usize, w: u32, h: u32) -> Option<GrayImage> {
        let v = self.pdf.render_fit(page, w, h, true).ok()?;
        Some(v.image.clone())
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
                Gesture::Drag { from, delta, phase } => {
                    if let Some(e) = self.on_drag(from, delta, phase, time_ms, fonts, w, h) {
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
                // Reported in place of the end of a drag.
                Gesture::Swipe { dx, dy, .. } => {
                    let e = self.on_drag((x - dx, y - dy), (dx, dy), PhaseKind::End, time_ms, fonts, w, h);
                    if let Some(e) = e {
                        effect = e;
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
    }

    /// A recognizer tap: map and tool taps act now; turns wait for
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
        let turns = matches!(self.zone(x, y, w, h), Zone::Back | Zone::Next);
        if !turns || self.in_minimap_thumb(x, y) {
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

    /// A held single tap whose time is over fires. Called between
    /// messages.
    pub fn poll(&mut self, fonts: &mut Fonts, w: u32, h: u32, now: Instant) -> TouchEffect {
        if let Some(p) = self.pending_tap {
            if now >= p.deadline {
                self.pending_tap = None;
                return self.tap(p.x, p.y, fonts, w, h);
            }
        }
        TouchEffect::None
    }

    #[allow(clippy::too_many_arguments)]
    fn on_drag(
        &mut self,
        from: (i32, i32),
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
                            }
                self.on_drag_move(delta, time_ms, fonts, w, h, true)
            }
            PhaseKind::Move => self.on_drag_move(delta, time_ms, fonts, w, h, false),
            PhaseKind::End => {
                let start = self.drag_start_pos.take();
                        if self.zoom <= 1.0 {
                    self.on_move(from, delta, fonts, w, h)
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
            rect: Some((0, 0, w as i32, h as i32)),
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
        // re-rendering the region (preview_canvas redraws the ribbon
        // and page map over the crop). Otherwise render normally.
        let canvas = if self.zoom > 1.0 && self.preview_covers(w, h) {
            self.preview_canvas(fonts, w, h)
        } else {
            self.render(fonts, w, h)
        };
        TouchEffect::Present {
            canvas,
            mode,
            rect: None,
            place_changed,
        }
    }

    fn zone(&self, x: i32, y: i32, w: u32, h: u32) -> Zone {
        let (x, y) = (x * kit::W / w.max(1) as i32, y * kit::H / h.max(1) as i32);
        zone(x, y, true)
    }

    /// A finger drawn over a whole page has lifted.
    fn on_move(
        &mut self,
        from: (i32, i32),
        by: (i32, i32),
        fonts: &mut Fonts,
        w: u32,
        h: u32,
    ) -> Option<TouchEffect> {
        let full = |(x, y): (i32, i32)| (x * kit::W / w.max(1) as i32, y * kit::H / h.max(1) as i32);
        match move_of(full(from), full(by))? {
            Move::Next => Some(self.turn(true, fonts, w, h)),
            Move::Back => Some(self.turn(false, fonts, w, h)),
            Move::Down { top: true } => Some(TouchEffect::GoHome),
            Move::Up { bottom: true } => Some(TouchEffect::Tools),
            _ => None,
        }
    }

    /// One step in reading order.
    pub fn turn(&mut self, forward: bool, fonts: &mut Fonts, w: u32, h: u32) -> TouchEffect {
        let moved = match forward {
            true => self.next(w, h),
            false => self.prev(w, h),
        };
        match moved {
            true => self.final_present(fonts, w, h, self.turn_mode(), true),
            false => TouchEffect::AtEnd(forward),
        }
    }

    /// A single tap's action.
    pub fn tap(&mut self, x: i32, y: i32, fonts: &mut Fonts, w: u32, h: u32) -> TouchEffect {
        if self.in_minimap_thumb(x, y) {
            self.move_view_to_minimap_point(x, y, w, h);
            return self.final_present(fonts, w, h, MODE_CONTENT, true);
        }
        match self.zone(x, y, w, h) {
            Zone::Tools => TouchEffect::Tools,
            Zone::Mark => TouchEffect::Mark,
            z => self.turn(z == Zone::Next, fonts, w, h),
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

    /// Thumb rect for the current page/screen. None unless zoomed.
    pub fn minimap_thumb(&mut self, w: u32, h: u32) -> Option<Rect> {
        if self.zoom <= 1.0 {
            return None;
        }
        let (bw, bh) = self.box_pt_current();
        Some(minimap::layout(w, h, bw / bh.max(1.0)).1)
    }

    fn in_minimap_thumb(&self, x: i32, y: i32) -> bool {
        self.zoom > 1.0 && self.map_thumb.is_some_and(|r| r.contains(x, y))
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
            (w as f32, h as f32),
            x,
            y,
        );
        self.x = pos.0;
        self.y = pos.1;
        self.preview = None;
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
        self.move_view_to_minimap_point(x, y, w, h);
        if phase == PhaseKind::End {
            self.minimap_dragging = false;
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
            rect: Some((0, 0, w as i32, h as i32)),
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
            && sy + h as i32 <= p.img.h as i32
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
        let (mx, my) = (w as f32 / 4.0, h as f32 / 4.0);
        let (pw, ph) = (
            (w as f32 + 2.0 * mx).round() as u32,
            (h as f32 + 2.0 * my).round() as u32,
        );
        if pw > folio_pdf::MAX_DIM || ph > folio_pdf::MAX_DIM {
            return;
        }
        let origin = (self.x - mx, self.y - my);
        let (_, zoom) = self.eff_scale_for(self.page, self.zoom, w, h);
        if let Ok(v) =
            self.pdf
                .render_region(self.page, zoom, origin.0, origin.1, pw, ph, self.trimmed())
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
    /// position. Falls back to the fit/region
    /// render when no overscan is cached.
    pub fn preview_canvas(&mut self, fonts: &mut Fonts, w: u32, h: u32) -> Canvas {
        let mut canvas = Canvas::new(w, h);
        let drawn = match (&self.preview, self.preview_offset()) {
            (Some(p), Some((sx, sy))) if self.preview_covers(w, h) => {
                paste_crop(&mut canvas, &p.img, sx, sy, 0, 0, w, h)
            }
            _ => false,
        };
        if !drawn {
            // No usable overscan: present the real render instead.
            return self.render(fonts, w, h);
        }
        self.draw_around(&mut canvas, w, h);
        canvas
    }

    // ------------------------------------------------------------ render

    /// Renders the current view with what stands around it.
    pub fn render(&mut self, _fonts: &mut Fonts, w: u32, h: u32) -> Canvas {
        let mut canvas = Canvas::new(w, h);
        let (view, off) = if self.zoom <= 1.0 {
            let e = self.edge(w);
            let (fw, fh) = (
                w.saturating_sub(2 * e).max(1),
                h.saturating_sub(2 * e).max(1),
            );
            (self.pdf.render_fit(self.page, fw, fh, self.trimmed()), e)
        } else {
            let (_, zoom) = self.eff_scale_for(self.page, self.zoom, w, h);
            let view = self
                .pdf
                .render_region(self.page, zoom, self.x, self.y, w, h, self.trimmed());
            (view, 0)
        };
        match view {
            Ok(v) => paste(&mut canvas, &v.image, off, off),
            Err(e) => eprintln!("folio-remarkable: PDF render failed: {e}"),
        }
        self.draw_around(&mut canvas, w, h);
        canvas
    }

    /// The ribbon and the handle, and in a zoomed page the map.
    fn draw_around(&mut self, canvas: &mut Canvas, w: u32, h: u32) {
        if (w as i32, h as i32) == (kit::W, kit::H) {
            screens::pdf::around(canvas, self.margin == Margin::Thin, self.kept);
        }
        self.map_thumb = None;
        if self.zoom > 1.0 {
            self.draw_minimap(canvas, w, h);
        }
    }

    /// The page map: the whole page, small, with a frame around the view.
    fn draw_minimap(&mut self, canvas: &mut Canvas, w: u32, h: u32) {
        let (bw, bh) = self.box_pt_current();
        let (footprint, thumb) = minimap::layout(w, h, bw / bh.max(1.0));
        self.map_thumb = Some(thumb);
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
            self.trimmed(),
        ) {
            paste(canvas, &v.image, thumb.x as u32, thumb.y as u32);
        }
        // View frame (5px at full size).
        let (s, _) = self.eff_scale_for(self.page, self.zoom, w, h);
        let frame = minimap::view_frame(
            thumb,
            (bw * s, bh * s),
            (self.x, self.y),
            (w as f32, h as f32),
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

/// "Whole page", "2×", "1.5×", "1.25×".
pub fn zoom_label(zoom: f32) -> String {
    if zoom <= 1.001 {
        return "Whole page".into();
    }
    let s = format!("{zoom:.2}");
    format!("{}×", s.trim_end_matches('0').trim_end_matches('.'))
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
        (h as i32 - bh) / 2,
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
pub fn paste(canvas: &mut Canvas, img: &GrayImage, x: u32, y: u32) {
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

/// The page point under a view pixel (for later pen work: stored
/// strokes are page points, never pixels).
pub fn view_point_to_page(transform: &folio_pdf::Transform, x: f32, y: f32) -> Option<Point> {
    transform.screen_to_page(Point::new(x, y))
}


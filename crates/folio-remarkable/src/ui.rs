//! Screens and hit areas. Every screen is drawn onto a full-size
//! `Canvas` (1404x1872 on the device, smaller in tests) and returns the
//! rectangles its taps act on, so drawing and hit-testing cannot drift.
//!
//! Sizes are in pixels at 226 ppi. Text size in points is converted
//! here as `pt * 226 / 72` (never the Kindle's `pt_to_px`).
//!
//! Layout scales with the screen width so the same code draws the
//! small test screens, but on the real panel every touch target is at
//! least 80 px (~9 mm).

use folio_layout::{wrap_lines, Canvas, Face, Family, Fonts, Settings};

use crate::proto::{PHASE_CANCEL, PHASE_DOWN, PHASE_UP};

/// reMarkable 2 density.
pub const PPI: f32 = 226.0;
/// Points to pixels at [`PPI`].
pub fn pt_to_px(pt: f32) -> f32 {
    pt * PPI / 72.0
}

/// Reader settings for a screen of `w` x `h` at `font_pt` points.
/// Margins are generous and centred: at the default 11 pt the measure
/// is about 65 characters. Our own footer band replaces the Kindle's
/// fixed 30 px `FOOTER_PX`.
pub fn reader_settings(w: u32, h: u32, font_pt: u32) -> Settings {
    let s = (w as f32 / 1404.0).clamp(0.25, 1.25);
    // v2 reading geometry: body 34 px at 11 pt, 3 px a step (28..49 px
    // at full size); text starts at y 120 and runs within 1580 px. The
    // 1080 px measure itself is set by the PageStyle in the reader
    // (see Reader::rm_style).
    let size_px = (34.0 + (font_pt as f32 - 11.0) * 3.0).clamp(28.0, 49.0) * s;
    Settings {
        size_px,
        margin_px: (162.0 * s).max(24.0) as u32,
        top_px: (120.0 * s).max(20.0) as u32,
        bottom_px: (172.0 * s).max(28.0) as u32,
        width: w,
        height: h,
        family: Family::Book,
        roomy: false,
        justify: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    pub fn centre(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }
}

/// Scale factor for chrome sizes, 1.0 on the real panel.
fn scale(w: u32) -> f32 {
    (w as f32 / 1404.0).clamp(0.25, 1.25)
}

fn margin(w: u32) -> f32 {
    (104.0 * scale(w)).max(18.0)
}

// ---------------------------------------------------------------- taps

/// A tap: down and up within 24 px and 700 ms, from one finger.
/// A second finger down cancels the tap; PEN never reaches this.
#[derive(Debug, Default)]
pub struct TapTracker {
    active: Option<(i32, i32, i32, i32)>, // id, x, y, time_ms
    poisoned: bool,
}

impl TapTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one TOUCH message's fields. Returns the tap position
    /// `(x, y)` (the down point) when the up completes a tap.
    pub fn feed(
        &mut self,
        phase: i32,
        id: i32,
        x: i32,
        y: i32,
        time_ms: i32,
    ) -> Option<(i32, i32)> {
        match phase {
            PHASE_DOWN => {
                if self.active.is_some() {
                    // A second finger: ignore this tap entirely.
                    self.poisoned = true;
                } else {
                    self.active = Some((id, x, y, time_ms));
                    self.poisoned = false;
                }
                None
            }
            PHASE_UP => {
                let st = self.active.take();
                let poisoned = std::mem::replace(&mut self.poisoned, false);
                let (aid, ax, ay, at) = st?;
                if poisoned || aid != id {
                    return None;
                }
                let dt = time_ms.wrapping_sub(at);
                let dx = x.wrapping_sub(ax);
                let dy = y.wrapping_sub(ay);
                if !(0..=700).contains(&dt) {
                    return None;
                }
                if dx * dx + dy * dy > 24 * 24 {
                    return None;
                }
                Some((ax, ay))
            }
            PHASE_CANCEL => {
                self.active = None;
                self.poisoned = false;
                None
            }
            _ => None,
        }
    }

    pub fn reset(&mut self) {
        self.active = None;
        self.poisoned = false;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_lines(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    face: Face,
    size: f32,
    x: f32,
    baseline: f32,
    lines: &[String],
    lh: f32,
    ink: u8,
) {
    for (i, line) in lines.iter().enumerate() {
        fonts.draw_text_ink(canvas, face, size, x, baseline + i as f32 * lh, line, ink);
    }
}

// ---------------------------------------------------------------- error

/// A plain message screen; any tap dismisses it.
pub fn draw_error(fonts: &mut Fonts, w: u32, h: u32, message: &str) -> (Canvas, Rect) {
    let mut canvas = Canvas::new(w, h);
    let s = scale(w);
    let mx = margin(w);
    let size = (42.0 * s).max(18.0);
    let lines = wrap_lines(fonts, Face::Sans, size, message, w as f32 - 2.0 * mx, 8);
    draw_text_lines(
        fonts,
        &mut canvas,
        Face::Sans,
        size,
        mx,
        (240.0 * s).max(80.0),
        &lines,
        size * 1.35,
        0,
    );
    let hint = "Tap to go to Home.";
    let hsize = (36.0 * s).max(15.0);
    let lines = wrap_lines(fonts, Face::Sans, hsize, hint, w as f32 - 2.0 * mx, 3);
    let gap = lines_hint_gap(message, fonts, size, w, mx);
    draw_text_lines(
        fonts,
        &mut canvas,
        Face::Sans,
        hsize,
        mx,
        (240.0 * s).max(80.0) + size * 1.35 * gap,
        &lines,
        hsize * 1.35,
        110,
    );
    (canvas, Rect::new(0, 0, w as i32, h as i32))
}

fn lines_hint_gap(message: &str, fonts: &mut Fonts, size: f32, w: u32, mx: f32) -> f32 {
    wrap_lines(fonts, Face::Sans, size, message, w as f32 - 2.0 * mx, 8).len() as f32 + 1.0
}

// ------------------------------------------------------------ buttons

/// The one button style of every screen (full size): 100 px high,
/// 28 px corner radius, a 5 px outline, a bold sans label of 32-34 px
/// and a solid 40-46 px icon. Smaller screens scale it by height.
pub const BUTTON_H: f32 = 100.0;
pub const BUTTON_RADIUS: f32 = 28.0;
pub const BUTTON_OUTLINE: f32 = 5.0;
const BUTTON_FONT: f32 = 33.0;
const BUTTON_ICON: f32 = 44.0;
const BUTTON_ICON_GAP: f32 = 16.0;
const BUTTON_PAD: f32 = 28.0;
/// Label pieces in a button row ("1 of 3", a PDF page label).
const ROW_LABEL_FONT: f32 = 30.0;

/// How a button looks. `Unavailable` is dashed with a gray label and
/// is not tappable; callers simply do not record a hit for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Normal,
    /// The main action: solid black, white label.
    Main,
    /// Outlined, with a thick bar under the label.
    Selected,
    /// Inverted, as if held down.
    Pressed,
    Unavailable,
}

/// An icon that can sit in a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonIcon {
    Screen(crate::screens::Icon),
    TwoPages,
    Margins,
    Turn,
    Undo,
    Plus,
    Minus,
    OnePage,
    Close,
    /// A page with a view window: the PDF page map.
    Map,
}

/// One button: an optional icon, a label, a shorter label for a
/// crowded row, and a style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonSpec<'a> {
    pub icon: Option<ButtonIcon>,
    pub label: &'a str,
    pub short: &'a str,
    pub style: ButtonStyle,
    /// Draw the icon after the label (Next's triangle).
    pub icon_after: bool,
}

impl<'a> ButtonSpec<'a> {
    pub fn new(icon: Option<ButtonIcon>, label: &'a str, style: ButtonStyle) -> Self {
        ButtonSpec {
            icon,
            label,
            short: "",
            style,
            icon_after: false,
        }
    }

    /// The label to fall back on when a row is crowded.
    pub fn short(mut self, short: &'a str) -> Self {
        self.short = short;
        self
    }
}

/// One piece of a button row: a button, or plain text between buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPiece<'a> {
    Button(ButtonSpec<'a>),
    Label(&'a str),
}

fn scale_of(h: i32) -> f32 {
    ((h as f32) / BUTTON_H).clamp(0.05, 3.0)
}

fn measure_bold(fonts: &mut Fonts, size: f32, label: &str) -> f32 {
    // Headline labels can be Devanagari: SansBold has no italic twin
    // to swap, and the font falls back to the Devanagari face itself.
    fonts.measure_text(Face::SansBold, size, label)
}

/// The width a button wants at height `h` with `label` shown: icon,
/// gap, label and padding. An icon-only button wants exactly 100 px
/// at full size.
pub fn button_desired_width(fonts: &mut Fonts, spec: &ButtonSpec, h: i32, label: &str) -> f32 {
    let s = scale_of(h);
    let mut w = 2.0 * BUTTON_PAD * s;
    if spec.icon.is_some() {
        w += BUTTON_ICON * s;
        if !label.is_empty() {
            w += BUTTON_ICON_GAP * s;
        }
    }
    if !label.is_empty() {
        w += measure_bold(fonts, BUTTON_FONT * s, label);
    }
    w.max(BUTTON_H * s)
}

fn draw_button_icon(canvas: &mut Canvas, kind: ButtonIcon, x: i32, y: i32, size: i32, ink: u8) {
    match kind {
        ButtonIcon::Screen(k) => {
            crate::screens::icon_ink(canvas, k, x as f32, y as f32, size as f32, ink)
        }
        ButtonIcon::TwoPages => crate::icons::two_pages(canvas, x, y, size, ink),
        ButtonIcon::Margins => crate::icons::margins(canvas, x, y, size, ink),
        ButtonIcon::Turn => crate::icons::turn(canvas, x, y, size, ink),
        ButtonIcon::Undo => crate::icons::undo(canvas, x, y, size, ink),
        ButtonIcon::Plus => {
            let t = (size as f32 * 0.2).round().max(1.0) as i32;
            let cx = x + size / 2;
            let cy = y + size / 2;
            canvas.fill_rect(x, cy - t / 2, size as u32, t as u32, ink);
            canvas.fill_rect(cx - t / 2, y, t as u32, size as u32, ink);
        }
        ButtonIcon::Minus => {
            let t = (size as f32 * 0.2).round().max(1.0) as i32;
            canvas.fill_rect(x, y + size / 2 - t / 2, size as u32, t as u32, ink);
        }
        ButtonIcon::Close => {
            let w = (size as f32 * 0.18).max(1.0);
            let m = size as f32 * 0.12;
            let (x0, y0) = (x as f32 + m, y as f32 + m);
            let (x1, y1) = (x as f32 + size as f32 - m, y as f32 + size as f32 - m);
            crate::draw::line(canvas, (x0, y0), (x1, y1), w, ink);
            crate::draw::line(canvas, (x1, y0), (x0, y1), w, ink);
        }
        ButtonIcon::Map => {
            // A thick page outline with a solid view window in it.
            let t = (size as f32 * 0.14).round().max(2.0) as i32;
            crate::draw::rect_outline(
                canvas,
                (x + t / 2) as f32,
                (y + t / 2) as f32,
                (size - t) as f32,
                (size - t) as f32,
                t as f32,
                ink,
            );
            let (wx, wy) = (x + size * 45 / 100, y + size * 45 / 100);
            let (ww, wh) = (size * 38 / 100, size * 38 / 100);
            canvas.fill_rect(wx, wy, ww.max(1) as u32, wh.max(1) as u32, ink);
        }
        ButtonIcon::OnePage => {
            // A solid page with the ground showing as text lines.
            let bg = 255 - ink;
            let (px0, py0) = (x + size * 22 / 100, y + size * 8 / 100);
            let (pw, ph) = (size * 56 / 100, size * 84 / 100);
            canvas.fill_rect(px0, py0, pw as u32, ph as u32, ink);
            let lt = (size as f32 * 0.09).round().max(1.0) as i32;
            for k in 0..3 {
                let ly = py0 + ph * (30 + k * 22) / 100;
                canvas.fill_rect(px0 + pw / 5, ly, (pw * 3 / 5).max(1) as u32, lt as u32, bg);
            }
        }
    }
}

/// Draws one button in `rect` and returns `rect` unchanged, so the
/// touch area the caller records is exactly what was drawn. Labels
/// shrink to fit, then are cut with an ellipsis.
pub fn button(fonts: &mut Fonts, canvas: &mut Canvas, rect: Rect, spec: &ButtonSpec) -> Rect {
    if rect.w <= 0 || rect.h <= 0 {
        return rect;
    }
    let s = scale_of(rect.h);
    let radius = (BUTTON_RADIUS * s).min(rect.w.min(rect.h) as f32 / 2.0);
    let outline = (BUTTON_OUTLINE * s).max(1.0);
    let (fill, fg): (u8, u8) = match spec.style {
        ButtonStyle::Normal | ButtonStyle::Selected | ButtonStyle::Unavailable => (255, 0),
        ButtonStyle::Main | ButtonStyle::Pressed => (0, 255),
    };
    let fg = if spec.style == ButtonStyle::Unavailable {
        85
    } else {
        fg
    };
    let (x, y, w, h) = (rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32);
    crate::draw::rounded_fill(canvas, x, y, w, h, radius, fill);
    match spec.style {
        ButtonStyle::Unavailable => {
            crate::draw::rounded_dashed_outline(canvas, x, y, w, h, radius, outline, 0);
        }
        _ => crate::draw::rounded_outline(canvas, x, y, w, h, radius, outline, 0),
    }
    let cy = rect.y + rect.h / 2;
    let icon_px = BUTTON_ICON * s;
    let icon_part = if spec.icon.is_some() {
        icon_px
            + if spec.label.is_empty() {
                0.0
            } else {
                BUTTON_ICON_GAP * s
            }
    } else {
        0.0
    };
    let mut size = BUTTON_FONT * s;
    let avail = (rect.w as f32 - icon_part - 36.0 * s).max(8.0);
    let mut label = spec.label.to_string();
    if !label.is_empty() {
        let lw = measure_bold(fonts, size, &label);
        if lw > avail && lw > 0.0 {
            size = (size * avail / lw).max(15.0 * s);
        }
        if measure_bold(fonts, size, &label) > avail {
            label = folio_layout::fit(fonts, Face::SansBold, size, &label, avail);
        }
    }
    let label_w = if label.is_empty() {
        0.0
    } else {
        measure_bold(fonts, size, &label)
    };
    let total = icon_part + label_w;
    let mut pen = rect.x as f32 + (rect.w as f32 - total) / 2.0;
    let draw_icon = |canvas: &mut Canvas, pen: f32| {
        if let Some(kind) = spec.icon {
            let isz = icon_px.round() as i32;
            draw_button_icon(canvas, kind, pen.round() as i32, cy - isz / 2, isz, fg);
        }
    };
    let draw_label = |fonts: &mut Fonts, canvas: &mut Canvas, pen: f32| {
        if label.is_empty() {
            return;
        }
        let adv = crate::screens::text_mid(
            fonts,
            canvas,
            Face::SansBold,
            size,
            pen,
            cy as f32,
            &label,
            fg,
        );
        if spec.style == ButtonStyle::Selected {
            let bar_y = cy as f32 + 23.0 * s;
            crate::draw::rect_fill(canvas, pen, bar_y, adv.max(12.0 * s), (6.0 * s).max(1.0), 0);
        }
    };
    if spec.icon_after && spec.icon.is_some() && !label.is_empty() {
        draw_label(fonts, canvas, pen);
        pen += label_w + BUTTON_ICON_GAP * s;
        draw_icon(canvas, pen);
    } else {
        draw_icon(canvas, pen);
        pen += icon_part;
        draw_label(fonts, canvas, pen);
    }
    rect
}

/// The label a button shows in layout mode 0 (full), 1 (short) or
/// 2 (icon only, where it has an icon).
fn row_label<'a>(spec: &ButtonSpec<'a>, mode: u8) -> &'a str {
    match mode {
        0 => spec.label,
        1 => {
            if spec.short.is_empty() {
                spec.label
            } else {
                spec.short
            }
        }
        _ => {
            if spec.icon.is_some() {
                ""
            } else if spec.short.is_empty() {
                spec.label
            } else {
                spec.short
            }
        }
    }
}

/// Lays a row of buttons (and plain labels) across `x..x+w` at height
/// `h`, never overlapping and never past `x+w`. Buttons start at
/// their desired widths and share any spare width equally; a crowded
/// row falls back to short labels, then to icons alone, then to a
/// narrower gap, and only then to narrower buttons.
#[allow(clippy::too_many_arguments)]
pub fn layout_row(
    fonts: &mut Fonts,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    gap: i32,
    pieces: &[RowPiece],
) -> Vec<Rect> {
    layout_row_labels(fonts, x, y, w, h, gap, pieces).0
}

/// [`layout_row`] with the label each button ended up showing (full,
/// short or icon-only), so drawing matches the measured widths.
#[allow(clippy::too_many_arguments)]
fn layout_row_labels(
    fonts: &mut Fonts,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    gap: i32,
    pieces: &[RowPiece],
) -> (Vec<Rect>, Vec<String>) {
    let n = pieces.len();
    if n == 0 {
        return (Vec::new(), Vec::new());
    }
    if w <= 0 || h <= 0 {
        return (
            (0..n).map(|_| Rect::new(x, y, 0, 0)).collect(),
            pieces
                .iter()
                .map(|p| match p {
                    RowPiece::Button(spec) => spec.label.to_string(),
                    RowPiece::Label(t) => t.to_string(),
                })
                .collect(),
        );
    }
    let s = scale_of(h);
    let label_ws: Vec<f32> = pieces
        .iter()
        .map(|p| match p {
            RowPiece::Label(t) => fonts.measure_text(Face::Sans, ROW_LABEL_FONT * s, t) + 16.0 * s,
            RowPiece::Button(_) => 0.0,
        })
        .collect();
    let widths_for = |mode: u8, fonts: &mut Fonts| -> Vec<f32> {
        pieces
            .iter()
            .enumerate()
            .map(|(i, p)| match p {
                RowPiece::Label(_) => label_ws[i],
                RowPiece::Button(spec) => {
                    button_desired_width(fonts, spec, h, row_label(spec, mode))
                }
            })
            .collect()
    };
    let total =
        |ws: &[f32], g: f32| -> f32 { ws.iter().sum::<f32>() + g * (n.saturating_sub(1) as f32) };
    let mut mode = 2u8;
    let mut widths = widths_for(2, fonts);
    let mut gap_eff = gap as f32;
    // Full labels first (at the full gap, then a narrower one),
    // then short labels, then icons alone: keeping the real label
    // matters more than the gap width.
    let small_gap = (gap as f32 * 0.6).clamp(10.0 * s, gap as f32);
    for (m, g) in [
        (0u8, gap as f32),
        (0, small_gap),
        (1, gap as f32),
        (1, small_gap),
        (2, gap as f32),
    ] {
        let ws = widths_for(m, fonts);
        if total(&ws, g) <= w as f32 {
            mode = m;
            widths = ws;
            gap_eff = g;
            break;
        }
    }
    if total(&widths, gap_eff) > w as f32 {
        gap_eff = gap_eff.min((12.0 * s).max(4.0));
        if total(&widths, gap_eff) > w as f32 {
            // Last resort: shrink buttons to fit, whatever the minimum.
            let labels: f32 = label_ws.iter().sum();
            let buttons: f32 = widths
                .iter()
                .zip(pieces)
                .filter(|(_, p)| matches!(p, RowPiece::Button(_)))
                .map(|(v, _)| *v)
                .sum();
            let avail = (w as f32 - gap_eff * (n.saturating_sub(1) as f32) - labels).max(0.0);
            if buttons > 0.0 && avail < buttons {
                let f = avail / buttons;
                for (i, p) in pieces.iter().enumerate() {
                    if matches!(p, RowPiece::Button(_)) {
                        widths[i] *= f;
                    }
                }
            }
        }
    }
    // Buttons in a row are the same width when the widest desired
    // width fits for every button (the usual case).
    {
        let nb0 = pieces
            .iter()
            .filter(|p| matches!(p, RowPiece::Button(_)))
            .count();
        if nb0 > 0 {
            let widest = widths
                .iter()
                .zip(pieces)
                .filter(|(_, p)| matches!(p, RowPiece::Button(_)))
                .map(|(v, _)| *v)
                .fold(0.0f32, f32::max);
            let labels: f32 = label_ws.iter().sum();
            if nb0 as f32 * widest + gap_eff * (n.saturating_sub(1) as f32) + labels <= w as f32 {
                for (i, p) in pieces.iter().enumerate() {
                    if matches!(p, RowPiece::Button(_)) {
                        widths[i] = widest;
                    }
                }
            }
        }
    }
    // Share spare width equally between the buttons.
    let used = total(&widths, gap_eff);
    let spare = (w as f32 - used).max(0.0);
    let nb = pieces
        .iter()
        .filter(|p| matches!(p, RowPiece::Button(_)))
        .count();
    if nb > 0 && spare > 0.0 {
        let each = spare / nb as f32;
        for (i, p) in pieces.iter().enumerate() {
            if matches!(p, RowPiece::Button(_)) {
                widths[i] += each;
            }
        }
    }
    let mut pos = x as f32;
    let mut out = Vec::with_capacity(n);
    for wi in &widths {
        let x0 = pos.round() as i32;
        let x1 = (pos + wi).round() as i32;
        out.push(Rect::new(x0, y, (x1 - x0).max(0), h));
        pos += *wi + gap_eff;
    }
    let labels = pieces
        .iter()
        .map(|p| match p {
            RowPiece::Button(spec) => row_label(spec, mode).to_string(),
            RowPiece::Label(t) => t.to_string(),
        })
        .collect();
    (out, labels)
}

/// [`layout_row`] plus the drawing: buttons in their style, labels
/// centred in their piece. Returns the rects, in the same order.
#[allow(clippy::too_many_arguments)]
pub fn draw_row(
    fonts: &mut Fonts,
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    gap: i32,
    pieces: &[RowPiece],
) -> Vec<Rect> {
    let (rects, labels) = layout_row_labels(fonts, x, y, w, h, gap, pieces);
    let s = scale_of(h);
    for ((p, r), label) in pieces.iter().zip(&rects).zip(&labels) {
        match p {
            RowPiece::Button(spec) => {
                let shown = ButtonSpec { label, ..*spec };
                button(fonts, canvas, *r, &shown);
            }
            RowPiece::Label(t) => {
                let size = ROW_LABEL_FONT * s;
                let tw = fonts.measure_text(Face::Sans, size, t);
                crate::screens::text_mid(
                    fonts,
                    canvas,
                    Face::Sans,
                    size,
                    r.x as f32 + (r.w as f32 - tw) / 2.0,
                    (r.y + r.h / 2) as f32,
                    t,
                    0,
                );
            }
        }
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{PHASE_DOWN, PHASE_MOVE, PHASE_UP};

    #[test]
    fn tap_within_24px_and_700ms() {
        let mut t = TapTracker::new();
        assert_eq!(t.feed(PHASE_DOWN, 1, 100, 100, 1000), None);
        assert_eq!(t.feed(PHASE_UP, 1, 110, 108, 1500), Some((100, 100)));
        // Too far.
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 130, 100, 100), None);
        // Exactly 24 px (15-... use 24,0) passes; 25 fails.
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 124, 100, 100), Some((100, 100)));
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        assert_eq!(t.feed(PHASE_UP, 1, 125, 100, 100), None);
    }

    #[test]
    fn tap_too_slow_or_cancelled_or_moved() {
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        t.feed(PHASE_MOVE, 1, 12, 12, 800);
        assert_eq!(t.feed(PHASE_UP, 1, 10, 10, 701), None, "over 700 ms");
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        assert_eq!(
            t.feed(PHASE_UP, 1, 10, 10, 700),
            Some((10, 10)),
            "700 ms passes"
        );
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        t.feed(PHASE_CANCEL, 1, 10, 10, 10);
        assert_eq!(t.feed(PHASE_UP, 1, 10, 10, 20), None);
        // Up without down, and a different finger's up.
        let mut t = TapTracker::new();
        assert_eq!(t.feed(PHASE_UP, 4, 10, 10, 0), None);
        t.feed(PHASE_DOWN, 1, 10, 10, 0);
        assert_eq!(t.feed(PHASE_UP, 2, 10, 10, 10), None);
    }

    #[test]
    fn second_finger_cancels_tap() {
        let mut t = TapTracker::new();
        t.feed(PHASE_DOWN, 1, 100, 100, 0);
        t.feed(PHASE_DOWN, 2, 300, 300, 50);
        assert_eq!(t.feed(PHASE_UP, 2, 300, 300, 80), None, "second finger up");
        assert_eq!(
            t.feed(PHASE_UP, 1, 100, 100, 100),
            None,
            "first finger poisoned"
        );
        // A clean tap afterwards still works.
        t.feed(PHASE_DOWN, 1, 100, 100, 200);
        assert_eq!(t.feed(PHASE_UP, 1, 100, 100, 250), Some((100, 100)));
    }

    #[test]
    fn pt_conversion_is_226ppi() {
        assert!((pt_to_px(11.0) - 11.0 * 226.0 / 72.0).abs() < 0.01);
        assert!((pt_to_px(72.0) - 226.0).abs() < 0.01);
        // It is not the Kindle conversion.
        assert!((pt_to_px(11.0) - 11.0 * 167.0 / 72.0).abs() > 1.0);
    }

    fn assert_row_ok(rects: &[Rect], x: i32, w: i32, h: i32) {
        for r in rects {
            assert_eq!(r.y, 1734);
            assert_eq!(r.h, h);
            assert!(
                r.x >= x && r.x + r.w <= x + w,
                "{r:?} escapes {x}..{}",
                x + w
            );
        }
        for (a, b) in rects.iter().zip(&rects[1..]) {
            assert!(a.x + a.w <= b.x, "overlap: {a:?} {b:?}");
        }
    }

    #[test]
    fn button_row_never_overlaps_or_overflows() {
        use crate::screens::Icon;
        let mut f = Fonts::new();
        let btn = |icon, label: &'static str, short: &'static str| {
            RowPiece::Button(ButtonSpec::new(icon, label, ButtonStyle::Normal).short(short))
        };
        let cases: Vec<Vec<RowPiece>> = vec![
            vec![btn(Some(ButtonIcon::Screen(Icon::Home)), "Home", "")],
            vec![
                btn(Some(ButtonIcon::Screen(Icon::Home)), "Home", ""),
                btn(
                    Some(ButtonIcon::Screen(Icon::ChevronLeft)),
                    "Back to the page",
                    "Back",
                ),
                btn(Some(ButtonIcon::Screen(Icon::List)), "Contents", ""),
                btn(Some(ButtonIcon::Screen(Icon::ChevronRight)), "Next", ""),
            ],
            vec![
                btn(
                    None,
                    "A very long value label in several scripts हिन्दी मराठी",
                    "Value",
                ),
                RowPiece::Label("12 of 345"),
                btn(Some(ButtonIcon::Plus), "Add books", "Add"),
            ],
            (0..10)
                .map(|_| btn(Some(ButtonIcon::Screen(Icon::Home)), "Home", ""))
                .collect(),
            (0..20)
                .map(|i| {
                    btn(
                        None,
                        Box::leak(format!("Button number {i} with a long name").into_boxed_str()),
                        "B",
                    )
                })
                .collect(),
        ];
        for pieces in &cases {
            for w in [1324, 900, 500, 260] {
                let rects = layout_row(&mut f, 40, 1734, w, 100, 28, pieces);
                assert_eq!(rects.len(), pieces.len());
                assert_row_ok(&rects, 40, w, 100);
            }
            // At full width, when 100 px each can fit, none goes below it.
            let nb = pieces
                .iter()
                .filter(|p| matches!(p, RowPiece::Button(_)))
                .count();
            if nb * 100 + 28 * pieces.len().saturating_sub(1) <= 1324 {
                let rects = layout_row(&mut f, 40, 1734, 1324, 100, 28, pieces);
                for (p, r) in pieces.iter().zip(&rects) {
                    if matches!(p, RowPiece::Button(_)) {
                        assert!(r.w >= 100, "button too narrow: {r:?}");
                    }
                }
            }
        }
        assert!(layout_row(&mut f, 0, 0, 100, 100, 28, &[]).is_empty());
    }

    #[test]
    fn button_styles_draw_their_fill_and_label() {
        use crate::screens::Icon;
        let px = |c: &Canvas, x: u32, y: u32| c.pixels[(y * c.width + x) as usize];
        let rect = Rect::new(40, 100, 320, 100);
        let drawn = |style: ButtonStyle, label: &str| {
            let mut f = Fonts::new();
            let mut c = Canvas::new(1404, 300);
            button(
                &mut f,
                &mut c,
                rect,
                &ButtonSpec::new(Some(ButtonIcon::Screen(Icon::Home)), label, style),
            );
            c
        };
        // Normal: white middle, black top edge.
        let c = drawn(ButtonStyle::Normal, "Home");
        assert_eq!(px(&c, 70, 120), 255, "white fill inside");
        assert_eq!(px(&c, 200, 100), 0);
        // Main and Pressed: black middle, white label pixels inside.
        for style in [ButtonStyle::Main, ButtonStyle::Pressed] {
            let c = drawn(style, "Done");
            assert_eq!(px(&c, 60, 150), 0, "{style:?}");
            assert!((60..340).any(|x| px(&c, x, 150) == 255), "white label");
        }
        // Selected: a thick bar under the label, in the lower half.
        let c = drawn(ButtonStyle::Selected, "Recent");
        let bar = (40..360).any(|x| px(&c, x, 172) == 0);
        assert!(bar, "selected bar under the label");
        // Unavailable: dashed top edge and gray (85) label pixels.
        let c = drawn(ButtonStyle::Unavailable, "Next");
        let top: Vec<u8> = (40..360).map(|x| px(&c, x, 100)).collect();
        assert!(top.contains(&0) && top.contains(&255), "dashed");
        let grays = (100..170).any(|y| (60..340).step_by(3).any(|x| px(&c, x, y) == 85));
        assert!(grays, "gray 85 label");
        // An icon-only button draws its icon in the middle.
        let c = drawn(ButtonStyle::Normal, "");
        let ink = (170..230).any(|y| (170..230).any(|x| px(&c, x, y) == 0));
        assert!(ink, "centred icon");
    }

    #[test]
    fn reader_settings_centred_measure_about_65_chars_at_default() {
        let s = reader_settings(1404, 1872, 11);
        assert_eq!(s.width, 1404);
        assert_eq!(s.margin_px, 162);
        assert!(
            s.bottom_px > folio_layout::FOOTER_PX,
            "own footer band, not the Kindle 30px"
        );
        let mut fonts = Fonts::new();
        let sample = "The quick brown fox jumps over the lazy dog while the library keeps";
        let w = fonts.measure_text(Face::Serif, s.size_px, sample);
        let content = s.width as f32 - 2.0 * s.margin_px as f32;
        // ~65 chars measured against the content width, within a loose band.
        let chars = sample.chars().count() as f32 * content / w;
        assert!(
            (55.0..=80.0).contains(&chars),
            "about {chars} chars per line"
        );
    }
}

//! The widgets of the v6 screens, drawn to the prototype's CSS (`folio-v6.html`).
//!
//! Each widget takes the fonts and the canvas, and the scene when it can be
//! touched. It draws inside its rect and pushes the touch area for that same
//! rect in the same call, so the picture and the touch zones cannot disagree.
//! Text and icons are cut at the rect, as CSS `overflow: hidden` would cut them.
//! Greys are the prototype's: `#aaa` is 170, `#999` 153, `#bbb` 187, `#333` 51.
//!
//! Text is set in device pixels, which are the prototype's CSS pixels. Sizes
//! above [`MAX_TEXT_PX`] are drawn at that size, so a bad size cannot exhaust
//! memory.

use folio_hal::Rect;
use folio_layout::{Canvas, Face, Fonts};

use super::icons::{self, battery, Ic};
use super::vector::{fill_path, fill_round, stroke_round, within, Xf};
use crate::scene::{Action, Hot, Scene, Status};

/// Icon button (`.ib`): 88 by 80, a 48 px icon centred.
pub const IB_W: u32 = 88;
pub const IB_H: u32 = 80;
pub const IB_ICON: u32 = 48;
/// Navigation button (`.nb`): 72 by 66, a 42 px icon centred.
pub const NB_W: u32 = 72;
pub const NB_H: u32 = 66;
pub const NB_ICON: u32 = 42;
/// Button (`.b`): 76 high, 2 px border, 10 px corners, 22 px bold text.
pub const BTN_H: u32 = 76;
/// Icon size on a button with only an icon (`.b.ic svg`).
pub const BTN_ICON: u32 = 42;
/// Icon size on a button with text (`.b svg`).
pub const BTN_ICON_TEXT: u32 = 30;
/// Library and list row (`.row`): 76 high in portrait, 64 in landscape.
pub const ROW_H: u32 = 76;
pub const ROW_H_LANDSCAPE: u32 = 64;
/// The largest font size the text helpers draw at.
pub const MAX_TEXT_PX: f32 = 512.0;

/// Ink of a disabled icon (`.ib.dis`, `.nb.dis`).
pub const DISABLED_ICON: u8 = 0xaa;
/// Ink of a disabled button's text (`.b.dis`).
pub const DISABLED_TEXT: u8 = 0x99;
/// Ink of a disabled button's border (`.b.dis`).
pub const DISABLED_BORDER: u8 = 0xbb;
/// Ink of a row's top line (`.row`).
const ROW_LINE: u8 = 0x99;

const BTN_RADIUS: f32 = 10.0;
const BTN_BORDER: f32 = 2.0;
const BTN_TEXT_PX: f32 = 22.0;
const BTN_PAD: i32 = 8;
const ROW_PAD: i32 = 16;
const ROW_GAP: i32 = 16;
const ROW_ICON: u32 = 34;
const ROW_RIGHT_ICON: u32 = 30;
const ROW_TEXT_PX: f32 = 24.0;
const ROW_LINE_H: u32 = 31;
const ROW_LINES: usize = 2;
/// How much of a long text is examined when it is cut or wrapped. A line
/// never holds this many characters on any screen.
const WINDOW: usize = 512;

/// Clamps a font size to what the text helpers draw.
fn px_of(px: f32) -> f32 {
    if px.is_finite() {
        px.clamp(1.0, MAX_TEXT_PX)
    } else {
        1.0
    }
}

/// Width in pixels of `s` in `face` at `px`, rounded up.
pub fn text_w(fonts: &mut Fonts, face: Face, px: f32, s: &str) -> u32 {
    let w = fonts.measure_text(face, px_of(px), s);
    w.ceil().max(0.0) as u32
}

/// Draws `s` with its baseline at `baseline`, the left edge of its first
/// glyph at `x`. Returns the advance in pixels, rounded up.
#[allow(clippy::too_many_arguments)]
pub fn text(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    baseline: f32,
    s: &str,
    ink: u8,
) -> u32 {
    let adv = fonts.draw_text_ink(c, face, px_of(px), x, baseline, s, ink);
    adv.ceil().max(0.0) as u32
}

/// The baseline of a line of text centred in a line box, as CSS does: the
/// glyphs' ascent and descent are centred in `line_h` pixels from `line_top`.
pub fn baseline_for(fonts: &Fonts, line_top: i32, line_h: u32, face: Face, px: f32) -> f32 {
    let m = fonts.line_metrics(face, px_of(px));
    line_top as f32 + (line_h as f32 - (m.ascent + m.descent)) / 2.0 + m.ascent
}

/// One line of `s`, centred in `rect` both ways, in black or `ink`. Cut at `rect`.
pub fn centred(
    fonts: &mut Fonts,
    c: &mut Canvas,
    rect: Rect,
    face: Face,
    px: f32,
    s: &str,
    ink: u8,
) {
    let px = px_of(px);
    let w = text_w(fonts, face, px, s) as f32;
    let x = rect.x as f32 + (rect.w as f32 - w) / 2.0;
    let base = baseline_for(fonts, rect.y, rect.h, face, px);
    within(c, rect, ink, |m, ox, oy| {
        fonts.draw_text_ink(m, face, px, x + ox as f32, base + oy as f32, s, 0);
    });
}

/// `s` cut to at most `max_w` pixels, with "…" at the end when it is cut.
pub fn fit_text(fonts: &mut Fonts, face: Face, px: f32, s: &str, max_w: f32) -> String {
    let px = px_of(px);
    if fonts.measure_text(face, px, s) <= max_w {
        return s.to_string();
    }
    let ends: Vec<usize> = s
        .char_indices()
        .map(|(i, ch)| i + ch.len_utf8())
        .take(WINDOW)
        .collect();
    // Widths grow with the kept prefix, so binary-search the longest one that fits.
    let (mut lo, mut hi) = (0, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand = format!("{}…", s[..ends[mid - 1]].trim_end());
        if fonts.measure_text(face, px, &cand) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        return "…".to_string();
    }
    format!("{}…", s[..ends[lo - 1]].trim_end())
}

/// `s` broken into lines of at most `max_w` pixels, at most `max_lines` of
/// them. Lines break at spaces where they can, and a word longer than a line
/// is broken inside. When text is left over, the last line ends with "…".
/// Never returns an empty line.
pub fn wrap(
    fonts: &mut Fonts,
    face: Face,
    px: f32,
    s: &str,
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() && lines.len() < max_lines {
        if lines.len() + 1 == max_lines {
            lines.push(fit_text(fonts, face, px, rest, max_w));
            break;
        }
        let end = break_at(fonts, face, px, rest, max_w);
        lines.push(rest[..end].trim_end().to_string());
        rest = rest[end..].trim_start();
    }
    lines
}

/// Byte index where the first line of `s` ends (`s` does not start with a space).
fn break_at(fonts: &mut Fonts, face: Face, px: f32, s: &str, max_w: f32) -> usize {
    let px = px_of(px);
    if fonts.measure_text(face, px, s) <= max_w {
        return s.len();
    }
    let ends: Vec<usize> = s
        .char_indices()
        .map(|(i, ch)| i + ch.len_utf8())
        .take(WINDOW)
        .collect();
    let (mut lo, mut hi) = (0, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fonts.measure_text(face, px, &s[..ends[mid - 1]]) <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    // At least one character, so the caller always makes progress.
    let e = ends[lo.max(1) - 1];
    if s[e..].starts_with(char::is_whitespace) {
        return e;
    }
    match s[..e].rfind(char::is_whitespace) {
        Some(ws) if ws > 0 => ws,
        _ => e,
    }
}

/// Which corner of the status line is fixed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// The clock starts at `x`.
    Left,
    /// The battery ends at `x`.
    Right,
}

/// The sizes of the status line: the title bar's (`.stt`), the reading menu's
/// (`.ck`) and the side rail's (`.rail .ck`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusSize {
    Stt,
    Ck,
    Rail,
}

struct StatusMetrics {
    px: f32,
    gap: u32,
    spacer: u32,
    icon: u32,
    line: u32,
}

impl StatusSize {
    fn metrics(self) -> StatusMetrics {
        match self {
            StatusSize::Stt => StatusMetrics {
                px: 20.0,
                gap: 7,
                spacer: 5,
                icon: 20,
                line: 24,
            },
            StatusSize::Ck => StatusMetrics {
                px: 20.0,
                gap: 8,
                spacer: 6,
                icon: 20,
                line: 25,
            },
            StatusSize::Rail => StatusMetrics {
                px: 19.0,
                gap: 5,
                spacer: 2,
                icon: 17,
                line: 24,
            },
        }
    }
}

/// One piece of the status line.
enum Piece {
    Text(String),
    Spacer,
    Wifi,
    Battery(u8, bool),
}

/// The status line (`stt()` in the prototype): the clock, a short gap, the
/// Wi-Fi icon when on, the level as "82%", and the battery. Its box is
/// `line` pixels high, with `x` as the left edge (`Align::Left`) or the
/// right edge (`Align::Right`) at top `y`. Returns the width drawn, which is
/// 0 when there is nothing to show.
pub fn status(
    fonts: &mut Fonts,
    c: &mut Canvas,
    st: &Status,
    x: i32,
    y: i32,
    align: Align,
    size: StatusSize,
) -> u32 {
    let m = size.metrics();
    let face = Face::SansBold;
    let mut pieces: Vec<(Piece, u32)> = Vec::new();
    if !st.clock.is_empty() {
        let w = text_w(fonts, face, m.px, &st.clock);
        pieces.push((Piece::Text(st.clock.clone()), w));
    }
    if (st.battery.is_some() || st.wifi) && !pieces.is_empty() {
        pieces.push((Piece::Spacer, m.spacer));
    }
    if st.wifi {
        pieces.push((Piece::Wifi, m.icon));
    }
    if let Some(pct) = st.battery {
        let label = format!("{pct}%");
        let w = text_w(fonts, face, m.px, &label);
        pieces.push((Piece::Text(label), w));
        pieces.push((Piece::Battery(pct, st.charging), 2 * m.icon));
    }
    if pieces.is_empty() {
        return 0;
    }
    let gaps = m.gap * (pieces.len() as u32 - 1);
    let total: u32 = pieces.iter().map(|(_, w)| *w).sum::<u32>() + gaps;
    let left = match align {
        Align::Left => x,
        Align::Right => x - total as i32,
    };
    let rect = Rect {
        x: left,
        y,
        w: total,
        h: m.line,
    };
    let icon_y = y + (m.line as i32 - m.icon as i32) / 2;
    within(c, rect, 0, |cv, ox, oy| {
        let mut cursor = left;
        for (piece, w) in &pieces {
            let (px_x, py) = (cursor + ox, y + oy);
            match piece {
                Piece::Text(s) => {
                    let base = baseline_for(fonts, py, m.line, face, m.px);
                    fonts.draw_text_ink(cv, face, m.px, px_x as f32, base, s, 0);
                }
                Piece::Spacer => {}
                Piece::Wifi => {
                    icons::draw(fonts, cv, Ic::Wifi, px_x, icon_y + oy, m.icon, 0);
                }
                Piece::Battery(pct, charging) => {
                    battery(cv, px_x, icon_y + oy, m.icon, *pct, *charging, 0);
                }
            }
            cursor += *w as i32 + m.gap as i32;
        }
    });
    total
}

/// Icon button (`.ib`): an icon centred in `rect` with the name `label`
/// shown on a long press. Disabled, the icon is grey and still takes the touch.
#[allow(clippy::too_many_arguments)]
pub fn icon_button(
    fonts: &mut Fonts,
    c: &mut Canvas,
    scene: &mut Scene,
    rect: Rect,
    ic: Ic,
    action: Action,
    label: &str,
    enabled: bool,
) {
    draw_icon_centred(fonts, c, rect, ic, IB_ICON, enabled);
    touch(scene, rect, action, Some(label), enabled);
}

/// Navigation button (`.nb`): a 42 px icon centred in `rect`, with the name
/// `label` shown on a long press.
#[allow(clippy::too_many_arguments)]
pub fn nav_button(
    fonts: &mut Fonts,
    c: &mut Canvas,
    scene: &mut Scene,
    rect: Rect,
    ic: Ic,
    action: Action,
    label: &str,
    enabled: bool,
) {
    draw_icon_centred(fonts, c, rect, ic, NB_ICON, enabled);
    touch(scene, rect, action, Some(label), enabled);
}

fn draw_icon_centred(
    fonts: &mut Fonts,
    c: &mut Canvas,
    rect: Rect,
    ic: Ic,
    size: u32,
    enabled: bool,
) {
    let ink = if enabled { 0 } else { DISABLED_ICON };
    let x = rect
        .x
        .saturating_add((rect.w as i32).saturating_sub(size as i32) / 2);
    let y = rect
        .y
        .saturating_add((rect.h as i32).saturating_sub(size as i32) / 2);
    within(c, rect, ink, |m, ox, oy| {
        icons::draw(fonts, m, ic, x + ox, y + oy, size, 0);
    });
}

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BtnStyle {
    /// White with a black border (`.b`).
    Normal,
    /// Black with white text (`.b.k` and `.b.on`).
    Black,
    /// White, grey text and border, and it does nothing (`.b.dis`).
    Disabled,
}

/// What a button shows and does.
#[derive(Debug, Clone, PartialEq)]
pub struct Btn<'a> {
    /// The label, set in 22 px bold.
    pub text: Option<&'a str>,
    /// An icon, 42 px with no text and 30 px beside text.
    pub icon: Option<Ic>,
    pub style: BtnStyle,
    /// What a tap does.
    pub action: Action,
    /// Shown on a long press. For an icon button this is its name.
    pub hold: Option<&'a str>,
}

/// A button (`.b`), 2 px border and 10 px corners, filling `rect`. The icon
/// and the text sit side by side, centred. Text too wide for the button is
/// cut with "…".
pub fn button(fonts: &mut Fonts, c: &mut Canvas, scene: &mut Scene, rect: Rect, b: &Btn) {
    let (bg, fg, border) = match b.style {
        BtnStyle::Normal => (255, 0, 0),
        BtnStyle::Black => (0, 255, 0),
        BtnStyle::Disabled => (255, DISABLED_TEXT, DISABLED_BORDER),
    };
    fill_round(c, rect, BTN_RADIUS, bg);
    stroke_round(c, rect, BTN_RADIUS, BTN_BORDER, border);

    let face = Face::SansBold;
    let icon_px = match (b.icon, b.text) {
        (None, _) => 0,
        (Some(_), None) => BTN_ICON,
        (Some(_), Some(_)) => BTN_ICON_TEXT,
    };
    let gap = if b.icon.is_some() && b.text.is_some() {
        6
    } else {
        0
    };
    let inner_w = rect.w as f32 - 2.0 * (BTN_BORDER + BTN_PAD as f32);
    let text_max = inner_w - icon_px as f32 - gap as f32;
    let text = b
        .text
        .map(|t| fit_text(fonts, face, BTN_TEXT_PX, t, text_max.max(0.0)));
    let text_w_px = match &text {
        Some(t) => text_w(fonts, face, BTN_TEXT_PX, t),
        None => 0,
    };
    let total = (icon_px + gap + text_w_px) as f32;
    let x0 = rect.x as f32 + (rect.w as f32 - total) / 2.0;
    let icon_x = x0.round() as i32;
    let text_x = x0 + icon_px as f32 + gap as f32;
    let icon_y = rect
        .y
        .saturating_add((rect.h as i32).saturating_sub(icon_px as i32) / 2);
    let base = baseline_for(fonts, rect.y, rect.h, face, BTN_TEXT_PX);
    within(c, rect, fg, |m, ox, oy| {
        if let Some(ic) = b.icon {
            icons::draw(fonts, m, ic, icon_x + ox, icon_y + oy, icon_px, 0);
        }
        if let Some(t) = &text {
            fonts.draw_text_ink(
                m,
                face,
                BTN_TEXT_PX,
                text_x + ox as f32,
                base + oy as f32,
                t,
                0,
            );
        }
    });
    touch(
        scene,
        rect,
        b.action.clone(),
        b.hold,
        b.style != BtnStyle::Disabled,
    );
}

/// A progress bar (`.pb`): a 2 px black border with 5 px corners and a black
/// fill for `fraction` (0 to 1) of the inside.
pub fn progress(c: &mut Canvas, rect: Rect, fraction: f32) {
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    fill_round(c, rect, 5.0, 255);
    let inner = Rect {
        x: rect.x.saturating_add(2),
        y: rect.y.saturating_add(2),
        w: rect.w.saturating_sub(4),
        h: rect.h.saturating_sub(4),
    };
    if inner.w > 0 && inner.h > 0 && f > 0.0 {
        if f >= 1.0 {
            fill_round(c, inner, 3.0, 0);
        } else {
            let fw = inner.w as f32 * f;
            let r = 3.0_f32.min(fw / 2.0).min(inner.h as f32 / 2.0);
            let (x, y, h) = (inner.x as f32, inner.y as f32, inner.h as f32);
            let d = if r > 0.0 {
                format!(
                    "M{} {y}H{}V{}H{}A{r} {r} 0 0 1 {x} {}V{}A{r} {r} 0 0 1 {} {y}Z",
                    x + r,
                    x + fw,
                    y + h,
                    x + r,
                    y + h - r,
                    y + r,
                    x + r,
                )
            } else {
                format!("M{x} {y}H{}V{}H{x}Z", x + fw, y + h)
            };
            fill_path(c, &d, Xf::IDENTITY, 0);
        }
    }
    stroke_round(c, rect, 5.0, 2.0, 0);
}

/// One row of a list (`.row`): an optional icon, the label in 24 px bold
/// (up to two lines), an optional icon on the right. `current` marks the
/// row being read, with a 10 px black bar at its left.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSpec<'a> {
    pub icon: Option<Ic>,
    pub label: &'a str,
    pub right: Option<Ic>,
    pub current: bool,
    pub action: Action,
}

/// Draws a row into `rect`, 76 px high in portrait and 64 in landscape (the
/// caller picks the height with the rect), and pushes its touch area.
pub fn row(fonts: &mut Fonts, c: &mut Canvas, scene: &mut Scene, rect: Rect, r: &RowSpec) {
    fill_rect(c, rect, 255);
    hline(c, rect.x, rect.y, rect.w, 2, ROW_LINE);
    let content = Rect {
        x: rect.x,
        y: rect.y.saturating_add(2),
        w: rect.w,
        h: rect.h.saturating_sub(2),
    };
    if r.current {
        fill_rect(c, Rect { w: 10, ..content }, 0);
    }

    let face = Face::SansBold;
    let left = rect.x.saturating_add(
        ROW_PAD
            + if r.icon.is_some() {
                ROW_ICON as i32 + ROW_GAP
            } else {
                0
            },
    );
    let right_edge = rect.x.saturating_add(rect.w as i32).saturating_sub(
        ROW_PAD
            + if r.right.is_some() {
                ROW_RIGHT_ICON as i32 + ROW_GAP
            } else {
                0
            },
    );
    let max_w = (right_edge.saturating_sub(left)).max(0) as f32;
    let lines = wrap(fonts, face, ROW_TEXT_PX, r.label, max_w, ROW_LINES);
    let block = lines.len() as i32 * ROW_LINE_H as i32;
    let block_top = content.y + (content.h as i32 - block) / 2;
    let baselines: Vec<f32> = (0..lines.len())
        .map(|i| {
            baseline_for(
                fonts,
                block_top + i as i32 * ROW_LINE_H as i32,
                ROW_LINE_H,
                face,
                ROW_TEXT_PX,
            )
        })
        .collect();
    let icon_y = content.y + (content.h as i32 - ROW_ICON as i32) / 2;
    let right_y = content.y + (content.h as i32 - ROW_RIGHT_ICON as i32) / 2;
    within(c, rect, 0, |m, ox, oy| {
        if let Some(ic) = r.icon {
            icons::draw(
                fonts,
                m,
                ic,
                rect.x + ROW_PAD + ox,
                icon_y + oy,
                ROW_ICON,
                0,
            );
        }
        for (line, base) in lines.iter().zip(&baselines) {
            fonts.draw_text_ink(
                m,
                face,
                ROW_TEXT_PX,
                left as f32 + ox as f32,
                base + oy as f32,
                line,
                0,
            );
        }
        if let Some(ic) = r.right {
            icons::draw(
                fonts,
                m,
                ic,
                right_edge + ROW_GAP + ox,
                right_y + oy,
                ROW_RIGHT_ICON,
                0,
            );
        }
    });
    touch(scene, rect, r.action.clone(), None, true);
}

/// A black pill with white bold text in the middle of the screen (`.bubble`).
/// `px` is 40 for a number or a page and 30 for a hold label. It is clamped to
/// the canvas: text wider than the screen is cut with "…".
pub fn bubble(fonts: &mut Fonts, c: &mut Canvas, text: &str, px: f32) {
    let (sw, sh) = (c.width, c.height);
    if sw == 0 || sh == 0 {
        return;
    }
    let px = px_of(px);
    let face = Face::SansBold;
    let line_h = fonts.line_metrics(face, px).height().ceil().max(1.0) as u32;
    let shown = fit_text(fonts, face, px, text, (sw as f32 - 60.0).max(0.0));
    let tw = text_w(fonts, face, px, &shown);
    let bw = tw.saturating_add(60).min(sw);
    let bh = line_h.saturating_add(36).min(sh);
    let rect = Rect {
        x: ((sw - bw) / 2) as i32,
        y: ((sh - bh) / 2) as i32,
        w: bw,
        h: bh,
    };
    fill_round(c, rect, 14.0, 0);
    let tx = rect.x as f32 + (bw as f32 - tw as f32) / 2.0;
    let base = baseline_for(fonts, rect.y + 18, line_h, face, px);
    within(c, rect, 255, |m, ox, oy| {
        fonts.draw_text_ink(m, face, px, tx + ox as f32, base + oy as f32, &shown, 0);
    });
}

/// Fills `rect` with `ink`, clipped to the canvas.
pub fn fill(c: &mut Canvas, rect: Rect, ink: u8) {
    fill_rect(c, rect, ink);
}

/// A horizontal line `t` pixels thick from (`x`, `y`) across `w` pixels.
pub fn hline(c: &mut Canvas, x: i32, y: i32, w: u32, t: u32, ink: u8) {
    fill_rect(c, Rect { x, y, w, h: t }, ink);
}

/// A vertical line `t` pixels wide from (`x`, `y`) down `h` pixels.
pub fn vline(c: &mut Canvas, x: i32, y: i32, h: u32, t: u32, ink: u8) {
    fill_rect(c, Rect { x, y, w: t, h }, ink);
}

/// Opaque fill of `rect` with `ink`, clipped to the canvas. The arithmetic is
/// done in 64 bits, so a huge rect cannot overflow.
fn fill_rect(c: &mut Canvas, rect: Rect, ink: u8) {
    let x0 = (rect.x as i64).clamp(0, c.width as i64);
    let y0 = (rect.y as i64).clamp(0, c.height as i64);
    let x1 = (rect.x as i64 + rect.w as i64).clamp(0, c.width as i64);
    let y1 = (rect.y as i64 + rect.h as i64).clamp(0, c.height as i64);
    if x1 > x0 && y1 > y0 {
        c.fill_rect(
            x0 as i32,
            y0 as i32,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
            ink,
        );
    }
}

/// Records a touch area for `rect` with its action, label and enabled state.
fn touch(scene: &mut Scene, rect: Rect, action: Action, label: Option<&str>, enabled: bool) {
    scene.hots.push(Hot {
        rect,
        action,
        label: label.map(str::to_string),
        enabled,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: u32, h: u32) -> Rect {
        Rect { x, y, w, h }
    }

    /// A canvas with grey noise, so any stray draw shows up.
    fn noisy(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h);
        for (i, p) in c.pixels.iter_mut().enumerate() {
            *p = (i * 37 % 251) as u8;
        }
        c
    }

    /// Asserts that every pixel outside `rect` is unchanged from `before`.
    fn only_inside(before: &Canvas, after: &Canvas, rect: Rect) {
        assert_eq!(before.pixels.len(), after.pixels.len());
        for y in 0..after.height as i32 {
            for x in 0..after.width as i32 {
                let i = (y as u32 * after.width + x as u32) as usize;
                if !rect.contains(x, y) {
                    assert_eq!(
                        before.pixels[i], after.pixels[i],
                        "drawn outside the rect at {x},{y}"
                    );
                }
            }
        }
    }

    fn tap() -> Action {
        Action::Nothing
    }

    #[test]
    fn baseline_centres_the_line_box() {
        let f = Fonts::new();
        let m = f.line_metrics(Face::Sans, 20.0);
        let b = baseline_for(&f, 100, 40, Face::Sans, 20.0);
        let expect = 100.0 + (40.0 - (m.ascent + m.descent)) / 2.0 + m.ascent;
        assert!((b - expect).abs() < 0.001);
        assert!(b > 100.0 && b < 140.0);
    }

    #[test]
    fn wrap_breaks_at_spaces_and_ellipsises_the_last_line() {
        let mut f = Fonts::new();
        let text = "Alice and her sister sat on the bank and got very tired of sitting";
        let lines = wrap(&mut f, Face::SansBold, 24.0, text, 200.0, 2);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'), "{lines:?}");
        for l in &lines {
            assert!(f.measure_text(Face::SansBold, 24.0, l) <= 200.0, "{l}");
        }
        let short = wrap(&mut f, Face::SansBold, 24.0, "Moby-Dick", 400.0, 2);
        assert_eq!(short, vec!["Moby-Dick".to_string()]);
    }

    #[test]
    fn wrap_breaks_a_long_word_and_keeps_progress() {
        let mut f = Fonts::new();
        let lines = wrap(
            &mut f,
            Face::SansBold,
            24.0,
            "Supercalifragilisticexpialidocious",
            80.0,
            3,
        );
        assert!(lines.len() >= 2 && lines.len() <= 3);
        assert!(lines.iter().all(|l| !l.is_empty()));
        assert!(wrap(&mut f, Face::SansBold, 24.0, "", 80.0, 2).is_empty());
        assert!(wrap(&mut f, Face::SansBold, 24.0, "abc", 80.0, 0).is_empty());
    }

    #[test]
    fn fit_text_keeps_short_text_and_cuts_long_text() {
        let mut f = Fonts::new();
        assert_eq!(fit_text(&mut f, Face::Sans, 20.0, "Hi", 500.0), "Hi");
        let cut = fit_text(
            &mut f,
            Face::Sans,
            20.0,
            "The quick brown fox jumps over",
            100.0,
        );
        assert!(cut.ends_with('…'));
        assert!(f.measure_text(Face::Sans, 20.0, &cut) <= 100.0);
        assert_eq!(fit_text(&mut f, Face::Sans, 20.0, "abc", 0.0), "…");
    }

    #[test]
    fn status_is_right_aligned_and_reports_its_width() {
        let mut f = Fonts::new();
        let st = Status {
            clock: "7:05".into(),
            battery: Some(82),
            charging: false,
            wifi: true,
        };
        let mut c = Canvas::new(300, 40);
        let w = status(&mut f, &mut c, &st, 290, 4, Align::Right, StatusSize::Stt);
        assert!(w > 60 && w < 200, "width {w}");
        assert!(c.pixels.iter().any(|&p| p < 128));
        let left = c
            .pixels
            .iter()
            .enumerate()
            .filter(|(_, &p)| p < 128)
            .map(|(i, _)| i % 300)
            .min()
            .unwrap();
        assert!(
            left as i32 >= 290 - w as i32 - 1,
            "ink starts at the left of the status"
        );
    }

    #[test]
    fn status_hides_what_is_missing() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(300, 40);
        let empty = Status::default();
        assert_eq!(
            status(&mut f, &mut c, &empty, 0, 0, Align::Left, StatusSize::Stt),
            0
        );
        assert!(c.pixels.iter().all(|&p| p == 255));
        let clock_only = Status {
            clock: "9:41".into(),
            ..Default::default()
        };
        let w = status(
            &mut f,
            &mut c,
            &clock_only,
            0,
            0,
            Align::Left,
            StatusSize::Ck,
        );
        assert!(w > 0);
    }

    #[test]
    fn status_sizes_differ() {
        let mut f = Fonts::new();
        let st = Status {
            clock: "10:00".into(),
            battery: Some(50),
            charging: true,
            wifi: false,
        };
        let mut c = Canvas::new(300, 40);
        let stt = status(&mut f, &mut c, &st, 0, 0, Align::Left, StatusSize::Stt);
        let rail = status(&mut f, &mut c, &st, 0, 0, Align::Left, StatusSize::Rail);
        assert!(rail < stt);
    }

    #[test]
    fn icon_button_pushes_its_rect_and_draws_inside_it() {
        let mut f = Fonts::new();
        let rect = r(20, 30, IB_W, IB_H);
        let mut c = noisy(200, 200);
        let before = c.clone();
        let mut s = Scene::default();
        icon_button(&mut f, &mut c, &mut s, rect, Ic::Menu, tap(), "Menu", true);
        only_inside(&before, &c, rect);
        assert_eq!(s.hots.len(), 1);
        assert_eq!(s.hots[0].rect, rect);
        assert_eq!(s.hots[0].label.as_deref(), Some("Menu"));
        assert!(s.hots[0].enabled);
    }

    #[test]
    fn disabled_icon_button_is_grey_and_still_takes_the_touch() {
        let mut f = Fonts::new();
        let rect = r(0, 0, IB_W, IB_H);
        let mut on = Canvas::new(100, 100);
        let mut s = Scene::default();
        icon_button(&mut f, &mut on, &mut s, rect, Ic::Left, tap(), "Back", true);
        let mut off = Canvas::new(100, 100);
        icon_button(
            &mut f,
            &mut off,
            &mut s,
            rect,
            Ic::Left,
            tap(),
            "Back",
            false,
        );
        let darkest = |c: &Canvas| *c.pixels.iter().min().unwrap();
        assert_eq!(darkest(&on), 0);
        assert!(darkest(&off) >= DISABLED_ICON, "disabled ink is #aaa");
        assert!(s.hots[0].enabled);
        assert!(!s.hots[1].enabled, "a disabled hot still takes the touch");
        assert!(s.at(5, 5).is_some());
    }

    #[test]
    fn nav_button_is_42_px_and_inside_its_rect() {
        let mut f = Fonts::new();
        let rect = r(40, 40, NB_W, NB_H);
        let mut c = noisy(200, 200);
        let before = c.clone();
        let mut s = Scene::default();
        nav_button(&mut f, &mut c, &mut s, rect, Ic::Right, tap(), "Next", true);
        only_inside(&before, &c, rect);
        assert_eq!(s.hots[0].rect, rect);
    }

    #[test]
    fn button_styles_draw_inside_and_push_their_rect() {
        let mut f = Fonts::new();
        let styles = [BtnStyle::Normal, BtnStyle::Black, BtnStyle::Disabled];
        for style in styles {
            for (text, icon) in [
                (Some("Done"), None),
                (None, Some(Ic::Ok)),
                (Some("Wi-Fi"), Some(Ic::Wifi)),
            ] {
                let rect = r(10, 20, 220, BTN_H);
                let mut c = noisy(300, 200);
                let before = c.clone();
                let mut s = Scene::default();
                let b = Btn {
                    text,
                    icon,
                    style,
                    action: tap(),
                    hold: Some("Name"),
                };
                button(&mut f, &mut c, &mut s, rect, &b);
                only_inside(&before, &c, rect);
                assert_eq!(s.hots[0].rect, rect);
                assert_eq!(s.hots[0].enabled, style != BtnStyle::Disabled);
            }
        }
    }

    #[test]
    fn black_button_is_black_with_white_text() {
        let mut f = Fonts::new();
        let rect = r(0, 0, 200, BTN_H);
        let mut c = Canvas::new(200, 100);
        let mut s = Scene::default();
        let b = Btn {
            text: Some("Save"),
            icon: None,
            style: BtnStyle::Black,
            action: tap(),
            hold: None,
        };
        button(&mut f, &mut c, &mut s, rect, &b);
        assert_eq!(c.pixels[40 * 200 + 5], 0, "black body");
        let inside_white = (10..66)
            .flat_map(|y| (10..190).map(move |x| (x, y)))
            .filter(|&(x, y)| c.pixels[y * 200 + x] == 255)
            .count();
        assert!(
            inside_white > 20,
            "white text on the black body: {inside_white}"
        );
        assert!(s.hots[0].label.is_none());
    }

    #[test]
    fn long_button_text_is_cut_inside_the_button() {
        let mut f = Fonts::new();
        let rect = r(0, 0, 120, BTN_H);
        let mut c = Canvas::new(130, 90);
        let mut s = Scene::default();
        let b = Btn {
            text: Some("An extremely long label that will never fit"),
            icon: Some(Ic::Edit),
            style: BtnStyle::Normal,
            action: tap(),
            hold: None,
        };
        button(&mut f, &mut c, &mut s, rect, &b);
        assert!(c.pixels[..]
            .chunks(130)
            .skip(80)
            .all(|row| row.iter().all(|&p| p == 255)));
    }

    #[test]
    fn progress_fills_by_fraction_inside_the_border() {
        let rect = r(10, 10, 200, 10);
        let mut c = Canvas::new(230, 30);
        progress(&mut c, rect, 0.5);
        let at = |x: usize| c.pixels[15 * 230 + x];
        // The inside is x 12..208; the fill is half of it, from its left end (which is round).
        assert_eq!(at(13), 0, "fill starts inside the border");
        assert_eq!(at(10 + 100 - 5), 0, "fill reaches half");
        assert_eq!(at(10 + 150), 255, "the rest is empty");
        assert_eq!(at(11), 0, "border is black");
        only_inside(&Canvas::new(230, 30), &c, rect);
        let mut full = Canvas::new(230, 30);
        progress(&mut full, rect, 1.0);
        assert_eq!(
            full.pixels[15 * 230 + 205],
            0,
            "full bar reaches the right end"
        );
        assert_eq!(full.pixels[15 * 230 + 210], 255, "nothing past the border");
    }

    #[test]
    fn progress_clamps_bad_fractions() {
        let rect = r(0, 0, 50, 10);
        for f in [-3.0, f32::NAN, 9.0, f32::INFINITY] {
            let mut c = Canvas::new(60, 20);
            progress(&mut c, rect, f);
            only_inside(&Canvas::new(60, 20), &c, rect);
        }
    }

    #[test]
    fn row_draws_inside_and_pushes_its_rect() {
        let mut f = Fonts::new();
        for (h, current, right) in [
            (ROW_H, true, Some(Ic::Open)),
            (ROW_H_LANDSCAPE, false, None),
        ] {
            let rect = r(0, 50, 400, h);
            let mut c = noisy(420, 200);
            let before = c.clone();
            let mut s = Scene::default();
            let spec = RowSpec {
                icon: Some(Ic::Books),
                label: "A very long book title that needs two lines to show properly here",
                right,
                current,
                action: tap(),
            };
            row(&mut f, &mut c, &mut s, rect, &spec);
            only_inside(&before, &c, rect);
            assert_eq!(s.hots[0].rect, rect);
            assert!(s.hots[0].label.is_none());
        }
    }

    #[test]
    fn current_row_has_a_black_bar_at_the_left() {
        let mut f = Fonts::new();
        let rect = r(0, 0, 300, ROW_H);
        let mut c = Canvas::new(300, 80);
        let mut s = Scene::default();
        let spec = RowSpec {
            icon: None,
            label: "Chapter 1",
            right: None,
            current: true,
            action: tap(),
        };
        row(&mut f, &mut c, &mut s, rect, &spec);
        assert_eq!(c.pixels[40 * 300 + 5], 0);
        assert_eq!(c.pixels[40 * 300 + 15], 255);
        assert_eq!(c.pixels[100], ROW_LINE, "the top line is grey");
    }

    #[test]
    fn bubble_is_centred_and_inside_the_screen() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(600, 800);
        bubble(&mut f, &mut c, "12 / 240", 40.0);
        assert_eq!(c.pixels[400 * 600 + 300], 0, "black at the centre");
        assert_eq!(c.pixels[0], 255, "corner untouched");
        let mut tiny = Canvas::new(40, 20);
        bubble(&mut f, &mut tiny, "A very long bubble text", 40.0);
        bubble(&mut f, &mut Canvas::new(0, 0), "x", 40.0);
    }

    #[test]
    fn hline_vline_and_fill_clip_to_the_canvas() {
        let mut c = Canvas::new(10, 10);
        hline(&mut c, -5, 2, 100, 1, 0);
        assert_eq!(c.pixels[2 * 10], 0);
        assert_eq!(c.pixels[2 * 10 + 9], 0);
        assert_eq!(c.pixels[3 * 10], 255);
        vline(&mut c, 4, -5, 100, 2, 7);
        assert_eq!(c.pixels[9 * 10 + 4], 7);
        assert_eq!(c.pixels[9 * 10 + 5], 7);
        fill(&mut c, r(i32::MAX - 2, i32::MAX - 2, u32::MAX, u32::MAX), 1);
        fill(&mut c, r(0, 0, 0, 5), 0);
        assert_eq!(c.pixels[0], 255, "zero-width fill draws nothing");
    }

    #[test]
    fn zero_tiny_and_huge_sizes_do_not_panic() {
        let mut f = Fonts::new();
        let mut c = noisy(8, 8);
        let mut s = Scene::default();
        let zero = r(0, 0, 0, 0);
        let tiny = r(3, 3, 1, 1);
        let huge = r(-100, -100, u32::MAX, u32::MAX);
        let giant_text = "word ".repeat(4000);
        for rect in [zero, tiny, huge] {
            icon_button(&mut f, &mut c, &mut s, rect, Ic::Zi, tap(), "x", true);
            nav_button(&mut f, &mut c, &mut s, rect, Ic::Zo, tap(), "y", false);
            progress(&mut c, rect, 0.4);
            row(
                &mut f,
                &mut c,
                &mut s,
                rect,
                &RowSpec {
                    icon: Some(Ic::Star),
                    label: giant_text.as_str(),
                    right: Some(Ic::Open),
                    current: true,
                    action: tap(),
                },
            );
            button(
                &mut f,
                &mut c,
                &mut s,
                rect,
                &Btn {
                    text: Some(giant_text.as_str()),
                    icon: Some(Ic::Ok),
                    style: BtnStyle::Normal,
                    action: tap(),
                    hold: None,
                },
            );
            centred(&mut f, &mut c, rect, Face::Sans, 20.0, "centre", 0);
        }
        bubble(&mut f, &mut c, &giant_text, 40.0);
        bubble(&mut f, &mut c, "x", 1.0e9);
        bubble(&mut f, &mut c, "x", f32::NAN);
        let mut m = Canvas::new(4, 4);
        status(
            &mut f,
            &mut m,
            &Status {
                clock: giant_text.clone(),
                battery: Some(255),
                charging: true,
                wifi: true,
            },
            -1000,
            -1000,
            Align::Right,
            StatusSize::Rail,
        );
        assert!(!wrap(&mut f, Face::Sans, 1.0e9, &giant_text, 1.0, 3).is_empty());
        assert!(text_w(&mut f, Face::Sans, f32::INFINITY, "x") > 0);
        assert!(fit_text(&mut f, Face::Sans, 20.0, &giant_text, 50.0).ends_with('…'));
        let _ = text(&mut f, &mut m, Face::Sans, 20.0, f32::NAN, 2.0, "ok", 0);
    }
}

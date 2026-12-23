//! Pure drawing for the v2 screens (Home, All books, Contents, Notes).
//!
//! Each screen is `draw(fonts, data) -> (Canvas, Vec<Hit>)`: plain data in,
//! a 1404x1872 page and the touch areas out. Nothing here reads a clock,
//! a file or the environment. Sizes are pixels from `remarkable/prototype/
//! SPEC.md`; a text size "36/52" is font px 36 on a line 52 px high.
//!
//! Text offsets are byte offsets into the `&str` passed in, always on char
//! boundaries. Counts such as "page" or "chapter" are whole numbers.

use folio_layout::fonts::has_devanagari;
use folio_layout::{wrap_lines, Canvas, Face, Fonts};

use crate::draw::{self, P};
use crate::ui::Rect;

pub mod add;
pub mod books;
pub mod contents;
pub mod home;
pub mod home_book;
pub mod notes;

/// Page width and height in pixels (portrait).
pub const PAGE_W: u32 = 1404;
pub const PAGE_H: u32 = 1872;

/// Ink (black).
pub const INK: u8 = 0;
/// Second text, grey 68.
pub const SECOND: u8 = 68;
/// Thin rules, ribbon, marked ticks: grey 85.
pub const RULE: u8 = 85;
/// Mark fill behind text: grey 204.
pub const MARK: u8 = 204;
/// Ornament lines: grey 119.
pub const ORNAMENT: u8 = 119;
/// Blank page.
pub const PAPER: u8 = 255;

/// The bottom strip's top edge and the row of buttons inside it.
/// Order on every screen: Home far left (Close on Home itself), then
/// Back, then the tools, then value controls (Previous/Next, -/+) at
/// the right.
pub const STRIP_Y: i32 = 1724;
pub const TOOL_Y: f32 = 1734.0;
pub const TOOL_H: i32 = 100;

/// What a tap does. Indexes refer to the data the screen was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Close,
    ContinueBook,
    /// Index of a book in the library.
    OpenBook(usize),
    /// A place in the text: spine item, block and char in the block.
    GoTo {
        spine: usize,
        block: usize,
        ch: usize,
    },
    AllBooks,
    /// Index of a shelf in the list shown.
    OpenShelf(usize),
    /// From a shelf to the one that holds it.
    ShelfUp,
    AllNotes,
    Home,
    BackToPage,
    Contents,
    Notes,
    SortRecent,
    SortTitle,
    SortAuthor,
    PrevPage,
    NextPage,
    LookAgain,
    /// Opens Add books; Done leaves it; Retry starts the server again.
    AddBooks,
    AddDone,
    Retry,
    /// Index of a row in "Just arrived".
    OpenArrived(usize),
}

/// A touch area and what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub rect: Rect,
    pub action: Action,
}

pub fn hit(x: i32, y: i32, w: i32, h: i32, action: Action) -> Hit {
    Hit {
        rect: Rect::new(x, y, w, h),
        action,
    }
}

/// A blank page.
pub fn new_page() -> Canvas {
    Canvas::new(PAGE_W, PAGE_H)
}

/// Hindi is never italic: an italic face becomes its upright twin when
/// the text holds Devanagari. Other faces are unchanged.
pub fn face_for(text: &str, face: Face) -> Face {
    if !has_devanagari(text) {
        return face;
    }
    match face {
        Face::SerifItalic => Face::Serif,
        Face::SansItalic => Face::Sans,
        Face::AndikaItalic => Face::Andika,
        f => f,
    }
}

/// Baseline of a line whose box starts at `top` and is `lh` high.
pub fn baseline(fonts: &mut Fonts, face: Face, px: f32, top: f32, lh: f32) -> f32 {
    let m = fonts.line_metrics(face, px);
    top + (lh - (m.ascent + m.descent)) / 2.0 + m.ascent
}

/// Baseline that centres a line on `cy` (ascent and descent balanced).
pub fn baseline_mid(fonts: &mut Fonts, face: Face, px: f32, cy: f32) -> f32 {
    let m = fonts.line_metrics(face, px);
    cy + (m.ascent - m.descent) / 2.0
}

/// Advance of one line of `s` (with the Devanagari rule applied).
pub fn measure(fonts: &mut Fonts, face: Face, px: f32, s: &str) -> f32 {
    let f = face_for(s, face);
    fonts.measure_text(f, px, s)
}

/// Draw one line with its box top at `top` and line height `lh`, from `x`.
/// Returns the advance.
#[allow(clippy::too_many_arguments)]
pub fn text(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    top: f32,
    lh: f32,
    s: &str,
    ink: u8,
) -> f32 {
    let f = face_for(s, face);
    let b = baseline(fonts, f, px, top, lh);
    fonts.draw_text_ink(c, f, px, x, b, s, ink)
}

/// Draw one line ending at `right`, box top at `top`.
#[allow(clippy::too_many_arguments)]
pub fn text_right(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    right: f32,
    top: f32,
    lh: f32,
    s: &str,
    ink: u8,
) {
    let w = measure(fonts, face, px, s);
    text(fonts, c, face, px, right - w, top, lh, s, ink);
}

/// Draw one line centred on `cx`, box top at `top`.
#[allow(clippy::too_many_arguments)]
pub fn text_centre(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    cx: f32,
    top: f32,
    lh: f32,
    s: &str,
    ink: u8,
) {
    let w = measure(fonts, face, px, s);
    text(fonts, c, face, px, cx - w / 2.0, top, lh, s, ink);
}

/// Draw one line from `x`, centred vertically on `cy`.
#[allow(clippy::too_many_arguments)]
pub fn text_mid(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    cy: f32,
    s: &str,
    ink: u8,
) -> f32 {
    let f = face_for(s, face);
    let b = baseline_mid(fonts, f, px, cy);
    fonts.draw_text_ink(c, f, px, x, b, s, ink)
}

/// Word-wrap `s` into at most `max_lines` lines of `w` px. A cut line ends
/// with "…" (see `folio_layout::wrap_lines`). Empty text gives no lines.
pub fn lines(
    fonts: &mut Fonts,
    face: Face,
    px: f32,
    s: &str,
    w: f32,
    max_lines: usize,
) -> Vec<String> {
    if s.trim().is_empty() {
        return Vec::new();
    }
    let f = face_for(s, face);
    let mut ls = wrap_lines(fonts, f, px, s, w, max_lines);
    // A truncated last line may end mid-word: cut it back to a word boundary.
    if let Some(last) = ls.last_mut() {
        if last.ends_with('…') {
            let base = last.trim_end_matches('…').trim_end();
            if let Some(p) = base.rfind(char::is_whitespace) {
                let cut = format!("{}…", base[..p].trim_end());
                if fonts.measure_text(f, px, &cut) <= w {
                    *last = cut;
                }
            }
        }
    }
    ls
}

/// Draw wrapped lines from `x`, first box top at `top`, each `lh` high.
/// Returns the number of lines drawn.
#[allow(clippy::too_many_arguments)]
pub fn block(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    top: f32,
    lh: f32,
    w: f32,
    max_lines: usize,
    s: &str,
    ink: u8,
) -> usize {
    let ls = lines(fonts, face, px, s, w, max_lines);
    for (i, l) in ls.iter().enumerate() {
        text(fonts, c, face, px, x, top + i as f32 * lh, lh, l, ink);
    }
    ls.len()
}

/// One line cut to `w` px with "…" if needed.
/// Cuts at a word boundary with "…". Falls back to a cluster cut only when
/// the first word alone is too long.
pub fn fit_line(fonts: &mut Fonts, face: Face, px: f32, s: &str, w: f32) -> String {
    let f = face_for(s, face);
    if fonts.measure_text(f, px, s) <= w {
        return s.to_string();
    }
    let starts: Vec<usize> = s
        .char_indices()
        .filter(|&(i, c)| i > 0 && c.is_whitespace())
        .map(|(i, _)| i)
        .collect();
    for &e in starts.iter().rev() {
        let head = s[..e].trim_end();
        if head.is_empty() {
            continue;
        }
        let cand = format!("{head}…");
        if fonts.measure_text(f, px, &cand) <= w {
            return cand;
        }
    }
    folio_layout::fit(fonts, f, px, s, w)
}

/// `s` without a bracketed part at its end: "Emma (excerpt)" is "Emma".
/// Unchanged when nothing would be left.
pub fn without_brackets(s: &str) -> &str {
    let t = s.trim_end();
    let (open, close) = match t.chars().last() {
        Some(')') => ('(', ')'),
        Some(']') => ('[', ']'),
        _ => return s,
    };
    let mut depth = 0;
    for (i, c) in t.char_indices().rev() {
        if c == close {
            depth += 1;
        } else if c == open {
            depth -= 1;
            if depth == 0 {
                let head = t[..i].trim_end();
                return if head.is_empty() { s } else { head };
            }
        }
    }
    s
}

/// [`lines`] for a title: one that is too long first loses a bracketed
/// part at its end, and only then is cut with "…".
pub fn title_lines(
    fonts: &mut Fonts,
    face: Face,
    px: f32,
    s: &str,
    w: f32,
    max: usize,
) -> Vec<String> {
    let bare = without_brackets(s);
    let full = lines(fonts, face, px, s, w, max + 1);
    if full.len() <= max || bare == s {
        return lines(fonts, face, px, s, w, max);
    }
    lines(fonts, face, px, bare, w, max)
}

/// [`fit_line`] for a title, as [`title_lines`].
pub fn fit_title(fonts: &mut Fonts, face: Face, px: f32, s: &str, w: f32) -> String {
    if fonts.measure_text(face_for(s, face), px, s) <= w {
        return s.to_string();
    }
    fit_line(fonts, face, px, without_brackets(s), w)
}

/// Icons on a 24 unit grid, drawn `size` px square with 2 unit strokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Home,
    Pencil,
    List,
    /// A filled triangle pointing left (Previous).
    ChevronLeft,
    /// A filled triangle pointing right (Next).
    ChevronRight,
    /// A back arrow: triangle head and a thick shaft.
    Back,
    Plus,
    Check,
    /// Book spines on a board (All books).
    Shelf,
}

pub fn icon(c: &mut Canvas, kind: Icon, x: f32, y: f32, size: f32) {
    icon_ink(c, kind, x, y, size, INK);
}

/// [`icon`] in any ink (white on a solid black button).
pub fn icon_ink(c: &mut Canvas, kind: Icon, x: f32, y: f32, size: f32, v: u8) {
    // Heavy, solid glyphs on a 24-unit grid, like the Close and +
    // button icons. Cut-outs use the inverse of `v`, which is the
    // button ground for the black/white styles.
    let bg = 255 - v;
    let u = size / 24.0;
    let at = |pts: &[(f32, f32)]| -> Vec<P> {
        pts.iter()
            .map(|&(px, py)| (x + px * u, y + py * u))
            .collect()
    };
    let rect = |c: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, ink: u8| {
        draw::rect_fill(c, x + x0 * u, y + y0 * u, (x1 - x0) * u, (y1 - y0) * u, ink);
    };
    match kind {
        Icon::Home => {
            draw::polygon_fill(
                c,
                &at(&[
                    (12.0, 3.0),
                    (21.5, 11.0),
                    (18.5, 11.0),
                    (18.5, 21.0),
                    (5.5, 21.0),
                    (5.5, 11.0),
                    (2.5, 11.0),
                ]),
                v,
            );
            rect(c, 10.0, 14.5, 14.0, 21.0, bg);
        }
        Icon::Pencil => {
            draw::polygon_fill(
                c,
                &at(&[
                    (16.0, 3.0),
                    (21.0, 8.0),
                    (9.0, 20.0),
                    (3.5, 20.5),
                    (4.5, 15.0),
                ]),
                v,
            );
            draw::polygon_fill(c, &at(&[(3.5, 20.5), (9.0, 20.0), (5.0, 16.0)]), bg);
        }
        Icon::List => {
            for py in [6.0, 12.0, 18.0] {
                rect(c, 3.0, py - 1.6, 6.2, py + 1.6, v);
                rect(c, 9.0, py - 1.1, 21.0, py + 1.1, v);
            }
        }
        Icon::Plus => {
            rect(c, 9.8, 4.0, 14.2, 20.0, v);
            rect(c, 4.0, 9.8, 20.0, 14.2, v);
        }
        Icon::Check => {
            draw::polyline(c, &at(&[(4.0, 12.5), (9.5, 18.5), (20.0, 6.0)]), 3.4 * u, v);
        }
        Icon::Shelf => {
            rect(c, 2.0, 19.0, 22.0, 21.2, v);
            for (sx, sy, sw) in [
                (4.0, 8.0, 3.4),
                (8.6, 5.5, 3.4),
                (13.2, 9.0, 3.4),
                (17.8, 6.5, 3.4),
            ] {
                rect(c, sx, sy, sx + sw, 19.0, v);
            }
        }
        Icon::ChevronLeft => {
            draw::polygon_fill(c, &at(&[(17.0, 4.0), (7.0, 12.0), (17.0, 20.0)]), v);
        }
        Icon::ChevronRight => {
            draw::polygon_fill(c, &at(&[(7.0, 4.0), (17.0, 12.0), (7.0, 20.0)]), v);
        }
        Icon::Back => {
            draw::polygon_fill(c, &at(&[(3.0, 12.0), (11.0, 4.5), (11.0, 19.5)]), v);
            rect(c, 9.0, 10.4, 21.0, 13.6, v);
        }
    }
}

/// One item of the bottom strip. `action: None` is an unavailable
/// button (dashed outline, gray label, not tappable) that keeps its
/// space, such as Previous on the first page. `short` is the label
/// for a crowded row ("" means none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StripItem {
    Tool {
        icon: Icon,
        label: String,
        short: String,
        /// Draw the icon after the label (Next).
        after: bool,
        action: Option<Action>,
    },
    /// Plain text in the strip, such as "1 of 3". Not a touch area.
    Label(String),
}

impl StripItem {
    pub fn tool(icon: Icon, label: &str, action: Option<Action>) -> Self {
        StripItem::Tool {
            icon,
            label: label.to_string(),
            short: String::new(),
            after: false,
            action,
        }
    }

    /// Draws the icon after the label (Next's triangle).
    pub fn with_icon_after(mut self) -> Self {
        if let StripItem::Tool { after, .. } = &mut self {
            *after = true;
        }
        self
    }

    pub fn with_short(mut self, short: &str) -> Self {
        if let StripItem::Tool { short: s, .. } = &mut self {
            *s = short.to_string();
        }
        self
    }
}

const STRIP_LEFT: i32 = 40;
const STRIP_RIGHT: i32 = 1364;

/// Draw the bottom strip (white box, 3 px top line) and its button
/// row across x 40 to 1364, in the order given. Returns the touch
/// areas: exactly the drawn rects of the available buttons.
pub fn bottom_strip(fonts: &mut Fonts, c: &mut Canvas, items: &[StripItem]) -> Vec<Hit> {
    c.fill_rect(0, STRIP_Y, PAGE_W, PAGE_H - STRIP_Y as u32, PAPER);
    draw::rect_fill(c, 0.0, STRIP_Y as f32, PAGE_W as f32, 3.0, INK);
    let pieces: Vec<crate::ui::RowPiece> = items
        .iter()
        .map(|it| match it {
            StripItem::Tool {
                icon: kind,
                label,
                short,
                after,
                action,
            } => crate::ui::RowPiece::Button(crate::ui::ButtonSpec {
                icon: Some(crate::ui::ButtonIcon::Screen(*kind)),
                label,
                short,
                icon_after: *after,
                style: if action.is_some() {
                    crate::ui::ButtonStyle::Normal
                } else {
                    crate::ui::ButtonStyle::Unavailable
                },
            }),
            StripItem::Label(s) => crate::ui::RowPiece::Label(s),
        })
        .collect();
    let rects = crate::ui::draw_row(
        fonts,
        c,
        STRIP_LEFT,
        TOOL_Y as i32,
        STRIP_RIGHT - STRIP_LEFT,
        TOOL_H,
        28,
        &pieces,
    );
    let mut hits = Vec::new();
    for (it, r) in items.iter().zip(&rects) {
        if let StripItem::Tool {
            action: Some(a), ..
        } = it
        {
            hits.push(Hit {
                rect: *r,
                action: a.clone(),
            });
        }
    }
    hits
}

/// Test helper: every touch area is at least 80 px high, inside the page,
/// and no two overlap.
#[cfg(test)]
pub fn assert_hits(hits: &[Hit]) {
    for h in hits {
        let r = h.rect;
        assert!(r.h >= 80, "touch too short: {r:?} {:?}", h.action);
        assert!(r.w > 0, "touch has no width: {r:?}");
        assert!(r.x >= 0 && r.y >= 0, "touch off page: {r:?}");
        assert!(
            r.x + r.w <= PAGE_W as i32 && r.y + r.h <= PAGE_H as i32,
            "touch off page: {r:?}"
        );
    }
    for (i, a) in hits.iter().enumerate() {
        for b in &hits[i + 1..] {
            let (p, q) = (a.rect, b.rect);
            let apart =
                p.x + p.w <= q.x || q.x + q.w <= p.x || p.y + p.h <= q.y || q.y + q.h <= p.y;
            assert!(apart, "touches overlap: {p:?} {q:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hindi_is_never_italic() {
        assert_eq!(face_for("खिड़की", Face::SerifItalic), Face::Serif);
        assert_eq!(face_for("Alice", Face::SerifItalic), Face::SerifItalic);
        assert_eq!(face_for("खिड़की", Face::SerifBold), Face::SerifBold);
    }

    #[test]
    fn wrap_limits_and_adds_ellipsis() {
        let mut f = Fonts::new();
        let s = "one two three four five six seven eight nine ten eleven twelve";
        let ls = lines(&mut f, Face::Serif, 36.0, s, 300.0, 2);
        assert!(!ls.is_empty() && ls.len() <= 2);
        assert!(ls.last().unwrap().ends_with('…'));
        assert!(lines(&mut f, Face::Serif, 36.0, "", 300.0, 3).is_empty());
        assert!(lines(&mut f, Face::Serif, 36.0, s, 300.0, 0).is_empty());
    }

    #[test]
    fn long_titles_lose_a_bracketed_end_before_any_dots() {
        assert_eq!(without_brackets("Emma (an excerpt (1))"), "Emma");
        for s in ["(excerpt)", "Emma", "f(x) maps", "odd)"] {
            assert_eq!(without_brackets(s), s);
        }
        let mut f = Fonts::new();
        let s = "Alice's Adventures in Wonderland (excerpt)";
        let ls = title_lines(&mut f, Face::SerifBold, 74.0, s, 816.0, 2);
        assert_eq!(ls.join(" "), "Alice's Adventures in Wonderland");
        let one = fit_title(&mut f, Face::SerifBold, 60.0, s, 1180.0);
        assert_eq!(one, "Alice's Adventures in Wonderland");
        assert_eq!(
            fit_title(&mut f, Face::Serif, 20.0, s, 1180.0),
            s,
            "kept when it fits"
        );
    }

    #[test]
    fn very_long_word_does_not_panic() {
        let mut f = Fonts::new();
        let word = "x".repeat(2000);
        let ls = lines(&mut f, Face::Serif, 36.0, &word, 200.0, 2);
        assert!(ls.len() <= 2);
    }

    #[test]
    fn right_and_centre_stay_in_place() {
        let mut f = Fonts::new();
        let w = measure(&mut f, Face::Serif, 36.0, "Close");
        assert!(w > 0.0);
        let mut c = new_page();
        text_right(
            &mut f,
            &mut c,
            Face::Serif,
            36.0,
            1340.0,
            100.0,
            50.0,
            "Close",
            INK,
        );
        // Nothing may be drawn past the right edge given.
        let past = (1341..PAGE_W as usize)
            .any(|x| (100..150).any(|y| c.pixels[y * PAGE_W as usize + x] != 255));
        assert!(!past);
    }

    #[test]
    fn strip_hits_are_the_drawn_buttons_only() {
        let mut f = Fonts::new();
        let mut c = new_page();
        let items = vec![
            StripItem::tool(Icon::Home, "Home", Some(Action::Home)),
            // Unavailable: drawn dashed, in its space, but no hit.
            StripItem::tool(Icon::ChevronLeft, "Previous", None).with_short("Prev"),
            StripItem::Label("1 of 3".into()),
            StripItem::tool(Icon::ChevronRight, "Next", Some(Action::NextPage)),
        ];
        let hits = bottom_strip(&mut f, &mut c, &items);
        assert_eq!(hits.len(), 2);
        assert_hits(&hits);
        assert!(hits
            .iter()
            .all(|h| h.rect.y == TOOL_Y as i32 && h.rect.h == TOOL_H));
        // Home is far left, the value control (Next) at the right.
        assert_eq!(hits[0].action, Action::Home);
        assert_eq!(hits[0].rect.x, 40);
        assert_eq!(hits[1].action, Action::NextPage);
        assert!(hits[1].rect.x + hits[1].rect.w <= 1364);
        // The unavailable button is drawn (dashed) between them.
        let y = TOOL_Y as usize;
        let dashed = (hits[0].rect.x + hits[0].rect.w..hits[1].rect.x)
            .any(|x| c.pixels[y * PAGE_W as usize + x as usize] == 0);
        assert!(dashed, "unavailable button drawn in its space");
    }
}

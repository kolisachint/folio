//! Contents (SPEC "Contents"): the book as a journey line. Each chapter is
//! a stop; the line is solid up to the reading place and dashed ahead.
//!
//! Positions: `word` and each chapter's `start` and `words` are word
//! counts in one book. "You are here" sits at t = (word - start) / words
//! on the current chapter's curve, where t is the cubic's own parameter.
//! Marks use the same t on their chapter's curve, kept to 0.20..=0.86.

use folio_layout::fonts::has_devanagari;
use folio_layout::{Canvas, Face, Fonts};

use super::{
    bottom_strip, fit_title, hit, lines, measure, new_page, text, text_mid, Action, Hit, Icon,
    StripItem, INK, PAPER, RULE, SECOND,
};
use crate::draw::{self, P};

/// Chapters on one page of the journey.
pub const ROWS_PER_PAGE: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chapter {
    pub name: String,
    /// Page number shown at the right; `None` until pages are counted.
    pub page: Option<u32>,
    /// First word of the chapter and its length in words.
    pub start: u64,
    pub words: u64,
    /// Where a tap goes: the chapter start.
    pub target: Action,
}

/// A passage marked in a chapter, at parameter `t` of that chapter's curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub chapter: usize,
    pub t: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContentsData {
    pub title: String,
    pub chapters: Vec<Chapter>,
    /// Index of the chapter being read, and the word being read.
    pub current: usize,
    pub word: u64,
    pub marks: Vec<Mark>,
    /// Zero-based page. Use [`page_of`] to open on the current chapter.
    pub page: usize,
}

/// The page that holds chapter `current`.
pub fn page_of(current: usize) -> usize {
    current / ROWS_PER_PAGE
}

const FIRST_Y: f32 = 270.0;
const LEAD_IN: f32 = 60.0;
const SHIFT: f32 = 48.0;
const SOLID: f32 = 8.0;
const AHEAD: f32 = 5.0;
const DASH_GAP: f32 = 11.0;

/// One piece of the journey line, before its status is known.
#[derive(Clone, Copy)]
enum Seg {
    Curve([P; 4]),
    Line(P, P),
}

impl Seg {
    fn point(&self, t: f32) -> P {
        match *self {
            Seg::Curve(p) => draw::cubic_at(p, t),
            Seg::Line(a, b) => (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t),
        }
    }

    fn tangent(&self, t: f32) -> P {
        match *self {
            Seg::Curve(p) => draw::cubic_tangent(p, t),
            Seg::Line(a, b) => (b.0 - a.0, b.1 - a.1),
        }
    }

    /// Curve parameter at arc-length fraction `f` of this piece. Sampled, so
    /// the share is by length along the curve, not by the cubic's own t.
    fn arc_param(&self, f: f32) -> f32 {
        let f = if f.is_finite() {
            f.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let Seg::Curve(p) = *self else { return f };
        const N: usize = 256;
        let mut acc = vec![0.0f32; N + 1];
        let mut prev = draw::cubic_at(p, 0.0);
        for i in 1..=N {
            let q = draw::cubic_at(p, i as f32 / N as f32);
            acc[i] = acc[i - 1] + ((q.0 - prev.0).powi(2) + (q.1 - prev.1).powi(2)).sqrt();
            prev = q;
        }
        let total = acc[N];
        if total <= 0.0 {
            return f;
        }
        let target = f * total;
        let i = acc.partition_point(|&v| v < target).clamp(1, N);
        let span = acc[i] - acc[i - 1];
        let k = if span > 0.0 {
            (target - acc[i - 1]) / span
        } else {
            0.0
        };
        ((i - 1) as f32 + k) / N as f32
    }

    fn part(&self, t0: f32, t1: f32) -> Vec<P> {
        match *self {
            Seg::Curve(p) => draw::cubic_part(p, t0, t1),
            Seg::Line(..) => vec![self.point(t0), self.point(t1)],
        }
    }
}

/// Stop centre for chapter `i` on the page starting at `first`.
fn stop(i: usize, first: usize, spacing: f32) -> P {
    let x = if i.is_multiple_of(2) { 286.0 } else { 314.0 };
    (x, FIRST_Y + (i - first) as f32 * spacing)
}

/// Mark parameter kept inside the visible band; NaN gives the middle.
fn clamp_mark_t(t: f32) -> f32 {
    if t.is_finite() {
        t.clamp(0.20, 0.86)
    } else {
        0.5
    }
}

/// Reading parameter within the current chapter, 0..=1.
fn here_t(data: &ContentsData) -> f32 {
    let Some(ch) = data.chapters.get(data.current) else {
        return 0.0;
    };
    if ch.words == 0 {
        return 0.0;
    }
    let t = data.word.saturating_sub(ch.start) as f32 / ch.words as f32;
    t.clamp(0.0, 1.0)
}

pub fn draw(fonts: &mut Fonts, data: &ContentsData) -> (Canvas, Vec<Hit>) {
    let mut c = new_page();
    let mut hits = Vec::new();
    let n = data.chapters.len();
    let pages = n.div_ceil(ROWS_PER_PAGE);
    let page = data.page.min(pages.saturating_sub(1));
    let first = page * ROWS_PER_PAGE;
    let last = (first + ROWS_PER_PAGE).min(n);
    let spacing = if n > 8 { 122.0 } else { 176.0 };
    let title = fit_title(fonts, Face::SerifBold, 60.0, &data.title, 1180.0);
    text(
        fonts,
        &mut c,
        Face::SerifBold,
        60.0,
        112.0,
        76.0,
        80.0,
        &title,
        INK,
    );

    let segs = segments(data, first, last, spacing);
    let t_here = here_t(data);
    for (j, seg) in &segs {
        draw_segment(&mut c, seg, *j, data.current, t_here);
    }
    for m in &data.marks {
        if let Some((_, seg)) = segs.iter().find(|(j, _)| *j == m.chapter) {
            let u = seg.arc_param(clamp_mark_t(m.t));
            let p = seg.point(u);
            let tan = seg.tangent(u);
            let len = (tan.0 * tan.0 + tan.1 * tan.1).sqrt();
            if len > 0.0 {
                let nx = -tan.1 / len * 20.0;
                let ny = tan.0 / len * 20.0;
                draw::line(
                    &mut c,
                    (p.0 - nx, p.1 - ny),
                    (p.0 + nx, p.1 + ny),
                    7.0,
                    RULE,
                );
            }
        }
    }
    for i in first..last {
        let (x, y) = stop(i, first, spacing);
        let filled = i <= data.current;
        draw::circle_fill(&mut c, x, y, 15.0, if filled { INK } else { PAPER });
        draw::circle_outline(&mut c, x, y, 15.0, 5.0, INK);
    }
    if let Some((_, seg)) = segs.iter().find(|(j, _)| *j == data.current) {
        here_flag(fonts, &mut c, seg.point(seg.arc_param(t_here)));
    }
    for i in first..last {
        let (_, y) = stop(i, first, spacing);
        let ch = &data.chapters[i];
        let current = i == data.current;
        name_and_page(fonts, &mut c, ch, current, y);
        hits.push(hit(
            260,
            (y - spacing / 2.0) as i32,
            1032,
            spacing as i32,
            ch.target.clone(),
        ));
    }
    let back = if pages > 1 {
        "Page"
    } else {
        "Back to the page"
    };
    let mut items = vec![
        StripItem::Tool {
            icon: Icon::ChevronLeft,
            label: back.into(),
            action: Some(Action::BackToPage),
        },
        StripItem::Tool {
            icon: Icon::Home,
            label: "Home".into(),
            action: Some(Action::Home),
        },
        StripItem::Tool {
            icon: Icon::Pencil,
            label: "Notes".into(),
            action: Some(Action::Notes),
        },
    ];
    if pages > 1 {
        items.push(StripItem::Tool {
            icon: Icon::ChevronLeft,
            label: "Previous".into(),
            action: (page > 0).then_some(Action::PrevPage),
        });
        items.push(StripItem::Label(format!("{} of {}", page + 1, pages)));
        items.push(StripItem::Tool {
            icon: Icon::ChevronRight,
            label: "Next".into(),
            action: (page + 1 < pages).then_some(Action::NextPage),
        });
    }
    hits.extend(bottom_strip(fonts, &mut c, &items));
    (c, hits)
}

/// The journey segments that reach this page: a lead-in from the page
/// before, the curves between its stops, and the tail after the last
/// chapter. The page break is not drawn across.
fn segments(data: &ContentsData, first: usize, last: usize, spacing: f32) -> Vec<(usize, Seg)> {
    let n = data.chapters.len();
    let mut out = Vec::new();
    let lo = first.saturating_sub(1);
    for j in lo..last {
        if j < first {
            let (x, y) = stop(first, first, spacing);
            out.push((j, Seg::Line((x, y - LEAD_IN), (x, y))));
        } else if j + 1 < last {
            let (x0, y0) = stop(j, first, spacing);
            let (x1, y1) = stop(j + 1, first, spacing);
            let off = if j.is_multiple_of(2) { -SHIFT } else { SHIFT };
            let third = spacing / 3.0;
            out.push((
                j,
                Seg::Curve([
                    (x0, y0),
                    (x0 + off, y0 + third),
                    (x1 + off, y0 + 2.0 * third),
                    (x1, y1),
                ]),
            ));
        } else if j + 1 == n {
            let (x, y) = stop(j, first, spacing);
            out.push((j, Seg::Line((x, y), (x, y + spacing / 2.0))));
        }
    }
    out
}

/// One segment: solid where read, solid then dashed at the reading place,
/// dashed ahead.
fn draw_segment(c: &mut Canvas, seg: &Seg, j: usize, current: usize, t_here: f32) {
    if j < current {
        draw::polyline(c, &seg.part(0.0, 1.0), SOLID, INK);
    } else if j == current {
        let u = seg.arc_param(t_here);
        draw::polyline(c, &seg.part(0.0, u), SOLID, INK);
        draw::dashed(c, &seg.part(u, 1.0), AHEAD, INK, AHEAD, DASH_GAP);
    } else {
        draw::dashed(c, &seg.part(0.0, 1.0), AHEAD, INK, AHEAD, DASH_GAP);
    }
}

/// The flag: a 3 px line left to x 212 and up 52, a filled triangle, and
/// "You are here" to the left of the pole.
fn here_flag(fonts: &mut Fonts, c: &mut Canvas, p: P) {
    draw::line(c, p, (212.0, p.1), 3.0, INK);
    draw::line(c, (212.0, p.1), (212.0, p.1 - 52.0), 3.0, INK);
    draw::polygon_fill(
        c,
        &[
            (212.0, p.1 - 54.0),
            (212.0, p.1 - 22.0),
            (176.0, p.1 - 38.0),
        ],
        INK,
    );
    let s = "You are here";
    let w = fonts.measure_text(Face::SerifItalic, 26.0, s);
    fonts.draw_text_ink(c, Face::SerifItalic, 26.0, 200.0 - w, p.1 + 10.0, s, INK);
}

/// Name (two lines at most, centred on the stop) and page number.
fn name_and_page(fonts: &mut Fonts, c: &mut Canvas, ch: &Chapter, current: bool, y: f32) {
    let face = if current {
        Face::SerifBold
    } else {
        Face::Serif
    };
    let hindi = has_devanagari(&ch.name);
    let lh = if hindi { 54.0 } else { 48.0 };
    let ls = lines(fonts, face, 37.0, &ch.name, 832.0, 2);
    let top = y - ls.len() as f32 * lh / 2.0;
    for (k, l) in ls.iter().enumerate() {
        text(fonts, c, face, 37.0, 380.0, top + k as f32 * lh, lh, l, INK);
    }
    let Some(pg) = ch.page.map(|p| p.to_string()) else {
        return;
    };
    let w = measure(fonts, Face::Serif, 33.0, &pg);
    text_mid(
        fonts,
        c,
        Face::Serif,
        33.0,
        1292.0 - w,
        y,
        &pg,
        if current { INK } else { SECOND },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::assert_hits;

    fn chapters(n: usize) -> Vec<Chapter> {
        (0..n)
            .map(|i| Chapter {
                name: format!("Chapter {i} with a rather long name that may need two lines to fit"),
                page: (i % 2 == 0).then_some(i as u32 + 1),
                start: i as u64 * 1000,
                words: 1000,
                target: Action::GoTo {
                    spine: 0,
                    block: 0,
                    ch: i,
                },
            })
            .collect()
    }

    fn data(n: usize, current: usize) -> ContentsData {
        ContentsData {
            title: "Alice’s Adventures in Wonderland".into(),
            chapters: chapters(n),
            current,
            word: current as u64 * 1000 + 300,
            marks: vec![Mark {
                chapter: current,
                t: 0.5,
            }],
            page: page_of(current),
        }
    }

    #[test]
    fn curve_maths_is_exact_at_the_ends() {
        let seg = Seg::Curve([
            (286.0, 270.0),
            (238.0, 300.0),
            (266.0, 300.0),
            (314.0, 392.0),
        ]);
        assert_eq!(seg.point(0.0), (286.0, 270.0));
        assert_eq!(seg.point(1.0), (314.0, 392.0));
        let l = Seg::Line((10.0, 0.0), (10.0, 60.0));
        assert_eq!(l.point(0.5), (10.0, 30.0));
    }

    #[test]
    fn split_at_t_covers_the_whole_curve() {
        let seg = Seg::Curve([
            (286.0, 270.0),
            (238.0, 300.0),
            (266.0, 360.0),
            (314.0, 392.0),
        ]);
        let a = seg.part(0.0, 0.4);
        let b = seg.part(0.4, 1.0);
        assert_eq!(a[0], (286.0, 270.0));
        assert_eq!(*a.last().unwrap(), *b.first().unwrap());
        assert_eq!(*b.last().unwrap(), (314.0, 392.0));
    }

    #[test]
    fn three_twelve_and_sixty_chapters_pass() {
        let mut f = Fonts::new();
        for (n, cur) in [(3, 1), (12, 7), (60, 0), (60, 59), (60, 30)] {
            let d = data(n, cur);
            let (_, hits) = draw(&mut f, &d);
            assert_hits(&hits);
            let rows = hits
                .iter()
                .filter(|h| matches!(h.action, Action::GoTo { .. }))
                .count();
            assert_eq!(rows, n.min(ROWS_PER_PAGE));
        }
    }

    #[test]
    fn hindi_names_and_degenerate_data_do_not_panic() {
        let mut f = Fonts::new();
        let mut d = data(3, 0);
        d.chapters[1].name = "गोदान का पहला अध्याय ".repeat(12);
        d.chapters[2].name = String::new();
        d.marks = vec![
            Mark {
                chapter: 99,
                t: f32::NAN,
            },
            Mark { chapter: 0, t: 7.0 },
        ];
        d.word = u64::MAX;
        d.chapters[0].words = 0;
        let (_, hits) = draw(&mut f, &d);
        assert_hits(&hits);
        let empty = ContentsData {
            chapters: vec![],
            page: 4,
            ..data(0, 0)
        };
        let (_, hits) = draw(&mut f, &empty);
        assert_hits(&hits);
    }

    #[test]
    fn arc_fraction_is_true_length_share() {
        let seg = Seg::Curve([(0.0, 0.0), (0.0, 0.0), (300.0, 0.0), (300.0, 0.0)]);
        let total = |u: f32| {
            let pts = seg.part(0.0, u);
            pts.windows(2)
                .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
                .sum::<f32>()
        };
        let whole = total(1.0);
        let u = seg.arc_param(0.25);
        assert!(
            (total(u) / whole - 0.25).abs() < 0.01,
            "share {}",
            total(u) / whole
        );
        assert!(
            (u - 0.25).abs() > 0.05,
            "cubic t must differ from arc share here"
        );
        assert_eq!(Seg::Line((0.0, 0.0), (0.0, 9.0)).arc_param(0.3), 0.3);
    }

    #[test]
    fn reading_place_is_a_fraction_of_the_chapter() {
        let d = data(12, 7);
        let t = here_t(&d);
        assert!((t - 0.3).abs() < 1e-5);
    }
}

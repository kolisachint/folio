//! The open book on Home (SPEC "Open book"): cover, page block, top pages,
//! gutter, ribbon, and the book's text in two justified columns.
//!
//! Frame coordinates are relative to the box origin `(ox, oy)` of the
//! 816x680 box. Text offsets are byte offsets into each paragraph, on char
//! boundaries (out-of-range or split marks are clamped by [`snap`]).

use folio_layout::fonts::has_devanagari;
use folio_layout::{Canvas, Face, Fonts, GrayImage};

use super::home::{Lead, Paragraph};
use super::{baseline, measure, INK, MARK, PAPER, RULE};
use crate::draw::{self, P};

/// Body text size and the column measure (px).
const TEXT_PX: f32 = 20.0;
const COL_W: f32 = 296.0;
const INDENT: f32 = 28.0;
const TEXT_TOP: f32 = 52.0;
/// Height the text may take (whole lines only).
const TEXT_H: f32 = 476.0;
/// Justified gaps may grow by at most this share of a space.
const MAX_GAP_GROW: f32 = 1.5;

/// One line of the flowed text: a byte range of its paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line {
    para: usize,
    start: usize,
    end: usize,
    indent: bool,
    justify: bool,
}

/// Draw the open book with its box origin at `(ox, oy)`. `paras` may be
/// empty (first run: the book without text).
pub fn draw(fonts: &mut Fonts, c: &mut Canvas, ox: f32, oy: f32, paras: &[Paragraph]) {
    frame(c, ox, oy);
    let hindi = paras.iter().any(|p| has_devanagari(&p.text));
    let lh = if hindi { 32.0 } else { 28.0 };
    let rows = (TEXT_H / lh).floor() as usize;
    set_text(fonts, c, ox, oy, paras, lh, 0..2 * rows);
}

/// Draw the open book at `lead`'s page: see [`Lead::picture`].
pub fn draw_pages(fonts: &mut Fonts, c: &mut Canvas, ox: f32, oy: f32, lead: &Lead) {
    frame(c, ox, oy);
    let hindi = lead.text.iter().any(|p| has_devanagari(&p.text));
    let lh = if hindi { 32.0 } else { 28.0 };
    let rows = (TEXT_H / lh).floor() as usize;
    let split = lead.right_at.unwrap_or(lead.text.len());
    let (own, right) = lead.text.split_at(split.min(lead.text.len()));
    let mut from = 0;
    if let Some(p) = &lead.picture {
        // Alone it may take the whole side, else it leaves room for text.
        let most = if own.is_empty() { IMAGE_H } else { 330 };
        let img = shrink(p, IMAGE_W, most);
        let y = if own.is_empty() {
            (IMAGE_H - img.h) / 2
        } else {
            0
        };
        paste(
            c,
            ox as i32 + 84,
            oy as i32 + (TEXT_TOP as i32) + y as i32,
            &img,
        );
        from = if own.is_empty() {
            rows
        } else {
            ((img.h as f32 + 12.0) / lh).ceil() as usize
        };
    }
    let fixed = lead.right_at.is_some() || lead.next.is_some();
    let end = if fixed { rows } else { 2 * rows };
    set_text(fonts, c, ox, oy, own, lh, from.min(end)..end);
    if let Some(p) = &lead.next {
        let img = shrink(p, IMAGE_W, IMAGE_H);
        let y = (IMAGE_H - img.h) / 2;
        paste(
            c,
            ox as i32 + 436,
            oy as i32 + (TEXT_TOP as i32) + y as i32,
            &img,
        );
    } else if fixed {
        set_text(fonts, c, ox, oy, right, lh, rows..2 * rows);
    }
}

/// Fits an image into a `w` x `h` box, centred in the width.
fn shrink(img: &GrayImage, w: u32, h: u32) -> GrayImage {
    let fitted = folio_layout::smooth_image(img, w as f32, h as f32, 4.0);
    let mut out = GrayImage {
        w,
        h: fitted.h,
        pixels: vec![255; (w * fitted.h) as usize],
    };
    let x = ((w - fitted.w.min(w)) / 2) as usize;
    for (d, s) in out
        .pixels
        .chunks_exact_mut(w as usize)
        .zip(fitted.pixels.chunks_exact(fitted.w as usize))
    {
        d[x..x + s.len()].copy_from_slice(s);
    }
    out
}

fn paste(c: &mut Canvas, x: i32, y: i32, img: &GrayImage) {
    for iy in 0..img.h {
        for ix in 0..img.w {
            let at = (y as u32 + iy) * c.width + x as u32 + ix;
            let v = img.pixels.get((iy * img.w + ix) as usize).copied();
            if let (Some(p), Some(v)) = (c.pixels.get_mut(at as usize), v) {
                *p = (*p).min(v);
            }
        }
    }
}

/// Size of the area a PDF page is fitted into on each side of the book.
pub const IMAGE_W: u32 = 296;
pub const IMAGE_H: u32 = 476;

/// Draw PDF pages, at most [`IMAGE_W`] x [`IMAGE_H`], on the open pages.
pub fn images(c: &mut Canvas, ox: i32, oy: i32, pages: &[GrayImage]) {
    for (img, x) in pages.iter().zip([84, 436]) {
        paste(c, ox + x, oy + TEXT_TOP as i32, img);
    }
}

fn frame(c: &mut Canvas, ox: f32, oy: f32) {
    let p = |x: f32, y: f32| (ox + x, oy + y);
    // Cover: flat edges, with the 16 px dip at the spine.
    let mut cover = vec![
        p(3.0, 44.0),
        p(813.0, 44.0),
        p(813.0, 600.0),
        p(440.0, 600.0),
    ];
    push_cubic(
        &mut cover,
        [
            p(440.0, 600.0),
            p(424.0, 610.0),
            p(392.0, 610.0),
            p(376.0, 600.0),
        ],
    );
    cover.push(p(3.0, 600.0));
    draw::polygon_fill(c, &cover, 34);
    close_stroke(c, &cover, 4.0);
    // Page block.
    draw::rect_fill(c, ox + 12.0, oy + 38.0, 792.0, 550.0, PAPER);
    draw::rect_outline(c, ox + 12.0, oy + 38.0, 792.0, 550.0, 2.0, INK);
    // Page edges: four lines each side, mirrored about the spine.
    for x in [20.0, 30.0, 40.0, 50.0] {
        for mx in [x, 816.0 - x] {
            draw::line(c, p(mx, 40.0), p(mx, 552.0), 2.0, RULE);
        }
    }
    // Four page-edge curves below the top pages, 7 px apart.
    for k in 1..=4 {
        let dy = 7.0 * k as f32;
        let left = [
            p(58.0, 552.0 + dy),
            p(176.0, 534.0 + dy),
            p(330.0, 538.0 + dy),
            p(408.0, 574.0 + dy),
        ];
        let right = [
            p(408.0, 574.0 + dy),
            p(486.0, 538.0 + dy),
            p(640.0, 534.0 + dy),
            p(758.0, 552.0 + dy),
        ];
        draw::cubic(c, left, 2.0, RULE);
        draw::cubic(c, right, 2.0, RULE);
    }
    // Top pages: curved top, sides, curved bottom.
    let mut pages = Vec::new();
    push_cubic(
        &mut pages,
        [p(58.0, 24.0), p(170.0, 2.0), p(330.0, 0.0), p(408.0, 34.0)],
    );
    push_cubic(
        &mut pages,
        [p(408.0, 34.0), p(486.0, 0.0), p(646.0, 2.0), p(758.0, 24.0)],
    );
    pages.push(p(758.0, 552.0));
    push_cubic(
        &mut pages,
        [
            p(758.0, 552.0),
            p(640.0, 534.0),
            p(486.0, 538.0),
            p(408.0, 574.0),
        ],
    );
    push_cubic(
        &mut pages,
        [
            p(408.0, 574.0),
            p(330.0, 538.0),
            p(176.0, 534.0),
            p(58.0, 552.0),
        ],
    );
    draw::polygon_fill(c, &pages, PAPER);
    close_stroke(c, &pages, 4.0);
    // Gutter.
    draw::line(c, p(408.0, 34.0), p(408.0, 574.0), 3.0, INK);
    // Ribbon.
    let ribbon = [
        p(436.0, 562.0),
        p(436.0, 664.0),
        p(455.0, 644.0),
        p(474.0, 664.0),
        p(474.0, 550.0),
    ];
    draw::polygon_fill(c, &ribbon, RULE);
    close_stroke(c, &ribbon, 3.0);
}

/// Append a cubic's samples to `out`, skipping a point equal to the last.
fn push_cubic(out: &mut Vec<P>, seg: [P; 4]) {
    for q in draw::cubic_part(seg, 0.0, 1.0) {
        if out.last() != Some(&q) {
            out.push(q);
        }
    }
}

/// Outline a closed point list (the first point is repeated at the end).
fn close_stroke(c: &mut Canvas, pts: &[P], width: f32) {
    if let Some(&first) = pts.first() {
        let mut v = pts.to_vec();
        v.push(first);
        draw::polyline(c, &v, width, INK);
    }
}

/// Clamp a mark to `text` and to char boundaries. `None` if it is empty.
pub fn snap(text: &str, s: usize, e: usize) -> Option<(usize, usize)> {
    let len = text.len();
    let mut s = s.min(len);
    let mut e = e.min(len);
    while s > 0 && !text.is_char_boundary(s) {
        s -= 1;
    }
    while e < len && !text.is_char_boundary(e) {
        e += 1;
    }
    (s < e).then_some((s, e))
}

/// The paragraph's marks, snapped and in order.
fn marks_of(para: &Paragraph) -> Vec<(usize, usize)> {
    para.marks
        .iter()
        .filter_map(|&(s, e)| snap(&para.text, s, e))
        .collect()
}

/// Whitespace-separated words as byte ranges.
fn words(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, ch) in s.char_indices() {
        if ch.is_whitespace() {
            if let Some(a) = start.take() {
                out.push((a, i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(a) = start {
        out.push((a, s.len()));
    }
    out
}

fn width(fonts: &mut Fonts, s: &str) -> f32 {
    fonts.measure_text(Face::Serif, TEXT_PX, s)
}

/// Longest prefix of `word` that fits `avail` and ends on a cluster
/// boundary (never between a letter and its vowel sign). Returns a byte
/// length; at least one cluster is taken so the flow always moves on.
fn cluster_cut(fonts: &mut Fonts, word: &str, avail: f32) -> usize {
    let adv = fonts.byte_advances(Face::Serif, TEXT_PX, word);
    let ok = |end: usize| end == word.len() || adv.get(end).is_some_and(|&a| a != 0.0);
    let mut best = None;
    for (k, ch) in word.char_indices() {
        let end = k + ch.len_utf8();
        if !ok(end) {
            continue;
        }
        if width(fonts, &word[..end]) > avail {
            break;
        }
        best = Some(end);
    }
    best.unwrap_or_else(|| {
        word.char_indices()
            .map(|(k, ch)| k + ch.len_utf8())
            .find(|&end| ok(end))
            .unwrap_or(word.len())
    })
}

/// Greedy line breaking into the column measure, with no hyphenation. A
/// word longer than a line is cut at a char boundary. Stops once `max`
/// lines exist.
fn flow(fonts: &mut Fonts, paras: &[Paragraph], max: usize) -> Vec<Line> {
    let mut out = Vec::new();
    for (pi, para) in paras.iter().enumerate() {
        let mut ws = words(&para.text);
        // The first line continues the page: no indent.
        let mut first = pi > 0;
        let mut i = 0;
        while i < ws.len() {
            if out.len() >= max {
                return out;
            }
            let avail = COL_W - if first { INDENT } else { 0.0 };
            let indent = first;
            first = false;
            let mut j = i + 1;
            while j < ws.len() && width(fonts, &para.text[ws[i].0..ws[j].1]) <= avail {
                j += 1;
            }
            if j == i + 1 && width(fonts, &para.text[ws[i].0..ws[i].1]) > avail {
                let s0 = ws[i].0;
                let cut = cluster_cut(fonts, &para.text[s0..ws[i].1], avail) + s0;
                out.push(Line {
                    para: pi,
                    start: s0,
                    end: cut,
                    indent,
                    justify: false,
                });
                ws[i].0 = cut;
                if cut >= ws[i].1 {
                    i += 1;
                }
                continue;
            }
            out.push(Line {
                para: pi,
                start: ws[i].0,
                end: ws[j - 1].1,
                indent,
                justify: j < ws.len(),
            });
            i = j;
        }
    }
    out
}

/// Sets `paras` on the book's lines `on`, counted down the left side and
/// then the right.
fn set_text(
    fonts: &mut Fonts,
    c: &mut Canvas,
    ox: f32,
    oy: f32,
    paras: &[Paragraph],
    lh: f32,
    on: std::ops::Range<usize>,
) {
    let per_col = (TEXT_H / lh).floor() as usize;
    let lines = flow(fonts, paras, on.len());
    for (at, line) in on.zip(&lines) {
        let col = at / per_col;
        let row = at % per_col;
        let x = ox + if col == 0 { 84.0 } else { 436.0 };
        let top = oy + TEXT_TOP + row as f32 * lh;
        draw_line(fonts, c, x, top, lh, &paras[line.para], line);
    }
}

fn draw_line(
    fonts: &mut Fonts,
    c: &mut Canvas,
    x: f32,
    top: f32,
    lh: f32,
    para: &Paragraph,
    line: &Line,
) {
    let base = baseline(fonts, Face::Serif, TEXT_PX, top, lh);
    let s = &para.text[line.start..line.end];
    let ws: Vec<(usize, usize)> = words(s)
        .into_iter()
        .map(|(a, b)| (a + line.start, b + line.start))
        .collect();
    if ws.is_empty() {
        return;
    }
    let space = measure(fonts, Face::Serif, TEXT_PX, " ");
    let x0 = x + if line.indent { INDENT } else { 0.0 };
    let avail = COL_W - if line.indent { INDENT } else { 0.0 };
    let widths: Vec<f32> = ws
        .iter()
        .map(|&(a, b)| width(fonts, &para.text[a..b]))
        .collect();
    let n = ws.len();
    let gap = if line.justify && n > 1 {
        let sum: f32 = widths.iter().sum();
        let extra = avail - sum - space * (n - 1) as f32;
        let per = extra / (n - 1) as f32;
        if extra >= 0.0 && per <= MAX_GAP_GROW * space {
            space + per
        } else {
            space
        }
    } else {
        space
    };
    let marks = marks_of(para);
    let marked: Vec<bool> = ws
        .iter()
        .map(|&(a, b)| marks.iter().any(|&(s, e)| s < b && e > a))
        .collect();
    let mut pen = x0;
    for k in 0..n {
        if marked[k] {
            draw::rect_fill(c, pen, base - 16.0, widths[k], 20.0, MARK);
            if k + 1 < n && marked[k + 1] {
                draw::rect_fill(c, pen + widths[k], base - 16.0, gap, 20.0, MARK);
            }
        }
        pen += widths[k] + gap;
    }
    let mut pen = x0;
    for k in 0..n {
        let w = &para.text[ws[k].0..ws[k].1];
        fonts.draw_text_ink(c, Face::Serif, TEXT_PX, pen, base, w, INK);
        pen += widths[k] + gap;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_clamps_and_keeps_char_boundaries() {
        let t = "añb";
        assert_eq!(snap(t, 0, 99), Some((0, 4)));
        // Byte 2 is inside "ñ" (bytes 1..3): start moves back, end forward,
        // so a mark on part of a char covers the whole char.
        assert_eq!(snap(t, 2, 2), Some((1, 3)));
        assert_eq!(snap(t, 2, 3), Some((1, 3)));
        assert_eq!(snap(t, 3, 2), None);
        assert_eq!(snap(t, 5, 9), None);
        assert_eq!(snap("", 0, 1), None);
    }

    #[test]
    fn words_split_on_whitespace() {
        assert_eq!(words("  one  two "), vec![(2, 5), (7, 10)]);
        assert!(words("   ").is_empty());
        assert!(words("").is_empty());
    }

    #[test]
    fn flow_breaks_within_the_column_and_never_panics() {
        let mut f = Fonts::new();
        let text = "There was a table set out under a tree in front of the house ".repeat(20);
        let paras = vec![Paragraph {
            text,
            marks: vec![],
        }];
        let lines = flow(&mut f, &paras, 34);
        assert_eq!(lines.len(), 34);
        assert!(!lines[0].indent && !lines[1].indent);
        for l in &lines {
            let s = &paras[0].text[l.start..l.end];
            let avail = COL_W - if l.indent { INDENT } else { 0.0 };
            assert!(width(&mut f, s) <= avail + 0.5, "line too wide: {s:?}");
        }
    }

    #[test]
    fn cluster_cut_keeps_devanagari_clusters_whole() {
        let mut f = Fonts::new();
        let word = "दीयादीयादीयादीयादीयादीया";
        for avail in [10.0, 60.0, 200.0, 1000.0] {
            let cut = cluster_cut(&mut f, word, avail);
            assert!(cut > 0 && cut <= word.len());
            assert!(word.is_char_boundary(cut));
            // A cut never leaves a dangling vowel sign at the start of the rest.
            let rest = &word[cut..];
            assert!(!rest.starts_with('ी'), "vowel sign starts a line: {rest:?}");
        }
    }

    #[test]
    fn hindi_lines_never_start_with_a_vowel_sign() {
        let mut f = Fonts::new();
        let text = "खिड़की की रोशनी में ".repeat(40) + &"दीया".repeat(20);
        let paras = vec![Paragraph {
            text,
            marks: vec![],
        }];
        let lines = flow(&mut f, &paras, 60);
        assert!(!lines.is_empty());
        for l in &lines {
            let first = paras[0].text[l.start..].chars().next().unwrap_or(' ');
            assert!(
                !('\u{093A}'..='\u{094F}').contains(&first),
                "line starts with a sign: {first:?}"
            );
        }
    }

    #[test]
    fn flow_cuts_a_very_long_word() {
        let mut f = Fonts::new();
        let paras = vec![Paragraph {
            text: "w".repeat(500),
            marks: vec![],
        }];
        let lines = flow(&mut f, &paras, 40);
        assert!(!lines.is_empty());
        assert!(lines.iter().all(|l| l.end > l.start));
        assert_eq!(lines.last().unwrap().end, 500);
    }

    #[test]
    fn draw_with_marks_and_no_text_does_not_panic() {
        let mut f = Fonts::new();
        let mut c = Canvas::new(1404, 1872);
        let paras = vec![
            Paragraph {
                text: "नमस्ते दुनिया ".repeat(30),
                marks: vec![(0, 9999), (5, 3)],
            },
            Paragraph {
                text: String::new(),
                marks: vec![(0, 2)],
            },
        ];
        draw(&mut f, &mut c, 64.0, 580.0, &paras);
        draw(&mut f, &mut c, 294.0, 720.0, &[]);
    }
}

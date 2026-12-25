//! Text set like a printed book (reMarkable v6): whole-pixel line grid,
//! justified in every size, face and script, English words cut with a
//! hyphen, no single lines at the foot or head of a page, verse, scene
//! breaks, and a chapter opening with a three-line initial.
//!
//! On only with [`PageStyle::fine`]; without it nothing here runs. Numbers
//! are the prototype's CSS (`remarkable/prototype/folio-rm-v6.html`,
//! `.flow` and `flowHtml`).

use super::*;
use crate::fonts::WORD_PX;
use crate::linebreak::{fit_prefix, tokenize};

/// Options of the printed-book setting. `Settings::justify` is the even
/// right edge; without it lines are ragged and only soft hyphens are used.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fine {
    /// Body line height in whole pixels.
    pub line_px: f32,
    /// Line height of text with Devanagari in it.
    pub deva_line_px: f32,
    /// Cut English words with a hyphen where that fills a line better.
    /// Never applies to Devanagari. For English books only: the patterns
    /// are wrong for other languages.
    pub hyphenate: bool,
    /// Gap between paragraphs, which then have no indent. 0 = indented.
    pub para_gap_px: f32,
    /// Every letter a little bolder; widths stay.
    pub dark: bool,
}

/// First-line indent of a paragraph, in ems.
const INDENT: f32 = 1.35;
/// Indent of verse, in ems.
const VERSE_INDENT: f32 = 2.4;
/// Size of the label above a chapter's title, and its line height.
pub const LABEL_PX: f32 = 28.0;
const LABEL_INK: u8 = 68;
/// Room between the label and the title.
const TITLE_PAD: f32 = 14.0;
/// Size of a Hindi or Marathi chapter's first word, in ems.
const FIRST_WORD: f32 = 1.6;
/// Fewest words, and lines, of a paragraph that opens with an initial.
const INITIAL_WORDS: usize = 27;
const INITIAL_LINES: usize = 3;
/// A cap's height in ems, and how far the initial sits below 2.5 lines.
const CAP_EM: f32 = 0.714;
const INITIAL_DROP_EM: f32 = 0.388;
const SOFT_HYPHEN: char = '\u{ad}';
/// A "word" of more bytes than this is no word, but text without spaces: it
/// is not searched for hyphens again at every line it fills.
const WORD_MAX: usize = 2000;

/// Size of a chapter's title for a body size.
pub fn title_size(size_px: f32) -> f32 {
    (size_px * 1.78).round()
}

/// Baseline in a line box, as browsers set it: whole pixels.
fn baseline(fonts: &Fonts, face: Face, size: f32, lh: f32) -> f32 {
    let m = fonts.line_metrics(face, size);
    let (a, d) = (m.ascent.round(), m.descent.round());
    a + ((lh - a - d) / 2.0).floor()
}

/// One piece of text to set.
struct Piece<'a> {
    segs: &'a [Seg],
    size: f32,
    line_h: f32,
    align: Align,
    hyphenate: bool,
    /// Every run in this face, whatever its style.
    face: Option<Face>,
    force_bold: bool,
    indent: f32,
    /// Extra indent of the first lines, and how many.
    drop: (f32, usize),
    x0: f32,
    w: f32,
    base: u32,
    ink: u8,
    /// Body text, eligible for the contrast curve (see `Op::Text`).
    body: bool,
}

/// `layout::inline` for this setting.
pub(super) fn inline(
    ctx: &mut Ctx,
    f: &Fine,
    segs: &[Seg],
    flow: &Flow,
    x0: f32,
    w: f32,
    char_base: u32,
) -> Vec<Line> {
    let line_h = if flow.deva_bonus && flow.size == ctx.px {
        body_line(f, segs)
    } else {
        (flow.size * flow.lh_factor).round()
    };
    let p = Piece {
        segs,
        size: flow.size,
        line_h,
        align: flow.align,
        hyphenate: f.hyphenate && flow.align == Align::Justify,
        face: None,
        force_bold: flow.force_bold,
        indent: flow.indent,
        drop: (0.0, 0),
        x0,
        w,
        base: char_base,
        ink: 0,
        body: flow.body,
    };
    set(ctx, f, &p)
}

fn body_line(f: &Fine, segs: &[Seg]) -> f32 {
    if segs.iter().any(|s| has_devanagari(&s.text)) {
        f.deva_line_px
    } else {
        f.line_px
    }
}

/// Where a line starts and ends in the text.
struct Cut {
    a: usize,
    b: usize,
    /// Ends inside a word: a hyphen is drawn after it.
    hyphen: bool,
    /// The last line before a forced break or the end.
    last: bool,
}

/// The lines of one piece of text. Every word is its own [`Op::Text`].
fn set(ctx: &mut Ctx, f: &Fine, p: &Piece) -> Vec<Line> {
    let family = ctx.family;
    let fonts = &mut *ctx.fonts;
    let mut text = String::new();
    // Byte range, face, counted, size.
    let mut spans: Vec<(usize, usize, Face, bool, f32)> = Vec::with_capacity(p.segs.len());
    for s in p.segs {
        let a = text.len();
        text.push_str(&s.text);
        let face = p
            .face
            .unwrap_or_else(|| face_of(family, s.style, p.force_bold));
        spans.push((a, text.len(), face, s.counted, p.size * s.size_scale));
    }
    let body = p
        .face
        .unwrap_or_else(|| Face::for_style(family, p.force_bold, false));
    let ascent = baseline(fonts, body, p.size, p.line_h);

    let mut prefix = Vec::with_capacity(text.len() + 1);
    let mut counted_before = Vec::with_capacity(text.len() + 1);
    prefix.push(0.0f32);
    let mut run = 0u32;
    for &(sa, sb, face, counted, size) in &spans {
        let k = size / WORD_PX;
        let mut at = sa;
        while at < sb {
            let rest = &text[at..sb];
            let n = rest.find(is_gap).unwrap_or(rest.len());
            let word = if n > 0 {
                &rest[..n]
            } else {
                &rest[..rest.chars().next().map_or(1, char::len_utf8)]
            };
            let end = prefix.last().copied().unwrap_or(0.0);
            if matches!(word, "\n" | "\u{ad}") {
                prefix.resize(prefix.len() + word.len(), end);
            } else {
                let mut x = end;
                for a in fonts.word_advances(face, word).iter() {
                    x += a * k;
                    prefix.push(x);
                }
            }
            at += word.len();
        }
        for i in sa..sb {
            counted_before.push(run);
            if counted && text.is_char_boundary(i) {
                run += 1;
            }
        }
    }
    counted_before.push(run);

    let width_at = |i: usize| {
        let mut v = p.w;
        if i == 0 {
            v -= p.indent;
        }
        if i < p.drop.1 {
            v -= p.drop.0;
        }
        v.max(0.0)
    };
    let hyphen_w = fonts.word_advances(body, "-").iter().sum::<f32>() * p.size / WORD_PX;
    let cuts = break_text(&text, &prefix, &width_at, hyphen_w, p.hyphenate);

    let mut out = Vec::with_capacity(cuts.len());
    for (i, c) in cuts.iter().enumerate() {
        let end = c.a + text[c.a..c.b].trim_end_matches([' ', SOFT_HYPHEN]).len();
        let nat = prefix[end] - prefix[c.a] + if c.hyphen { hyphen_w } else { 0.0 };
        let avail = width_at(i);
        let mut pen =
            p.x0 + if i == 0 { p.indent } else { 0.0 } + if i < p.drop.1 { p.drop.0 } else { 0.0 };
        let mut extra = 0.0;
        match p.align {
            Align::Justify if !c.last => {
                let n = text[c.a..end].matches(' ').count();
                if n > 0 {
                    extra = ((avail - nat) / n as f32).max(0.0);
                }
            }
            Align::Centre => pen += ((avail - nat) / 2.0).max(0.0),
            _ => {}
        }
        let mut ops = Vec::new();
        let first_span = spans.partition_point(|s| s.1 <= c.a);
        for &(sa, sb, face, counted, size) in &spans[first_span..] {
            if sa >= end {
                break;
            }
            let (mut at, hi) = (sa.max(c.a), sb.min(end));
            while at < hi {
                let rest = &text[at..hi];
                let n = rest.find(is_gap).unwrap_or(rest.len());
                if n == 0 {
                    let gap = rest.chars().next().map_or(1, char::len_utf8);
                    pen += prefix[at + gap] - prefix[at];
                    if rest.starts_with(' ') {
                        pen += extra;
                    }
                    at += gap;
                    continue;
                }
                let w = prefix[at + n] - prefix[at];
                if !rest[..n].trim().is_empty() {
                    ops.push(Op::Text {
                        face,
                        size,
                        x: pen,
                        end_x: pen + w,
                        char: counted.then_some(p.base + counted_before[at]),
                        text: rest[..n].to_string(),
                        ink: p.ink,
                        dy: 0.0,
                        dark: f.dark,
                        body: p.body,
                    });
                }
                pen += w;
                at += n;
            }
        }
        if c.hyphen {
            if let Some(Op::Text {
                face, size, end_x, ..
            }) = ops.last_mut()
            {
                // The word's own area takes in its hyphen, so a mark that
                // goes on in the next line reaches the edge.
                *end_x = pen + hyphen_w;
                let op = Op::Text {
                    face: *face,
                    size: *size,
                    x: pen,
                    end_x: pen + hyphen_w,
                    char: None,
                    text: "-".into(),
                    ink: p.ink,
                    dy: 0.0,
                    dark: f.dark,
                    body: p.body,
                };
                ops.push(op);
            }
        }
        out.push(Line {
            block: 0,
            pos: p.base + counted_before[c.a],
            height: p.line_h,
            ascent,
            gap_before: 0.0,
            gap_after: 0.0,
            glued: false,
            keep: 0,
            ops,
        });
    }
    out
}

/// Chars that end a word op: what justifying widens, forced breaks, and
/// the hyphens that are not drawn.
fn is_gap(c: char) -> bool {
    matches!(c, ' ' | '\n' | SOFT_HYPHEN)
}

/// Fills lines one by one, cutting the word that no longer fits where a
/// hyphen may go, else breaking before it.
fn break_text(
    text: &str,
    prefix: &[f32],
    width_at: &dyn Fn(usize) -> f32,
    hyphen_w: f32,
    hyphenate: bool,
) -> Vec<Cut> {
    let mut out: Vec<Cut> = Vec::new();
    let width = |a: usize, b: usize| {
        let end = a + text[a..b].trim_end_matches([' ', SOFT_HYPHEN]).len();
        prefix[end] - prefix[a]
    };
    let mut push = |a, b, hyphen, last| {
        out.push(Cut { a, b, hyphen, last });
        out.len()
    };
    let mut n = 0;
    let mut ls = 0;
    loop {
        let le = text[ls..].find('\n').map_or(text.len(), |k| ls + k);
        let mut cur = ls;
        for (mut a, b) in tokenize(text, ls, le) {
            // A hair of room: sums of widths are not exact.
            while width(cur, b) > width_at(n) + 0.05 {
                let room = width_at(n) + 0.05 - hyphen_w;
                let cut = word_cuts(text, a, b, hyphenate)
                    .into_iter()
                    .rev()
                    .find(|&e| width(cur, e) <= room);
                if let Some(e) = cut {
                    n = push(cur, e, true, false);
                    cur = e;
                    a = e;
                } else if cur < a {
                    n = push(cur, a, false, false);
                    cur = a;
                } else {
                    // Longer than a line and no place for a hyphen.
                    let mut width_of = |s: &str| {
                        let o = s.as_ptr() as usize - text.as_ptr() as usize;
                        prefix[o + s.len()] - prefix[o]
                    };
                    let e = fit_prefix(text, a, b, width_at(n), &mut width_of, &cut_ok_for(prefix));
                    n = push(a, e, false, e == le);
                    cur = e;
                    a = e;
                    if a == b {
                        break;
                    }
                }
            }
        }
        if cur < le || ls == le {
            n = push(cur, le, false, true);
        }
        if le >= text.len() {
            return out;
        }
        ls = le + 1;
    }
}

/// Ends, in bytes, where the word `text[a..b]` may be cut with a hyphen.
/// Its own soft hyphens win; else the English patterns, on its runs of
/// Latin letters, leaving at least 2 letters before and 3 after the cut and
/// never in a word with a capital, as in the prototype.
fn word_cuts(text: &str, a: usize, b: usize, hyphenate: bool) -> Vec<usize> {
    let word = &text[a..b];
    if word.len() > WORD_MAX || has_devanagari(word) {
        return Vec::new();
    }
    if word.contains(SOFT_HYPHEN) {
        return word
            .match_indices(SOFT_HYPHEN)
            .map(|(i, s)| a + i + s.len())
            .filter(|&e| e < b)
            .collect();
    }
    let mut out = Vec::new();
    if !hyphenate || word.len() < 5 {
        return out;
    }
    let mut at = 0;
    while at < word.len() {
        let rest = &word[at..];
        let n = rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(rest.len());
        // Names stay whole. Very long runs are not English words.
        if (5..=45).contains(&n) && !rest.starts_with(char::is_uppercase) {
            let mut e = a + at;
            for s in hypher::hyphenate_bounded(&rest[..n], hypher::Lang::English, 2, 3) {
                e += s.len();
                if e < a + at + n {
                    out.push(e);
                }
            }
        }
        at += n.max(rest.chars().next().map_or(1, char::len_utf8));
    }
    out
}

// ------------------------------------------------------------- blocks

/// The lines of block `b`. `opening` is how many headings open the
/// chapter; `plain` is a picture page, which has no opening.
pub(super) fn lines(
    ctx: &mut Ctx,
    f: &Fine,
    ch: &Chapter,
    b: usize,
    opening: usize,
    plain: bool,
) -> Vec<Line> {
    let block = &ch.blocks[b];
    if plain {
        return block_lines(ctx, block, false, false);
    }
    // A title said twice stands right after the headings.
    let repeated =
        |i: usize| opening > 0 && i >= opening && i < opening + 3 && repeats_title(ch, i);
    if repeated(b) {
        return Vec::new();
    }
    let prev = b.checked_sub(1).filter(|&i| !repeated(i));
    let after = prev.map(|i| &ch.blocks[i]);
    let first = (0..b).all(|i| i < opening || repeated(i));
    let lh = f.line_px;
    let (before, end) = match block {
        Block::Heading { text, .. } if b < opening => {
            return opening_lines(ctx, f, text, b, opening);
        }
        Block::Heading { .. } => ((0.75 * lh).round(), (0.25 * lh).round()),
        Block::Rule => {
            // At either end of a chapter it is an ornament of the file.
            if first || b + 1 == ch.blocks.len() {
                return Vec::new();
            }
            return stars(ctx, f);
        }
        Block::Paragraph(runs) => {
            if is_stars(runs) {
                return stars(ctx, f);
            }
            let gap = match after {
                Some(Block::Heading { .. }) | None => 0.0,
                Some(_) => f.para_gap_px,
            };
            let indent = f.para_gap_px <= 0.0 && !first && !starts_afresh(after);
            let mut out = paragraph(ctx, f, runs, first, indent);
            if let Some(l) = out.first_mut() {
                l.gap_before += gap;
            }
            return out;
        }
        Block::Quote(inner) if inner.iter().all(is_verse_block) && !inner.is_empty() => {
            let mut out = Vec::new();
            let mut base = 0;
            for p in inner {
                if let Block::Paragraph(runs) = p {
                    out.extend(verse(ctx, f, runs, base));
                }
                base += p.text_len() as u32;
            }
            return out;
        }
        _ => ((0.5 * lh).round(), (0.5 * lh).round()),
    };
    let mut out = Vec::new();
    let (x0, w) = (ctx.margin, ctx.content_w);
    if let Block::Heading { level, text } = block {
        let size = (ctx.px * if *level <= 2 { 1.15 } else { 1.05 }).round();
        let segs = runs_to_segs(text);
        let piece = Piece {
            line_h: lh.max((size * 1.3).round()),
            force_bold: true,
            body: false,
            ..plain_piece(&segs, size, x0, w)
        };
        out = set(ctx, f, &piece);
    } else {
        flatten(ctx, block, x0, w, 0, 0.0, false, &mut out);
    }
    for i in 1..out.len() {
        out[i].glued = out[i].pos <= out[i - 1].pos;
    }
    if let Some(l) = out.first_mut() {
        l.gap_before = before;
    }
    if let Some(l) = out.last_mut() {
        l.gap_after = end;
    }
    out
}

/// Left-aligned text in the body colour; the caller sets the rest.
fn plain_piece(segs: &[Seg], size: f32, x0: f32, w: f32) -> Piece<'_> {
    Piece {
        segs,
        size,
        line_h: size,
        align: Align::Left,
        hyphenate: false,
        face: None,
        force_bold: false,
        indent: 0.0,
        drop: (0.0, 0),
        x0,
        w,
        base: 0,
        ink: 0,
        body: true,
    }
}

/// Whether the text after this block starts without an indent.
fn starts_afresh(b: Option<&Block>) -> bool {
    match b {
        None | Some(Block::Heading { .. } | Block::Image { .. } | Block::Rule) => true,
        Some(Block::Paragraph(runs)) => is_stars(runs),
        _ => false,
    }
}

/// A line of stars between two scenes.
fn is_stars(runs: &[Run]) -> bool {
    let mut marks = 0;
    for c in runs.iter().flat_map(|r| r.text.chars()) {
        match c {
            '*' | '•' | '·' | '⁂' => marks += 1,
            c if c.is_whitespace() => {}
            _ => return false,
        }
    }
    (1..=12).contains(&marks)
}

fn stars(ctx: &mut Ctx, f: &Fine) -> Vec<Line> {
    let (size, face) = (ctx.px, ctx.body_face());
    let gap = 1.2 * size;
    let step = ctx.fonts.measure_text(face, size, "*") + gap;
    let x = ctx.margin + (ctx.content_w - 3.0 * step - gap) / 2.0 + gap;
    vec![Line {
        block: 0,
        pos: 0,
        height: f.line_px,
        ascent: baseline(ctx.fonts, face, size, f.line_px),
        gap_before: 0.0,
        gap_after: 0.0,
        glued: false,
        keep: 0,
        ops: (0..3)
            .map(|i| Op::Text {
                face,
                size,
                x: x + i as f32 * step,
                end_x: x + (i + 1) as f32 * step - gap,
                char: None,
                text: "*".into(),
                ink: 0,
                dy: 0.0,
                dark: f.dark,
                body: false,
            })
            .collect(),
    }]
}

/// Verse: a paragraph of short lines with forced breaks.
fn is_verse(runs: &[Run]) -> bool {
    let mut n = 0;
    let mut len = 0;
    for c in runs.iter().flat_map(|r| r.text.chars()) {
        len += 1;
        if c == '\n' {
            n += 1;
            len = 0;
        }
        if len > 70 || n > 80 {
            return false;
        }
    }
    n > 0
}

fn is_verse_block(b: &Block) -> bool {
    matches!(b, Block::Paragraph(runs) if is_verse(runs))
}

/// Verse stands in, in italics (never Devanagari, which has none), with a
/// quarter line of air above and below each stanza.
fn verse(ctx: &mut Ctx, f: &Fine, runs: &[Run], base: u32) -> Vec<Line> {
    let mut segs = runs_to_segs(runs);
    for s in &mut segs {
        s.style.italic = !has_devanagari(&s.text);
    }
    let dx = VERSE_INDENT * ctx.px;
    let lh = body_line(f, &segs);
    let piece = Piece {
        line_h: lh,
        base,
        ..plain_piece(&segs, ctx.px, ctx.margin + dx, ctx.content_w - dx)
    };
    let mut out = set(ctx, f, &piece);
    if let Some(l) = out.first_mut() {
        l.gap_before = lh / 4.0;
    }
    if let Some(l) = out.last_mut() {
        l.gap_after = lh / 4.0;
    }
    out
}

fn paragraph(ctx: &mut Ctx, f: &Fine, runs: &[Run], first: bool, indent: bool) -> Vec<Line> {
    if is_verse(runs) {
        return verse(ctx, f, runs, 0);
    }
    let mut segs = runs_to_segs(runs);
    let line_h = body_line(f, &segs);
    let (size, x0, w) = (ctx.px, ctx.margin, ctx.content_w);
    let justify = ctx.justify;
    let piece = |segs| Piece {
        line_h,
        align: if justify { Align::Justify } else { Align::Left },
        hyphenate: f.hyphenate && justify,
        indent: if indent { (INDENT * size).round() } else { 0.0 },
        ..plain_piece(segs, size, x0, w)
    };
    if first {
        if let Some(out) = initial(ctx, f, &segs, &piece) {
            return out;
        }
        big_first_word(ctx, &mut segs);
    }
    set(ctx, f, &piece(&segs))
}

/// The opening paragraph with its first letter three lines tall. `None`
/// when it does not start with a Latin capital or is too short for one.
fn initial<'a>(
    ctx: &mut Ctx,
    f: &Fine,
    segs: &[Seg],
    piece: &dyn Fn(&'a [Seg]) -> Piece<'a>,
) -> Option<Vec<Line>> {
    let text: String = segs.iter().map(|s| s.text.as_str()).collect();
    let (letter, mut skip) = drop_initial(&text)?;
    if !letter.is_ascii_uppercase() || text.split_whitespace().count() < INITIAL_WORDS {
        return None;
    }
    let base = skip as u32;
    let mut rest = segs.to_vec();
    for s in &mut rest {
        let at = s.text.char_indices().nth(skip).map(|(i, _)| i);
        skip = skip.saturating_sub(s.text.chars().count());
        s.text.drain(..at.unwrap_or(s.text.len()));
        if skip == 0 {
            break;
        }
    }
    let p = piece(&[]);
    let (lh, em) = (p.line_h, p.size);
    let size = (lh * 2.0 + em * CAP_EM) / CAP_EM;
    // Kids letters are drawn round and even; their bold is not.
    let face = Face::for_style(ctx.family, ctx.family != Family::Kids, false);
    let letter = letter.to_string();
    let wide = ctx.fonts.measure_text(face, size, &letter).ceil();
    // Moved left by its side bearing, 4 px at most, to line up with the text.
    let x = p.x0 - ctx.fonts.ink_left(face, size, &letter).clamp(0.0, 4.0);
    let p = Piece {
        segs: &rest,
        base,
        drop: (wide + 16.0, 3),
        ..p
    };
    let mut out = set(ctx, f, &p);
    if out.len() < INITIAL_LINES {
        return None;
    }
    let first = &mut out[0];
    first.keep = INITIAL_LINES;
    first.ops.push(Op::Text {
        face,
        size,
        x,
        end_x: x + wide,
        char: None,
        text: letter,
        ink: 0,
        dy: lh * 2.5 + em * INITIAL_DROP_EM - first.ascent,
        dark: false,
        body: false,
    });
    Some(out)
}

/// Devanagari has no capitals: the first word is large and bold instead.
fn big_first_word(ctx: &Ctx, segs: &mut Vec<Seg>) {
    let Some(i) = segs.iter().position(|s| !s.text.trim().is_empty()) else {
        return;
    };
    let lead = segs[i].text.len() - segs[i].text.trim_start().len();
    let end = segs[i].text[lead..]
        .find(char::is_whitespace)
        .map_or(segs[i].text.len(), |n| lead + n);
    if !has_devanagari(&segs[i].text[..end]) {
        return;
    }
    let mut rest = segs[i].clone();
    rest.text.drain(..end);
    let word = &mut segs[i];
    word.text.truncate(end);
    word.size_scale = FIRST_WORD;
    word.style.bold = ctx.family != Family::Kids;
    if !rest.text.is_empty() {
        segs.insert(i + 1, rest);
    }
}

/// One heading of a chapter's opening: two lines of air, a small label,
/// the title, a line of air. The first of several headings is the label;
/// a single "CHAPTER I. Down the Rabbit-Hole" is split into both.
fn opening_lines(ctx: &mut Ctx, f: &Fine, runs: &[Run], b: usize, opening: usize) -> Vec<Line> {
    let mut segs = runs_to_segs(runs);
    for s in &mut segs {
        s.style.bold = false;
    }
    let (x0, w) = (ctx.margin, ctx.content_w);
    let label_chars = if b == 0 && opening > 1 {
        usize::MAX
    } else if b == 0 {
        label_len(&runs.iter().map(|r| r.text.as_str()).collect::<String>())
    } else {
        0
    };
    let (label, title) = split_segs(segs, label_chars);
    let mut out = Vec::new();
    let mut top = if b == 0 { 2.0 * f.line_px } else { 0.0 };
    if !label.is_empty() {
        // The break after the label is not a line of its own.
        let mut shown = label.clone();
        if let Some(s) = shown.last_mut() {
            s.text.truncate(s.text.trim_end().len());
        }
        let p = Piece {
            face: Some(Face::Sans),
            ink: LABEL_INK,
            body: false,
            ..plain_piece(&shown, LABEL_PX, x0, w)
        };
        out = set(ctx, f, &p);
        // Never let the lines of a long label touch.
        for l in out.iter_mut().skip(1) {
            l.height += 8.0;
            l.ascent += 8.0;
        }
        pad_top(&mut out, top);
        top = 0.0;
    } else if b == 0 && ctx.style.opening_name_px > 0.0 {
        top += LABEL_PX;
    }
    if !title.is_empty() {
        let size = title_size(ctx.px);
        let deva = title.iter().any(|s| has_devanagari(&s.text));
        let p = Piece {
            line_h: (size * if deva { 1.45 } else { 1.18 }).round(),
            base: if label.is_empty() {
                0
            } else {
                label.iter().map(|s| s.text.chars().count() as u32).sum()
            },
            body: false,
            ..plain_piece(&title, size, x0, w)
        };
        let mut t = set(ctx, f, &p);
        pad_top(&mut t, top + TITLE_PAD);
        out.extend(t);
    }
    if b + 1 == opening {
        if let Some(l) = out.last_mut() {
            l.gap_after = f.line_px;
        }
    }
    out
}

/// Air above a line that stays at the top of a page.
fn pad_top(lines: &mut [Line], pad: f32) {
    if let Some(l) = lines.first_mut() {
        l.height += pad;
        l.ascent += pad;
    }
}

/// Splits after `n` chars; white space at the cut goes with the first part.
fn split_segs(segs: Vec<Seg>, n: usize) -> (Vec<Seg>, Vec<Seg>) {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let mut left = n;
    for s in segs {
        let len = s.text.chars().count();
        if left >= len {
            left -= len;
            a.push(s);
        } else if left == 0 {
            b.push(s);
        } else {
            let at = s
                .text
                .char_indices()
                .nth(left)
                .map_or(s.text.len(), |(i, _)| i);
            let mut rest = s.clone();
            rest.text.drain(..at);
            let mut head = s;
            head.text.truncate(at);
            a.push(head);
            b.push(rest);
            left = 0;
        }
    }
    (a, b)
}

/// The label ("Chapter Seven") and the title ("A Mad Tea-Party") that the
/// opening of a chapter shows, each on one line. The label is empty when
/// there is only a title. `None` without a heading at the start.
pub fn opening_title(ch: &Chapter) -> Option<(String, String)> {
    let n = opening_headings(ch);
    let heads: Vec<String> = ch.blocks[..n]
        .iter()
        .map(|b| match b {
            Block::Heading { text, .. } => text.iter().map(|r| r.text.as_str()).collect(),
            _ => String::new(),
        })
        .collect();
    let line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    match &heads[..] {
        [] => None,
        [one] => {
            let k = label_len(one);
            let head: String = one.chars().take(k).collect();
            let rest: String = one.chars().skip(k).collect();
            let label = line(&head);
            Some((
                label
                    .trim_end_matches(['.', ':', '—', '–', '-', ' '])
                    .into(),
                line(&rest),
            ))
        }
        [label, rest @ ..] => Some((line(label), line(&rest.join(" ")))),
    }
}

/// How many chars of a one-heading opening are its label: a first line of
/// its own, or "Chapter" and a number before the title. 0 = no label.
fn label_len(text: &str) -> usize {
    let chars = |s: &str| s.chars().count();
    if let Some((first, rest)) = text.split_once('\n') {
        let n = chars(first);
        return if n <= 40 && !rest.trim().is_empty() {
            n + 1
        } else {
            0
        };
    }
    let mut words = text.split_inclusive(char::is_whitespace);
    let (Some(kind), Some(no)) = (words.next(), words.next()) else {
        return 0;
    };
    let is_kind = matches!(
        kind.trim().to_lowercase().as_str(),
        "chapter" | "part" | "book" | "अध्याय" | "प्रकरण" | "भाग"
    );
    let mark = no.trim().trim_end_matches(['.', ':', '—', '–']);
    let numeral = !mark.is_empty()
        && (mark.chars().all(char::is_numeric) || mark.chars().all(|c| "IVXLCivxlc".contains(c)));
    let rest = &text[kind.len() + no.len()..];
    // "Chapter 5 Rules" may be one phrase, so the number must end in a mark.
    if is_kind && numeral && mark.len() < no.trim().len() && !rest.trim().is_empty() {
        let dash = rest.len() - rest.trim_start_matches(['—', '–', '-', ' ']).len();
        chars(&text[..kind.len() + no.len() + dash])
    } else {
        0
    }
}

// -------------------------------------------------------------- pages

/// Where a page ends when line `i` of block `b` does not fit: never after
/// one line of a paragraph, never before its last unless it has just three,
/// never after a heading.
/// Lines that go to the next page are taken off `placed`. `skip` is the
/// block's first line on this page.
pub(super) fn page_break(
    placed: &mut Vec<(f32, Line)>,
    ch: &Chapter,
    lines: &[Line],
    b: usize,
    skip: usize,
    i: usize,
    opening: usize,
) -> Pos {
    let more_before = placed.first().is_some_and(|(_, l)| (l.block as usize) < b);
    let mut cut = i;
    // Three lines cannot be parted without a single one: 2 and 1.
    if lines.len() - cut == 1 && cut > skip + 2 {
        cut -= 1;
    }
    while cut > skip && lines[cut].glued {
        cut -= 1;
    }
    if more_before && skip == 0 && cut < 2 && lines.len() > 1 {
        cut = 0;
    } else if cut <= skip && i > skip {
        // Nothing else is on the page: a single line is better than none.
        cut = i;
    }
    placed.truncate(placed.len() - (i - cut));
    if cut > 0 {
        return (b as u32, lines[cut].pos);
    }
    let mut to = b;
    while to > opening
        && matches!(ch.blocks[to - 1], Block::Heading { .. })
        && placed
            .first()
            .is_some_and(|(_, l)| (l.block as usize) < to - 1)
    {
        to -= 1;
        placed.retain(|(_, l)| (l.block as usize) < to);
    }
    (to as u32, 0)
}

#[cfg(test)]
#[path = "fine_tests.rs"]
mod tests;

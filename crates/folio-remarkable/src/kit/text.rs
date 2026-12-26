//! One and many lines of text, mixed Latin and Devanagari.
//!
//! `folio_layout::Fonts` shapes each script with its own font; these add
//! the line box of CSS (`font: 36px/52px` is `px` 36, `lh` 52), cutting
//! with "…", wrapping and alignment.

use folio_layout::fonts::has_devanagari;
use folio_layout::{wrap_lines, Canvas, Face, Fonts};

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
        // The text's own dots are no cut.
        if last.ends_with('…') && !s.trim_end().ends_with(last.as_str()) {
            let base = last.trim_end_matches('…').trim_end();
            let whole = s
                .match_indices(base)
                .any(|(i, _)| s[i + base.len()..].starts_with(char::is_whitespace));
            if let Some(p) = base.rfind(char::is_whitespace).filter(|_| !whole) {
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

/// One line cut to `w` px anywhere between syllables, with "…": what the
/// prototype's `.one` does. [`fit_line`] cuts between words instead.
pub fn cut(fonts: &mut Fonts, face: Face, px: f32, s: &str, w: f32) -> String {
    let f = face_for(s, face);
    folio_layout::fit(fonts, f, px, s, w)
}

/// [`cut`] and [`text`] in one. Returns the advance.
#[allow(clippy::too_many_arguments)]
pub fn one(
    fonts: &mut Fonts,
    c: &mut Canvas,
    face: Face,
    px: f32,
    x: f32,
    top: f32,
    lh: f32,
    w: f32,
    s: &str,
    ink: u8,
) -> f32 {
    let t = cut(fonts, face, px, s, w);
    text(fonts, c, face, px, x, top, lh, &t, ink)
}

/// Digits in the script of the book: "41" is "४१" in Hindi and Marathi.
pub fn digits(n: impl std::fmt::Display, deva: bool) -> String {
    let s = n.to_string();
    if !deva {
        return s;
    }
    s.chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => char::from_u32(0x0966 + d).unwrap_or(c),
            None => c,
        })
        .collect()
}

/// The largest of `sizes` (given from large to small) at which `s` needs at
/// most `max_lines` lines of width `w`, and those lines. At the smallest
/// size the rest is cut off.
pub fn fit_size(
    f: &mut Fonts,
    face: Face,
    sizes: &[f32],
    s: &str,
    w: f32,
    max_lines: usize,
) -> (f32, Vec<String>) {
    for &px in sizes {
        let l = lines(f, face, px, s, w, max_lines + 1);
        let words_fit = l.iter().all(|x| measure(f, face, px, x) <= w);
        if l.len() <= max_lines && words_fit {
            return (px, l);
        }
    }
    let px = sizes.last().copied().unwrap_or(40.0);
    (px, lines(f, face, px, s, w, max_lines))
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
    fn a_text_that_ends_in_dots_is_kept_whole() {
        let mut f = Fonts::new();
        let s = "Turning Wi-Fi on…";
        assert_eq!(lines(&mut f, Face::Serif, 37.0, s, 780.0, 4), [s]);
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
        let mut c = Canvas::new(400, 200);
        text_right(
            &mut f,
            &mut c,
            Face::Serif,
            36.0,
            300.0,
            100.0,
            50.0,
            "Close",
            0,
        );
        // Nothing may be drawn past the right edge given.
        let past = (301..400).any(|x| (100..150).any(|y| c.pixels[y * 400 + x] != 255));
        assert!(!past);
    }

    #[test]
    fn digits_follow_the_script() {
        assert_eq!(digits(1047, true), "१०४७");
        assert_eq!(digits(41, false), "41");
    }
}

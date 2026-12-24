//! Greedy line breaking that works on byte ranges of a string.

use std::ops::Range;

/// Where a line may be cut and how wide it may be.
pub struct Limits<'a> {
    /// Width for line `i` (0 is the first line of the text).
    pub width_at: &'a dyn Fn(usize) -> f32,
    /// Whether a line may end at this byte. Used when a word is too long
    /// and must be cut, so a Devanagari cluster is never split.
    pub cut_ok: &'a dyn Fn(usize) -> bool,
}

/// Splits `text` into lines no wider than `max_w`, returned as byte ranges.
///
/// Break opportunities are after spaces and after `-`, `\u{2010}`, `–` and
/// `—`. A word wider than `max_w` is split at char boundaries. A `\n` forces
/// a break and is not part of any range. Trailing spaces belong to their
/// range but are not measured. Ranges are in order and cover every
/// non-newline byte. An empty input gives one empty range.
pub fn break_lines(
    text: &str,
    max_w: f32,
    width_of: &mut dyn FnMut(&str) -> f32,
) -> Vec<Range<usize>> {
    let lim = Limits {
        width_at: &|_| max_w,
        cut_ok: &|_| true,
    };
    break_lines_with(text, &lim, width_of)
}

/// [`break_lines`] with a width per line and a rule for where a cut is
/// allowed.
///
/// A word that is too long is cut at the longest prefix that fits and is
/// cut only where `cut_ok` allows. If no such cut fits, the shortest allowed
/// cut is taken, so a line may overflow but a cluster is never split.
pub fn break_lines_with(
    text: &str,
    lim: &Limits,
    width_of: &mut dyn FnMut(&str) -> f32,
) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut ls = 0;
    loop {
        let le = text[ls..].find('\n').map_or(text.len(), |k| ls + k);
        wrap_hard_line(text, ls, le, lim, width_of, &mut out);
        if le >= text.len() {
            break;
        }
        ls = le + 1;
    }
    out
}

fn wrap_hard_line(
    text: &str,
    ls: usize,
    le: usize,
    lim: &Limits,
    width_of: &mut dyn FnMut(&str) -> f32,
    out: &mut Vec<Range<usize>>,
) {
    if ls == le {
        out.push(ls..le);
        return;
    }
    let mut cur = ls;
    for (a, b) in tokenize(text, ls, le) {
        let mut a = a;
        while !fits(text, cur, b, (lim.width_at)(out.len()), width_of) {
            if cur < a {
                // Break before this token.
                out.push(cur..a);
                cur = a;
                continue;
            }
            // The token does not fit even on a line of its own: split it.
            let j = fit_prefix(text, a, b, (lim.width_at)(out.len()), width_of, lim.cut_ok);
            out.push(a..j);
            cur = j;
            a = j;
            if a == b {
                break;
            }
        }
    }
    if cur < le {
        out.push(cur..le);
    }
}

/// Splits `text[ls..le]` into words, each ending at a break opportunity.
pub(crate) fn tokenize(text: &str, ls: usize, le: usize) -> Vec<(usize, usize)> {
    let mut tokens = Vec::new();
    let mut a = ls;
    for (i, c) in text[ls..le].char_indices() {
        let end = ls + i + c.len_utf8();
        let is_break_char = matches!(c, ' ' | '-' | '\u{2010}' | '–' | '—');
        let next_is_space = text[end..le].starts_with(' ');
        if end < le && is_break_char && !next_is_space {
            tokens.push((a, end));
            a = end;
        }
    }
    tokens.push((a, le));
    tokens
}

/// Whether `text[start..end]` (trailing spaces ignored) fits in `max_w`.
fn fits(
    text: &str,
    start: usize,
    end: usize,
    max_w: f32,
    width_of: &mut dyn FnMut(&str) -> f32,
) -> bool {
    width_of(text[start..end].trim_end_matches(' ')) <= max_w
}

/// End of the longest prefix of `text[a..b]` that fits and ends where
/// `cut_ok` allows. If no allowed end fits, the first allowed end is taken,
/// so there is always progress. Ends at `b` are always allowed.
pub(crate) fn fit_prefix(
    text: &str,
    a: usize,
    b: usize,
    max_w: f32,
    width_of: &mut dyn FnMut(&str) -> f32,
    cut_ok: &dyn Fn(usize) -> bool,
) -> usize {
    let mut best: Option<usize> = None;
    let mut first: Option<usize> = None;
    for (i, c) in text[a..b].char_indices() {
        let end = a + i + c.len_utf8();
        if end != b && !cut_ok(end) {
            continue;
        }
        first.get_or_insert(end);
        if fits(text, a, end, max_w, width_of) {
            best = Some(end);
        } else if best.is_some() {
            break;
        }
    }
    best.or(first).unwrap_or(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> f32 {
        s.chars().count() as f32
    }

    fn lines(text: &str, max_w: f32) -> Vec<&str> {
        let mut w = |s: &str| chars(s);
        break_lines(text, max_w, &mut w)
            .into_iter()
            .map(|r| &text[r])
            .collect()
    }

    fn ranges(text: &str, max_w: f32) -> Vec<Range<usize>> {
        let mut w = |s: &str| chars(s);
        break_lines(text, max_w, &mut w)
    }

    #[test]
    fn wraps_at_spaces() {
        assert_eq!(lines("aaa bbb ccc", 7.0), vec!["aaa bbb ", "ccc"]);
    }

    #[test]
    fn hyphen_is_a_break_opportunity() {
        assert_eq!(
            lines("well-known thing", 6.0),
            vec!["well-", "known ", "thing"]
        );
    }

    #[test]
    fn dashes_are_break_opportunities() {
        assert_eq!(lines("ab–cd", 3.0), vec!["ab–", "cd"]);
        assert_eq!(lines("ab—cd", 3.0), vec!["ab—", "cd"]);
        assert_eq!(lines("ab\u{2010}cd", 3.0), vec!["ab\u{2010}", "cd"]);
    }

    #[test]
    fn long_word_splits_at_char_boundaries() {
        assert_eq!(lines("abcdefghij", 4.0), vec!["abcd", "efgh", "ij"]);
    }

    #[test]
    fn newline_forces_break_and_is_excluded() {
        assert_eq!(ranges("ab\ncd", 10.0), vec![0..2, 3..5]);
    }

    #[test]
    fn empty_lines_are_kept() {
        assert_eq!(lines("a\n\nb", 10.0), vec!["a", "", "b"]);
    }

    #[test]
    fn empty_text_gives_one_empty_range() {
        assert_eq!(ranges("", 10.0), vec![0..0]);
    }

    #[test]
    fn trailing_spaces_are_not_measured() {
        assert_eq!(lines("ab   ", 2.0), vec!["ab   "]);
    }

    #[test]
    fn multibyte_text_breaks_on_char_boundaries() {
        assert_eq!(lines("héllo wörld", 5.0), vec!["héllo ", "wörld"]);
        assert_eq!(lines("ééééé", 2.0), vec!["éé", "éé", "é"]);
    }

    #[test]
    fn ranges_cover_all_non_newline_bytes() {
        let texts = [
            "The quick brown fox jumps over the lazy dog.\nSecond—line here-ok.",
            "   leading and trailing   \n\n  x  ",
            "ünïcödé wörds with nó spaces-at-all\nend",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "",
            "\n",
        ];
        for text in texts {
            for max in 1..=12 {
                let max = max as f32;
                let rs = ranges(text, max);
                let joined: String = rs.iter().map(|r| &text[r.clone()]).collect();
                assert_eq!(joined, text.replace('\n', ""), "text {text:?} max {max}");
                let mut prev_end = 0;
                for r in &rs {
                    assert!(r.start >= prev_end, "ranges out of order");
                    prev_end = r.end;
                    let s = text[r.clone()].trim_end_matches(' ');
                    assert!(
                        chars(s) <= max || s.chars().count() <= 1,
                        "line {s:?} too wide for {max}"
                    );
                }
            }
        }
    }
}

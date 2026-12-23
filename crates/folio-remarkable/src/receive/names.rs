//! File and shelf names from the phone, made safe for `books/`.
//!
//! Hindi and Marathi stay as typed: only path parts, control characters
//! and leading dots go. The page sends names already in NFC (the browser
//! knows all of Unicode); [`nfc`] repeats it here for the letters our
//! readers use, so no large table is needed on the tablet.

/// Longest file or shelf name kept, in bytes.
pub const MAX_NAME_BYTES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Epub,
    Pdf,
    Text,
}

/// The kind of book a file name claims to be.
pub fn kind_of(name: &str) -> Option<Kind> {
    let (_, ext) = name.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "epub" => Some(Kind::Epub),
        "pdf" => Some(Kind::Pdf),
        "md" | "txt" => Some(Kind::Text),
        _ => None,
    }
}

/// A safe file name. `None` when nothing but an ending is left of it.
pub fn clean_file(raw: &str) -> Option<String> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let name = visible(base);
    let name = name
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end();
    let (stem, ext) = split_ext(name);
    let stem = stem.trim_end();
    if stem.is_empty() {
        return None;
    }
    Some(compose(stem, "", ext))
}

/// A name for a new top-level shelf, or `None` when it cannot be one.
/// Nothing is repaired here beyond spaces: a shelf with another name than
/// the one typed would only confuse.
pub fn clean_shelf(raw: &str) -> Option<String> {
    if raw.chars().any(is_unwanted) {
        return None;
    }
    let name = nfc(raw.trim());
    let bad = name.is_empty()
        || name.len() > MAX_NAME_BYTES
        || name.starts_with('.')
        || name.eq_ignore_ascii_case("__MACOSX")
        || name.contains(['/', '\\', ':']);
    (!bad).then_some(name)
}

/// `name` with ` (n)` before its ending, still within the limit.
pub fn numbered(name: &str, n: u32) -> String {
    let (stem, ext) = split_ext(name);
    compose(stem, &format!(" ({n})"), ext)
}

pub fn stem(name: &str) -> &str {
    split_ext(name).0
}

/// Names that look the same to a reader compare equal.
pub fn fold(name: &str) -> String {
    nfc(name).to_lowercase()
}

/// A short, printable form of a name we refuse, for the tablet's list.
pub fn for_display(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    cut(visible(base).trim(), MAX_NAME_BYTES).to_string()
}

fn visible(s: &str) -> String {
    nfc(&s.chars().filter(|&c| !is_unwanted(c)).collect::<String>())
}

/// Control characters, and the marks that reverse text to hide an ending.
/// The zero-width joiners stay: Hindi and Marathi words need them.
fn is_unwanted(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) => name.split_at(i),
        None => (name, ""),
    }
}

fn compose(stem: &str, suffix: &str, ext: &str) -> String {
    let ext = cut(ext, 16);
    let room = MAX_NAME_BYTES - suffix.len() - ext.len();
    format!("{}{suffix}{ext}", cut(stem, room).trim_end())
}

/// The longest start of `s` within `max` bytes that ends between characters.
fn cut(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// mark, letters without it, the same letters with it.
const PAIRS: &[(char, &str, &str)] = &[
    ('\u{0300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        '\u{0301}',
        "AEIOUYaeiouyCcLlNnRrSsZz",
        "ÁÉÍÓÚÝáéíóúýĆćĹĺŃńŔŕŚśŹź",
    ),
    (
        '\u{0302}',
        "AEIOUaeiouCcGgHhJjSsWwYy",
        "ÂÊÎÔÛâêîôûĈĉĜĝĤĥĴĵŜŝŴŵŶŷ",
    ),
    ('\u{0303}', "ANOanoIiUu", "ÃÑÕãñõĨĩŨũ"),
    ('\u{0304}', "AaEeIiOoUu", "ĀāĒēĪīŌōŪū"),
    ('\u{0306}', "AaEeGgIiOoUu", "ĂăĔĕĞğĬĭŎŏŬŭ"),
    ('\u{0307}', "CcEeGgIZz", "ĊċĖėĠġİŻż"),
    ('\u{0308}', "AEIOUaeiouyY", "ÄËÏÖÜäëïöüÿŸ"),
    ('\u{030A}', "AaUu", "ÅåŮů"),
    ('\u{030B}', "OoUu", "ŐőŰű"),
    ('\u{030C}', "CcDdEeLlNnRrSsTtZz", "ČčĎďĚěĽľŇňŘřŠšŤťŽž"),
    ('\u{0327}', "CcGgKkLlNnRrSsTt", "ÇçĢģĶķĻļŅņŖŗŞşŢţ"),
    ('\u{0328}', "AaEeIiUu", "ĄąĘęĮįŲų"),
    (
        '\u{093C}',
        "\u{0928}\u{0930}\u{0933}",
        "\u{0929}\u{0931}\u{0934}",
    ),
];

/// NFC for Latin letters with one accent and for Devanagari. Other scripts
/// pass unchanged.
pub fn nfc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        // These eight are written as two characters in NFC, never as one.
        let base = match c {
            '\u{0958}' => Some('\u{0915}'),
            '\u{0959}' => Some('\u{0916}'),
            '\u{095A}' => Some('\u{0917}'),
            '\u{095B}' => Some('\u{091C}'),
            '\u{095C}' => Some('\u{0921}'),
            '\u{095D}' => Some('\u{0922}'),
            '\u{095E}' => Some('\u{092B}'),
            '\u{095F}' => Some('\u{092F}'),
            _ => None,
        };
        if let Some(base) = base {
            out.push(base);
            out.push('\u{093C}');
            continue;
        }
        let joined = PAIRS.iter().find(|p| p.0 == c).and_then(|p| {
            let last = out.chars().next_back()?;
            let i = p.1.chars().position(|b| b == last)?;
            p.2.chars().nth(i)
        });
        if let Some(j) = joined {
            out.pop();
            out.push(j);
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hindi_and_marathi_names_stay_whole() {
        for n in [
            "ईदगाह.epub",
            "श्यामची आई.epub",
            "क्षत्रिय.md",
            "र\u{094D}\u{200D}य.txt",
        ] {
            assert_eq!(clean_file(n).as_deref(), Some(n));
        }
        assert_eq!(nfc("\u{0928}\u{093C}"), "\u{0929}");
        assert_eq!(nfc("\u{095C}"), "\u{0921}\u{093C}");
        assert_eq!(nfc("cafe\u{0301}"), "café");
        for p in PAIRS {
            assert_eq!(p.1.chars().count(), p.2.chars().count(), "{:?}", p.0);
        }
    }

    #[test]
    fn path_parts_controls_and_dots_go() {
        assert_eq!(clean_file("../../etc/x.epub").as_deref(), Some("x.epub"));
        assert_eq!(clean_file("C:\\books\\x.pdf").as_deref(), Some("x.pdf"));
        assert_eq!(
            clean_file(".. .hid\u{0}den\n.md").as_deref(),
            Some("hidden.md")
        );
        assert_eq!(
            clean_file("a\u{202E}fdp.epub").as_deref(),
            Some("afdp.epub")
        );
        assert_eq!(clean_file("book .epub").as_deref(), Some("book.epub"));
        for bad in ["", "..", "/", "a/", " . "] {
            assert_eq!(clean_file(bad), None, "{bad:?}");
        }
        // Only an ending: the dot goes, and so does the kind.
        assert_eq!(kind_of(&clean_file(".epub").unwrap()), None);
    }

    #[test]
    fn long_names_end_between_characters() {
        let long = format!("{}.epub", "आ".repeat(300));
        let n = clean_file(&long).unwrap();
        assert!(n.len() <= MAX_NAME_BYTES && n.ends_with("आ.epub"));
        let m = numbered(&n, 12);
        assert!(m.len() <= MAX_NAME_BYTES && m.ends_with("आ (12).epub"));
        assert_eq!(numbered("Heidi.epub", 2), "Heidi (2).epub");
    }

    #[test]
    fn shelf_names() {
        assert_eq!(clean_shelf(" मराठी ").as_deref(), Some("मराठी"));
        let long = "x".repeat(201);
        for bad in [
            "", " ", "..", ".x", "a/b", "a\\b", "a:b", "a\nb", "__MACOSX", &long,
        ] {
            assert_eq!(clean_shelf(bad), None, "{bad:?}");
        }
    }
}

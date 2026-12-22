//! File and folder naming rules (design §7.8).

use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Longest file or folder name kept, in bytes.
pub const MAX_NAME_BYTES: usize = 120;

/// Longest folder name typed in the New folder keyboard, in characters.
pub const MAX_FOLDER_CHARS: usize = 30;

/// The kinds of upload that Folio accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Epub,
    Md,
    Txt,
    Pdf,
    Zip,
}

/// True for names that Folio ignores: dotfiles and the `__MACOSX` folder
/// that macOS puts in zips.
pub fn is_skipped(name: &str) -> bool {
    name.starts_with('.') || name == "__MACOSX"
}

/// Map a file name to its upload kind by extension (any case).
/// Returns `None` for other extensions and names with no extension.
pub fn kind_of(name: &str) -> Option<Kind> {
    let (_, ext) = name.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "epub" => Some(Kind::Epub),
        "md" => Some(Kind::Md),
        "txt" => Some(Kind::Txt),
        "pdf" => Some(Kind::Pdf),
        "zip" => Some(Kind::Zip),
        _ => None,
    }
}

/// Make a name safe for the Kindle file system.
///
/// Keeps letters, digits, spaces and `.-_()`; other characters (including
/// path separators) become `_`. Leading and trailing dots and spaces are
/// trimmed, and the stem's trailing dots and spaces are trimmed too. DOS
/// reserved device names (CON, NUL, COM1, ...) get a leading `_`. An empty
/// result becomes `file`. Names longer than 120 bytes are cut, keeping the
/// extension.
pub fn sanitize(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if is_letter(c) || c.is_ascii_digit() || matches!(c, ' ' | '.' | '-' | '_' | '(' | ')')
            {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(['.', ' ']);
    if trimmed.is_empty() {
        return "file".to_string();
    }
    let (stem, ext) = split_ext(trimmed);
    let stem = stem.trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        return "file".to_string();
    }
    let stem = if is_reserved_device_name(stem) {
        format!("_{stem}")
    } else {
        stem.to_string()
    };
    compose(&stem, ext, MAX_NAME_BYTES)
}

/// A name for `name` inside `dir` that does not clash with an existing entry.
///
/// Adds ` (2)`, ` (3)` and so on before the extension:
/// `Dune.epub` becomes `Dune (2).epub`. The result stays within 120 bytes.
/// `name` should already be sanitized. For folders, use [`unique_folder_name`].
pub fn unique_name(dir: &Path, name: &str) -> String {
    unique_with(dir, name, true)
}

/// Like [`unique_name`], but for folders: no extension is split off,
/// so `My.Book` becomes `My.Book (2)`.
pub fn unique_folder_name(dir: &Path, name: &str) -> String {
    unique_with(dir, name, false)
}

fn unique_with(dir: &Path, name: &str, split: bool) -> String {
    let existing = dir_names_lower(dir);
    if !existing.contains(&name.to_lowercase()) {
        return name.to_string();
    }
    let (stem, ext) = if split { split_ext(name) } else { (name, "") };
    for n in 2u64.. {
        let suffix = format!(" ({n})");
        let candidate = compose_with_suffix(stem, &suffix, ext, MAX_NAME_BYTES);
        if !existing.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!("u64 counter cannot run out")
}

/// Highest clash number tried before giving up.
const MAX_CLASH_NUMBER: u64 = 9999;

/// The names in `dir`, Unicode-lowercased, for a case-insensitive clash
/// check that does not depend on the file system's case folding.
///
/// Known limitation: names are not NFC-normalised, so two spellings that
/// differ only by composition (for example `é` and `e` + U+0301) are not
/// seen as a clash. Full Unicode normalisation needs large tables; folding
/// just ASCII or a hand-picked subset would miss most scripts, so this is
/// left until a normalisation crate is worth its size.
fn dir_names_lower(dir: &Path) -> HashSet<String> {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().to_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

/// Why a folder name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// A character outside the safe set or `__MACOSX`.
    Invalid,
    /// The name starts with a dot, so the scan would skip it.
    LeadingDot,
    /// A DOS reserved device name (CON, NUL, COM1 and so on).
    Reserved,
    TooLong,
    /// Too many clashing names were tried (the clash search is bounded).
    TooMany,
}

impl std::fmt::Display for NameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NameError::Empty => write!(f, "Type a name first."),
            NameError::Invalid => write!(f, "Not allowed: / \\ : * ? \" < > |"),
            NameError::LeadingDot => write!(f, "Cannot start with a dot"),
            NameError::Reserved => write!(f, "That name is reserved"),
            NameError::TooLong => write!(f, "That is long enough"),
            NameError::TooMany => write!(f, "Too many items with that name"),
        }
    }
}

/// True for DOS reserved device names: bare or with any extension, any case,
/// and with trailing spaces before the first dot (Windows ignores those).
fn is_reserved_device_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = base.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

/// True for a letter of any alphabet, including the combining marks that
/// Indic scripts need inside a word (Devanagari vowel signs, virama, anusvara).
///
/// `char::is_alphabetic` is false for many of those marks, so a word such as
/// `हिंदी` would lose its vowel signs. Marks are matched by Unicode block, which
/// is a simple approximation (see the notes on [`is_indic_block`]).
pub fn is_letter(c: char) -> bool {
    c.is_alphabetic() || is_combining_mark(c)
}

/// Combining marks: the Latin accents written as separate characters, the
/// zero-width joiners that Indic words use, and the Indic blocks.
fn is_combining_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{200C}' | '\u{200D}') || is_indic_block(c)
}

/// The Indic blocks from Devanagari (U+0900) to Malayalam (U+0DFF). Their
/// marks are not `is_alphabetic`, so the whole block is accepted except the
/// danda, double danda and abbreviation sign, which are punctuation. Some
/// rare symbols in these blocks are accepted too (verify on device).
fn is_indic_block(c: char) -> bool {
    matches!(c, '\u{0900}'..='\u{0DFF}') && !matches!(c, '\u{0964}' | '\u{0965}' | '\u{0970}')
}

/// True for a character a folder name may contain: letters of any alphabet,
/// digits, space and the FAT-safe signs of the on-screen symbol page.
/// `/`, `\` and `:` are never allowed, and uploads keep the narrower
/// [`sanitize`] set.
fn is_folder_char(c: char) -> bool {
    is_letter(c)
        || c.is_ascii_digit()
        || matches!(
            c,
            ' ' | '-'
                | '_'
                | '.'
                | ','
                | '!'
                | '('
                | ')'
                | '@'
                | '\''
                | '&'
                | '#'
                | '+'
                | '='
                | ';'
        )
}

/// Check a name typed for a new folder. Returns the trimmed name.
///
/// Only the folder set is allowed (see [`is_folder_char`]), so `/`, `\` and
/// `:` are refused, not replaced. Names made only of dots and spaces are
/// refused, and trailing dots and spaces are trimmed (FAT). Names starting
/// with a dot are refused too, because the scan skips them and the folder
/// would vanish. The limit is [`MAX_FOLDER_CHARS`] characters.
pub fn check_folder_name(name: &str) -> Result<String, NameError> {
    let name = name.trim().trim_end_matches(['.', ' ']);
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.chars().count() > MAX_FOLDER_CHARS {
        return Err(NameError::TooLong);
    }
    if name.starts_with('.') {
        return Err(NameError::LeadingDot);
    }
    if name == "__MACOSX" || !name.chars().all(is_folder_char) {
        return Err(NameError::Invalid);
    }
    if is_reserved_device_name(name) {
        return Err(NameError::Reserved);
    }
    Ok(name.to_string())
}

/// A name for a new or moved folder that does not clash inside `dir`.
///
/// Adds ` 2`, ` 3` and so on (space and number, no brackets), so `Fiction`
/// becomes `Fiction 2`. Books keep the ` (2)` form from [`unique_name`].
/// Folder names stay within [`MAX_FOLDER_CHARS`].
pub fn unique_new_folder_name(dir: &Path, name: &str) -> Result<String, NameError> {
    let existing = dir_names_lower(dir);
    if !existing.contains(&name.to_lowercase()) {
        return Ok(name.to_string());
    }
    for n in 2..=MAX_CLASH_NUMBER {
        let candidate = compose_chars(name, &format!(" {n}"), MAX_FOLDER_CHARS);
        if !existing.contains(&candidate.to_lowercase()) {
            return Ok(candidate);
        }
    }
    Err(NameError::TooMany)
}

/// A name for an item moved into `dir` that does not clash: ` 2`, ` 3` and so
/// on, the same rule as a new folder. A folder keeps its dots (`My.Book` becomes
/// `My.Book 2`); a book puts the number before the extension (`Moby.epub`
/// becomes `Moby 2.epub`). Uploads keep [`unique_name`]'s ` (2)` form. Names
/// stay within [`MAX_NAME_BYTES`], cutting the stem on a char boundary to make
/// room for the number.
pub fn unique_moved_name(dir: &Path, name: &str, is_folder: bool) -> Result<String, NameError> {
    let existing = dir_names_lower(dir);
    if !existing.contains(&name.to_lowercase()) {
        return Ok(name.to_string());
    }
    let (stem, ext) = if is_folder {
        (name, "")
    } else {
        split_ext(name)
    };
    for n in 2..=MAX_CLASH_NUMBER {
        let suffix = format!(" {n}");
        let candidate = compose_with_suffix(stem, &suffix, ext, MAX_NAME_BYTES);
        if !existing.contains(&candidate.to_lowercase()) {
            return Ok(candidate);
        }
    }
    Err(NameError::TooMany)
}

/// Join `stem` + `suffix` within `cap` characters, cutting the stem first.
fn compose_chars(stem: &str, suffix: &str, cap: usize) -> String {
    let stem_chars: Vec<char> = stem.chars().collect();
    let suffix_len = suffix.chars().count();
    if stem_chars.len() + suffix_len <= cap {
        return format!("{stem}{suffix}");
    }
    let budget = cap.saturating_sub(suffix_len);
    let cut: String = stem_chars.into_iter().take(budget).collect();
    format!("{cut}{suffix}")
}

/// Split `name` into (stem, ext) where ext keeps its dot.
/// A leading dot alone (`.gitignore`) is not an extension.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Join stem and ext within `cap` bytes, cutting the stem on a char boundary.
fn compose(stem: &str, ext: &str, cap: usize) -> String {
    compose_with_suffix(stem, "", ext, cap)
}

/// Join stem + suffix + ext within `cap` bytes. The stem is cut first so the
/// suffix and extension survive. If the extension alone is too long, the
/// whole string is cut instead.
fn compose_with_suffix(stem: &str, suffix: &str, ext: &str, cap: usize) -> String {
    let full = format!("{stem}{suffix}{ext}");
    if full.len() <= cap {
        return full;
    }
    if ext.len() + suffix.len() >= cap {
        return truncate_chars(&full, cap).to_string();
    }
    let budget = cap - ext.len() - suffix.len();
    format!("{}{suffix}{ext}", truncate_chars(stem, budget))
}

/// The longest prefix of `s` that is at most `max` bytes and ends on a char boundary.
fn truncate_chars(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_replaces_unsafe_characters() {
        assert_eq!(sanitize("Dune: Part?.epub"), "Dune_ Part_.epub");
        assert_eq!(sanitize("a/b\\c*d\"e.txt"), "a_b_c_d_e.txt");
    }

    #[test]
    fn sanitize_keeps_allowed_characters() {
        assert_eq!(sanitize("My-Book_v2 (final).md"), "My-Book_v2 (final).md");
    }

    #[test]
    fn sanitize_keeps_unicode_letters() {
        assert_eq!(sanitize("Ünïcode café.epub"), "Ünïcode café.epub");
    }

    #[test]
    fn sanitize_trims_leading_dots_and_spaces() {
        assert_eq!(sanitize("  ..hidden.epub"), "hidden.epub");
        assert_eq!(sanitize(".. .x"), "x");
    }

    #[test]
    fn sanitize_trims_trailing_dots_and_spaces_from_the_stem() {
        assert_eq!(sanitize("book .epub"), "book.epub");
        assert_eq!(sanitize("book...epub"), "book.epub");
        assert_eq!(sanitize("pack..zip"), "pack.zip");
        assert_eq!(sanitize("Notes..."), "Notes");
        assert_eq!(sanitize("Notes . . "), "Notes");
    }

    #[test]
    fn sanitize_renames_reserved_device_names() {
        assert_eq!(sanitize("CON.epub"), "_CON.epub");
        assert_eq!(sanitize("nul"), "_nul");
        assert_eq!(sanitize("com1.TXT"), "_com1.TXT");
        assert_eq!(sanitize("LPT9 .md"), "_LPT9.md");
        assert_eq!(sanitize("console.epub"), "console.epub");
    }

    #[test]
    fn sanitize_empty_becomes_file() {
        assert_eq!(sanitize(""), "file");
        assert_eq!(sanitize("..."), "file");
        assert_eq!(sanitize("   "), "file");
        assert_eq!(sanitize(" .epub"), "epub");
        assert_eq!(sanitize(" . "), "file");
        assert_eq!(sanitize("///"), "___");
    }

    #[test]
    fn sanitize_caps_length_and_keeps_extension() {
        let long = format!("{}.epub", "a".repeat(200));
        let out = sanitize(&long);
        assert_eq!(out.len(), MAX_NAME_BYTES);
        assert!(out.ends_with(".epub"));
    }

    #[test]
    fn sanitize_cap_respects_char_boundaries() {
        // Each "é" is 2 bytes. The cut must not split one.
        let long = format!("{}.md", "é".repeat(100));
        let out = sanitize(&long);
        assert!(out.len() <= MAX_NAME_BYTES);
        assert!(out.ends_with(".md"));
        assert!(out.starts_with('é'));
    }

    #[test]
    fn sanitize_long_name_without_extension() {
        let out = sanitize(&"b".repeat(300));
        assert_eq!(out.len(), MAX_NAME_BYTES);
    }

    #[test]
    fn kind_of_matches_case_insensitively() {
        assert_eq!(kind_of("a.epub"), Some(Kind::Epub));
        assert_eq!(kind_of("a.EPUB"), Some(Kind::Epub));
        assert_eq!(kind_of("b.Md"), Some(Kind::Md));
        assert_eq!(kind_of("c.TXT"), Some(Kind::Txt));
        assert_eq!(kind_of("d.zip"), Some(Kind::Zip));
        assert_eq!(kind_of("e.PDF"), Some(Kind::Pdf));
    }

    #[test]
    fn kind_of_rejects_others() {
        assert_eq!(kind_of("e.exe"), None);
        assert_eq!(kind_of("noext"), None);
        assert_eq!(kind_of("folder.md.bak"), None);
        assert_eq!(kind_of("x.epub.txt"), Some(Kind::Txt));
    }

    #[test]
    fn unique_name_returns_name_when_free() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(unique_name(dir.path(), "Dune.epub"), "Dune.epub");
    }

    #[test]
    fn unique_name_counts_up_before_extension() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Dune.epub"), b"x").unwrap();
        assert_eq!(unique_name(dir.path(), "Dune.epub"), "Dune (2).epub");
        std::fs::write(dir.path().join("Dune (2).epub"), b"x").unwrap();
        assert_eq!(unique_name(dir.path(), "Dune.epub"), "Dune (3).epub");
    }

    #[test]
    fn unique_name_without_extension() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("README"), b"x").unwrap();
        assert_eq!(unique_name(dir.path(), "README"), "README (2)");
    }

    #[test]
    fn unique_name_stays_within_cap() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("{}.epub", "c".repeat(115));
        std::fs::write(dir.path().join(&name), b"x").unwrap();
        let out = unique_name(dir.path(), &name);
        assert!(out.len() <= MAX_NAME_BYTES, "len {}", out.len());
        assert!(out.ends_with(" (2).epub"));
    }

    #[test]
    fn check_folder_name_accepts_plain_names() {
        assert_eq!(check_folder_name("  Fiction  ").unwrap(), "Fiction");
        assert_eq!(check_folder_name("Sci-Fi (2024)").unwrap(), "Sci-Fi (2024)");
        assert_eq!(check_folder_name("Ünïcode café").unwrap(), "Ünïcode café");
    }

    #[test]
    fn check_folder_name_accepts_the_keyboard_punctuation() {
        let all = "- _ . , ! ( ) @ ' & # + = ;";
        assert_eq!(check_folder_name(all).unwrap(), all);
        assert_eq!(check_folder_name("A+B = C; 1").unwrap(), "A+B = C; 1");
    }

    #[test]
    fn check_folder_name_refuses_signs_outside_the_symbol_page() {
        // Brackets were in the old set; the v6 symbol page does not offer them.
        for bad in [
            "[1]",
            "a{b}",
            "x*y",
            "q?",
            "\"quoted\"",
            "a%b",
            "$5",
            "a~b",
            "a^b",
            "a`b",
        ] {
            assert_eq!(check_folder_name(bad), Err(NameError::Invalid), "{bad:?}");
        }
    }

    #[test]
    fn check_folder_name_accepts_devanagari_with_its_marks() {
        for ok in ["हिंदी कहानी", "नई किताब", "कहानी २", "पुस्तकें (२०२६)"]
        {
            assert_eq!(check_folder_name(ok).unwrap(), ok, "{ok}");
        }
        // The danda is punctuation, not part of a word.
        assert_eq!(check_folder_name("हिंदी।"), Err(NameError::Invalid));
    }

    #[test]
    fn check_folder_name_refuses_path_separators_and_reserved_names_in_any_script() {
        assert_eq!(check_folder_name("हिंदी/कहानी"), Err(NameError::Invalid));
        assert_eq!(check_folder_name("..हिंदी"), Err(NameError::LeadingDot));
        assert_eq!(check_folder_name("CON"), Err(NameError::Reserved));
    }

    #[test]
    fn check_folder_name_trims_trailing_dots_and_spaces() {
        assert_eq!(check_folder_name("Notes...").unwrap(), "Notes");
        assert_eq!(check_folder_name("Notes. . ").unwrap(), "Notes");
    }

    #[test]
    fn check_folder_name_refuses_only_dots_and_spaces() {
        for bad in ["", "   ", ".", "..", " . . ", "..."] {
            assert_eq!(check_folder_name(bad), Err(NameError::Empty), "{bad:?}");
        }
    }

    #[test]
    fn check_folder_name_refuses_reserved_device_names() {
        let reserved = [
            "CON",
            "con",
            "Con.epub",
            "CON.txt",
            "CON .txt",
            "PRN",
            "AUX",
            "NUL",
            "nul",
            "NUL .txt",
            "COM1",
            "com9.txt",
            "COM1 .md",
            "LPT1",
            "lpt9.epub",
        ];
        for bad in reserved {
            assert_eq!(check_folder_name(bad), Err(NameError::Reserved), "{bad:?}");
        }
        assert_eq!(NameError::Reserved.to_string(), "That name is reserved");
        for ok in ["CONSOLE", "COM0", "LPT0", "COM10", "conx", "mycon"] {
            assert!(check_folder_name(ok).is_ok(), "{ok:?}");
        }
    }

    #[test]
    fn check_folder_name_refuses_empty_and_separators() {
        assert_eq!(check_folder_name(""), Err(NameError::Empty));
        assert_eq!(check_folder_name("   "), Err(NameError::Empty));
        for bad in ["a/b", "a\\b", "a:b", "__MACOSX"] {
            assert_eq!(check_folder_name(bad), Err(NameError::Invalid), "{bad}");
        }
        assert_eq!(
            NameError::Invalid.to_string(),
            "Not allowed: / \\ : * ? \" < > |"
        );
        assert_eq!(check_folder_name(".hidden"), Err(NameError::LeadingDot));
        assert_eq!(NameError::LeadingDot.to_string(), "Cannot start with a dot");
        assert_eq!(
            NameError::TooMany.to_string(),
            "Too many items with that name"
        );
    }

    #[test]
    fn check_folder_name_caps_length_at_30_characters() {
        assert_eq!(MAX_FOLDER_CHARS, 30);
        assert!(check_folder_name(&"x".repeat(30)).is_ok());
        assert_eq!(check_folder_name(&"x".repeat(31)), Err(NameError::TooLong));
        assert_eq!(NameError::TooLong.to_string(), "That is long enough");
        // The limit is characters, not bytes: 30 two-byte letters are accepted.
        assert!(check_folder_name(&"é".repeat(30)).is_ok());
        assert_eq!(check_folder_name(&"é".repeat(31)), Err(NameError::TooLong));
    }

    #[test]
    fn sanitize_keeps_devanagari_vowel_signs_and_virama() {
        assert_eq!(sanitize("हिंदी कहानी.epub"), "हिंदी कहानी.epub");
        assert_eq!(sanitize("क्षत्रिय.md"), "क्षत्रिय.md");
        assert_eq!(sanitize("नई/किताब.txt"), "नई_किताब.txt");
    }

    #[test]
    fn is_letter_covers_marks_that_is_alphabetic_misses() {
        // Vowel sign I, virama and anusvara are not alphabetic in Rust.
        for mark in ['\u{093F}', '\u{094D}', '\u{0902}', '\u{0301}'] {
            assert!(is_letter(mark), "{mark:?}");
        }
        assert!(!is_letter('!'));
        assert!(!is_letter('\u{0964}'));
    }

    #[test]
    fn upload_sanitize_stays_fat_safe() {
        // The upload set is narrower than the folder set: keyboard punctuation
        // is still replaced in upload file names.
        assert_eq!(sanitize("a!b@c,d+[e].epub"), "a_b_c_d__e_.epub");
        assert_eq!(sanitize("My-Book_v2 (final).md"), "My-Book_v2 (final).md");
    }

    #[test]
    fn unique_new_folder_name_counts_with_a_space() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            unique_new_folder_name(dir.path(), "Fiction").unwrap(),
            "Fiction"
        );
        std::fs::create_dir(dir.path().join("Fiction")).unwrap();
        assert_eq!(
            unique_new_folder_name(dir.path(), "Fiction").unwrap(),
            "Fiction 2"
        );
        std::fs::create_dir(dir.path().join("Fiction 2")).unwrap();
        assert_eq!(
            unique_new_folder_name(dir.path(), "Fiction").unwrap(),
            "Fiction 3"
        );
    }

    #[test]
    fn unique_new_folder_name_ignores_case() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Fiction")).unwrap();
        assert_eq!(
            unique_new_folder_name(dir.path(), "fiction").unwrap(),
            "fiction 2"
        );
        assert_eq!(
            unique_new_folder_name(dir.path(), "FICTION").unwrap(),
            "FICTION 2"
        );
        std::fs::create_dir(dir.path().join("Ünïcode")).unwrap();
        assert_eq!(
            unique_new_folder_name(dir.path(), "ünïcode").unwrap(),
            "ünïcode 2"
        );
    }

    #[test]
    fn unique_new_folder_name_stays_within_30_characters() {
        let dir = tempfile::tempdir().unwrap();
        let name = "c".repeat(30);
        std::fs::create_dir(dir.path().join(&name)).unwrap();
        let out = unique_new_folder_name(dir.path(), &name).unwrap();
        assert_eq!(out.chars().count(), 30);
        assert!(out.ends_with(" 2"));
    }

    #[test]
    fn unique_moved_name_numbers_before_the_extension() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Moby.epub"), b"x").unwrap();
        std::fs::write(dir.path().join("Moby 2.epub"), b"x").unwrap();
        assert_eq!(
            unique_moved_name(dir.path(), "Moby.epub", false).unwrap(),
            "Moby 3.epub"
        );
    }

    #[test]
    fn unique_moved_name_ignores_case() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Fiction")).unwrap();
        assert_eq!(
            unique_moved_name(dir.path(), "fiction", true).unwrap(),
            "fiction 2"
        );
        std::fs::write(dir.path().join("Moby.epub"), b"x").unwrap();
        assert_eq!(
            unique_moved_name(dir.path(), "moby.EPUB", false).unwrap(),
            "moby 2.EPUB"
        );
    }

    #[test]
    fn unique_moved_name_keeps_folder_dots() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("My.Book")).unwrap();
        assert_eq!(
            unique_moved_name(dir.path(), "My.Book", true).unwrap(),
            "My.Book 2"
        );
        assert_eq!(
            unique_moved_name(dir.path(), "Other", true).unwrap(),
            "Other"
        );
    }

    #[test]
    fn unique_moved_name_book_stays_within_cap() {
        let dir = tempfile::tempdir().unwrap();
        let name = format!("{}.epub", "c".repeat(115));
        std::fs::write(dir.path().join(&name), b"x").unwrap();
        let out = unique_moved_name(dir.path(), &name, false).unwrap();
        assert!(out.len() <= MAX_NAME_BYTES, "len {}", out.len());
        assert!(out.ends_with(" 2.epub"));
    }

    #[test]
    fn unique_moved_folder_name_is_not_capped_at_30_characters() {
        let dir = tempfile::tempdir().unwrap();
        let name = "c".repeat(45);
        std::fs::create_dir(dir.path().join(&name)).unwrap();
        let out = unique_moved_name(dir.path(), &name, true).unwrap();
        assert_eq!(out, format!("{name} 2"));
        assert!(out.chars().count() > 30);
        assert!(out.len() <= MAX_NAME_BYTES);
    }

    #[test]
    fn unique_moved_folder_name_cuts_on_a_char_boundary() {
        let dir = tempfile::tempdir().unwrap();
        // 70 two-byte letters is 140 bytes; the stem must be cut for " 2".
        let name = "é".repeat(70);
        std::fs::create_dir(dir.path().join(&name)).unwrap();
        let out = unique_moved_name(dir.path(), &name, true).unwrap();
        assert!(out.len() <= MAX_NAME_BYTES, "len {}", out.len());
        assert!(out.ends_with(" 2"));
        assert!(out.starts_with('é'));
    }

    #[test]
    fn unique_folder_name_keeps_dots() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("My.Book")).unwrap();
        assert_eq!(unique_folder_name(dir.path(), "My.Book"), "My.Book (2)");
        assert_eq!(unique_folder_name(dir.path(), "Other"), "Other");
    }
}

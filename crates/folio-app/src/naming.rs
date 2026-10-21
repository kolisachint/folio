//! File and folder naming rules (design §7.8).

use std::path::Path;

/// Longest file or folder name kept, in bytes.
pub const MAX_NAME_BYTES: usize = 120;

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
/// Keeps letters, digits, spaces and `.-_()`; other characters become `_`.
/// Leading dots and spaces are trimmed. An empty result becomes `book`.
/// Names longer than 120 bytes are cut, keeping the extension.
pub fn sanitize(name: &str) -> String {
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_alphabetic()
                || c.is_ascii_digit()
                || matches!(c, ' ' | '.' | '-' | '_' | '(' | ')')
            {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped.trim_start_matches(['.', ' ']);
    if trimmed.is_empty() {
        return "book".to_string();
    }
    let (stem, ext) = split_ext(trimmed);
    compose(stem, ext, MAX_NAME_BYTES)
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
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = if split { split_ext(name) } else { (name, "") };
    for n in 2u64.. {
        let suffix = format!(" ({n})");
        let candidate = compose_with_suffix(stem, &suffix, ext, MAX_NAME_BYTES);
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!("u64 counter cannot run out")
}

/// Why a folder name was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// A character outside the safe set, a leading dot or `__MACOSX`.
    Invalid,
    TooLong,
}

impl std::fmt::Display for NameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NameError::Empty => write!(f, "Type a name first."),
            NameError::Invalid => write!(f, "Use letters, digits, spaces and . - _ ( )"),
            NameError::TooLong => write!(f, "That name is too long."),
        }
    }
}

/// Check a name typed for a new folder. Returns the trimmed name.
///
/// Only the sanitize set is allowed, so `/`, `\` and `:` are refused, not
/// replaced. Names starting with a dot are refused too, because the scan
/// skips them and the folder would vanish.
pub fn check_folder_name(name: &str) -> Result<String, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.len() > MAX_NAME_BYTES {
        return Err(NameError::TooLong);
    }
    if name.starts_with('.') || name == "__MACOSX" || sanitize(name) != name {
        return Err(NameError::Invalid);
    }
    Ok(name.to_string())
}

/// A name for a new or moved folder that does not clash inside `dir`.
///
/// Adds ` 2`, ` 3` and so on (space and number, no brackets), so `Fiction`
/// becomes `Fiction 2`. Books keep the ` (2)` form from [`unique_name`].
pub fn unique_new_folder_name(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    for n in 2u64.. {
        let candidate = compose_with_suffix(name, &format!(" {n}"), "", MAX_NAME_BYTES);
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    unreachable!("u64 counter cannot run out")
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
    fn sanitize_empty_becomes_book() {
        assert_eq!(sanitize(""), "book");
        assert_eq!(sanitize("..."), "book");
        assert_eq!(sanitize("   "), "book");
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
    fn check_folder_name_refuses_empty_and_separators() {
        assert_eq!(check_folder_name(""), Err(NameError::Empty));
        assert_eq!(check_folder_name("   "), Err(NameError::Empty));
        for bad in ["a/b", "a\\b", "a:b", ".hidden", "__MACOSX", "what?"] {
            assert_eq!(check_folder_name(bad), Err(NameError::Invalid), "{bad}");
        }
    }

    #[test]
    fn check_folder_name_caps_length() {
        assert!(check_folder_name(&"x".repeat(MAX_NAME_BYTES)).is_ok());
        assert_eq!(
            check_folder_name(&"x".repeat(MAX_NAME_BYTES + 1)),
            Err(NameError::TooLong)
        );
    }

    #[test]
    fn unique_new_folder_name_counts_with_a_space() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(unique_new_folder_name(dir.path(), "Fiction"), "Fiction");
        std::fs::create_dir(dir.path().join("Fiction")).unwrap();
        assert_eq!(unique_new_folder_name(dir.path(), "Fiction"), "Fiction 2");
        std::fs::create_dir(dir.path().join("Fiction 2")).unwrap();
        assert_eq!(unique_new_folder_name(dir.path(), "Fiction"), "Fiction 3");
    }

    #[test]
    fn unique_folder_name_keeps_dots() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("My.Book")).unwrap();
        assert_eq!(unique_folder_name(dir.path(), "My.Book"), "My.Book (2)");
        assert_eq!(unique_folder_name(dir.path(), "Other"), "Other");
    }
}

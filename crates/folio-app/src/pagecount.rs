//! Page counts for the whole EPUB, for the reader footer and menu (spec: Reader).
//!
//! Laying out every chapter at once would keep the whole book in memory, so the
//! counts are made one chapter at a time while the reader is open, and only the
//! numbers are kept. When every chapter is counted, the result is cached in
//! `library.json` under a key of book size, font size, margin and layout version,
//! so reopening the book at the same size shows page numbers at once. A changed
//! font size gives a different key, and the counts are made again.
//!
//! Until every chapter is counted, the labels fall back to the page within the
//! current chapter, "Ch 3/12 · 2/18".

use serde::{Deserialize, Serialize};

/// Bump when the layout changes in a way that moves page breaks.
pub const LAYOUT_VERSION: u32 = 2;

/// What the counts were measured with. Any difference makes a cache entry stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub layout: u32,
    /// Font size in tenths of a pixel (26 px is 260).
    pub size_tenths: u32,
    /// Left and right margin in pixels.
    pub margin: u32,
    /// Number of spine items (chapters).
    pub chapters: u32,
    /// Size of the .epub file in bytes.
    pub file_size: u64,
    /// Counted on the landscape page (800 x 600). Absent in older caches,
    /// which were all portrait.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub landscape: bool,
    /// Index of the reader's font family (0 = book, 1 = clear, 2 = kids).
    #[serde(default)]
    pub font: u8,
    /// True for the wide line spacing.
    #[serde(default)]
    pub wide_spacing: bool,
}

impl Key {
    pub fn new(size_px: f32, margin: u32, chapters: usize, file_size: u64) -> Key {
        Key {
            layout: LAYOUT_VERSION,
            size_tenths: (size_px * 10.0).round() as u32,
            margin,
            chapters: chapters as u32,
            file_size,
            landscape: false,
            font: 0,
            wide_spacing: false,
        }
    }

    /// The same key with the reader's font family and line spacing. Counts
    /// measured with one face or spacing do not hold for another.
    pub fn with_typography(mut self, font: u8, wide_spacing: bool) -> Key {
        self.font = font;
        self.wide_spacing = wide_spacing;
        self
    }

    /// The same key for the landscape page when `on` is true.
    pub fn with_landscape(mut self, on: bool) -> Key {
        self.landscape = on;
        self
    }
}

/// Finished counts, as stored in `library.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cached {
    pub key: Key,
    /// Pages in each chapter, in spine order.
    pub pages: Vec<u32>,
}

/// Counts for the open book. A chapter is `None` until it has been laid out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    key: Key,
    pages: Vec<Option<u32>>,
}

impl Counts {
    /// Nothing counted yet.
    pub fn new(key: Key) -> Counts {
        Counts {
            key,
            pages: vec![None; key.chapters as usize],
        }
    }

    /// The cached counts, if they were measured with `key`.
    pub fn from_cache(cached: &Cached, key: Key) -> Option<Counts> {
        if cached.key != key || cached.pages.len() != key.chapters as usize {
            return None;
        }
        Some(Counts {
            key,
            pages: cached.pages.iter().map(|&n| Some(n.max(1))).collect(),
        })
    }

    pub fn key(&self) -> Key {
        self.key
    }

    /// Record the page count of chapter `chapter`. A chapter always has at least one page.
    pub fn set(&mut self, chapter: usize, pages: u32) {
        if let Some(slot) = self.pages.get_mut(chapter) {
            *slot = Some(pages.max(1));
        }
    }

    /// Pages in chapter `chapter`, once it has been counted.
    pub fn chapter_len(&self, chapter: usize) -> Option<u32> {
        self.pages.get(chapter).copied().flatten()
    }

    /// The first chapter that has not been counted yet.
    pub fn next_unknown(&self) -> Option<usize> {
        self.pages.iter().position(Option::is_none)
    }

    pub fn is_complete(&self) -> bool {
        self.next_unknown().is_none()
    }

    /// Page `page` (0-based) of chapter `chapter`, as (1-based page number in the
    /// book, total pages in the book). `None` until every chapter is counted.
    pub fn position(&self, chapter: usize, page: usize) -> Option<(u64, u64)> {
        let counts: Vec<u64> = self
            .pages
            .iter()
            .map(|n| n.map(u64::from))
            .collect::<Option<_>>()?;
        let here = *counts.get(chapter)?;
        let total: u64 = counts.iter().sum();
        let before: u64 = counts.iter().take(chapter).sum();
        let page = (page as u64).min(here.saturating_sub(1));
        Some((before + page + 1, total))
    }

    /// The finished counts for the cache. `None` until every chapter is counted.
    pub fn to_cached(&self) -> Option<Cached> {
        let pages = self.pages.iter().copied().collect::<Option<Vec<u32>>>()?;
        Some(Cached {
            key: self.key,
            pages,
        })
    }
}

/// "Ch 3/12 · 2/18": chapter and page within it, both 0-based inputs.
fn within_chapter(chapter: usize, chapters: usize, page: usize, pages: usize) -> String {
    format!("Ch {}/{chapters} · {}/{pages}", chapter + 1, page + 1)
}

/// Footer, right side: "12 / 240" once the counts are known, else "Ch 3/12 · 2/18".
pub fn footer_text(
    known: Option<(u64, u64)>,
    chapter: usize,
    chapters: usize,
    page: usize,
    pages: usize,
) -> String {
    match known {
        Some((p, n)) => format!("{p} / {n}"),
        None => within_chapter(chapter, chapters, page, pages),
    }
}

/// Menu panel, before the percentage: "Page 12 of 240", else "Ch 3/12 · 2/18".
pub fn panel_text(
    known: Option<(u64, u64)>,
    chapter: usize,
    chapters: usize,
    page: usize,
    pages: usize,
) -> String {
    match known {
        Some((p, n)) => format!("Page {p} of {n}"),
        None => within_chapter(chapter, chapters, page, pages),
    }
}

/// Progress through the book, 0 to 1. Uses the book's page when known, else the chapter.
pub fn fraction(
    known: Option<(u64, u64)>,
    chapter: usize,
    chapters: usize,
    page: usize,
    pages: usize,
) -> f32 {
    let f = match known {
        Some((p, n)) => p as f32 / n.max(1) as f32,
        None => (chapter as f32 + (page + 1) as f32 / pages.max(1) as f32) / chapters.max(1) as f32,
    };
    f.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(size: f32, chapters: usize) -> Key {
        Key::new(size, 40, chapters, 1000)
    }

    #[test]
    fn counts_fill_in_one_chapter_at_a_time() {
        let mut c = Counts::new(key(26.0, 3));
        assert_eq!(c.next_unknown(), Some(0));
        assert!(!c.is_complete());
        c.set(0, 3);
        assert_eq!(c.next_unknown(), Some(1));
        c.set(1, 2);
        c.set(2, 4);
        assert!(c.is_complete());
        assert_eq!(c.next_unknown(), None);
    }

    #[test]
    fn empty_chapter_counts_as_one_page() {
        let mut c = Counts::new(key(26.0, 1));
        c.set(0, 0);
        assert_eq!(c.position(0, 0), Some((1, 1)));
    }

    #[test]
    fn book_page_is_known_only_when_every_chapter_is_counted() {
        let mut c = Counts::new(key(26.0, 3));
        c.set(0, 3);
        c.set(1, 2);
        assert_eq!(c.position(1, 0), None);
        c.set(2, 4);
        assert_eq!(c.position(0, 0), Some((1, 9)));
        assert_eq!(c.position(1, 1), Some((5, 9)));
        assert_eq!(c.position(2, 3), Some((9, 9)));
        assert_eq!(
            c.position(2, 99),
            Some((9, 9)),
            "a page past the chapter's end is clamped"
        );
        assert_eq!(c.position(7, 0), None, "no such chapter");
    }

    #[test]
    fn cache_is_used_only_for_the_same_key() {
        let k26 = key(26.0, 3);
        let cached = Cached {
            key: k26,
            pages: vec![3, 2, 4],
        };
        assert!(Counts::from_cache(&cached, k26).is_some());
        assert!(
            Counts::from_cache(&cached, key(30.0, 3)).is_none(),
            "font size"
        );
        assert!(
            Counts::from_cache(&cached, Key::new(26.0, 48, 3, 1000)).is_none(),
            "margin"
        );
        assert!(
            Counts::from_cache(&cached, Key::new(26.0, 40, 3, 999)).is_none(),
            "file changed"
        );
        assert!(
            Counts::from_cache(&cached, k26.with_landscape(true)).is_none(),
            "orientation"
        );
        assert!(
            Counts::from_cache(&cached, key(26.0, 4)).is_none(),
            "chapter count"
        );
        assert!(Counts::from_cache(
            &cached,
            Key {
                layout: LAYOUT_VERSION + 1,
                ..k26
            }
        )
        .is_none());
        assert!(
            Counts::from_cache(&cached, k26.with_typography(1, false)).is_none(),
            "font family"
        );
        assert!(
            Counts::from_cache(&cached, k26.with_typography(0, true)).is_none(),
            "line spacing"
        );
    }

    #[test]
    fn typography_is_part_of_the_key() {
        let base = key(26.0, 3);
        assert_eq!(base.font, 0);
        assert!(!base.wide_spacing);
        let wide = base.with_typography(2, true);
        assert_ne!(wide, base);
        assert_eq!((wide.font, wide.wide_spacing), (2, true));
    }

    #[test]
    fn counts_from_before_the_typography_keys_are_not_used() {
        // An entry written by layout 1 has no font or spacing fields and
        // its layout number is old, so it never matches.
        let old = r#"{"key":{"layout":1,"size_tenths":260,"margin":40,"chapters":2,"file_size":1000},"pages":[3,4]}"#;
        let cached: Cached = serde_json::from_str(old).unwrap();
        assert!(Counts::from_cache(&cached, key(26.0, 2)).is_none());
    }

    #[test]
    fn cache_round_trips_through_json() {
        let mut c = Counts::new(key(26.0, 2));
        c.set(0, 5);
        assert_eq!(c.to_cached(), None, "partial counts are not stored");
        c.set(1, 7);
        let cached = c.to_cached().unwrap();
        let json = serde_json::to_string(&cached).unwrap();
        let back: Cached = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cached);
        let again = Counts::from_cache(&back, key(26.0, 2)).unwrap();
        assert!(again.is_complete());
        assert_eq!(again.position(1, 0), Some((6, 12)));
    }

    #[test]
    fn footer_shows_book_page_or_chapter_fallback() {
        assert_eq!(footer_text(Some((12, 240)), 2, 12, 3, 18), "12 / 240");
        assert_eq!(footer_text(None, 2, 12, 1, 18), "Ch 3/12 · 2/18");
    }

    #[test]
    fn menu_panel_shows_book_page_or_chapter_fallback() {
        assert_eq!(panel_text(Some((12, 240)), 2, 12, 3, 18), "Page 12 of 240");
        assert_eq!(panel_text(None, 2, 12, 1, 18), "Ch 3/12 · 2/18");
    }

    #[test]
    fn progress_uses_book_pages_when_known() {
        let known = fraction(Some((12, 240)), 2, 12, 3, 18);
        assert_eq!((known * 100.0).round() as u32, 5);
        assert_eq!(
            (fraction(Some((240, 240)), 11, 12, 17, 18) * 100.0).round() as u32,
            100
        );
        // Fallback: chapter 2 of 12, page 2 of 18.
        let guess = fraction(None, 2, 12, 1, 18);
        assert!((guess - (2.0 + 2.0 / 18.0) / 12.0).abs() < 1e-6);
    }
}

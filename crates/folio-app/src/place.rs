//! Where the reader is in a book, in plain numbers: the page label, the
//! slider, the time left, and the Back button's memory (spec: Reader).
//!
//! This module takes plain data, not the App. The page counts come from
//! [`Counts`] (see `pagecount`); until every chapter is counted, a place is
//! named by its chapter and the page within it.
//!
//! A place is a (chapter, page) pair. For an EPUB, a chapter is a spine item.
//! A PDF has no chapters here: its place is a page index, and the slider picks
//! a page with [`slider_index`]. Markdown and text are one chapter.

use crate::pagecount::{self, Counts};

/// Words read per minute, for the time left (prototype `WPM`).
pub const WPM: u32 = 150;

/// Total pages of the book, once every chapter is counted.
pub fn total_pages(counts: &Counts) -> Option<u64> {
    let chapters = counts.key().chapters as usize;
    (0..chapters)
        .map(|ch| counts.chapter_len(ch).map(u64::from))
        .sum::<Option<u64>>()
}

/// Book page (1-based) to (chapter, page within it, 0-based). The inverse of
/// [`Counts::position`]. `None` until every chapter is counted, or past the
/// last page.
pub fn locate(counts: &Counts, book_page: u64) -> Option<(usize, usize)> {
    // Every chapter must be counted, as for `Counts::position`.
    total_pages(counts)?;
    if book_page == 0 {
        return None;
    }
    let chapters = counts.key().chapters as usize;
    let mut before = 0u64;
    for ch in 0..chapters {
        let len = u64::from(counts.chapter_len(ch)?);
        if book_page <= before + len {
            return Some((ch, (book_page - before - 1) as usize));
        }
        before += len;
    }
    None
}

/// The page a slider fraction picks, 0-based, out of `n` pages: `floor(fraction
/// * n)`, kept in `[0, n - 1]`. A fraction is clamped to `[0, 1]`. This is the
/// prototype's `slide`. `n` must be at least 1.
pub fn slider_index(fraction: f32, n: u64) -> u64 {
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let i = (f64::from(f) * n as f64).floor();
    (i.max(0.0) as u64).min(n.saturating_sub(1))
}

/// Where a press on the page slider goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SliderTarget {
    /// The exact page of the book, when every chapter is counted.
    Page { chapter: usize, page: usize },
    /// Until then: the chapter whose equal share of the book the press is in,
    /// and how far through that chapter it is (0 to 1).
    Share { chapter: usize, share: f32 },
}

/// Where a slider press at `fraction` of the book goes. With every chapter
/// counted, that is the exact page. Otherwise the book is cut into `chapters`
/// equal shares, and the press picks the chapter and the place inside it.
/// `None` when there is nothing to go to (no chapters).
pub fn slider_target(
    fraction: f32,
    counts: Option<&Counts>,
    chapters: usize,
) -> Option<SliderTarget> {
    if let Some(counts) = counts {
        if let Some(total) = total_pages(counts) {
            let book_page = slider_index(fraction, total) + 1;
            let (chapter, page) = locate(counts, book_page)?;
            return Some(SliderTarget::Page { chapter, page });
        }
    }
    if chapters == 0 {
        return None;
    }
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let at = f * chapters as f32;
    let chapter = (at.floor() as usize).min(chapters - 1);
    let share = (at - chapter as f32).clamp(0.0, 1.0);
    Some(SliderTarget::Share { chapter, share })
}

/// The label on the right of the footer and in the menu: the place in the
/// whole book, "12 / 240", when the pages are known; else, while an EPUB's
/// chapters are still being counted, "Ch 3/12 · 2/18" (chapter of the book,
/// then page of the chapter; see `pagecount::footer_text`). Chapter and page
/// are 0-based.
pub fn place_label(
    known: Option<(u64, u64)>,
    chapter: usize,
    chapters: usize,
    page: usize,
    pages: usize,
) -> String {
    pagecount::footer_text(known, chapter, chapters, page, pages)
}

/// Minutes to read `words`, at [`WPM`], rounded to the nearest minute and never
/// less than 1: `max(1, round(words / 150))`.
pub fn minutes(words: u32) -> u32 {
    let m = (u64::from(words) + u64::from(WPM) / 2) / u64::from(WPM);
    m.max(1) as u32
}

/// The Back button's memory: where a jump started, so Back returns there.
/// The prototype's `S.jump`.
///
/// The first jump records the place it left. Later jumps keep that place. A
/// jump back to it clears the memory, and so does using Back, opening the
/// book, and a page turn with the menu closed. A page turn with the menu open
/// keeps it, so the menu's arrows do not lose the way back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JumpBack<P> {
    from: Option<P>,
}

impl<P> Default for JumpBack<P> {
    fn default() -> Self {
        JumpBack { from: None }
    }
}

impl<P: Copy + PartialEq> JumpBack<P> {
    /// A jump from `current` to `target`.
    pub fn jump(&mut self, current: P, target: P) {
        let from = *self.from.get_or_insert(current);
        if from == target {
            self.from = None;
        }
    }

    /// The place Back returns to, if any.
    pub fn target(&self) -> Option<P> {
        self.from
    }

    /// Back is used: returns the place to go to and clears the memory.
    pub fn take(&mut self) -> Option<P> {
        self.from.take()
    }

    /// A page was turned. With the menu closed, Back is cleared.
    pub fn page_turn(&mut self, menu_open: bool) {
        if !menu_open {
            self.from = None;
        }
    }

    /// A book is opened: nothing to go back to.
    pub fn clear(&mut self) {
        self.from = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chapters of 3, 2 and 4 pages: 9 in all.
    fn counted() -> Counts {
        let key = pagecount::Key::new(26.0, 40, 3, 1000);
        let mut c = Counts::new(key);
        c.set(0, 3);
        c.set(1, 2);
        c.set(2, 4);
        c
    }

    #[test]
    fn locate_is_the_inverse_of_position() {
        let c = counted();
        assert_eq!(locate(&c, 1), Some((0, 0)));
        assert_eq!(locate(&c, 3), Some((0, 2)));
        assert_eq!(locate(&c, 4), Some((1, 0)));
        assert_eq!(locate(&c, 5), Some((1, 1)));
        assert_eq!(locate(&c, 6), Some((2, 0)));
        assert_eq!(locate(&c, 9), Some((2, 3)));
        for ch in 0..3 {
            let len = c.chapter_len(ch).unwrap() as usize;
            for page in 0..len {
                let (b, _) = c.position(ch, page).unwrap();
                assert_eq!(locate(&c, b), Some((ch, page)));
            }
        }
    }

    #[test]
    fn locate_out_of_range_and_partial_counts_are_none() {
        let c = counted();
        assert_eq!(locate(&c, 0), None);
        assert_eq!(locate(&c, 10), None);
        let key = pagecount::Key::new(26.0, 40, 3, 1000);
        let mut partial = Counts::new(key);
        partial.set(0, 3);
        assert_eq!(locate(&partial, 1), None, "not every chapter is counted");
        assert_eq!(total_pages(&partial), None);
    }

    #[test]
    fn total_pages_sums_the_chapters() {
        assert_eq!(total_pages(&counted()), Some(9));
    }

    #[test]
    fn slider_index_is_floor_clamped_to_the_book() {
        assert_eq!(slider_index(0.0, 9), 0);
        assert_eq!(slider_index(0.5, 9), 4);
        assert_eq!(slider_index(1.0, 9), 8, "the last page, not past it");
        assert_eq!(slider_index(1.7, 9), 8);
        assert_eq!(slider_index(-0.2, 9), 0);
        assert_eq!(slider_index(f32::NAN, 9), 0);
        assert_eq!(slider_index(0.5, 1), 0);
    }

    #[test]
    fn slider_goes_to_the_exact_page_when_counted() {
        let c = counted();
        assert_eq!(
            slider_target(0.0, Some(&c), 3),
            Some(SliderTarget::Page {
                chapter: 0,
                page: 0
            })
        );
        assert_eq!(
            slider_target(0.5, Some(&c), 3),
            Some(SliderTarget::Page {
                chapter: 1,
                page: 1
            }),
            "book page 5"
        );
        assert_eq!(
            slider_target(1.0, Some(&c), 3),
            Some(SliderTarget::Page {
                chapter: 2,
                page: 3
            })
        );
    }

    #[test]
    fn slider_picks_a_chapter_by_its_share_until_counted() {
        let mut partial = Counts::new(pagecount::Key::new(26.0, 40, 4, 1000));
        partial.set(0, 3);
        let got = slider_target(0.6, Some(&partial), 4).unwrap();
        match got {
            SliderTarget::Share { chapter, share } => {
                assert_eq!(chapter, 2, "0.6 of 4 chapters is 2.4");
                assert!((share - 0.4).abs() < 1e-5);
            }
            other => panic!("want a share, got {other:?}"),
        }
        assert_eq!(
            slider_target(1.0, None, 4),
            Some(SliderTarget::Share {
                chapter: 3,
                share: 1.0
            })
        );
        assert_eq!(
            slider_target(0.0, None, 4),
            Some(SliderTarget::Share {
                chapter: 0,
                share: 0.0
            })
        );
        assert_eq!(slider_target(0.5, None, 0), None, "no chapters");
    }

    #[test]
    fn place_label_shows_the_book_page_when_known() {
        assert_eq!(place_label(Some((12, 240)), 2, 12, 3, 18), "12 / 240");
        assert_eq!(place_label(None, 2, 12, 1, 18), "Ch 3/12 · 2/18");
    }

    #[test]
    fn minutes_round_to_the_nearest_and_never_zero() {
        assert_eq!(minutes(0), 1);
        assert_eq!(minutes(74), 1);
        assert_eq!(minutes(75), 1, "0.5 rounds up, as Math.round does");
        assert_eq!(minutes(150), 1);
        assert_eq!(minutes(225), 2, "1.5 rounds up");
        assert_eq!(minutes(1574), 10);
        assert_eq!(minutes(1575), 11);
        assert_eq!(minutes(u32::MAX), 28_633_115, "no overflow");
    }

    #[test]
    fn jump_back_records_the_first_place_and_keeps_it() {
        let mut j = JumpBack::default();
        j.jump(10, 40);
        assert_eq!(j.target(), Some(10));
        j.jump(40, 70);
        assert_eq!(j.target(), Some(10), "later jumps keep the first place");
    }

    #[test]
    fn jump_back_to_the_same_place_clears_it() {
        let mut j = JumpBack::default();
        j.jump(10, 40);
        j.jump(40, 10);
        assert_eq!(j.target(), None);
    }

    #[test]
    fn jump_back_returns_and_clears_on_use() {
        let mut j = JumpBack::default();
        j.jump(10, 40);
        assert_eq!(j.take(), Some(10));
        assert_eq!(j.take(), None);
    }

    #[test]
    fn jump_back_survives_page_turns_only_with_the_menu_open() {
        let mut j = JumpBack::default();
        j.jump(10, 40);
        j.page_turn(true);
        assert_eq!(j.target(), Some(10), "menu open: kept");
        j.page_turn(false);
        assert_eq!(j.target(), None, "menu closed: cleared");
    }

    #[test]
    fn jump_back_clears_when_a_book_opens() {
        let mut j = JumpBack::default();
        j.jump(10, 40);
        j.clear();
        assert_eq!(j.target(), None);
        j.jump(3, 4);
        assert_eq!(j.target(), Some(3), "a new jump starts afresh");
    }
}

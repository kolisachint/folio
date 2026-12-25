//! Everything version 6 draws that is not a control: covers, spines, the
//! sky, the sleeping cat, the postcard. Pure drawing on a `Canvas`; no
//! state, no files (except [`store`], the disk cache of real covers).
//!
//! A book without a picture gets a cover made in code from its title. The
//! same title always gives the same cover and spine. Numbers and paths come
//! from `remarkable/prototype/folio-rm-v6.html` ("ART"); covers are drawn in
//! its 300 x 420 units, everything else in screen pixels.

pub mod cover;
pub mod moves;
pub mod photo;
pub mod raster;
pub mod scene;
pub mod spine;
pub mod store;

pub use crate::kit::Rect;
pub use cover::draw_cover;
pub use scene::{
    card_frame, end_scene, first_book_card, home_geo, home_scene, rest_scene, sky, sky_rect,
    sleeping_cat, stamp, DayPart, HomeGeo, FIRST_CARD, FIRST_SKY,
};
pub use spine::{
    draw_arrival, draw_shelf_row, draw_spine, lay_arrivals, lay_pile, shelf_row_width, Arrival,
    PILE_MAX,
};

use folio_layout::{Face, Fonts, GrayImage};

/// Top of the line above the tabs: piles and the Home cover stand here.
pub const TABLE_Y: i32 = 1736;

/// What the pictures need to know about a book.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArtBook<'a> {
    pub title: &'a str,
    /// Second line of the cover, right end of the spine. May be empty.
    pub author: &'a str,
    /// How thick the spine is, see [`thickness`]. 0 or less: not known.
    pub thick: f32,
    /// Small text at the right end of a lying spine in place of the
    /// author: "New", "Tap to read".
    pub note: Option<&'a str>,
    /// The real cover, prepared by [`photo::prepare`] for the size it is
    /// drawn at (other sizes are scaled roughly). None: made in code.
    pub photo: Option<&'a GrayImage>,
}

impl ArtBook<'_> {
    /// Thickness, or a steady guess when it is not known.
    fn thick(&self) -> f32 {
        if self.thick.is_finite() && self.thick > 0.0 {
            self.thick
        } else {
            1.0 + (seed(self.title) % 3) as f32
        }
    }
}

/// Spine thickness of a book with `chars` characters of text: 1 for a
/// leaflet, 2 for 60,000 characters, 4 and more for a big novel.
pub fn thickness(chars: usize) -> f32 {
    1.0 + chars as f32 / 60_000.0
}

/// Steady number for a title: the prototype's hash, so a title gets the
/// same colours there and here. Changing it changes every cover.
pub fn seed(title: &str) -> u32 {
    title
        .chars()
        .fold(7u32, |h, c| h.wrapping_mul(31).wrapping_add(c as u32))
}

/// JavaScript's `Math.round`.
fn round(v: f32) -> i32 {
    (v + 0.5).floor() as i32
}

/// Marks that belong to the letter before them (Devanagari vowel signs,
/// virama, nukta; joiners; Latin combining accents).
fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0900..=0x0903 | 0x093A..=0x093C | 0x093E..=0x094F
        | 0x0951..=0x0957 | 0x0962..=0x0963 | 0x200C | 0x200D | 0xFE00..=0xFE0F)
}

/// Takes the last whole letter off `s`, with its marks and with the
/// half-letters joined to it.
fn pop_letter(s: &mut String) {
    while s.chars().next_back().is_some_and(is_mark) {
        s.pop();
    }
    s.pop();
    // A virama or joiner left at the end would show as a broken half.
    while s
        .chars()
        .next_back()
        .is_some_and(|c| matches!(c as u32, 0x094D | 0x200C | 0x200D))
    {
        s.pop();
        s.pop();
    }
}

/// `s`, or as much of it as fits `w` with an ellipsis.
fn ellipsis(fonts: &mut Fonts, face: Face, size: f32, s: &str, w: f32) -> String {
    if fonts.measure_text(face, size, s) <= w {
        return s.to_string();
    }
    // Shape once, cut near the place, then check by measuring.
    let mut left = w;
    let mut keep = 0;
    for (i, adv) in fonts.byte_advances(face, size, s).iter().enumerate() {
        left -= adv;
        if left < 0.0 {
            break;
        }
        keep = i + 1;
    }
    while keep < s.len() && !s.is_char_boundary(keep) {
        keep += 1;
    }
    let mut t = s[..keep].to_string();
    if s[keep..].chars().next().is_some_and(is_mark) {
        pop_letter(&mut t);
    }
    loop {
        let cand = format!("{}…", t.trim_end());
        if t.is_empty() || fonts.measure_text(face, size, &cand) <= w {
            return cand;
        }
        pop_letter(&mut t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeds_match_the_prototype() {
        // From seedOf() in the prototype.
        assert_eq!(seed(""), 7);
        assert_eq!(seed("Emma"), 8_628_451);
        assert_eq!(seed("मनू बाबा"), 3_511_093_763);
    }

    #[test]
    fn cutting_never_leaves_half_a_letter() {
        let mut f = Fonts::new();
        let t = "क्षत्रिय श्रृंखला विद्यार्थी";
        for w in (20..600).step_by(7) {
            let s = ellipsis(&mut f, Face::SerifBold, 40.0, t, w as f32);
            if s == t {
                continue;
            }
            let body = s.strip_suffix('…').unwrap();
            assert!(t.starts_with(body));
            let last = body.chars().next_back();
            assert_ne!(last, Some('\u{94d}'), "{body}");
            let next = t[body.len()..].chars().next().unwrap();
            assert!(!is_mark(next), "{body}|{next}");
        }
    }
}

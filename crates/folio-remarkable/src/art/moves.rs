//! The three small movements, as data: what to draw at each step and which
//! part of the screen changes. Everything else in Folio is one update.

use super::Rect;

/// Steps of [`super::sky`] when Folio starts: it rises once, in the disc.
/// Three only: every step redraws the disc, and the panel shows some
/// sixty of them a second at most in practice (verify).
pub const SKY_STEPS: [f32; 3] = [0.5, 0.78, 1.0];

/// How far above its place a book is on its way down to the pile, then
/// it lies. Three steps: a fall made of more of them only stutters on
/// this panel.
pub const DROP_STEPS: [i32; 3] = [300, 60, 0];

/// A moving picture: draw it in `place`; `dirty` is all that changes since
/// the step before (first restore the page there, then draw).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub place: Rect,
    pub dirty: Rect,
}

/// A book opens: its cover grows from `from` to the whole page. After the
/// last step the page of the book is shown.
pub fn cover_opens(from: Rect, page: Rect) -> [Step; 3] {
    let mix = |a: i32, b: i32, t: i32| a + ((b - a) * t + (b - a).signum()) / 3;
    let mut before = from;
    [1, 2, 3].map(|t| {
        let place = Rect::new(
            mix(from.x, page.x, t),
            mix(from.y, page.y, t),
            mix(from.w, page.w, t),
            mix(from.h, page.h, t),
        );
        let dirty = union(before, place);
        before = place;
        Step { place, dirty }
    })
}

/// A sent book falls onto the pile, where it lies in `place`.
pub fn book_lands(place: Rect) -> [Step; 3] {
    let mut before: Option<Rect> = None;
    DROP_STEPS.map(|up| {
        let at = Rect::new(place.x, place.y - up, place.w, place.h);
        let dirty = before.map_or(at, |b| union(b, at));
        before = Some(at);
        Step { place: at, dirty }
    })
}

/// The smallest box round both.
pub fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_opens_to_the_whole_page() {
        let (from, page) = (Rect::new(150, 700, 480, 672), Rect::new(0, 0, 1404, 1872));
        let s = cover_opens(from, page);
        assert_eq!(s[2].place, page);
        assert_eq!(s[0].place, Rect::new(100, 467, 788, 1072));
        for w in s.windows(2) {
            assert!(w[0].place.w < w[1].place.w);
            assert_eq!(union(w[1].dirty, w[0].place), w[1].dirty);
        }
        // From a spine as wide as the page to a smaller one: no surprises.
        assert_eq!(cover_opens(page, from)[2].place, from);
    }

    #[test]
    fn a_book_lands_in_its_place() {
        let at = Rect::new(200, 1600, 1000, 108);
        let s = book_lands(at);
        assert_eq!(s[0].place.y, 1300);
        assert_eq!(s[2].place, at);
        for w in s.windows(2) {
            assert_eq!(w[1].dirty, union(w[0].place, w[1].place));
        }
    }
}

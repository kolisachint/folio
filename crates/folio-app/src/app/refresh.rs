//! Which panel refresh a frame gets (DESIGN §7.4, the v6 refresh rules).
//!
//! A full GC16 refresh flashes the whole panel and clears ghosts. A partial
//! one is quick but leaves a faint trace. So most frames are partial, and a
//! full one comes when the picture needs it: a new screen, a page turn
//! every `full_every` turns, or after too many partials in a row.

use folio_hal::RefreshMode;

/// Partial frames in a row before the next one is full, whatever it shows.
pub const MAX_PARTIALS: u32 = 20;

/// What a frame is, for the refresh choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A new screen, sleep, wake, rotation or a book opened: always full.
    Full,
    /// Menus, sheets, keys, toasts, bubbles, paging and size changes.
    Partial,
    /// A page turn: partial, with a full one every `full_every` turns.
    Turn,
}

/// The refresh policy. Holds the counts it needs between frames.
#[derive(Debug, Clone)]
pub struct Refresh {
    full_every: u32,
    /// Page turns since the last full frame.
    turns: u32,
    /// Partial frames in a row since the last full frame.
    partials: u32,
    /// True until the first frame: the first frame after start is full.
    fresh: bool,
}

impl Refresh {
    /// A policy that makes a full frame every `full_every` page turns.
    /// `full_every` of 1 or less makes every frame full.
    pub fn new(full_every: u32) -> Refresh {
        Refresh {
            full_every,
            turns: 0,
            partials: 0,
            fresh: true,
        }
    }

    /// Changes the page-turn interval (from `[display] full_every`).
    pub fn set_full_every(&mut self, full_every: u32) {
        self.full_every = full_every;
    }

    /// The refresh for the next frame of `kind`, and the counts that follow from it.
    pub fn next(&mut self, kind: Kind) -> RefreshMode {
        if kind == Kind::Turn {
            self.turns += 1;
        }
        let due = kind == Kind::Turn && self.turns >= self.full_every;
        let full = self.fresh
            || kind == Kind::Full
            || self.full_every <= 1
            || due
            || self.partials >= MAX_PARTIALS;
        if full {
            self.fresh = false;
            self.turns = 0;
            self.partials = 0;
            RefreshMode::Gc16Full
        } else {
            self.partials += 1;
            RefreshMode::Gc16Partial
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(r: &mut Refresh, kinds: &[Kind]) -> Vec<bool> {
        kinds
            .iter()
            .map(|&k| r.next(k) == RefreshMode::Gc16Full)
            .collect()
    }

    #[test]
    fn the_first_frame_is_full_and_then_partial() {
        let mut r = Refresh::new(6);
        assert_eq!(
            modes(&mut r, &[Kind::Partial, Kind::Partial]),
            [true, false]
        );
    }

    #[test]
    fn a_full_frame_is_always_full() {
        let mut r = Refresh::new(6);
        modes(&mut r, &[Kind::Partial]);
        assert_eq!(modes(&mut r, &[Kind::Full]), [true]);
    }

    #[test]
    fn page_turns_are_full_every_n_turns() {
        let mut r = Refresh::new(3);
        modes(&mut r, &[Kind::Full]);
        // Two partial turns, then the third is full, then the count starts again.
        assert_eq!(
            modes(&mut r, &[Kind::Turn, Kind::Turn, Kind::Turn, Kind::Turn]),
            [false, false, true, false]
        );
    }

    #[test]
    fn menus_and_toasts_never_count_toward_the_page_turn_interval() {
        let mut r = Refresh::new(2);
        modes(&mut r, &[Kind::Full]);
        assert_eq!(
            modes(
                &mut r,
                &[Kind::Partial, Kind::Partial, Kind::Partial, Kind::Turn]
            ),
            [false, false, false, false],
            "one turn so far, and only turns count"
        );
        assert_eq!(modes(&mut r, &[Kind::Turn]), [true]);
    }

    #[test]
    fn twenty_partials_in_a_row_make_the_next_one_full() {
        let mut r = Refresh::new(6);
        modes(&mut r, &[Kind::Full]);
        let mut kinds = vec![Kind::Partial; MAX_PARTIALS as usize];
        kinds.push(Kind::Partial);
        let got = modes(&mut r, &kinds);
        assert!(got[..20].iter().all(|f| !f), "20 partials are partial");
        assert!(got[20], "the 21st is full (ghosting)");
    }

    #[test]
    fn full_every_one_makes_everything_full() {
        let mut r = Refresh::new(1);
        modes(&mut r, &[Kind::Full]);
        assert_eq!(
            modes(&mut r, &[Kind::Partial, Kind::Turn, Kind::Turn]),
            [true, true, true]
        );
    }
}

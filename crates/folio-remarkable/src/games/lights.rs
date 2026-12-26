//! Lights out: a tap turns a square and its neighbours over; turn every
//! light off. A puzzle is made by such taps from a dark board, so it can
//! always be done.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, ring, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "lights",
    name: "Lights out",
    rule: "Turn every light off.",
    how_to: "A black square with a sun is a light that is on. \
             Tap a square to turn it over, and the squares beside, above and below it too. \
             Turn them all off. \
             Hint shows a good square, and Undo takes a move back.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Lights::new(level, seed)),
    load: |v| Lights::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SIDES: [usize; 3] = [3, 4, 5];
/// The fewest and most taps the best answer needs.
const TAPS: [(usize, usize); 3] = [(2, 3), (3, 5), (5, 9)];
/// Moves kept for Undo.
const KEPT: usize = 500;

/// A board as bits, one per square, row by row.
type Bits = u32;

/// The squares a tap on `i` turns over.
fn cross(n: usize, i: usize) -> Bits {
    let (x, y) = (i % n, i / n);
    let mut m = 1 << i;
    if x > 0 {
        m |= 1 << (i - 1);
    }
    if x + 1 < n {
        m |= 1 << (i + 1);
    }
    if y > 0 {
        m |= 1 << (i - n);
    }
    if y + 1 < n {
        m |= 1 << (i + n);
    }
    m
}

/// The fewest squares to tap to put out `lit`, by elimination over the
/// field of two. `None` when it cannot be done.
fn solve(n: usize, lit: Bits) -> Option<Bits> {
    let cells = n * n;
    // Row i: which taps turn square i over, and above them whether it is on.
    let mut rows: Vec<u64> = (0..cells)
        .map(|i| u64::from(cross(n, i)) | u64::from(lit >> i & 1) << 32)
        .collect();
    let mut pivots = Vec::new();
    let mut free = Vec::new();
    for col in 0..cells {
        let r = pivots.len();
        match (r..cells).find(|&k| rows[k] >> col & 1 > 0) {
            Some(k) => {
                rows.swap(r, k);
                for k in 0..cells {
                    if k != r && rows[k] >> col & 1 > 0 {
                        rows[k] ^= rows[r];
                    }
                }
                pivots.push(col);
            }
            None => free.push(col),
        }
    }
    if rows[pivots.len()..].iter().any(|&r| r >> 32 > 0) {
        return None;
    }
    // Every choice of the free taps gives one answer; keep the shortest.
    (0..1u32 << free.len())
        .map(|choice| {
            let mut taps: Bits = 0;
            for (k, &col) in free.iter().enumerate() {
                taps |= (choice >> k & 1) << col;
            }
            for (r, &col) in pivots.iter().enumerate() {
                let others = (rows[r] as u32 & taps).count_ones();
                taps |= ((rows[r] >> 32) as u32 ^ others & 1) << col;
            }
            taps
        })
        .min_by_key(|t| t.count_ones())
}

fn make(level: usize, rng: &mut Rng) -> Bits {
    let n = SIDES[level];
    let (low, high) = TAPS[level];
    let mut places: Vec<usize> = (0..n * n).collect();
    for _ in 0..200 {
        rng.shuffle(&mut places);
        let k = low + rng.below(high - low + 1);
        let lit = places[..k].iter().fold(0, |b, &i| b ^ cross(n, i));
        let best = solve(n, lit).map_or(0, |t| t.count_ones() as usize);
        if lit != 0 && best >= low {
            return lit;
        }
    }
    // Two taps in opposite corners always light something.
    cross(n, 0) ^ cross(n, n * n - 1)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    lit: Bits,
    history: Vec<usize>,
    moves: u32,
    hint: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Lights {
    level: usize,
    lit: Bits,
    history: Vec<usize>,
    moves: u32,
    hint: Option<usize>,
}

impl Lights {
    pub fn new(level: usize, seed: u64) -> Lights {
        let level = level.min(2);
        Lights {
            level,
            lit: make(level, &mut Rng::new(seed)),
            history: Vec::new(),
            moves: 0,
            hint: None,
        }
    }

    pub fn load(v: Value) -> Option<Lights> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let n = SIDES[s.level];
        let odd = s.lit >> (n * n) != 0
            || solve(n, s.lit).is_none()
            || s.history.len() > KEPT.min(s.moves as usize)
            || s.history.iter().any(|&i| i >= n * n)
            || s.hint.is_some_and(|i| i >= n * n);
        (!odd).then_some(Lights {
            level: s.level,
            lit: s.lit,
            history: s.history,
            moves: s.moves,
            hint: s.hint,
        })
    }

    fn side(&self) -> usize {
        SIDES[self.level]
    }

    fn grid(&self) -> Grid {
        let n = self.side();
        Grid::fit(Rect::new(BOARD.x, BOARD.y + 60, BOARD.w, 1240), n, n)
    }

    fn press(&mut self, x: i32, y: i32) -> Reply {
        let Some((col, row)) = self.grid().hit(x, y) else {
            return Reply::Same;
        };
        if self.lit == 0 {
            return Reply::Same;
        }
        let i = row * self.side() + col;
        self.lit ^= cross(self.side(), i);
        if self.history.len() == KEPT {
            self.history.remove(0);
        }
        self.history.push(i);
        self.moves = self.moves.saturating_add(1);
        self.hint = None;
        Reply::All
    }
}

/// A lamp that is on: a white sun on black.
fn sun(c: &mut Canvas, r: Rect) {
    block(c, r, INK);
    let (x, y) = r.centre();
    let size = r.w;
    disc(c, x, y, size * 2 / 11, PAPER);
    let (a, b) = (size * 13 / 50, size * 19 / 50);
    let thick = (size / 22).max(3);
    for (dx, dy) in [(10, 0), (0, 10), (7, 7), (7, -7)] {
        for s in [1, -1] {
            let at = |d: i32| (x + s * dx * d / 10, y + s * dy * d / 10);
            line(c, at(a), at(b), thick, PAPER);
        }
    }
}

impl Game for Lights {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        let n = self.side();
        let g = self.grid();
        for i in 0..n * n {
            let r = g.cell(i % n, i / n);
            let tile = r.grow(-18);
            if self.lit >> i & 1 > 0 {
                sun(c, tile);
            } else {
                outline(c, tile, 6, INK);
                let (x, y) = tile.centre();
                ring(c, x, y, tile.w / 9, 5, INK);
            }
            if self.hint == Some(i) {
                outline(c, r.grow(-2), 10, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Tap(x, y) | Input::Up(x, y) => self.press(x, y),
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match n {
            0 => {
                let Some(i) = self.history.pop() else {
                    return Reply::Same;
                };
                self.lit ^= cross(self.side(), i);
                self.moves = self.moves.saturating_sub(1);
                self.hint = None;
                Reply::All
            }
            1 => {
                let best = solve(self.side(), self.lit).filter(|&t| t != 0);
                let at = best.map(|t| t.trailing_zeros() as usize);
                if at.is_none() || at == self.hint {
                    return Reply::Same;
                }
                self.hint = at;
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![
            GameButton::new("Undo").enabled(!self.history.is_empty()),
            GameButton::new("Hint").enabled(self.lit != 0),
        ]
    }

    fn status(&self) -> String {
        if self.lit == 0 {
            return format!("All dark! Moves: {}.", self.moves);
        }
        if self.hint.is_some() {
            return "Try the square with the thick frame.".into();
        }
        if self.moves == 0 {
            return "Turn every light off. Tap a square.".into();
        }
        format!(
            "Moves: {}. Lights on: {}.",
            self.moves,
            self.lit.count_ones()
        )
    }

    fn outcome(&self) -> Option<Outcome> {
        (self.lit == 0).then(|| {
            let s = if self.moves == 1 { "move" } else { "moves" };
            Outcome::won(format!("Every light is off, in {} {s}.", self.moves))
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            lit: self.lit,
            history: self.history.clone(),
            moves: self.moves,
            hint: self.hint,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Four lamps, two of them on.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 2, 2);
    for i in 0..4 {
        let tile = g.cell(i % 2, i / 2).grow(-4);
        if i == 0 || i == 3 {
            sun(c, tile);
        } else {
            outline(c, tile, 5, INK);
        }
    }
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)] // rows and columns by number
mod tests {
    use super::*;

    fn centre(g: &Lights, i: usize) -> (i32, i32) {
        let n = g.side();
        g.grid().cell(i % n, i / n).centre()
    }

    fn tap(g: &mut Lights, i: usize) -> Reply {
        let (x, y) = centre(g, i);
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn a_tap_turns_a_plus_over() {
        assert_eq!(cross(3, 4), 0b010_111_010);
        assert_eq!(cross(3, 0), 0b000_001_011);
        assert_eq!(cross(3, 8), 0b110_100_000);
    }

    #[test]
    fn every_puzzle_can_be_done_and_is_won_by_the_hints() {
        for level in 0..3 {
            let (low, high) = TAPS[level];
            for seed in 0..300 {
                let mut g = Lights::new(level, seed);
                let best = solve(g.side(), g.lit).unwrap().count_ones() as usize;
                assert!(best >= low && best <= high, "{level} {seed}: {best}");
                if seed >= 30 {
                    continue;
                }
                for _ in 0..best {
                    assert!(g.outcome().is_none());
                    assert_eq!(g.act(1), Reply::All);
                    assert_eq!(g.act(1), Reply::Same);
                    let i = g.hint.unwrap();
                    tap(&mut g, i);
                }
                assert!(g.outcome().is_some());
                assert_eq!(tap(&mut g, 0), Reply::Same);
                assert!(g.grid().cell >= 90);
            }
        }
    }

    #[test]
    fn a_board_with_no_answer_is_told_apart() {
        // On 5 x 5 one light alone cannot be put out.
        assert_eq!(solve(5, 1), None);
        assert_eq!(solve(3, cross(3, 4)), Some(1 << 4));
    }

    #[test]
    fn undo_takes_moves_back_and_a_slid_finger_taps() {
        let mut g = Lights::new(1, 3);
        let start = g.lit;
        assert_eq!(g.act(0), Reply::Same);
        tap(&mut g, 5);
        let mut h = Lights::new(1, 3);
        let (x, y) = centre(&h, 5);
        h.input(Input::Down(x - 40, y));
        h.input(Input::Up(x, y));
        assert_eq!(g.save(), h.save());
        tap(&mut g, 6);
        assert_eq!(g.moves, 2);
        assert_eq!(g.act(0), Reply::All);
        assert_eq!(g.act(0), Reply::All);
        assert_eq!((g.lit, g.moves), (start, 0));
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let mut g = Lights::new(2, 1);
        tap(&mut g, 0);
        let good = g.save();
        assert!(Lights::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("lit", serde_json::json!(1u32 << 25)),
            ("lit", serde_json::json!(1)),
            ("history", serde_json::json!([25])),
            ("history", serde_json::json!([1, 2, 3])),
            ("hint", serde_json::json!(25)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Lights::load(v).is_none(), "{key}");
        }
        assert!(Lights::load(Value::Null).is_none());
    }
}

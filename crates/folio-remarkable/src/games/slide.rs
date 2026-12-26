//! Slide: number tiles and one gap; put them in order. A tile in the gap's
//! row or column moves, with all between. The start is made by moving the
//! gap about, so it can always be undone.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, Grid};
use super::rng::Rng;
use super::{Entry, Game, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::{dashed, outline};
use crate::kit::{block, Rect, INK, MARK};

pub const ENTRY: Entry = Entry {
    id: "slide",
    name: "Slide",
    rule: "Put the numbers in order.",
    how_to: "Tap a tile next to the gap, or drag it in. \
             A tile further along the row or column takes the others with it. \
             Count from 1 at the top left, with the gap last. \
             A gray tile is in its place.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Slide::new(level, seed)),
    load: |v| Slide::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SIDES: [usize; 3] = [3, 4, 5];
/// Moves of the gap that mix the tiles.
const MIX: [usize; 3] = [14, 60, 160];
const GAP: u8 = 0;

fn in_order(n: usize) -> Vec<u8> {
    (1..n * n).map(|v| v as u8).chain([GAP]).collect()
}

/// Moves the tile at `i`, and those between it and the gap, one step towards
/// the gap. False when it is not in line with the gap.
fn shift(n: usize, tiles: &mut [u8], i: usize) -> bool {
    let Some(mut gap) = tiles.iter().position(|&v| v == GAP) else {
        return false;
    };
    let step = match (i / n == gap / n, i % n == gap % n) {
        (true, false) => 1,
        (false, true) => n,
        _ => return false,
    };
    while gap != i {
        let next = if i > gap { gap + step } else { gap - step };
        tiles.swap(gap, next);
        gap = next;
    }
    true
}

fn mix(level: usize, rng: &mut Rng) -> Vec<u8> {
    let n = SIDES[level];
    let mut tiles = in_order(n);
    let (mut gap, mut last) = (n * n - 1, n * n);
    let mut k = 0;
    while k < MIX[level] || tiles == in_order(n) {
        let (x, y) = (gap % n, gap / n);
        let next: Vec<usize> = [
            (x > 0).then(|| gap - 1),
            (x + 1 < n).then(|| gap + 1),
            (y > 0).then(|| gap - n),
            (y + 1 < n).then(|| gap + n),
        ]
        .into_iter()
        .flatten()
        .filter(|&i| i != last)
        .collect();
        let i = next[rng.below(next.len())];
        tiles.swap(gap, i);
        (last, gap) = (gap, i);
        k += 1;
    }
    tiles
}

/// Half of all orders cannot be reached; these can be.
fn reachable(n: usize, tiles: &[u8]) -> bool {
    let l: Vec<u8> = tiles.iter().copied().filter(|&v| v != GAP).collect();
    let pairs = (0..l.len())
        .map(|i| l[i + 1..].iter().filter(|&&v| v < l[i]).count())
        .sum::<usize>();
    let below = n - 1 - tiles.iter().position(|&v| v == GAP).unwrap_or(0) / n;
    if n % 2 == 1 {
        pairs % 2 == 0
    } else {
        (pairs + below).is_multiple_of(2)
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    tiles: Vec<u8>,
    moves: u32,
}

#[derive(Debug, Clone)]
pub struct Slide {
    level: usize,
    tiles: Vec<u8>,
    moves: u32,
    /// Where the finger came down.
    down: Option<(i32, i32)>,
}

impl Slide {
    pub fn new(level: usize, seed: u64) -> Slide {
        let level = level.min(2);
        Slide {
            level,
            tiles: mix(level, &mut Rng::new(seed)),
            moves: 0,
            down: None,
        }
    }

    pub fn load(v: Value) -> Option<Slide> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let n = SIDES[s.level];
        let mut sorted = s.tiles.clone();
        sorted.sort_unstable();
        let all: Vec<u8> = (0..(n * n) as u8).collect();
        (sorted == all && reachable(n, &s.tiles)).then_some(Slide {
            level: s.level,
            tiles: s.tiles,
            moves: s.moves,
            down: None,
        })
    }

    fn side(&self) -> usize {
        SIDES[self.level]
    }

    fn grid(&self) -> Grid {
        let n = self.side();
        Grid::fit(Rect::new(BOARD.x, BOARD.y + 60, BOARD.w, 1220), n, n)
    }

    fn solved(&self) -> bool {
        self.tiles == in_order(self.side())
    }

    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let (col, row) = self.grid().hit(x, y)?;
        Some(row * self.side() + col)
    }

    fn slide(&mut self, i: usize) -> Reply {
        let n = self.side();
        if self.solved() || !shift(n, &mut self.tiles, i) {
            return Reply::Same;
        }
        self.moves = self.moves.saturating_add(1);
        Reply::All
    }

    /// The finger lifted after moving: the tile it took goes if it was drawn
    /// towards the gap.
    fn lift(&mut self, x: i32, y: i32) -> Reply {
        let Some(from) = self.down.take() else {
            return Reply::Same;
        };
        let Some(i) = self.at(from.0, from.1) else {
            return Reply::Same;
        };
        let n = self.side() as i32;
        let gap = self.tiles.iter().position(|&v| v == GAP).unwrap_or(0) as i32;
        let (dx, dy) = (gap % n - i as i32 % n, gap / n - i as i32 / n);
        if (x - from.0) * dx.signum() + (y - from.1) * dy.signum() > 0 {
            self.slide(i)
        } else {
            Reply::Same
        }
    }
}

impl Game for Slide {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let n = self.side();
        let g = self.grid();
        outline(c, g.rect().grow(10), 8, INK);
        let px = g.cell as f32 * 0.5;
        for (i, &v) in self.tiles.iter().enumerate() {
            let r = g.cell(i % n, i / n).grow(-8);
            if v == GAP {
                dashed(c, r.grow(-10), 5.0, 18.0, 16.0, INK);
                continue;
            }
            if usize::from(v) == i + 1 {
                block(c, r, MARK);
            }
            outline(c, r, 7, INK);
            centred(f, c, r, Face::SerifBold, px, &v.to_string(), INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Down(x, y) => {
                self.down = Some((x, y));
                Reply::Same
            }
            Input::Tap(x, y) => {
                self.down = None;
                match self.at(x, y) {
                    Some(i) => self.slide(i),
                    None => Reply::Same,
                }
            }
            Input::Up(x, y) => self.lift(x, y),
            Input::Move(..) => Reply::Same,
            Input::Cancel => {
                self.down = None;
                Reply::Same
            }
        }
    }

    fn status(&self) -> String {
        let last = self.tiles.len() - 1;
        if self.solved() {
            format!("All in order! Moves: {}.", self.moves)
        } else if self.moves == 0 {
            format!("Put 1 to {last} in order, gap last.")
        } else {
            format!("Moves: {}.", self.moves)
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.solved().then(|| {
            let s = if self.moves == 1 { "move" } else { "moves" };
            Outcome::won(format!("All in order, in {} {s}.", self.moves))
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            tiles: self.tiles.clone(),
            moves: self.moves,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Three tiles and a gap.
fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 2, 2);
    for (i, s) in ["1", "2", "3"].into_iter().enumerate() {
        let tile = g.cell(i % 2, i / 2).grow(-3);
        outline(c, tile, 6, INK);
        centred(f, c, tile, Face::SerifBold, 46.0, s, INK);
    }
    let (x, y) = g.cell(1, 1).centre();
    disc(c, x, y, 7, INK);
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)] // rows and columns by number
mod tests {
    use super::*;

    fn centre(g: &Slide, i: usize) -> (i32, i32) {
        let n = g.side();
        g.grid().cell(i % n, i / n).centre()
    }

    fn tap(g: &mut Slide, i: usize) -> Reply {
        let (x, y) = centre(g, i);
        g.input(Input::Tap(x, y))
    }

    /// A 3 x 3 with 7 and 8 one step to the left.
    fn nearly() -> Slide {
        let mut g = Slide::new(0, 1);
        g.tiles = vec![1, 2, 3, 4, 5, 6, 0, 7, 8];
        g
    }

    #[test]
    fn every_start_is_mixed_and_can_be_solved() {
        for level in 0..3 {
            let n = SIDES[level];
            for seed in 0..300 {
                let g = Slide::new(level, seed);
                assert!(!g.solved() && reachable(n, &g.tiles), "{level} {seed}");
                assert!(Slide::load(g.save()).is_some());
                assert!(g.grid().cell >= 90);
            }
        }
        // Two tiles swapped cannot be.
        for n in SIDES {
            let mut t = in_order(n);
            assert!(reachable(n, &t));
            t.swap(0, 1);
            assert!(!reachable(n, &t));
        }
    }

    #[test]
    fn a_run_moves_and_the_last_move_wins() {
        let mut g = nearly();
        assert_eq!(tap(&mut g, 0), Reply::All, "a whole column");
        assert_eq!(g.tiles, [0, 2, 3, 1, 5, 6, 4, 7, 8]);
        assert_eq!(tap(&mut g, 4), Reply::Same);
        assert_eq!(tap(&mut g, 6), Reply::All);
        assert_eq!(tap(&mut g, 8), Reply::All);
        assert!(g.outcome().is_some());
        assert_eq!(g.moves, 3);
        assert_eq!(tap(&mut g, 7), Reply::Same, "the game is over");
    }

    #[test]
    fn a_drag_towards_the_gap_is_a_tap() {
        let mut a = nearly();
        let mut b = a.clone();
        tap(&mut a, 8);
        let (x, y) = centre(&b, 8);
        assert_eq!(b.input(Input::Down(x, y)), Reply::Same);
        assert_eq!(b.input(Input::Up(x - 200, y)), Reply::All);
        assert_eq!(a.save(), b.save());
        // Away from the gap, or across, nothing moves.
        let mut c = nearly();
        for (dx, dy) in [(60, 0), (0, -90)] {
            let (x, y) = centre(&c, 7);
            c.input(Input::Down(x, y));
            assert_eq!(c.input(Input::Up(x + dx, y + dy)), Reply::Same);
        }
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = nearly().save();
        assert!(Slide::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("level", serde_json::json!(1)),
            ("tiles", serde_json::json!([1, 2])),
            ("tiles", serde_json::json!([1, 1, 3, 4, 5, 6, 0, 7, 8])),
            ("tiles", serde_json::json!([2, 1, 3, 4, 5, 6, 0, 7, 8])),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Slide::load(v).is_none(), "{key}");
        }
        assert!(Slide::load(Value::Null).is_none());
    }
}

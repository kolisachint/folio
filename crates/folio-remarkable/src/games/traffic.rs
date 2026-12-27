//! Traffic jam: slide the cars, each only along its own line, until the
//! black one can drive out. The puzzles were made for Folio by looking
//! through every place the cars can reach; the drawing of the cars follows
//! OpenMove (MIT, see `THIRD_PARTY.md`).

use std::collections::HashSet;

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{ring, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "traffic",
    name: "Traffic jam",
    rule: "Let the black car out.",
    how_to: "Drag a car along its lane, or tap it and then tap where it is to go. \
             Cars only go forward and back, and never over another car. \
             Make a way for the black car to the gap on the right.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Jam::new(level, seed)),
    load: |v| Jam::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The puzzles: of each car the column, the row, the length and whether it
/// lies across (`h`) or down (`v`), the black one first; and then the
/// fewest moves.
const EASY: [&str; 24] = [
    "022h 322v 242h 353h 2",
    "122h 013v 452h 512v 2",
    "022h 112h 352h 503v 2",
    "022h 522v 412h 542v 042v 233h 3",
    "022h 002v 232v 042h 513v 313v 3",
    "022h 402v 212h 322v 043h 152h 512v 3",
    "022h 343h 503v 232h 153h 212h 3",
    "222h 022v 133v 452h 413v 042v 3",
    "122h 312v 512v 422v 302h 4",
    "022h 102v 522v 203v 043h 4",
    "022h 242h 212v 032h 542v 402v 303v 4",
    "022h 432v 412v 152h 242h 452h 222v 202v 4",
    "122h 322v 422v 153h 302h 102h 523v 022v 4",
    "222h 413v 342h 142h 012v 232h 4",
    "022h 422v 232h 242h 522v 212v 302h 442v 5",
    "022h 402h 012h 542v 423v 322v 522v 5",
    "122h 402h 032v 232v 522v 422v 313v 153h 5",
    "122h 152h 033h 412v 303v 003v 242h 512v 5",
    "022h 312v 142v 032v 413v 222v 332v 523v 5",
    "022h 332h 102v 002v 203v 042v 252h 412v 452h 5",
    "022h 522v 432v 002h 332v 312v 043h 412h 033h 542v 6",
    "022h 132h 303v 352h 242v 002v 403v 042h 6",
    "022h 042h 342v 312v 403v 513v 202h 212v 6",
    "022h 312v 202h 402h 352h 522v 412v 242h 332h 002v 6",
];

const MEDIUM: [&str; 24] = [
    "022h 222v 103h 323v 413v 033v 153h 7",
    "122h 302v 532v 232v 152h 412v 342h 402h 322v 202v 7",
    "022h 353h 402v 032h 523v 142h 213v 7",
    "022h 242v 412h 133h 303h 532v 112h 442v 422v 142v 002v 7",
    "122h 352h 002h 012v 532v 413v 202h 512v 243h 142v 7",
    "122h 233h 202v 503v 312v 032v 343h 142h 452h 7",
    "022h 343h 402v 053h 513v 142h 112h 322v 002v 222v 8",
    "122h 002v 332v 203h 442h 142v 522v 502v 113h 132h 022v 8",
    "122h 342h 312v 332h 242v 403v 003v 8",
    "022h 423v 142v 202h 312v 353h 222v 332v 513v 8",
    "022h 403v 322v 002v 042v 232v 103h 442h 503v 8",
    "022h 213h 442h 003h 452h 042h 232v 153h 503v 322v 422v 8",
    "022h 032v 242h 212v 332h 303v 532v 352h 132v 402h 053h 9",
    "022h 413v 102v 513v 342h 322v 202h 033v 132h 252h 452h 9",
    "022h 042h 342h 302v 533v 002v 153h 223v 422v 112h 9",
    "022h 202v 002v 242v 412h 442v 302v 422v 9",
    "022h 402h 522v 343h 002h 032h 213h 322v 142h 042v 9",
    "122h 513v 102v 232v 252h 132v 312h 343h 202h 013v 322v 9",
    "022h 232v 522v 422v 042v 312h 203h 012h 332v 212v 352h 502v 10",
    "122h 253h 133h 423v 402h 142v 002h 513v 10",
    "022h 232v 112h 403v 343h 322v 252h 003h 042v 10",
    "022h 322v 242v 132h 342h 422v 102v 542v 042v 352h 402h 202h 10",
    "122h 102v 333h 312v 512v 412v 152h 232v 352h 042v 202h 013v 10",
    "122h 442h 242h 202h 503v 413v 352h 032v 113h 132v 152h 002h 10",
];

const HARD: [&str; 24] = [
    "022h 403v 212v 522v 132h 052h 322v 452h 242v 102h 302v 342h 11",
    "022h 213v 152h 413v 542v 102v 032v 242h 11",
    "022h 142v 242h 432h 542v 213v 442v 032v 512v 103h 11",
    "122h 302h 053h 023v 332v 502v 312v 102v 432h 542v 11",
    "022h 302v 212v 402h 442v 102v 033v 542v 422v 322v 152h 132h 12",
    "122h 002v 442h 022v 242v 332h 312v 202h 503v 342v 12",
    "022h 243h 513v 302h 322v 202v 042v 412v 222v 133v 012h 12",
    "022h 032v 052h 233v 102v 523v 432v 402h 452h 412v 322v 212v 12",
    "022h 242v 352h 002v 212v 402v 442h 133h 312v 512v 202h 142v 13",
    "022h 033h 053h 532v 303h 342v 042h 422v 002v 203v 13",
    "022h 213v 303h 333h 412v 542v 243h 142v 002v 102v 252h 13",
    "022h 243h 532v 203h 212v 312v 352h 042v 032h 102v 502v 13",
    "022h 442h 313v 223v 003h 142v 403v 14",
    "022h 513v 442h 042v 352h 313v 233v 132v 14",
    "122h 313v 252h 232v 142v 202v 503v 432h 442h 14",
    "022h 353h 402h 412v 142v 233h 203v 513v 102v 14",
    "022h 313v 222v 103h 012h 403v 353h 032h 522v 042v 242v 15",
    "022h 312v 442h 422v 452h 132v 242v 513v 032v 342v 402v 212v 15",
    "022h 032v 532v 402h 512v 142h 103h 132h 332v 212v 16",
    "022h 242h 042v 412v 032h 222v 432v 113h 512v 322v 16",
    "022h 012h 422v 042v 142h 522v 303h 213v 002h 542v 17",
    "022h 242v 532v 502v 313v 342h 212v 032v 102h 412v 132v 17",
    "122h 452h 132v 312v 103h 342h 232v 152h 413v 503v 042v 012h 18",
    "122h 202v 242v 452h 523v 403v 342h 313v 032h 142v 18",
];

const N: usize = 6;
/// The row of the black car and of the gap.
const LANE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Car {
    /// The column of one that lies down, the row of one that lies across.
    lane: usize,
    len: usize,
    across: bool,
}

fn puzzle(level: usize, n: usize) -> (Vec<Car>, Vec<u8>, usize) {
    let list = [&EASY, &MEDIUM, &HARD][level];
    let mut cars = Vec::new();
    let mut at = Vec::new();
    let mut fewest = 0;
    for w in list[n].split(' ') {
        let b = w.as_bytes();
        let digit = |i: usize| usize::from(b[i] - b'0');
        if b.len() < 4 {
            fewest = w.parse().unwrap_or(0);
            continue;
        }
        let across = b[3] == b'h';
        let (x, y) = (digit(0), digit(1));
        cars.push(Car {
            lane: if across { y } else { x },
            len: digit(2),
            across,
        });
        at.push(if across { x } else { y } as u8);
    }
    (cars, at, fewest)
}

/// The squares of a car, one bit each.
fn mask(c: Car, at: u8) -> u64 {
    (0..c.len)
        .map(|k| {
            let p = usize::from(at) + k;
            let i = if c.across {
                c.lane * N + p
            } else {
                p * N + c.lane
            };
            1u64 << i
        })
        .sum()
}

/// The places car `i` can slide to: from the first to the last.
fn reach(cars: &[Car], at: &[u8], i: usize) -> (u8, u8) {
    let others: u64 = (0..cars.len())
        .filter(|&k| k != i)
        .map(|k| mask(cars[k], at[k]))
        .sum();
    let last = (N - cars[i].len) as u8;
    let free = |p: u8| mask(cars[i], p) & others == 0;
    let (mut a, mut b) = (at[i], at[i]);
    while a > 0 && free(a - 1) {
        a -= 1;
    }
    while b < last && free(b + 1) {
        b += 1;
    }
    (a, b)
}

fn out(at: &[u8]) -> bool {
    at[0] == (N - 2) as u8
}

/// The first of the fewest moves that let the black car out: which car goes
/// where, and how many moves there are. `None` when that needs too long a
/// search.
fn solve(cars: &[Car], from: &[u8]) -> Option<((usize, u8), usize)> {
    let pack = |at: &[u8]| at.iter().fold(0u64, |v, p| v << 3 | u64::from(*p));
    // Each board, and the first move that led there.
    let mut seen: HashSet<u64> = HashSet::new();
    type Board = (Vec<u8>, Option<(usize, u8)>);
    let mut now: Vec<Board> = vec![(from.to_vec(), None)];
    seen.insert(pack(from));
    let mut n = 0;
    while !now.is_empty() && seen.len() < 60_000 {
        let mut later = Vec::new();
        for (at, first) in &now {
            if out(at) {
                return first.map(|f| (f, n));
            }
            for i in 0..cars.len() {
                let (a, b) = reach(cars, at, i);
                for p in (a..=b).filter(|p| *p != at[i]) {
                    let mut next = at.clone();
                    next[i] = p;
                    if seen.insert(pack(&next)) {
                        later.push((next, first.or(Some((i, p)))));
                    }
                }
            }
        }
        now = later;
        n += 1;
    }
    None
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    puzzle: usize,
    /// The moves: which car, and where it stood before.
    moves: Vec<(u8, u8)>,
    at: Vec<u8>,
    chosen: Option<usize>,
    hint: Option<(usize, u8)>,
    hints: u32,
}

pub struct Jam {
    level: usize,
    puzzle: usize,
    cars: Vec<Car>,
    at: Vec<u8>,
    fewest: usize,
    moves: Vec<(u8, u8)>,
    chosen: Option<usize>,
    hint: Option<(usize, u8)>,
    hints: u32,
    /// A car being dragged: which, where it stood, and how far from its
    /// front it was taken.
    drag: Option<(usize, u8, i32)>,
}

const STREET: Grid = Grid {
    x: BOARD.x + 20,
    y: BOARD.y + 84,
    cell: 200,
    cols: N,
    rows: N,
};

impl Jam {
    pub fn new(level: usize, seed: u64) -> Jam {
        let level = level.min(2);
        Jam::at(level, Rng::new(seed).below(EASY.len()))
    }

    fn at(level: usize, n: usize) -> Jam {
        let (cars, at, fewest) = puzzle(level, n);
        Jam {
            level,
            puzzle: n,
            cars,
            at,
            fewest,
            moves: Vec::new(),
            chosen: None,
            hint: None,
            hints: 0,
            drag: None,
        }
    }

    pub fn load(v: Value) -> Option<Jam> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 || s.puzzle >= EASY.len() || s.moves.len() > 5000 {
            return None;
        }
        let mut g = Jam::at(s.level, s.puzzle);
        // Back from where the cars stand to the start, each move a good one.
        let n = g.cars.len();
        let fits = |c: &Car, p: u8| usize::from(p) + c.len <= N;
        let apart = |at: &[u8]| {
            let all = g.cars.iter().zip(at).fold(0, |m, (c, p)| m | mask(*c, *p));
            let squares: usize = g.cars.iter().map(|c| c.len).sum();
            all.count_ones() as usize == squares
        };
        let inside = |at: &[u8]| g.cars.iter().zip(at).all(|(c, p)| fits(c, *p));
        if s.at.len() != n || !inside(&s.at) || !apart(&s.at) {
            return None;
        }
        let mut at = s.at.clone();
        for &(i, p) in s.moves.iter().rev() {
            let i = usize::from(i);
            if i >= n {
                return None;
            }
            let (a, b) = reach(&g.cars, &at, i);
            if !(a..=b).contains(&p) {
                return None;
            }
            at[i] = p;
        }
        let hint_fits = s.hint.is_none_or(|(i, p)| i < n && fits(&g.cars[i], p));
        if at != g.at || s.chosen.is_some_and(|i| i >= n) || !hint_fits {
            return None;
        }
        g.at = s.at;
        g.moves = s.moves;
        (g.chosen, g.hint, g.hints) = (s.chosen, s.hint, s.hints);
        Some(g)
    }

    fn over(&self) -> bool {
        out(&self.at)
    }
    fn car_at(&self, col: usize, row: usize) -> Option<usize> {
        let bit = 1u64 << (row * N + col);
        (0..self.cars.len()).find(|&i| mask(self.cars[i], self.at[i]) & bit != 0)
    }
    /// The picture of car `i` at place `p`.
    fn rect(&self, i: usize, p: u8) -> Rect {
        let c = self.cars[i];
        let (p, last) = (usize::from(p), usize::from(p) + c.len - 1);
        let (a, b) = if c.across {
            (STREET.cell(p, c.lane), STREET.cell(last, c.lane))
        } else {
            (STREET.cell(c.lane, p), STREET.cell(c.lane, last))
        };
        a.union(b)
    }
    fn went(&mut self, i: usize, from: u8) {
        if self.at[i] != from {
            self.moves = self.with(i, from);
            self.hint = None;
        }
    }
    /// The moves with one more: car `i` came from `from`.
    fn with(&self, i: usize, from: u8) -> Vec<(u8, u8)> {
        let mut moves = self.moves.clone();
        if self.at[i] == from {
            return moves;
        }
        // One car slid twice is one move.
        match moves.last() {
            Some(&(k, first)) if usize::from(k) == i => {
                if first == self.at[i] {
                    moves.pop();
                }
            }
            _ => moves.push((i as u8, from)),
        }
        moves
    }
    /// The car in the hand, or else the chosen one.
    fn held(&self) -> Option<usize> {
        self.drag.map(|d| d.0).or(self.chosen)
    }
    /// A hint is gone as soon as a car moves.
    fn shown_hint(&self) -> Option<(usize, u8)> {
        let still = self.drag.is_none_or(|(i, from, _)| self.at[i] == from);
        self.hint.filter(|_| still)
    }
    /// The moves, with the one under the finger.
    fn all_moves(&self) -> Vec<(u8, u8)> {
        match self.drag {
            Some((i, from, _)) => self.with(i, from),
            None => self.moves.clone(),
        }
    }
}

/// A car seen from above, with windows; the long ones are lorries.
fn car(c: &mut Canvas, r: Rect, across: bool, black: bool, long: bool) {
    let r = r.grow(-14);
    let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
    let body = Path::rounded(x, y, w, h, 34.0);
    fill(c, &body, if black { INK } else { PAPER });
    stroke(c, &body, Stroke::round(9.0), INK);
    let ink = if black { PAPER } else { INK };
    // Along the car, `a` to `b` of its length, and across it.
    let part = |a: f32, b: f32, s: f32| {
        let (l, t) = if across { (w, h) } else { (h, w) };
        let (u, v) = (l * a, t * s);
        let (du, dv) = (l * (b - a), t * (1.0 - 2.0 * s));
        if across {
            Path::rounded(x + u, y + v, du, dv, 14.0)
        } else {
            Path::rounded(x + v, y + u, dv, du, 14.0)
        }
    };
    if long {
        stroke(c, &part(0.06, 0.66, 0.12), Stroke::round(6.0), ink);
        for k in [0.21, 0.36, 0.51] {
            fill(c, &part(k - 0.004, k + 0.004, 0.12), ink);
        }
        fill(c, &part(0.76, 0.86, 0.2), ink);
    } else {
        fill(c, &part(0.66, 0.78, 0.18), ink);
        fill(c, &part(0.16, 0.25, 0.22), ink);
        stroke(c, &part(0.25, 0.66, 0.18), Stroke::round(6.0), ink);
    }
}

impl Game for Jam {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        let g = STREET;
        let r = g.rect();
        outline(c, r.grow(16), 16, INK);
        // The gap, and an arrow through it.
        let gap = g.cell(N - 1, LANE);
        block(c, Rect::new(r.right(), gap.y + 4, 20, gap.h - 8), PAPER);
        for y in 1..N {
            for x in 1..N {
                let q = g.cell(x, y);
                block(c, Rect::new(q.x - 4, q.y - 4, 8, 8), INK);
            }
        }
        for i in 0..self.cars.len() {
            let q = self.rect(i, self.at[i]);
            let black = i == 0;
            car(c, q, self.cars[i].across, black, self.cars[i].len > 2);
            let held = self.held() == Some(i);
            if held && !self.over() {
                outline(c, q.grow(-2), 9, INK);
            }
        }
        if let Some((i, p)) = self.shown_hint() {
            let c0 = self.cars[i];
            let front = if p > self.at[i] {
                usize::from(p) + c0.len - 1
            } else {
                usize::from(p)
            };
            let q = if c0.across {
                g.cell(front, c0.lane)
            } else {
                g.cell(c0.lane, front)
            };
            let (x, y) = q.centre();
            fill(c, &Path::circle(x as f32, y as f32, 50.0), PAPER);
            ring(c, x, y, 48, 14, INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        let along = |c: Car, x: i32, y: i32| if c.across { x - STREET.x } else { y - STREET.y };
        match i {
            Input::Down(x, y) => {
                let old = self.held();
                let hit = STREET.hit(x, y).and_then(|(a, b)| self.car_at(a, b));
                self.drag = hit.map(|i| {
                    let front = i32::from(self.at[i]) * STREET.cell;
                    (i, self.at[i], along(self.cars[i], x, y) - front)
                });
                if self.held() == old {
                    Reply::Same
                } else {
                    Reply::All
                }
            }
            Input::Move(x, y) | Input::Up(x, y) => {
                let Some((k, from, grip)) = self.drag else {
                    return Reply::Same;
                };
                let old = self.at[k];
                let want = along(self.cars[k], x, y) - grip + STREET.cell / 2;
                let (a, b) = reach(&self.cars, &self.at, k);
                let p = want.div_euclid(STREET.cell).clamp(a.into(), b.into()) as u8;
                self.at[k] = p;
                // Out of the gap: the game is over, with the finger still down.
                if matches!(i, Input::Up(..)) || self.over() {
                    self.drag = None;
                    self.chosen = None;
                    self.went(k, from);
                    return Reply::All;
                }
                if p == old {
                    return Reply::Same;
                }
                if self.hint.is_some() {
                    return Reply::All;
                }
                Reply::Dirty(self.rect(k, old).union(self.rect(k, p)))
            }
            Input::Cancel => match self.drag.take() {
                Some((k, from, _)) => {
                    self.at[k] = from;
                    Reply::All
                }
                None => Reply::Same,
            },
            Input::Tap(x, y) => {
                self.drag = None;
                let Some((col, row)) = STREET.hit(x, y) else {
                    return Reply::Same;
                };
                if let Some(k) = self.car_at(col, row) {
                    self.chosen = if self.chosen == Some(k) {
                        None
                    } else {
                        Some(k)
                    };
                    return Reply::All;
                }
                let Some(k) = self.chosen else {
                    return Reply::Same;
                };
                let c0 = self.cars[k];
                let (lane, p) = if c0.across { (row, col) } else { (col, row) };
                let (a, b) = reach(&self.cars, &self.at, k);
                // The end that comes first goes to the square.
                let to = if p as u8 > self.at[k] {
                    (p + 1).saturating_sub(c0.len) as u8
                } else {
                    p as u8
                };
                if lane != c0.lane || !(a..=b).contains(&to) {
                    return Reply::Same;
                }
                let from = self.at[k];
                self.at[k] = to;
                self.went(k, from);
                Reply::All
            }
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        // A car in the hand is let go where it is.
        if let Some((i, from, _)) = self.drag.take() {
            self.chosen = Some(i);
            self.went(i, from);
        }
        match n {
            0 => {
                let Some((i, p)) = self.moves.pop() else {
                    return Reply::Same;
                };
                self.at[usize::from(i)] = p;
                (self.chosen, self.hint) = (None, None);
            }
            1 => {
                if self.moves.is_empty() {
                    return Reply::Same;
                }
                let hints = self.hints;
                *self = Jam::at(self.level, self.puzzle);
                self.hints = hints;
            }
            2 => {
                let Some((step, _)) = solve(&self.cars, &self.at) else {
                    return Reply::Same;
                };
                if self.hint == Some(step) {
                    return Reply::Same;
                }
                self.hint = Some(step);
                self.chosen = Some(step.0);
                self.hints += 1;
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let some = !self.all_moves().is_empty() && !self.over();
        vec![
            GameButton::new("Undo").enabled(some),
            GameButton::new("Start again").enabled(some),
            GameButton::new("Hint").enabled(!self.over()),
        ]
    }

    fn status(&self) -> String {
        let n = self.all_moves().len();
        if self.over() {
            return "Off it goes!".into();
        }
        if self.shown_hint().is_some() {
            return "Slide this car to the ring.".into();
        }
        match n {
            0 => "Make a way for the black car.".into(),
            1 => "1 move".into(),
            n => format!("{n} moves"),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        let n = self.moves.len();
        self.over().then(|| {
            Outcome::won(if n <= self.fewest {
                format!("Out in {n} moves. Nobody can do it with fewer!")
            } else {
                format!("Out in {n} moves. It can be done in {}.", self.fewest)
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            puzzle: self.puzzle,
            moves: self.all_moves(),
            at: self.at.clone(),
            chosen: self.held(),
            hint: self.shown_hint(),
            hints: self.hints,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32, w: f32, h: f32, t: f32| {
        Path::rounded(r.x as f32 + x * s, r.y as f32 + y * s, w * s, h * s, t * s)
    };
    for (x, y, w, h, black) in [
        (4.0, 38.0, 54.0, 26.0, true),
        (68.0, 4.0, 26.0, 56.0, false),
        (4.0, 4.0, 54.0, 26.0, false),
        (4.0, 72.0, 90.0, 24.0, false),
    ] {
        let p = at(x, y, w, h, 7.0);
        fill(c, &p, if black { INK } else { PAPER });
        stroke(c, &p, Stroke::round(4.0 * s), INK);
        let ink = if black { PAPER } else { INK };
        let w0 = if w > h {
            at(x + w - 17.0, y + 5.0, 7.0, h - 10.0, 2.0)
        } else {
            at(x + 5.0, y + h - 17.0, w - 10.0, 7.0, 2.0)
        };
        fill(c, &w0, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_puzzle_can_be_solved_in_so_many_moves() {
        for level in 0..3 {
            for n in 0..EASY.len() {
                let g = Jam::at(level, n);
                assert!(g.cars[0].across && g.cars[0].lane == LANE && g.cars[0].len == 2);
                let (_, moves) = solve(&g.cars, &g.at).unwrap();
                assert_eq!(moves, g.fewest, "{level} {n}");
                assert!([2..=6, 7..=10, 11..=18][level].contains(&moves));
                assert!(Jam::load(g.save()).is_some(), "{level} {n}");
            }
        }
    }

    fn middle(g: &Jam, i: usize, p: u8) -> (i32, i32) {
        g.rect(i, p).centre()
    }

    #[test]
    fn hints_lead_out_by_dragging_and_by_tapping() {
        for (level, drag) in [(0, true), (0, false), (1, true), (2, false)] {
            let mut g = Jam::at(level, 3);
            while g.outcome().is_none() {
                g.act(2);
                let (i, p) = g.hint.unwrap();
                if drag {
                    let (x, y) = middle(&g, i, g.at[i]);
                    g.input(Input::Down(x, y));
                    let (x, y) = middle(&g, i, p);
                    g.input(Input::Move(x, y));
                    g.input(Input::Up(x, y));
                } else {
                    let q = g.rect(i, p);
                    let (x, y) = if p > g.at[i] {
                        (q.right() - 20, q.bottom() - 20)
                    } else {
                        (q.x + 20, q.y + 20)
                    };
                    g.input(Input::Down(x, y));
                    assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
                }
                assert_eq!(g.at[i], p);
                assert!(g.over() || Jam::load(g.save()).is_some());
            }
            assert_eq!(g.moves.len(), g.fewest);
        }
    }

    #[test]
    fn a_car_stops_at_the_next_one_and_undo_brings_it_back() {
        let mut g = Jam::at(1, 0);
        let start = g.at.clone();
        for i in 0..g.cars.len() {
            let (a, b) = reach(&g.cars, &g.at, i);
            let (x, y) = middle(&g, i, g.at[i]);
            g.input(Input::Down(x, y));
            let far = if g.cars[i].across {
                (x + 3000, y)
            } else {
                (x, y + 3000)
            };
            g.input(Input::Move(far.0, far.1));
            assert_eq!(g.at[i], b);
            g.input(Input::Cancel);
            assert_eq!(g.at, start);
            assert!(a <= b);
        }
        let (step, _) = solve(&g.cars, &g.at).unwrap();
        let from = g.at[step.0];
        g.at[step.0] = step.1;
        g.went(step.0, from);
        assert_eq!(g.moves.len(), 1);
        assert_eq!(g.act(0), Reply::All);
        assert_eq!(g.at, start);
        assert_eq!(g.act(0), Reply::Same);
    }
}

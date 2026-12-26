//! Sudoku: 4 x 4, 6 x 6 (boxes 2 high, 3 wide) and a gentle 9 x 9. Every
//! puzzle can be finished one sure number at a time, so it has one answer and
//! never needs a guess. A cell or a digit is chosen first; what is chosen
//! stays.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, Grid, Key, Pad};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, MARK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "sudoku",
    name: "Sudoku",
    rule: "Fill the squares with numbers.",
    how_to: "Every row, column and thick box needs each number once. \
             Tap a square, then a number, or the number first. \
             A number that is there twice turns black. \
             Notes writes small numbers, and Hint fills one square.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Sudoku::new(level, seed)),
    load: |v| Sudoku::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Side, box width and box height.
const SHAPES: [(usize, usize, usize); 3] = [(4, 2, 2), (6, 3, 2), (9, 3, 3)];
/// Numbers shown at the start; fewer are not taken out.
const GIVENS: [usize; 3] = [8, 18, 40];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    n: usize,
    bw: usize,
    bh: usize,
}

impl Shape {
    fn of(level: usize) -> Shape {
        let (n, bw, bh) = SHAPES[level.min(2)];
        Shape { n, bw, bh }
    }
    /// The row, column and box of a cell.
    fn units(&self, i: usize) -> [usize; 3] {
        let (r, c) = (i / self.n, i % self.n);
        [r, c, r / self.bh * self.bh + c / self.bw]
    }
    fn peers(&self, i: usize, j: usize) -> bool {
        let (a, b) = (self.units(i), self.units(j));
        i != j && (0..3).any(|k| a[k] == b[k])
    }
}

/// Fills `g` with sure numbers only: a cell that can hold one number, or a
/// number that has one place in a row, column or box. True when full.
fn finish(s: Shape, g: &mut [u8]) -> bool {
    let n = s.n;
    let full = (1u16 << n) - 1;
    loop {
        let mut used = [[0u16; 9]; 3];
        for (i, &v) in g.iter().enumerate() {
            if v > 0 {
                for (k, u) in s.units(i).into_iter().enumerate() {
                    used[k][u] |= 1 << (v - 1);
                }
            }
        }
        let mut open = vec![0u16; g.len()];
        for (i, m) in open.iter_mut().enumerate() {
            if g[i] == 0 {
                let u = s.units(i);
                *m = full & !(used[0][u[0]] | used[1][u[1]] | used[2][u[2]]);
                if *m == 0 {
                    return false;
                }
            }
        }
        if g.iter().all(|&v| v > 0) {
            return true;
        }
        // One sure number at a time keeps the masks right.
        let single = (0..g.len()).find(|&i| open[i].count_ones() == 1);
        let found = single
            .map(|i| (i, open[i].trailing_zeros() as u8 + 1))
            .or_else(|| {
                (0..3).find_map(|k| {
                    (0..n).find_map(|u| {
                        (0..n).find_map(|d| {
                            let mut at = (0..g.len())
                                .filter(|&i| s.units(i)[k] == u && open[i] >> d & 1 > 0);
                            match (at.next(), at.next()) {
                                (Some(i), None) => Some((i, d as u8 + 1)),
                                _ => None,
                            }
                        })
                    })
                })
            });
        match found {
            Some((i, v)) => g[i] = v,
            None => return false,
        }
    }
}

/// A full grid, and the numbers left of it at the start.
fn make(level: usize, rng: &mut Rng) -> (Vec<u8>, Vec<u8>) {
    let s = Shape::of(level);
    let n = s.n;
    // Shuffled groups, and shuffled lines inside each group.
    let order = |size: usize, rng: &mut Rng| -> Vec<usize> {
        let mut groups: Vec<usize> = (0..n / size).collect();
        rng.shuffle(&mut groups);
        groups
            .into_iter()
            .flat_map(|g| {
                let mut inside: Vec<usize> = (0..size).collect();
                rng.shuffle(&mut inside);
                inside.into_iter().map(move |i| g * size + i)
            })
            .collect()
    };
    let rows = order(s.bh, rng);
    let cols = order(s.bw, rng);
    let mut digits: Vec<u8> = (1..=n as u8).collect();
    rng.shuffle(&mut digits);
    let solution: Vec<u8> = (0..n * n)
        .map(|i| {
            let (r, c) = (rows[i / n], cols[i % n]);
            digits[(s.bw * (r % s.bh) + r / s.bh + c) % n]
        })
        .collect();
    let mut start = solution.clone();
    let mut places: Vec<usize> = (0..n * n).collect();
    rng.shuffle(&mut places);
    let mut left = n * n;
    for i in places {
        if left <= GIVENS[level.min(2)] {
            break;
        }
        let v = std::mem::replace(&mut start[i], 0);
        if finish(s, &mut start.clone()) {
            left -= 1;
        } else {
            start[i] = v;
        }
    }
    (solution, start)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    solution: Vec<u8>,
    given: Vec<bool>,
    cells: Vec<u8>,
    notes: Vec<u16>,
    cell: Option<usize>,
    held: Option<u8>,
    noting: bool,
    hinted: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct Sudoku {
    level: usize,
    solution: Vec<u8>,
    given: Vec<bool>,
    cells: Vec<u8>,
    /// Bit `d - 1` for a small `d`.
    notes: Vec<u16>,
    /// The chosen cell; never together with `held`.
    cell: Option<usize>,
    /// The chosen digit, 0 to rub out.
    held: Option<u8>,
    noting: bool,
    hinted: Option<usize>,
    /// Where the finger came down.
    down: Option<(i32, i32)>,
}

fn key_digit(k: Key) -> u8 {
    match k {
        Key::Digit(d) => d,
        Key::Erase => 0,
    }
}

impl Sudoku {
    pub fn new(level: usize, seed: u64) -> Sudoku {
        let level = level.min(2);
        let (solution, cells) = make(level, &mut Rng::new(seed));
        Sudoku {
            level,
            given: cells.iter().map(|&v| v > 0).collect(),
            notes: vec![0; cells.len()],
            solution,
            cells,
            cell: None,
            held: None,
            noting: false,
            hinted: None,
            down: None,
        }
    }

    pub fn load(v: Value) -> Option<Sudoku> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let shape = Shape::of(s.level);
        let (n, len) = (shape.n, shape.n * shape.n);
        let sizes = [
            s.solution.len(),
            s.given.len(),
            s.cells.len(),
            s.notes.len(),
        ];
        let solved = sizes == [len; 4]
            && s.solution.iter().all(|&v| v >= 1 && usize::from(v) <= n)
            && (0..len)
                .all(|i| (0..len).all(|j| !shape.peers(i, j) || s.solution[i] != s.solution[j]));
        let odd = !solved
            || s.cells.iter().any(|&v| usize::from(v) > n)
            || (0..len).any(|i| s.given[i] && s.cells[i] != s.solution[i])
            || s.notes.iter().any(|&m| m >> n != 0)
            || s.cell.is_some_and(|i| i >= len)
            || s.hinted.is_some_and(|i| i >= len)
            || s.held.is_some_and(|d| usize::from(d) > n)
            || (s.cell.is_some() && s.held.is_some());
        (!odd).then_some(Sudoku {
            level: s.level,
            solution: s.solution,
            given: s.given,
            cells: s.cells,
            notes: s.notes,
            cell: s.cell,
            held: s.held,
            noting: s.noting,
            hinted: s.hinted,
            down: None,
        })
    }

    fn shape(&self) -> Shape {
        Shape::of(self.level)
    }

    fn grid(&self) -> Grid {
        let n = self.shape().n;
        Grid::fit(Rect::new(BOARD.x, BOARD.y + 8, BOARD.w, 1152), n, n)
    }

    fn pad(&self) -> Pad {
        let n = self.shape().n;
        Pad {
            area: Rect::new(BOARD.x, BOARD.bottom() - 162, BOARD.w, 150),
            cols: n + 1,
            digits: n as u8,
            erase: true,
        }
    }

    fn solved(&self) -> bool {
        self.cells == self.solution
    }

    /// The same number is in the row, column or box.
    fn clash(&self, i: usize) -> bool {
        let s = self.shape();
        let v = self.cells[i];
        v > 0 && (0..self.cells.len()).any(|j| s.peers(i, j) && self.cells[j] == v)
    }

    /// Writes `d` (0 rubs out) into a cell; the same number again takes it
    /// away. False when nothing changed.
    fn place(&mut self, i: usize, d: u8) -> bool {
        if self.given[i] {
            return false;
        }
        if d == 0 {
            if self.cells[i] == 0 && self.notes[i] == 0 {
                return false;
            }
            (self.cells[i], self.notes[i]) = (0, 0);
        } else if self.noting {
            if self.cells[i] != 0 {
                return false;
            }
            self.notes[i] ^= 1 << (d - 1);
        } else if self.cells[i] == d {
            self.cells[i] = 0;
        } else {
            (self.cells[i], self.notes[i]) = (d, 0);
            let s = self.shape();
            for j in 0..self.cells.len() {
                if s.peers(i, j) {
                    self.notes[j] &= !(1 << (d - 1));
                }
            }
        }
        true
    }

    fn tap(&mut self, x: i32, y: i32) -> Reply {
        if let Some((col, row)) = self.grid().hit(x, y) {
            let i = row * self.shape().n + col;
            if let Some(d) = self.held {
                if !self.place(i, d) {
                    return Reply::Same;
                }
            } else if self.given[i] {
                if self.cell.take().is_none() {
                    return Reply::Same;
                }
            } else {
                self.cell = (self.cell != Some(i)).then_some(i);
            }
        } else if let Some(k) = self.pad().hit(x, y) {
            let d = key_digit(k);
            match self.cell {
                Some(i) => {
                    if !self.place(i, d) {
                        return Reply::Same;
                    }
                }
                None => self.held = (self.held != Some(d)).then_some(d),
            }
        } else {
            return Reply::Same;
        }
        self.hinted = None;
        Reply::All
    }

    /// The finger lifted after moving: a number dragged onto a square goes
    /// there; anything else is a tap where it lifted.
    fn lift(&mut self, x: i32, y: i32) -> Reply {
        let from = self.down.take().and_then(|(x, y)| self.pad().hit(x, y));
        match (from, self.grid().hit(x, y)) {
            (Some(k), Some((col, row))) => {
                let i = row * self.shape().n + col;
                let d = key_digit(k);
                // Dragging the number that is there leaves it.
                if (d > 0 && !self.noting && self.cells[i] == d) || !self.place(i, d) {
                    return Reply::Same;
                }
                self.hinted = None;
                Reply::All
            }
            _ => self.tap(x, y),
        }
    }

    /// Fills one square rightly: the chosen one if it needs it, else a wrong
    /// one, else the empty one with the fewest choices.
    fn hint(&mut self) -> Reply {
        let len = self.cells.len();
        let needs = |i: usize| self.cells[i] != self.solution[i];
        let choices = |i: usize| {
            let s = self.shape();
            (1..=s.n as u8)
                .filter(|&d| (0..len).all(|j| !s.peers(i, j) || self.cells[j] != d))
                .count()
        };
        let at = self
            .cell
            .filter(|&i| needs(i))
            .or_else(|| (0..len).find(|&i| self.cells[i] != 0 && needs(i)))
            .or_else(|| (0..len).filter(|&i| needs(i)).min_by_key(|&i| choices(i)));
        let Some(i) = at else {
            return Reply::Same;
        };
        let noting = std::mem::replace(&mut self.noting, false);
        self.cells[i] = 0;
        self.place(i, self.solution[i]);
        self.noting = noting;
        self.given[i] = true;
        (self.cell, self.hinted) = (None, Some(i));
        Reply::All
    }

    fn draw_cell(&self, f: &mut Fonts, c: &mut Canvas, i: usize, r: Rect) {
        let s = self.shape();
        let v = self.cells[i];
        let clash = self.clash(i);
        if clash {
            block(c, r.grow(-8), INK);
        } else if self.given[i] {
            block(c, r.grow(-8), MARK);
        }
        let ink = if clash { PAPER } else { INK };
        if v > 0 {
            let face = if self.given[i] {
                Face::SerifBold
            } else {
                Face::Sans
            };
            let px = r.h as f32 * 0.66;
            centred(f, c, r, face, px, &v.to_string(), ink);
        } else {
            let cols = if s.n == 4 { 2 } else { 3 };
            let rows = s.n.div_ceil(cols);
            let (w, h) = ((r.w - 32) / cols as i32, (r.h - 32) / rows as i32);
            for d in 0..s.n {
                if self.notes[i] >> d & 1 == 0 {
                    continue;
                }
                let (col, row) = ((d % cols) as i32, (d / cols) as i32);
                let at = Rect::new(r.x + 16 + col * w, r.y + 16 + row * h, w, h);
                let px = (h.min(w) as f32 * 1.2).min(60.0);
                centred(f, c, at, Face::Sans, px, &(d + 1).to_string(), INK);
            }
        }
        if self.cell == Some(i) || self.hinted == Some(i) {
            outline(c, r.grow(-3), 12, INK);
            if clash {
                outline(c, r.grow(-15), 5, PAPER);
            }
        }
    }
}

impl Game for Sudoku {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let s = self.shape();
        let g = self.grid();
        for i in 0..self.cells.len() {
            self.draw_cell(f, c, i, g.cell(i % s.n, i / s.n));
        }
        g.lines(c, 3, 10);
        let r = g.rect();
        for col in (s.bw..s.n).step_by(s.bw) {
            block(
                c,
                Rect::new(r.x + col as i32 * g.cell - 5, r.y, 10, r.h),
                INK,
            );
        }
        for row in (s.bh..s.n).step_by(s.bh) {
            block(
                c,
                Rect::new(r.x, r.y + row as i32 * g.cell - 5, r.w, 10),
                INK,
            );
        }
        // Digits that are all in place are struck out.
        let done: Vec<u8> = (1..=s.n as u8)
            .filter(|&d| {
                let at = (0..self.cells.len()).filter(|&i| self.cells[i] == d);
                at.clone().count() == s.n && at.into_iter().all(|i| !self.clash(i))
            })
            .collect();
        let chosen = self.held.map(|d| match d {
            0 => Key::Erase,
            d => Key::Digit(d),
        });
        self.pad().draw(f, c, chosen, &done);
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Down(x, y) => {
                self.down = Some((x, y));
                Reply::Same
            }
            Input::Tap(x, y) => {
                self.down = None;
                self.tap(x, y)
            }
            Input::Up(x, y) => self.lift(x, y),
            Input::Move(..) => Reply::Same,
            Input::Cancel => {
                self.down = None;
                Reply::Same
            }
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match n {
            0 => {
                self.noting = !self.noting;
                Reply::All
            }
            1 => self.hint(),
            _ => Reply::Same,
        }
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![
            GameButton::new("Notes").on(self.noting),
            GameButton::new("Hint").enabled(!self.solved()),
        ]
    }

    fn status(&self) -> String {
        if self.solved() {
            return "All done!".into();
        }
        if (0..self.cells.len()).any(|i| self.clash(i)) {
            return "A number is there twice: look at the black squares.".into();
        }
        if self.hinted.is_some() {
            return "Here is one. Look at the thick square.".into();
        }
        match (self.held, self.cell, self.noting) {
            (Some(0), _, _) => "Rubbing out: tap squares.".into(),
            (Some(d), _, false) => format!("Putting {d}: tap squares."),
            (Some(d), _, true) => format!("Small {d}: tap squares."),
            (None, Some(_), false) => "Now tap a number.".into(),
            (None, Some(_), true) => "Tap numbers to note them.".into(),
            (None, None, false) => "Tap a square, then a number.".into(),
            (None, None, true) => "Notes: tap a square, then small numbers.".into(),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.solved()
            .then(|| Outcome::won("Every row, column and box is right."))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            solution: self.solution.clone(),
            given: self.given.clone(),
            cells: self.cells.clone(),
            notes: self.notes.clone(),
            cell: self.cell,
            held: self.held,
            noting: self.noting,
            hinted: self.hinted,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A small grid with a few numbers.
fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    for (col, row, d) in [(0, 0, "5"), (1, 1, "3"), (2, 2, "7"), (2, 0, "1")] {
        let cell = g.cell(col, row);
        centred(f, c, cell, Face::SerifBold, 44.0, d, INK);
    }
    g.lines(c, 3, 8);
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)] // rows and columns by number
mod tests {
    use super::*;

    /// How many ways the grid can be filled, up to two.
    fn answers(s: Shape, g: &mut Vec<u8>) -> usize {
        let fits = |g: &[u8], i: usize, d: u8| (0..g.len()).all(|j| !s.peers(i, j) || g[j] != d);
        let best = (0..g.len())
            .filter(|&i| g[i] == 0)
            .map(|i| {
                let c: Vec<u8> = (1..=s.n as u8).filter(|&d| fits(g, i, d)).collect();
                (c.len(), i, c)
            })
            .min();
        let Some((_, i, choices)) = best else {
            return 1;
        };
        let mut found = 0;
        for d in choices {
            g[i] = d;
            found += answers(s, g);
            g[i] = 0;
            if found > 1 {
                break;
            }
        }
        found
    }

    fn at(g: &Sudoku, i: usize) -> Input {
        let n = g.shape().n;
        let (x, y) = g.grid().cell(i % n, i / n).centre();
        Input::Tap(x, y)
    }

    fn key(g: &Sudoku, d: u8) -> Input {
        let p = g.pad();
        let i = if d == 0 { g.shape().n } else { d as usize - 1 };
        let (x, y) = p.key_rect(i).centre();
        Input::Tap(x, y)
    }

    fn empty(g: &Sudoku) -> usize {
        (0..g.cells.len()).find(|&i| g.cells[i] == 0).unwrap()
    }

    #[test]
    fn every_puzzle_has_one_answer_and_needs_no_guess() {
        for level in 0..3 {
            let s = Shape::of(level);
            let mut grids = std::collections::BTreeSet::new();
            for seed in 0..150 {
                let g = Sudoku::new(level, seed);
                assert_eq!(answers(s, &mut g.cells.clone()), 1, "{level} {seed}");
                let mut t = g.cells.clone();
                assert!(finish(s, &mut t));
                assert_eq!(t, g.solution);
                let givens = g.given.iter().filter(|&&v| v).count();
                assert!(givens >= GIVENS[level] && givens <= GIVENS[level] + 6);
                for i in 0..g.cells.len() {
                    assert!((0..g.cells.len())
                        .all(|j| !s.peers(i, j) || g.solution[i] != g.solution[j]));
                }
                grids.insert(g.solution.clone());
                assert!(g.grid().cell >= 90);
            }
            assert!(grids.len() > 50, "{level}: {}", grids.len());
        }
    }

    #[test]
    fn a_game_is_won_cell_first_or_digit_first() {
        for level in 0..3 {
            let mut g = Sudoku::new(level, 5);
            let free: Vec<usize> = (0..g.cells.len()).filter(|&i| !g.given[i]).collect();
            for (k, &i) in free.iter().enumerate() {
                let d = g.solution[i];
                assert!(g.outcome().is_none());
                if k % 2 == 0 {
                    g.input(at(&g, i));
                    g.input(key(&g, d));
                    g.input(at(&g, i));
                } else {
                    g.input(key(&g, d));
                    g.input(at(&g, i));
                    g.input(key(&g, d));
                }
                assert_eq!((g.cell, g.held), (None, None));
                assert!(Sudoku::load(g.save()).is_some());
            }
            assert_eq!(g.outcome().unwrap().heading(), "You won!");
        }
    }

    #[test]
    fn a_clash_shows_at_once_and_notes_rub_out() {
        let mut g = Sudoku::new(2, 3);
        let i = empty(&g);
        let s = g.shape();
        let d = (0..81)
            .find(|&j| s.peers(i, j) && g.cells[j] > 0)
            .map(|j| g.cells[j])
            .unwrap();
        g.input(at(&g, i));
        g.input(key(&g, d));
        assert!(g.clash(i) && g.status().contains("twice"));
        g.input(key(&g, 0));
        assert!(!g.clash(i) && g.cells[i] == 0);
        g.act(0);
        g.input(key(&g, d));
        g.input(key(&g, d % 9 + 1));
        assert_eq!(g.notes[i].count_ones(), 2);
        g.input(key(&g, d % 9 + 1));
        assert_eq!(g.notes[i], 1 << (d - 1));
        g.act(0);
        g.input(key(&g, g.solution[i]));
        assert_eq!((g.cells[i], g.notes[i]), (g.solution[i], 0));
        // A given stays.
        let given = g.given.iter().position(|&v| v).unwrap();
        g.input(at(&g, i));
        g.input(key(&g, 0));
        assert_eq!(g.input(at(&g, given)), Reply::Same);
    }

    #[test]
    fn hints_finish_a_puzzle_and_mend_a_wrong_number_first() {
        for level in 0..3 {
            let mut g = Sudoku::new(level, 9);
            let i = empty(&g);
            g.cells[i] = g.solution[i] % g.shape().n as u8 + 1;
            assert_eq!(g.act(1), Reply::All);
            assert_eq!((g.cells[i], g.hinted), (g.solution[i], Some(i)));
            for _ in 0..81 {
                g.act(1);
            }
            assert!(g.outcome().is_some());
            assert_eq!(g.act(1), Reply::Same);
        }
    }

    #[test]
    fn a_dragged_number_lands_like_a_tapped_one() {
        let mut a = Sudoku::new(1, 2);
        let mut b = a.clone();
        let i = empty(&a);
        let d = a.solution[i];
        a.input(at(&a, i));
        a.input(key(&a, d));
        a.input(at(&a, i));
        let (Input::Tap(kx, ky), Input::Tap(cx, cy)) = (key(&b, d), at(&b, i)) else {
            unreachable!()
        };
        assert_eq!(b.input(Input::Down(kx, ky)), Reply::Same);
        assert_eq!(b.input(Input::Move(cx, cy)), Reply::Same);
        assert_eq!(b.input(Input::Up(cx, cy)), Reply::All);
        assert_eq!(a.save(), b.save());
        // A finger that slid a little inside a square is a tap.
        let mut c = a.clone();
        let j = empty(&c);
        let Input::Tap(x, y) = at(&c, j) else {
            unreachable!()
        };
        c.input(Input::Down(x, y));
        c.input(Input::Up(x + 30, y));
        assert_eq!(c.cell, Some(j));
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Sudoku::new(1, 1).save();
        assert!(Sudoku::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("level", serde_json::json!(2)),
            ("cells", serde_json::json!([1])),
            ("cells", serde_json::json!(vec![9; 36])),
            ("solution", serde_json::json!(vec![1; 36])),
            ("solution", serde_json::json!(vec![0; 36])),
            ("notes", serde_json::json!(vec![64; 36])),
            ("cell", serde_json::json!(36)),
            ("held", serde_json::json!(7)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Sudoku::load(v).is_none(), "{key}");
        }
        assert!(Sudoku::load(Value::Null).is_none());
    }
}

//! Picture sudoku: four or six pictures, each once in every row, column and
//! box. For a child who does not read yet; PaperGames' animal sudoku (MIT,
//! see `THIRD_PARTY.md`) had the idea.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{line, Grid};
use super::pics::{self, Look, COUNT};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::{dashed, outline};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "picsudoku",
    name: "Picture sudoku",
    rule: "Each picture once in every row and box.",
    how_to: "Every row, every column and every box with thick lines holds each picture once. \
             Tap a picture below, then tap the square where it goes, or drag it there. \
             Tap a square with that picture again to empty it. \
             Two that are struck out are in each other's way.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Pictures::new(level, seed)),
    load: |v| Pictures::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Pictures, the width of a box, and squares left empty.
const LEVEL: [(usize, usize, usize); 3] = [(4, 2, 6), (4, 2, 10), (6, 3, 20)];

/// The squares that must not hold the same as `i`.
fn sees(n: usize, wide: usize, a: usize, b: usize) -> bool {
    let (ax, ay, bx, by) = (a % n, a / n, b % n, b / n);
    let high = n / wide;
    a != b && (ax == bx || ay == by || (ax / wide == bx / wide && ay / high == by / high))
}

/// The pictures that can go to `i`, one bit each.
fn can(n: usize, wide: usize, c: &[u8], i: usize) -> u32 {
    let mut m = (2u32 << n) - 2;
    for k in (0..n * n).filter(|&k| sees(n, wide, i, k)) {
        m &= !(1 << c[k]);
    }
    m
}

/// Fills in what is sure, square by square; true when that fills all.
fn sure(n: usize, wide: usize, c: &mut [u8]) -> bool {
    loop {
        let mut more = false;
        for i in 0..n * n {
            let m = can(n, wide, c, i);
            if c[i] == 0 && m.count_ones() == 1 {
                c[i] = m.trailing_zeros() as u8;
                more = true;
            }
        }
        if !more {
            return !c.contains(&0);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    /// Which pictures play.
    pics: Vec<u8>,
    right: Vec<u8>,
    given: Vec<bool>,
    cells: Vec<u8>,
    chosen: u8,
    hints: u32,
    drag: Option<(u8, i32, i32)>,
}

pub struct Pictures {
    level: usize,
    pics: Vec<u8>,
    /// 1 to the number of pictures; 0 is an empty square.
    right: Vec<u8>,
    given: Vec<bool>,
    cells: Vec<u8>,
    chosen: u8,
    hints: u32,
    /// A picture under the finger.
    drag: Option<(u8, i32, i32)>,
}

const FIELD: Rect = Rect::new(BOARD.x + 80, BOARD.y + 6, 1080, 1080);

impl Pictures {
    pub fn new(level: usize, seed: u64) -> Pictures {
        let level = level.min(2);
        let (n, wide, empty) = LEVEL[level];
        let mut rng = Rng::new(seed);
        let mut all: Vec<u8> = (0..COUNT as u8).collect();
        rng.shuffle(&mut all);
        all.truncate(n);
        // A full field, with rows, columns and pictures mixed.
        let high = n / wide;
        let mix = |rng: &mut Rng, size: usize| {
            let mut bands: Vec<usize> = (0..n / size).collect();
            rng.shuffle(&mut bands);
            let mut out = Vec::new();
            for b in bands {
                let mut l: Vec<usize> = (0..size).map(|k| b * size + k).collect();
                rng.shuffle(&mut l);
                out.extend(l);
            }
            out
        };
        let (rows, cols) = (mix(&mut rng, high), mix(&mut rng, wide));
        let mut names: Vec<u8> = (1..=n as u8).collect();
        rng.shuffle(&mut names);
        let right: Vec<u8> = (0..n * n)
            .map(|i| {
                let (r, c) = (rows[i / n], cols[i % n]);
                names[(r % high * wide + r / high + c) % n]
            })
            .collect();
        // Squares are emptied while each step stays sure.
        let mut order: Vec<usize> = (0..n * n).collect();
        rng.shuffle(&mut order);
        let mut cells = right.clone();
        let mut left = empty;
        for i in order {
            if left == 0 {
                break;
            }
            let mut c = cells.clone();
            c[i] = 0;
            if sure(n, wide, &mut c) {
                cells[i] = 0;
                left -= 1;
            }
        }
        Pictures {
            level,
            pics: all,
            right,
            given: cells.iter().map(|c| *c != 0).collect(),
            cells,
            chosen: 1,
            hints: 0,
            drag: None,
        }
    }

    pub fn load(v: Value) -> Option<Pictures> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let &(n, wide, _) = LEVEL.get(s.level)?;
        let all = n * n;
        let fits =
            |l: &[u8], least: u8| l.len() == all && l.iter().all(|v| (least..=n as u8).contains(v));
        let mut p = s.pics.clone();
        p.sort_unstable();
        p.dedup();
        if p.len() != n
            || s.pics.len() != n
            || s.pics.iter().any(|p| usize::from(*p) >= COUNT)
            || !fits(&s.right, 1)
            || !fits(&s.cells, 0)
            || s.given.len() != all
            || !(1..=n as u8).contains(&s.chosen)
            || s.drag.is_some_and(|d| !(1..=n as u8).contains(&d.0))
            || (0..all).any(|i| s.given[i] && s.cells[i] != s.right[i])
            || (0..all).any(|i| (0..i).any(|k| sees(n, wide, i, k) && s.right[i] == s.right[k]))
        {
            return None;
        }
        let g = Pictures {
            level: s.level,
            pics: s.pics,
            right: s.right,
            given: s.given,
            cells: s.cells,
            chosen: s.chosen,
            hints: s.hints,
            drag: s.drag,
        };
        Some(g)
    }

    fn n(&self) -> usize {
        LEVEL[self.level].0
    }
    fn grid(&self) -> Grid {
        Grid::fit(FIELD, self.n(), self.n())
    }
    fn wrong(&self, i: usize) -> bool {
        let (n, wide, _) = LEVEL[self.level];
        let v = self.cells[i];
        v != 0 && (0..n * n).any(|k| self.cells[k] == v && sees(n, wide, i, k))
    }
    fn over(&self) -> bool {
        (0..self.cells.len()).all(|i| self.cells[i] != 0 && !self.wrong(i))
    }
    /// The picture to take, below.
    fn choice(&self, k: usize) -> Rect {
        let n = self.n() as i32;
        let w = 1240 / n.max(6);
        let x = 702 - n * w / 2 + k as i32 * w;
        Rect::new(x + 5, BOARD.y + 1140, w - 10, w - 10)
    }
    fn picture(&self, c: &mut Canvas, v: u8, r: Rect) {
        let n = self.pics[usize::from(v) - 1];
        pics::draw(c, n.into(), r, Look::default());
    }
}

impl Game for Pictures {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        let (n, wide, _) = LEVEL[self.level];
        let high = n / wide;
        let g = self.grid();
        g.lines(c, 3, 10);
        let all = g.rect();
        for k in 1..n as i32 {
            if (k as usize).is_multiple_of(wide) {
                block(c, Rect::new(all.x + k * g.cell - 5, all.y, 11, all.h), INK);
            }
            if (k as usize).is_multiple_of(high) {
                block(c, Rect::new(all.x, all.y + k * g.cell - 5, all.w, 11), INK);
            }
        }
        for (i, &v) in self.cells.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let r = g.cell(i % n, i / n);
            self.picture(c, v, r.grow(-g.cell / 8));
            if !self.given[i] {
                // One's own can be changed: a dashed frame.
                dashed(c, r.grow(-14), 4.0, 12.0, 12.0, INK);
            }
            if self.wrong(i) {
                let d = g.cell * 3 / 10;
                let (x, y) = r.centre();
                line(c, (x - d, y + d), (x + d, y - d), 26, PAPER);
                line(c, (x - d, y + d), (x + d, y - d), 12, INK);
            }
        }
        if self.over() {
            return;
        }
        for k in 0..n {
            let r = self.choice(k);
            let on = usize::from(self.chosen) == k + 1;
            outline(c, r, if on { 14 } else { 4 }, INK);
            self.picture(c, k as u8 + 1, r.grow(-26));
        }
        if let Some((v, x, y)) = self.drag {
            let d = g.cell * 3 / 8;
            let edge = |v: i32, a: i32, b: i32| v.clamp(a + d, b - d);
            let x = edge(x, BOARD.x, BOARD.right());
            let y = edge(y, BOARD.y, BOARD.bottom());
            self.picture(c, v, Rect::new(x - d, y - d, 2 * d, 2 * d));
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        let n = self.n();
        let choice = |g: &Self, x, y| (0..n).find(|&k| g.choice(k).contains(x, y));
        let square = |g: &Self, x, y| {
            let hit = g.grid().hit(x, y).map(|(a, b)| b * n + a);
            hit.filter(|&i| !g.given[i])
        };
        match i {
            Input::Down(x, y) => {
                self.drag = None;
                let Some(k) = choice(self, x, y) else {
                    return Reply::Same;
                };
                let v = k as u8 + 1;
                self.drag = Some((v, x, y));
                self.chosen = v;
                Reply::All
            }
            Input::Move(x, y) => match &mut self.drag {
                Some(d) if (d.1, d.2) != (x, y) => {
                    (d.1, d.2) = (x, y);
                    Reply::All
                }
                _ => Reply::Same,
            },
            Input::Up(x, y) => {
                let Some((v, _, _)) = self.drag.take() else {
                    return Reply::Same;
                };
                if let Some(i) = square(self, x, y) {
                    self.cells[i] = v;
                }
                Reply::All
            }
            Input::Tap(x, y) => {
                if self.drag.take().is_some() {
                    return Reply::All;
                }
                let Some(i) = square(self, x, y) else {
                    return Reply::Same;
                };
                self.cells[i] = if self.cells[i] == self.chosen {
                    0
                } else {
                    self.chosen
                };
                Reply::All
            }
            Input::Cancel => match self.drag.take() {
                Some(_) => Reply::All,
                None => Reply::Same,
            },
        }
    }

    fn act(&mut self, k: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        self.drag = None;
        let all = self.cells.len();
        let empty = |g: &Self| (0..all).find(|&i| !g.given[i] && g.cells[i] != 0);
        match k {
            0 => {
                if empty(self).is_none() {
                    return Reply::Same;
                }
                for i in 0..all {
                    if !self.given[i] {
                        self.cells[i] = 0;
                    }
                }
            }
            1 => {
                // A wrong one first, then the next that is sure.
                let (n, wide, _) = LEVEL[self.level];
                let bad = (0..all).find(|&i| self.cells[i] != 0 && self.cells[i] != self.right[i]);
                let sure = (0..all)
                    .filter(|&i| self.cells[i] == 0)
                    .min_by_key(|&i| can(n, wide, &self.cells, i).count_ones());
                let Some(i) = bad.or(sure) else {
                    return Reply::Same;
                };
                self.cells[i] = self.right[i];
                self.hints += 1;
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let on = !self.over();
        let any = (0..self.cells.len()).any(|i| !self.given[i] && self.cells[i] != 0);
        vec![
            GameButton::new("Start again").enabled(on && any),
            GameButton::new("Hint").enabled(on),
        ]
    }

    fn status(&self) -> String {
        if self.over() {
            return "Every picture is in its place!".into();
        }
        if (0..self.cells.len()).any(|i| self.wrong(i)) {
            return "Two of the same are in each other’s way.".into();
        }
        match self.cells.iter().filter(|c| **c == 0).count() {
            1 => "One square is empty.".into(),
            n => format!("{n} squares are empty."),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over().then(|| {
            Outcome::won(if self.hints == 0 {
                "Every picture is where it belongs."
            } else {
                "Every picture is there. Hints helped a little."
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            pics: self.pics.clone(),
            right: self.right.clone(),
            given: self.given.clone(),
            cells: self.cells.clone(),
            chosen: self.chosen,
            hints: self.hints,
            drag: self.drag,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let h = r.w / 2;
    outline(c, Rect::new(r.x, r.y, 2 * h, 2 * h), 6, INK);
    block(c, Rect::new(r.x + h - 3, r.y, 6, 2 * h), INK);
    block(c, Rect::new(r.x, r.y + h - 3, 2 * h, 6), INK);
    for (k, s) in ["fish", "star", "apple", "cat"].into_iter().enumerate() {
        let q = Rect::new(r.x + k as i32 % 2 * h, r.y + k as i32 / 2 * h, h, h);
        if let Some(n) = pics::find(s) {
            pics::draw(c, n, q.grow(-r.w / 14), Look::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_is_right_and_can_be_filled_step_by_step() {
        for level in [0, 1, 2] {
            let (n, wide, empty) = LEVEL[level];
            for seed in 0..80 {
                let g = Pictures::new(level, seed);
                for i in 0..n * n {
                    for k in 0..i {
                        assert!(!sees(n, wide, i, k) || g.right[i] != g.right[k]);
                    }
                }
                let gaps = g.cells.iter().filter(|c| **c == 0).count();
                assert!(gaps + 2 >= empty && gaps <= empty, "{level} {seed}: {gaps}");
                let mut c = g.cells.clone();
                assert!(sure(n, wide, &mut c));
                assert_eq!(c, g.right);
            }
        }
    }

    #[test]
    fn a_game_is_won_by_tapping_and_by_dragging() {
        for (level, drag) in [(0, true), (1, false), (2, true)] {
            let mut g = Pictures::new(level, 4);
            let n = g.n();
            for i in 0..n * n {
                if g.cells[i] != 0 {
                    continue;
                }
                assert!(g.outcome().is_none() && Pictures::load(g.save()).is_some());
                let (x, y) = g.choice(usize::from(g.right[i]) - 1).centre();
                let (sx, sy) = g.grid().cell(i % n, i / n).centre();
                g.input(Input::Down(x, y));
                if drag {
                    g.input(Input::Move((x + sx) / 2, (y + sy) / 2));
                    g.input(Input::Up(sx, sy));
                } else {
                    g.input(Input::Tap(x, y));
                    g.input(Input::Down(sx, sy));
                    g.input(Input::Tap(sx, sy));
                }
            }
            assert!(g.outcome().is_some());
        }
    }

    #[test]
    fn two_of_the_same_are_struck_out_and_hints_mend_it() {
        let mut g = Pictures::new(1, 2);
        let i = g.cells.iter().position(|c| *c == 0).unwrap();
        g.cells[i] = g.right[i] % 4 + 1;
        assert!(g.act(1) == Reply::All && g.cells[i] == g.right[i]);
        let mut n = 0;
        while g.outcome().is_none() {
            g.act(1);
            n += 1;
            assert!(n < 20);
        }
        let given = g.given.iter().position(|v| *v).unwrap();
        let mut g = Pictures::new(1, 2);
        let (x, y) = g.grid().cell(given % 4, given / 4).centre();
        assert_eq!(g.input(Input::Tap(x, y)), Reply::Same, "a given one stays");
    }
}

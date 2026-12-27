//! Pipes: turn the pieces until the water comes to every flower. The pipes
//! are a tree that grows from the pump, so there is always an answer.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::Grid;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "pipes",
    name: "Pipes",
    rule: "Bring the water to every flower.",
    how_to: "Tap a piece to turn it. \
             The water runs from the pump, the drop in a ring, through pipes that meet: they turn black. \
             A flower with water opens. \
             Bring water to every piece to win.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Pipes::new(level, seed)),
    load: |v| Pipes::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SIZE: [usize; 3] = [4, 6, 8];

/// The ways of a piece: up 1, right 2, down 4, left 8.
fn turned(p: u8) -> u8 {
    (p << 1 | p >> 3) & 15
}

fn next(n: usize, i: usize, way: usize) -> Option<usize> {
    let (x, y) = (i % n, i / n);
    match way {
        0 => (y > 0).then(|| i - n),
        1 => (x + 1 < n).then(|| i + 1),
        2 => (y + 1 < n).then(|| i + n),
        _ => (x > 0).then(|| i - 1),
    }
}

/// The pieces the water reaches.
fn wet(n: usize, pieces: &[u8], pump: usize) -> Vec<bool> {
    let mut wet = vec![false; pieces.len()];
    let mut todo = vec![pump];
    wet[pump] = true;
    while let Some(i) = todo.pop() {
        for way in 0..4 {
            if pieces[i] & 1 << way == 0 {
                continue;
            }
            if let Some(k) = next(n, i, way) {
                if pieces[k] & 1 << ((way + 2) % 4) != 0 && !wet[k] {
                    wet[k] = true;
                    todo.push(k);
                }
            }
        }
    }
    wet
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    pump: usize,
    right: Vec<u8>,
    now: Vec<u8>,
    fixed: Vec<bool>,
    turns: u32,
    rng: u64,
}

pub struct Pipes {
    level: usize,
    pump: usize,
    /// The pieces as they were laid, and as they lie.
    right: Vec<u8>,
    now: Vec<u8>,
    /// Put right by a hint: does not turn any more.
    fixed: Vec<bool>,
    turns: u32,
    rng: Rng,
}

impl Pipes {
    pub fn new(level: usize, seed: u64) -> Pipes {
        let level = level.min(2);
        let n = SIZE[level];
        let mut rng = Rng::new(seed);
        let pump = (n / 2) * n + n / 2;
        let mut right = vec![0u8; n * n];
        // The tree grows from pieces with less than three ways, so that
        // there is no cross: a cross looks the same however it is turned.
        let mut edge = vec![pump];
        while !edge.is_empty() {
            let k = rng.below(edge.len());
            // Mostly on from the newest piece: long pipes.
            let k = if rng.chance(3, 5) { edge.len() - 1 } else { k };
            let i = edge[k];
            let ways: Vec<usize> = (0..4)
                .filter(|&w| next(n, i, w).is_some_and(|j| right[j] == 0 && j != pump))
                .collect();
            if ways.is_empty() || (right[i].count_ones() >= 3 && !tight(n, &right, i, pump)) {
                edge.swap_remove(k);
                continue;
            }
            let w = ways[rng.below(ways.len())];
            if let Some(j) = next(n, i, w) {
                right[i] |= 1 << w;
                right[j] |= 1 << ((w + 2) % 4);
                edge.push(j);
            }
        }
        let mut now = right.clone();
        for p in &mut now {
            for _ in 0..rng.below(4) {
                *p = turned(*p);
            }
        }
        let mut g = Pipes {
            level,
            pump,
            right,
            now,
            fixed: vec![false; n * n],
            turns: 0,
            rng,
        };
        // Never solved at the start.
        while g.over() {
            let i = g.rng.below(n * n);
            g.now[i] = turned(g.now[i]);
        }
        g
    }

    pub fn load(v: Value) -> Option<Pipes> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n = *SIZE.get(s.level)?;
        let all = n * n;
        if [s.right.len(), s.now.len(), s.fixed.len()] != [all; 3] || s.pump >= all {
            return None;
        }
        let same = |a: u8, b: u8| {
            (0..4)
                .scan(a, |p, _| {
                    *p = turned(*p);
                    Some(*p)
                })
                .any(|p| p == b)
        };
        let odd = s.right.iter().any(|p| *p == 0 || *p > 15)
            || !wet(n, &s.right, s.pump).iter().all(|w| *w)
            || s.right.iter().zip(&s.now).any(|(a, b)| !same(*a, *b))
            || (0..all).any(|i| s.fixed[i] && s.now[i] != s.right[i])
            || wet(n, &s.now, s.pump).iter().all(|w| *w);
        (!odd).then_some(Pipes {
            level: s.level,
            pump: s.pump,
            right: s.right,
            now: s.now,
            fixed: s.fixed,
            turns: s.turns,
            rng: Rng::new(s.rng),
        })
    }

    fn n(&self) -> usize {
        SIZE[self.level]
    }
    fn wet(&self) -> Vec<bool> {
        wet(self.n(), &self.now, self.pump)
    }
    fn over(&self) -> bool {
        self.wet().iter().all(|w| *w)
    }
    fn grid(&self) -> Grid {
        Grid::fit(
            Rect::new(BOARD.x, BOARD.y + 60, BOARD.w, BOARD.w),
            self.n(),
            self.n(),
        )
    }
}

/// Only a fourth way from `i` reaches some piece that is still free.
fn tight(n: usize, right: &[u8], i: usize, pump: usize) -> bool {
    (0..4).filter_map(|w| next(n, i, w)).any(|j| {
        right[j] == 0
            && j != pump
            && (0..4)
                .filter_map(|w| next(n, j, w))
                .all(|k| k == i || (right[k] != 0 && right[k].count_ones() >= 3))
    })
}

fn flower(c: &mut Canvas, x: f32, y: f32, r: f32, open: bool) {
    let petals = |d: f32, size: f32| {
        (0..6).map(move |k| {
            let t = k as f32 * std::f32::consts::TAU / 6.0;
            Path::circle(x + d * t.sin(), y - d * t.cos(), size)
        })
    };
    if open {
        for p in petals(r * 0.62, r * 0.38) {
            fill(c, &p, INK);
        }
        fill(c, &Path::circle(x, y, r * 0.36), PAPER);
        fill(c, &Path::circle(x, y, r * 0.2), INK);
    } else {
        // A bud.
        fill(c, &Path::circle(x, y, r * 0.56), PAPER);
        stroke(
            c,
            &Path::circle(x, y, r * 0.5),
            Stroke::round(r * 0.13),
            INK,
        );
        fill(c, &Path::circle(x, y, r * 0.14), INK);
    }
}

fn piece(c: &mut Canvas, r: Rect, p: u8, wet: bool, pump: bool) {
    let (cx, cy) = r.centre();
    let (x, y, s) = (cx as f32, cy as f32, r.w as f32);
    let end = |w: usize| {
        let d = s / 2.0 - 1.0;
        [(x, y - d), (x + d, y), (x, y + d), (x - d, y)][w]
    };
    let ways = || (0..4).filter(|w| p & 1 << w != 0);
    let wide = s * 0.25;
    // An empty pipe has two walls, a full one is black.
    for (w, ink) in [(wide, INK), (wide - (s * 0.075).max(10.0), PAPER)] {
        if ink == PAPER && wet {
            continue;
        }
        for k in ways() {
            stroke(c, &Path::line((x, y), end(k)), Stroke::sharp(w), ink);
        }
        fill(c, &Path::circle(x, y, w / 2.0), ink);
    }
    if pump {
        let ring = s * 0.31;
        fill(c, &Path::circle(x, y, ring), INK);
        fill(c, &Path::circle(x, y, ring * 0.8), PAPER);
        let d = ring * 0.55;
        fill(c, &Path::circle(x, y + d * 0.3, d * 0.62), INK);
        let tip = [
            (x, y - d),
            (x + d * 0.56, y + d * 0.1),
            (x - d * 0.56, y + d * 0.1),
        ];
        fill(c, &Path::poly(&tip, true), INK);
    } else if p.count_ones() == 1 {
        flower(c, x, y, s * 0.36, wet);
    }
}

impl Game for Pipes {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        let g = self.grid();
        g.lines(c, 2, 2);
        let wet = self.wet();
        for (i, &p) in self.now.iter().enumerate() {
            let r = g.cell(i % g.cols, i / g.cols);
            piece(c, r, p, wet[i], i == self.pump);
            if self.fixed[i] {
                // A nail in each corner.
                for (x, y) in [
                    (r.x + 10, r.y + 10),
                    (r.right() - 20, r.y + 10),
                    (r.x + 10, r.bottom() - 20),
                    (r.right() - 20, r.bottom() - 20),
                ] {
                    block(c, Rect::new(x, y, 11, 11), INK);
                }
            }
        }
        outline(c, g.rect(), 8, INK);
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        let Some((col, row)) = self.grid().hit(x, y) else {
            return Reply::Same;
        };
        let i = row * self.n() + col;
        let to = turned(self.now[i]);
        if self.fixed[i] || to == self.now[i] {
            return Reply::Same;
        }
        self.now[i] = to;
        self.turns += 1;
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.over() {
            return Reply::Same;
        }
        // The nearest piece to the pump that lies wrong.
        let size = self.n();
        let mut todo = vec![self.pump];
        let mut seen = vec![false; self.now.len()];
        seen[self.pump] = true;
        let mut at = 0;
        while at < todo.len() {
            let i = todo[at];
            if self.now[i] != self.right[i] {
                self.now[i] = self.right[i];
                self.fixed[i] = true;
                return Reply::All;
            }
            for w in (0..4).filter(|w| self.right[i] & 1 << w != 0) {
                if let Some(k) = next(size, i, w).filter(|&k| !seen[k]) {
                    seen[k] = true;
                    todo.push(k);
                }
            }
            at += 1;
        }
        Reply::Same
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Hint").enabled(!self.over())]
    }

    fn status(&self) -> String {
        if self.over() {
            return "Every flower is open!".into();
        }
        let wet = self.wet();
        let flowers =
            || (0..self.now.len()).filter(|&i| i != self.pump && self.now[i].count_ones() == 1);
        let open = flowers().filter(|&i| wet[i]).count();
        format!("{open} of {} flowers have water", flowers().count())
    }

    fn outcome(&self) -> Option<Outcome> {
        let n = self.fixed.iter().filter(|f| **f).count();
        self.over().then(|| {
            Outcome::won(match n {
                0 => "The water runs to every flower!".to_string(),
                1 => "Every flower has water, with one hint.".into(),
                n => format!("Every flower has water, with {n} hints."),
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            pump: self.pump,
            right: self.right.clone(),
            now: self.now.clone(),
            fixed: self.fixed.clone(),
            turns: self.turns,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let h = r.w / 2;
    for (x, y, p, wet) in [
        (0, 0, 6, true),
        (1, 0, 8, true),
        (0, 1, 3, true),
        (1, 1, 8, true),
    ] {
        let q = Rect::new(r.x + x * h, r.y + y * h, h, h);
        piece(c, q, p, wet, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_garden_can_be_watered_and_is_not_at_the_start() {
        for level in 0..3 {
            for seed in 0..60 {
                let mut g = Pipes::new(level, seed);
                assert!(!g.over());
                assert!(g.right.iter().all(|p| *p != 0));
                let n = g.n();
                // A tree: one pipe less than pieces.
                let ways: u32 = g.right.iter().map(|p| p.count_ones()).sum();
                assert_eq!(ways as usize, 2 * (n * n - 1));
                assert!(Pipes::load(g.save()).is_some());
                for i in 0..n * n {
                    let (x, y) = g.grid().cell(i % n, i / n).centre();
                    for _ in 0..4 {
                        if g.now[i] != g.right[i] {
                            g.input(Input::Tap(x, y));
                        }
                    }
                }
                assert!(g.outcome().is_some(), "{level} {seed}");
            }
        }
    }

    #[test]
    fn hints_nail_pieces_down_and_solve_it() {
        let mut g = Pipes::new(1, 2);
        let mut n = 0;
        while g.outcome().is_none() {
            assert_eq!(g.act(0), Reply::All);
            n += 1;
            assert!(n <= 36);
        }
        assert_eq!(g.act(0), Reply::Same);
        let i = g.fixed.iter().position(|f| *f).unwrap();
        let (x, y) = g.grid().cell(i % 6, i / 6).centre();
        assert_eq!(g.input(Input::Tap(x, y)), Reply::Same);
    }
}

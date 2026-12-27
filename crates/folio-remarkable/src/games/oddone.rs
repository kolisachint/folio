//! Odd one out: one picture does not belong. For a child who does not read
//! yet; PaperGames (MIT, see `THIRD_PARTY.md`) has a game like it.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::Grid;
use super::party::star;
use super::pics::{self, Look, COUNT, PICS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Stroke};
use crate::kit::shapes::{dashed, outline};
use crate::kit::{Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "oddone",
    name: "Odd one out",
    rule: "Find the picture that is different.",
    how_to: "One picture does not belong with the others: tap it. \
             On Medium look at what the things are, like animals and one car. \
             On Hard one picture looks the other way. \
             Six finds make a game.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Odd::new(level, seed)),
    load: |v| Odd::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const ROUNDS: usize = 6;
/// Pictures across and down.
const SIZE: [(usize, usize); 3] = [(2, 2), (3, 2), (4, 4)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Tile {
    pic: u8,
    dark: bool,
    mirror: bool,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    tiles: Vec<Tile>,
    odd: usize,
    /// Of each find: at the first tap?
    first: Vec<bool>,
    /// The tiles tapped in this round that were not it.
    tried: Vec<u8>,
    rng: u64,
}

pub struct Odd {
    level: usize,
    tiles: Vec<Tile>,
    odd: usize,
    first: Vec<bool>,
    tried: Vec<u8>,
    rng: Rng,
}

impl Odd {
    pub fn new(level: usize, seed: u64) -> Odd {
        let mut g = Odd {
            level: level.min(2),
            tiles: Vec::new(),
            odd: 0,
            first: Vec::new(),
            tried: Vec::new(),
            rng: Rng::new(seed),
        };
        g.deal();
        g
    }

    pub fn load(v: Value) -> Option<Odd> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let &(w, h) = SIZE.get(s.level)?;
        let odd = s.tiles.len() != w * h
            || s.odd >= s.tiles.len()
            || s.tiles.iter().any(|t| usize::from(t.pic) >= COUNT)
            || s.first.len() >= ROUNDS
            || s.tried.len() >= s.tiles.len()
            || s.tried
                .iter()
                .any(|&t| usize::from(t) >= s.tiles.len() || usize::from(t) == s.odd);
        (!odd).then_some(Odd {
            level: s.level,
            tiles: s.tiles,
            odd: s.odd,
            first: s.first,
            tried: s.tried,
            rng: Rng::new(s.rng),
        })
    }

    fn over(&self) -> bool {
        self.first.len() == ROUNDS
    }

    /// The pictures of the next round.
    fn deal(&mut self) {
        let (w, h) = SIZE[self.level];
        let n = w * h;
        let rng = &mut self.rng;
        let plain = |pic: usize| Tile {
            pic: pic as u8,
            dark: false,
            mirror: false,
        };
        let last = self.tiles.get(self.odd).map(|t| usize::from(t.pic));
        self.odd = rng.below(n);
        self.tried.clear();
        // The odd one is never the odd one of the round before.
        let pick = |rng: &mut Rng, good: &dyn Fn(usize) -> bool| {
            let all: Vec<usize> = (0..COUNT).filter(|&p| Some(p) != last && good(p)).collect();
            all[rng.below(all.len())]
        };
        match self.level {
            0 => {
                let odd = pick(rng, &|_| true);
                let other = pick(rng, &|p| PICS[p].group != PICS[odd].group);
                self.tiles = vec![plain(other); n];
                self.tiles[self.odd] = plain(odd);
            }
            1 => {
                let group = |p: usize| PICS[p].group;
                // A group with enough pictures for all the other tiles.
                let many = |p: usize| (0..COUNT).filter(|&q| group(q) == group(p)).count() >= n - 1;
                let one = pick(rng, &many);
                let odd = pick(rng, &|p| group(p) != group(one));
                let mut same: Vec<usize> = (0..COUNT).filter(|&p| group(p) == group(one)).collect();
                rng.shuffle(&mut same);
                self.tiles = same.into_iter().take(n - 1).map(plain).collect();
                self.tiles.insert(self.odd, plain(odd));
            }
            _ => {
                let p = pick(rng, &|p| PICS[p].turns);
                let base = Tile {
                    pic: p as u8,
                    dark: rng.chance(1, 3),
                    mirror: rng.chance(1, 2),
                };
                self.tiles = vec![base; n];
                self.tiles[self.odd].mirror = !base.mirror;
            }
        }
    }

    fn grid(&self) -> Grid {
        let (w, h) = SIZE[self.level];
        Grid::fit(Rect::new(BOARD.x, BOARD.y + 124, BOARD.w, 1240), w, h)
    }
}

impl Game for Odd {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        for k in 0..ROUNDS {
            let x = 702 + (k as i32 * 2 + 1 - ROUNDS as i32) * 60;
            let p = star(x as f32, (BOARD.y + 60) as f32, 46.0);
            if k < self.first.len() {
                fill(c, &p, INK);
            }
            stroke(c, &p, Stroke::round(5.0), INK);
        }
        let g = self.grid();
        for (i, t) in self.tiles.iter().enumerate() {
            let r = g.cell(i % g.cols, i / g.cols).grow(-14);
            let look = Look {
                dark: t.dark,
                mirror: t.mirror,
            };
            pics::draw(c, t.pic.into(), r.grow(-g.cell / 9), look);
            if self.over() && i == self.odd {
                outline(c, r, 16, INK);
            } else if self.tried.contains(&(i as u8)) {
                dashed(c, r, 5.0, 10.0, 14.0, INK);
            } else {
                outline(c, r, 6, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        let g = self.grid();
        let Some(i) = g.hit(x, y).map(|(a, b)| b * g.cols + a) else {
            return Reply::Same;
        };
        if i == self.odd {
            self.first.push(self.tried.is_empty());
            if !self.over() {
                self.deal();
            }
            return Reply::All;
        }
        if self.tried.contains(&(i as u8)) {
            return Reply::Same;
        }
        self.tried.push(i as u8);
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.over() {
            return Reply::Same;
        }
        // One that is not it gets a dashed frame; one other always stays.
        let left: Vec<u8> = (0..self.tiles.len() as u8)
            .filter(|i| usize::from(*i) != self.odd && !self.tried.contains(i))
            .collect();
        if left.len() < 2 {
            return Reply::Same;
        }
        let i = left[self.rng.below(left.len())];
        self.tried.push(i);
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let left = self.tiles.len() - 1 - self.tried.len();
        vec![GameButton::new("Hint").enabled(!self.over() && left > 1)]
    }

    fn status(&self) -> String {
        let n = self.first.len();
        if self.over() {
            return "You found them all!".into();
        }
        if !self.tried.is_empty() {
            return "That one belongs. Look again.".into();
        }
        match n {
            0 => "Which one is different?".into(),
            _ => "Yes! And which one here?".into(),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        let n = self.first.iter().filter(|f| **f).count();
        self.over().then(|| {
            Outcome::won(if n == ROUNDS {
                "Six of six at the first tap. Sharp eyes!".to_string()
            } else {
                format!("{n} of {ROUNDS} at the first tap.")
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            tiles: self.tiles.clone(),
            odd: self.odd,
            first: self.first.clone(),
            tried: self.tried.clone(),
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let h = r.w / 2;
    for (k, s) in ["apple", "apple", "fish", "apple"].into_iter().enumerate() {
        let q = Rect::new(r.x + k as i32 % 2 * h, r.y + k as i32 / 2 * h, h, h);
        if let Some(n) = pics::find(s) {
            let look = Look {
                dark: k == 2,
                mirror: false,
            };
            pics::draw(c, n, q.grow(-r.w / 20), look);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_and_only_one_is_odd() {
        for level in 0..3 {
            for seed in 0..100 {
                let g = Odd::new(level, seed);
                let odd = g.tiles[g.odd];
                let same = g.tiles.iter().filter(|t| **t == odd).count();
                assert_eq!(same, 1);
                if level == 1 {
                    let group = |t: &Tile| PICS[usize::from(t.pic)].group;
                    let n = g.tiles.iter().filter(|t| group(t) == group(&odd)).count();
                    assert_eq!(n, 1);
                    let mut p: Vec<u8> = g.tiles.iter().map(|t| t.pic).collect();
                    p.sort_unstable();
                    p.dedup();
                    assert_eq!(p.len(), g.tiles.len());
                } else {
                    let other = g.tiles[(g.odd + 1) % g.tiles.len()];
                    let n = g.tiles.iter().filter(|t| **t == other).count();
                    assert_eq!(n, g.tiles.len() - 1);
                }
            }
        }
    }

    #[test]
    fn six_finds_win_and_a_wrong_tap_does_no_harm() {
        for level in 0..3 {
            let mut g = Odd::new(level, 3);
            for n in 0..ROUNDS {
                let grid = g.grid();
                let at = |i: usize| grid.cell(i % grid.cols, i / grid.cols).centre();
                if n == 2 {
                    let i = (g.odd + 1) % g.tiles.len();
                    let (x, y) = at(i);
                    assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
                    assert_eq!(g.input(Input::Tap(x, y)), Reply::Same);
                    assert_eq!(g.act(0), Reply::All);
                }
                assert!(Odd::load(g.save()).is_some());
                let (x, y) = at(g.odd);
                assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
            }
            assert!(g.outcome().unwrap().text.contains("5 of 6"));
        }
    }
}

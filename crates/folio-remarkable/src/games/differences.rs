//! Spot the difference: two pictures full of small things that are not
//! quite the same. Made anew for every game from the drawings in `pics`.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::hoop;
use super::pics::{self, Look, COUNT, PICS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "differences",
    name: "Spot the difference",
    rule: "Two pictures. What is not the same?",
    how_to: "The two pictures look the same, but some things are different. \
             Something may be missing, black, turned round, or another thing. \
             Tap it in one of the pictures. \
             Find them all to win.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Pair::new(level, seed)),
    load: |v| Pair::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Things across and down, and the differences.
const LEVEL: [(usize, usize, usize); 3] = [(4, 2, 3), (5, 3, 5), (6, 3, 7)];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Thing {
    pic: u8,
    dark: bool,
    mirror: bool,
    /// Moved a little, so that it does not look like a table.
    dx: i8,
    dy: i8,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    top: Vec<Option<Thing>>,
    low: Vec<Option<Thing>>,
    found: Vec<u8>,
    misses: u32,
    /// The last tap was on something that is the same.
    same: bool,
}

pub struct Pair {
    level: usize,
    top: Vec<Option<Thing>>,
    low: Vec<Option<Thing>>,
    found: Vec<u8>,
    misses: u32,
    same: bool,
}

/// The two pictures.
const TOP: Rect = Rect::new(BOARD.x, BOARD.y, BOARD.w, 670);
const LOW: Rect = Rect::new(BOARD.x, BOARD.y + 698, BOARD.w, 670);

impl Pair {
    pub fn new(level: usize, seed: u64) -> Pair {
        let level = level.min(2);
        let (w, h, n) = LEVEL[level];
        let mut rng = Rng::new(seed);
        let mut all: Vec<u8> = (0..COUNT as u8).collect();
        rng.shuffle(&mut all);
        let spare = all.split_off(w * h);
        let shift = |rng: &mut Rng| rng.below(25) as i8 - 12;
        let top: Vec<Option<Thing>> = all
            .iter()
            .map(|&pic| {
                Some(Thing {
                    pic,
                    dark: rng.chance(1, 4),
                    mirror: rng.chance(1, 2),
                    dx: shift(&mut rng),
                    dy: shift(&mut rng),
                })
            })
            .collect();
        let mut low = top.clone();
        let mut places: Vec<usize> = (0..w * h).collect();
        rng.shuffle(&mut places);
        for (k, &i) in places.iter().take(n).enumerate() {
            let Some(mut t) = top[i] else {
                continue;
            };
            // Every kind comes once before one comes twice. On Easy nothing
            // is only turned round.
            let turns = level > 0 && PICS[usize::from(t.pic)].turns;
            low[i] = match k % 4 {
                0 => None,
                3 if turns => {
                    t.mirror = !t.mirror;
                    Some(t)
                }
                2 => {
                    t.pic = spare[k % spare.len()];
                    Some(t)
                }
                _ => {
                    t.dark = !t.dark;
                    Some(t)
                }
            };
        }
        // What is missing may be missing in either picture.
        let mut g = Pair {
            level,
            top,
            low,
            found: Vec::new(),
            misses: 0,
            same: false,
        };
        for i in 0..w * h {
            if g.top[i] != g.low[i] && rng.chance(1, 2) {
                std::mem::swap(&mut g.top[i], &mut g.low[i]);
            }
        }
        g
    }

    pub fn load(v: Value) -> Option<Pair> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let &(w, h, n) = LEVEL.get(s.level)?;
        let good = |l: &[Option<Thing>]| {
            l.len() == w * h
                && l.iter()
                    .flatten()
                    .all(|t| usize::from(t.pic) < COUNT && t.dx.abs() <= 12 && t.dy.abs() <= 12)
        };
        if !good(&s.top) || !good(&s.low) {
            return None;
        }
        let g = Pair {
            level: s.level,
            top: s.top,
            low: s.low,
            found: s.found,
            misses: s.misses,
            same: s.same,
        };
        let mut f = g.found.clone();
        f.sort_unstable();
        f.dedup();
        let odd = g.differences().count() != n
            || f.len() != g.found.len()
            || f.len() >= n
            || f.iter()
                .any(|&i| !g.differences().any(|d| d == usize::from(i)));
        (!odd).then_some(g)
    }

    fn differences(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.top.len()).filter(|&i| self.top[i] != self.low[i])
    }
    fn count(&self) -> usize {
        LEVEL[self.level].2
    }
    fn over(&self) -> bool {
        self.found.len() == self.count()
    }
    /// The place of thing `i` in one of the pictures.
    fn place(&self, r: Rect, i: usize) -> Rect {
        let (w, h, _) = LEVEL[self.level];
        let (cw, ch) = (r.w / w as i32, r.h / h as i32);
        Rect::new(r.x + (i % w) as i32 * cw, r.y + (i / w) as i32 * ch, cw, ch)
    }
}

impl Game for Pair {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        for (frame, things) in [(TOP, &self.top), (LOW, &self.low)] {
            outline(c, frame, 8, INK);
            for (i, t) in things.iter().enumerate() {
                let r = self.place(frame, i);
                let (x, y) = r.centre();
                let d = r.w.min(r.h) * 37 / 100;
                if let Some(t) = t {
                    let look = Look {
                        dark: t.dark,
                        mirror: t.mirror,
                    };
                    let (x, y) = (x + i32::from(t.dx), y + i32::from(t.dy));
                    let q = Rect::new(x - d, y - d, 2 * d, 2 * d);
                    pics::draw(c, t.pic.into(), q, look);
                }
                if self.found.contains(&(i as u8)) {
                    hoop(c, x, y, r.w.min(r.h) / 2 - 8, 9, INK);
                }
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
        let hit = [TOP, LOW]
            .into_iter()
            .find_map(|frame| (0..self.top.len()).find(|&i| self.place(frame, i).contains(x, y)));
        let Some(i) = hit else {
            return Reply::Same;
        };
        if self.found.contains(&(i as u8)) {
            return Reply::Same;
        }
        if self.top[i] == self.low[i] {
            self.misses += 1;
            self.same = true;
        } else {
            self.found.push(i as u8);
            self.same = false;
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.over() {
            return Reply::Same;
        }
        let next = self
            .differences()
            .find(|i| !self.found.contains(&(*i as u8)));
        let Some(i) = next else {
            return Reply::Same;
        };
        self.found.push(i as u8);
        self.misses += 1;
        self.same = false;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Show one").enabled(!self.over())]
    }

    fn status(&self) -> String {
        let (n, all) = (self.found.len(), self.count());
        if self.over() {
            return "You found them all!".into();
        }
        if self.same {
            return format!("That is the same in both. {n} of {all} found.");
        }
        format!("{n} of {all} found")
    }

    fn outcome(&self) -> Option<Outcome> {
        let n = self.count();
        self.over().then(|| {
            Outcome::won(if self.misses == 0 {
                format!("All {n} at once. What sharp eyes!")
            } else {
                format!("All {n} differences are found.")
            })
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            top: self.top.clone(),
            low: self.low.clone(),
            found: self.found.clone(),
            misses: self.misses,
            same: self.same,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let h = r.w * 46 / 100;
    for (k, y) in [r.y, r.bottom() - h].into_iter().enumerate() {
        let q = Rect::new(r.x, y, r.w, h);
        outline(c, q, 5, INK);
        for (n, s) in ["tree", "house"].into_iter().enumerate() {
            let look = Look {
                dark: n == 1 && k == 1,
                mirror: false,
            };
            let x = q.x + 6 + n as i32 * (r.w / 2 - 4);
            if let Some(n) = pics::find(s) {
                pics::draw(c, n, Rect::new(x, y + 5, h - 8, h - 10), look);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_as_many_differences_as_promised() {
        for level in 0..3 {
            for seed in 0..100 {
                let g = Pair::new(level, seed);
                assert_eq!(g.differences().count(), g.count(), "{level} {seed}");
                // One that is turned round looks different.
                for i in g.differences() {
                    if let (Some(a), Some(b)) = (g.top[i], g.low[i]) {
                        let only_turned = a.pic == b.pic && a.dark == b.dark;
                        assert!(!only_turned || PICS[usize::from(a.pic)].turns);
                    }
                }
            }
        }
    }

    #[test]
    fn finding_them_in_either_picture_wins() {
        for level in 0..3 {
            let mut g = Pair::new(level, 8);
            let all: Vec<usize> = g.differences().collect();
            let same = (0..g.top.len()).find(|i| !all.contains(i)).unwrap();
            let (x, y) = g.place(TOP, same).centre();
            assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
            assert!(g.status().contains("same in both"));
            for (k, i) in all.into_iter().enumerate() {
                assert!(Pair::load(g.save()).is_some());
                let frame = if k % 2 == 0 { TOP } else { LOW };
                let (x, y) = g.place(frame, i).centre();
                assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
            }
            assert!(g.outcome().is_some());
        }
    }
}

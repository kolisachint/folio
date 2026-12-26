//! Number pyramid: each brick is made of the two below it. Easy has four rows
//! of small sums, Medium five rows that need taking away too, Hard four rows
//! that multiply. Every puzzle is solved one brick at a time: wherever two of
//! a brick and the two below it are known, so is the third.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, line, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, MARK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "pyramid",
    name: "Number pyramid",
    rule: "Each brick is made of the two below it.",
    how_to: "Each brick is the two bricks under it added, or on Hard multiplied. \
             Tap an empty brick, then tap its digits. \
             Sometimes you must work downwards to find a brick. \
             Check shows mistakes and Hint fills one brick.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Pyramid::new(level, seed)),
    load: |v| Pyramid::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Rows, greatest number of the bottom row, and bricks given beyond the
/// fewest, by level.
const ROWS: [usize; 3] = [4, 5, 4];
const BOTTOM: [usize; 3] = [6, 9, 5];
const EXTRA: [usize; 3] = [1, 0, 0];
const MOST: u32 = 999;

fn bricks(rows: usize) -> usize {
    rows * (rows + 1) / 2
}

/// Every brick with the two below it, as (top, left, right).
fn triples(rows: usize) -> impl Iterator<Item = [usize; 3]> {
    (0..rows.saturating_sub(1)).flat_map(|r| {
        (0..=r).map(move |c| {
            let below = bricks(r + 1) + c;
            [bricks(r) + c, below, below + 1]
        })
    })
}

fn join(times: bool, a: u32, b: u32) -> u32 {
    if times {
        a * b
    } else {
        a + b
    }
}

/// The third of a triple from the other two, `from` holding the top one.
fn take(times: bool, top: u32, one: u32) -> Option<u32> {
    if times {
        (one != 0 && top.is_multiple_of(one)).then(|| top / one)
    } else {
        top.checked_sub(one)
    }
}

/// Fills in all that can be worked out, building up before taking away.
/// Returns the number of steps that went downwards.
fn solve(known: &mut [Option<u32>], rows: usize, times: bool) -> usize {
    let mut down = 0;
    loop {
        let up = triples(rows).find_map(|[t, l, r]| match (known[t], known[l], known[r]) {
            (None, Some(a), Some(b)) => Some((t, join(times, a, b))),
            _ => None,
        });
        if let Some((i, v)) = up {
            known[i] = Some(v);
            continue;
        }
        let back = triples(rows).find_map(|[t, l, r]| match (known[t], known[l], known[r]) {
            (Some(s), Some(a), None) => take(times, s, a).map(|v| (r, v)),
            (Some(s), None, Some(a)) => take(times, s, a).map(|v| (l, v)),
            _ => None,
        });
        let Some((i, v)) = back else {
            return down;
        };
        known[i] = Some(v);
        down += 1;
    }
}

/// All the bricks from a bottom row.
fn built(rows: usize, times: bool, bottom: &[u32]) -> Vec<u32> {
    let mut all = vec![0; bricks(rows)];
    all[bricks(rows - 1)..].copy_from_slice(bottom);
    for r in (0..rows - 1).rev() {
        for c in 0..=r {
            let below = bricks(r + 1) + c;
            all[bricks(r) + c] = join(times, all[below], all[below + 1]);
        }
    }
    all
}

/// The bricks and which of them are given.
fn make(level: usize, rng: &mut Rng) -> (Vec<u32>, Vec<bool>) {
    let (rows, times) = (ROWS[level], level == 2);
    let n = bricks(rows);
    let mut last = None;
    for _ in 0..200 {
        let bottom: Vec<u32> = (0..rows)
            .map(|_| 1 + rng.below(BOTTOM[level]) as u32)
            .collect();
        let all = built(rows, times, &bottom);
        // Times one teaches nothing, so hardly any ones.
        if all[0] > MOST || times && bottom.iter().filter(|&&v| v == 1).count() > 1 {
            continue;
        }
        // Take bricks away for as long as the rest can be worked out.
        let mut given = vec![true; n];
        let mut order: Vec<usize> = (0..n).collect();
        rng.shuffle(&mut order);
        for i in order {
            given[i] = false;
            let mut known: Vec<Option<u32>> = (0..n).map(|k| given[k].then(|| all[k])).collect();
            solve(&mut known, rows, times);
            if known.iter().any(Option::is_none) {
                given[i] = true;
            }
        }
        let mut blank: Vec<usize> = (0..n).filter(|&i| !given[i]).collect();
        rng.shuffle(&mut blank);
        for &i in blank.iter().take(EXTRA[level]) {
            given[i] = true;
        }
        let mut known: Vec<Option<u32>> = (0..n).map(|k| given[k].then(|| all[k])).collect();
        let down = solve(&mut known, rows, times);
        let fits = match level {
            0 => down <= 2,
            1 => down >= 3,
            _ => (1..=3).contains(&down),
        };
        if fits {
            return (all, given);
        }
        last = Some((all, given));
    }
    // With the whole bottom row given there is always a way.
    last.unwrap_or_else(|| {
        let all = built(rows, times, &vec![2; rows]);
        let given = (0..n).map(|i| i >= bricks(rows - 1)).collect();
        (all, given)
    })
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    solution: Vec<u32>,
    given: Vec<bool>,
    entries: Vec<u32>,
    chosen: Option<usize>,
    marked: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct Pyramid {
    level: usize,
    solution: Vec<u32>,
    given: Vec<bool>,
    /// What the child has typed; 0 is empty.
    entries: Vec<u32>,
    chosen: Option<usize>,
    /// Found wrong by Check.
    marked: Vec<bool>,
    /// Check found nothing wrong.
    praise: bool,
}

/// The digit keys: 1 to 9, 0 and the key that rubs out, six to a row.
fn key(i: usize) -> Rect {
    let (col, row) = ((i % 6) as i32, (i / 6) as i32);
    // The second row stands in the middle.
    let shift = if row == 1 { 105 } else { 0 };
    Rect::new(BOARD.x + shift + col * 209, 1276 + row * 166, 195, 154)
}

/// Keys 0 to 8 are the digits 1 to 9, then 0; key 10 rubs out.
const ERASE: usize = 10;

impl Pyramid {
    pub fn new(level: usize, seed: u64) -> Pyramid {
        let level = level.min(2);
        let (solution, given) = make(level, &mut Rng::new(seed));
        let n = solution.len();
        Pyramid {
            level,
            solution,
            given,
            entries: vec![0; n],
            chosen: None,
            marked: vec![false; n],
            praise: false,
        }
    }

    pub fn load(v: Value) -> Option<Pyramid> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let rows = *ROWS.get(s.level)?;
        let n = bricks(rows);
        let times = s.level == 2;
        if [
            s.solution.len(),
            s.given.len(),
            s.entries.len(),
            s.marked.len(),
        ] != [n; 4]
            || s.solution.iter().any(|&v| v == 0 || v > MOST)
            || s.entries.iter().any(|&v| v > MOST)
            || s.chosen.is_some_and(|i| i >= n || s.given[i])
            || triples(rows)
                .any(|[t, l, r]| s.solution[t] != join(times, s.solution[l], s.solution[r]))
        {
            return None;
        }
        let mut known: Vec<Option<u32>> =
            (0..n).map(|k| s.given[k].then(|| s.solution[k])).collect();
        solve(&mut known, rows, times);
        known.iter().all(Option::is_some).then_some(Pyramid {
            level: s.level,
            solution: s.solution,
            given: s.given,
            entries: s.entries,
            chosen: s.chosen,
            marked: s.marked,
            praise: false,
        })
    }

    fn rows(&self) -> usize {
        ROWS[self.level]
    }

    fn brick(&self, i: usize) -> Rect {
        let rows = self.rows();
        let row = (0..rows).find(|&r| i < bricks(r + 1)).unwrap_or(0);
        let col = (i - bricks(row)) as i32;
        let (w, h) = (BOARD.w / rows.max(5) as i32, 160);
        let left = 702 - (row as i32 + 1) * w / 2;
        let top = 1230 - (rows - row) as i32 * h;
        Rect::new(left + col * w, top, w, h)
    }

    fn value(&self, i: usize) -> u32 {
        if self.given[i] {
            self.solution[i]
        } else {
            self.entries[i]
        }
    }

    fn over(&self) -> bool {
        (0..self.solution.len()).all(|i| self.value(i) == self.solution[i])
    }

    fn press(&mut self, k: usize) -> Reply {
        let Some(i) = self.chosen else {
            return Reply::Same;
        };
        let old = self.entries[i];
        let new = if k == ERASE {
            old / 10
        } else {
            let d = (k as u32 + 1) % 10;
            if old > MOST / 10 {
                old
            } else {
                old * 10 + d
            }
        };
        if new == old {
            return Reply::Same;
        }
        self.entries[i] = new;
        self.marked[i] = false;
        self.praise = false;
        if self.over() {
            self.chosen = None;
        }
        Reply::All
    }

    fn check(&mut self) -> Reply {
        let marked: Vec<bool> = (0..self.solution.len())
            .map(|i| self.value(i) != 0 && self.value(i) != self.solution[i])
            .collect();
        let praise = !marked.contains(&true);
        if marked == self.marked && praise == self.praise {
            return Reply::Same;
        }
        self.marked = marked;
        self.praise = praise;
        Reply::All
    }

    /// Fills the chosen brick, or else the next that can be worked out from
    /// those that are right, and keeps it.
    fn hint(&mut self) -> Reply {
        let right = |i: usize| self.value(i) == self.solution[i];
        let next = self.chosen.filter(|&i| !right(i)).or_else(|| {
            let known = |i| right(i);
            triples(self.rows())
                .find_map(|t| {
                    let open: Vec<usize> = t.into_iter().filter(|&i| !known(i)).collect();
                    (open.len() == 1).then(|| open[0])
                })
                .or_else(|| (0..self.solution.len()).find(|&i| !known(i)))
        });
        let Some(i) = next else {
            return Reply::Same;
        };
        self.given[i] = true;
        self.marked[i] = false;
        self.praise = false;
        if self.chosen == Some(i) {
            self.chosen = None;
        }
        Reply::All
    }
}

impl Game for Pyramid {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let times = self.level == 2;
        // The sign of the pyramid, big, in the top corner.
        let sign = Rect::new(BOARD.x + 20, BOARD.y + 40, 130, 130);
        outline(c, sign, 6, INK);
        let (x, y) = sign.centre();
        if times {
            line(c, (x - 32, y - 32), (x + 32, y + 32), 16, INK);
            line(c, (x - 32, y + 32), (x + 32, y - 32), 16, INK);
        } else {
            line(c, (x - 40, y), (x + 40, y), 16, INK);
            line(c, (x, y - 40), (x, y + 40), 16, INK);
        }
        for i in 0..self.solution.len() {
            let r = self.brick(i);
            let inner = r.grow(-3);
            if self.given[i] {
                block(c, inner, MARK);
            }
            outline(c, inner, if self.given[i] { 8 } else { 4 }, INK);
            if self.chosen == Some(i) {
                outline(c, inner, 16, INK);
            }
            let v = self.value(i);
            if v != 0 {
                let face = if self.given[i] {
                    Face::SansBold
                } else {
                    Face::Serif
                };
                centred(f, c, r, face, 80.0, &v.to_string(), INK);
            }
            if self.marked[i] {
                // A wavy line under a number to look at again.
                let y = r.bottom() - 26;
                for k in 0..6 {
                    let x = r.x + r.w / 2 - 60 + k * 20;
                    let (a, b) = if k % 2 == 0 { (8, -8) } else { (-8, 8) };
                    line(c, (x, y + a), (x + 20, y + b), 8, INK);
                }
            }
        }
        for k in 0..11 {
            let r = key(k);
            outline(c, r, 5, INK);
            if k == ERASE {
                centred(f, c, r, Face::SansBold, 46.0, "Erase", INK);
            } else {
                let s = ((k + 1) % 10).to_string();
                centred(f, c, r, Face::SansBold, 72.0, &s, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (x, y) = match i {
            Input::Tap(x, y) | Input::Up(x, y) => (x, y),
            _ => return Reply::Same,
        };
        if self.over() {
            return Reply::Same;
        }
        if let Some(k) = (0..11).find(|&k| key(k).contains(x, y)) {
            return self.press(k);
        }
        match (0..self.solution.len()).find(|&i| self.brick(i).contains(x, y)) {
            Some(i) if !self.given[i] && self.chosen != Some(i) => {
                self.chosen = Some(i);
                self.praise = false;
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match n {
            0 if !self.over() => self.check(),
            1 if !self.over() => self.hint(),
            _ => Reply::Same,
        }
    }

    fn buttons(&self) -> Vec<GameButton> {
        let typed = self.entries.iter().any(|&v| v != 0);
        vec![
            GameButton::new("Check").enabled(!self.over() && typed),
            GameButton::new("Hint").enabled(!self.over()),
        ]
    }

    fn status(&self) -> String {
        let full = (0..self.solution.len()).all(|i| self.value(i) != 0);
        if self.over() {
            "The pyramid is complete!"
        } else if self.marked.contains(&true) {
            "Have another look at the wavy ones."
        } else if self.praise {
            "All good so far!"
        } else if full {
            "Nearly there. Tap Check to look."
        } else if self.chosen.is_some() {
            "Now tap the digits."
        } else if self.level == 2 {
            "Times the two below. Tap an empty brick."
        } else {
            "Add the two below. Tap an empty brick."
        }
        .into()
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over()
            .then(|| Outcome::won("Every brick is right. Great sums!"))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            solution: self.solution.clone(),
            given: self.given.clone(),
            entries: self.entries.clone(),
            chosen: self.chosen,
            marked: self.marked.clone(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Six bricks.
fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r.grow(-4), 3, 3);
    let (w, h) = (g.cell, g.cell * 5 / 6);
    for (i, s) in ["8", "3", "5", "1", "2", "3"].iter().enumerate() {
        let row = (0..3).find(|&k| i < bricks(k + 1)).unwrap_or(0);
        let col = (i - bricks(row)) as i32;
        let x = r.x + r.w / 2 - (row as i32 + 1) * w / 2 + col * w;
        let y = r.y + (r.h - 3 * h) / 2 + row as i32 * h;
        let b = Rect::new(x, y, w, h);
        block(c, b, PAPER);
        outline(c, b.grow(1), 5, INK);
        centred(f, c, b, Face::SansBold, 34.0, s, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(g: &mut Pyramid, r: Rect) -> Reply {
        let (x, y) = r.centre();
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    fn typed(g: &mut Pyramid, v: u32) {
        for d in v.to_string().bytes() {
            tap(g, key(usize::from((d - b'0' + 9) % 10)));
        }
    }

    /// The blank bricks in turn, typed right.
    fn solve_by_hand(g: &mut Pyramid) {
        for i in 0..g.solution.len() {
            if !g.given[i] {
                assert!(g.outcome().is_none());
                let r = g.brick(i);
                tap(g, r);
                let v = g.solution[i];
                typed(g, v);
                assert_eq!(g.entries[i], g.solution[i]);
                assert!(Pyramid::load(g.save()).is_some());
            }
        }
    }

    #[test]
    fn every_puzzle_is_worked_out_step_by_step_and_fits_its_level() {
        for level in 0..3 {
            let (rows, times) = (ROWS[level], level == 2);
            for seed in 0..500 {
                let g = Pyramid::new(level, seed);
                assert_eq!(g.solution.len(), bricks(rows));
                assert!(g.solution.iter().all(|&v| (1..=MOST).contains(&v)));
                assert_eq!(
                    g.given.iter().filter(|&&v| v).count(),
                    rows + EXTRA[level],
                    "{level} {seed}"
                );
                let mut known: Vec<Option<u32>> = (0..g.solution.len())
                    .map(|i| g.given[i].then(|| g.solution[i]))
                    .collect();
                let down = solve(&mut known, rows, times);
                // Every step is forced, so this is the only answer.
                let all: Vec<u32> = known.into_iter().map(Option::unwrap).collect();
                assert_eq!(all, g.solution, "{level} {seed}");
                match level {
                    0 => assert!(down <= 2, "{seed}: {down}"),
                    1 => assert!(down >= 3, "{seed}: {down}"),
                    _ => assert!((1..=3).contains(&down), "{seed}: {down}"),
                }
            }
        }
    }

    #[test]
    fn typing_every_brick_wins() {
        for level in 0..3 {
            let mut g = Pyramid::new(level, 6);
            solve_by_hand(&mut g);
            assert!(g.outcome().is_some());
            let r = g.brick(0);
            assert_eq!(tap(&mut g, r), Reply::Same);
        }
    }

    #[test]
    fn a_drag_that_ends_on_a_key_is_a_tap() {
        let mut a = Pyramid::new(1, 2);
        let mut b = a.clone();
        let i = a.given.iter().position(|&v| !v).unwrap();
        let (x, y) = a.brick(i).centre();
        let r = b.brick(i);
        tap(&mut a, r);
        b.input(Input::Down(x, y + 60));
        b.input(Input::Move(x, y));
        b.input(Input::Up(x, y));
        assert_eq!(a.save(), b.save());
    }

    #[test]
    fn digits_are_typed_up_to_three_and_rubbed_out() {
        let mut g = Pyramid::new(0, 1);
        assert_eq!(tap(&mut g, key(0)), Reply::Same, "no brick chosen");
        let i = g.given.iter().position(|&v| !v).unwrap();
        let r = g.brick(i);
        tap(&mut g, r);
        assert_eq!(tap(&mut g, key(9)), Reply::Same, "no leading nought");
        typed(&mut g, 120);
        assert_eq!(g.entries[i], 120);
        assert_eq!(tap(&mut g, key(3)), Reply::Same);
        tap(&mut g, key(ERASE));
        assert_eq!(g.entries[i], 12);
        for k in 0..11 {
            let r = key(k);
            assert!(r.w >= 90 && r.h >= 90);
            assert!(r.x >= BOARD.x && r.right() <= BOARD.right() && r.bottom() <= BOARD.bottom());
        }
    }

    #[test]
    fn check_marks_the_wrong_ones_and_hints_finish_the_pyramid() {
        for level in 0..3 {
            let mut g = Pyramid::new(level, 3);
            assert!(!g.buttons()[0].enabled);
            let i = g.given.iter().position(|&v| !v).unwrap();
            let r = g.brick(i);
            tap(&mut g, r);
            let s = g.solution[i];
            typed(&mut g, s % 9 + 1 + s / 500);
            let wrong = g.entries[i] != g.solution[i];
            assert_eq!(g.act(0), Reply::All);
            assert_eq!(g.marked[i], wrong);
            assert_eq!(g.act(0), Reply::Same);
            for _ in 0..g.solution.len() {
                g.act(1);
                assert!(Pyramid::load(g.save()).is_some());
            }
            assert!(g.outcome().is_some());
        }
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Pyramid::new(0, 1).save();
        assert!(Pyramid::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(5)),
            ("level", serde_json::json!(1)),
            ("solution", serde_json::json!(vec![1; 10])),
            ("given", serde_json::json!(vec![false; 10])),
            ("entries", serde_json::json!(vec![5000; 10])),
            ("chosen", serde_json::json!(50)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Pyramid::load(v).is_none(), "{key}");
        }
        assert!(Pyramid::load(Value::Null).is_none());
    }
}

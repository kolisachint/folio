//! Bees: find where the bees hide among the flowers. The first tap is safe
//! and opens a patch. The bees are placed at that tap, so that the whole
//! garden can be worked out without a guess.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, line, ring, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, Path};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "bees",
    name: "Bees",
    rule: "Open every flower without a bee.",
    how_to: "A number says how many bees touch that square. \
             Tap a flower to look under it. \
             Turn Flag on to mark a bee. \
             Tap a number with all its flags to open around it.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Bees::new(level, seed)),
    load: |v| Bees::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SIDES: [usize; 3] = [6, 8, 9];
const BEES: [usize; 3] = [5, 10, 12];
/// Gardens tried before one with fewer bees, and in all.
const TRIES: usize = 40;

/// A set of squares of the garden, row by row.
type Set = u128;

fn all(n: usize) -> Set {
    (1 << (n * n)) - 1
}

fn has(s: Set, i: usize) -> bool {
    s >> i & 1 > 0
}

/// The squares of a set.
fn each(mut s: Set) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (s != 0).then(|| {
            let i = s.trailing_zeros() as usize;
            s &= s - 1;
            i
        })
    })
}

/// The squares that touch `i`.
fn around(n: usize, i: usize) -> Set {
    let (x, y) = ((i % n) as i32, (i / n) as i32);
    let mut s = 0;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (px, py) = (x + dx, y + dy);
            let inside = (0..n as i32).contains(&px) && (0..n as i32).contains(&py);
            if inside && (dx, dy) != (0, 0) {
                s |= 1 << (py * n as i32 + px);
            }
        }
    }
    s
}

fn count(n: usize, bees: Set, i: usize) -> u32 {
    (around(n, i) & bees).count_ones()
}

/// Opens `i`, and around every square that no bee touches. Not for a bee.
fn flood(n: usize, bees: Set, open: &mut Set, i: usize) {
    let mut todo = vec![i];
    while let Some(i) = todo.pop() {
        if has(*open | bees, i) {
            continue;
        }
        *open |= 1 << i;
        if count(n, bees, i) == 0 {
            todo.extend(each(around(n, i) & !*open));
        }
    }
}

/// What can be told for sure from the open numbers, the bees already known
/// and how many there are: squares that are safe, and squares with a bee.
fn tell(n: usize, bees: Set, open: Set, known: Set) -> (Set, Set) {
    let hidden = all(n) & !open & !known;
    let mut facts: Vec<(Set, u32)> = each(open)
        .map(|i| {
            let near = around(n, i);
            (
                near & hidden,
                count(n, bees, i) - (near & known).count_ones(),
            )
        })
        .filter(|&(s, _)| s != 0)
        .collect();
    facts.push((hidden, bees.count_ones() - known.count_ones()));
    let (mut safe, mut found) = (0, 0);
    let mut note = |s: Set, k: u32| {
        if k == 0 {
            safe |= s;
        } else if k == s.count_ones() {
            found |= s;
        }
    };
    for &(s, k) in &facts {
        note(s, k);
        for &(t, j) in &facts {
            // All of one group lies in the other: the rest holds the rest.
            if s != t && s & !t == 0 && j >= k {
                note(t & !s, j - k);
            }
        }
    }
    (safe & hidden, found & hidden)
}

/// Can the whole garden be opened from `first` without a guess?
fn can_be_done(n: usize, bees: Set, first: usize) -> bool {
    let (mut open, mut known) = (0, 0);
    flood(n, bees, &mut open, first);
    loop {
        let (safe, found) = tell(n, bees, open, known);
        if safe == 0 && found == 0 {
            return open == all(n) & !bees;
        }
        known |= found;
        for i in each(safe) {
            flood(n, bees, &mut open, i);
        }
    }
}

/// The bees of a garden, none on or beside the first square tapped. Bounded:
/// after enough tries there is a bee fewer.
fn place(level: usize, first: usize, rng: &mut Rng) -> Set {
    let n = SIDES[level];
    let clear = around(n, first) | 1 << first;
    let mut places: Vec<usize> = each(all(n) & !clear).collect();
    let set = |l: &[usize]| l.iter().fold(0, |s, &i| s | 1 << i);
    for bees in (1..=BEES[level]).rev() {
        for _ in 0..TRIES {
            rng.shuffle(&mut places);
            let s = set(&places[..bees]);
            if can_be_done(n, s, first) {
                return s;
            }
        }
    }
    // One bee in the last corner that is free.
    set(&places[places.len() - 1..])
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    bees: Vec<usize>,
    open: Vec<usize>,
    flags: Vec<usize>,
    flagging: bool,
    hit: Option<usize>,
    hinted: Option<usize>,
    rng: u64,
}

#[derive(Debug, Clone)]
pub struct Bees {
    level: usize,
    /// Empty until the first tap.
    bees: Set,
    open: Set,
    flags: Set,
    flagging: bool,
    /// The bee that was opened.
    hit: Option<usize>,
    hinted: Option<usize>,
    rng: Rng,
}

impl Bees {
    pub fn new(level: usize, seed: u64) -> Bees {
        Bees {
            level: level.min(2),
            bees: 0,
            open: 0,
            flags: 0,
            flagging: false,
            hit: None,
            hinted: None,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Bees> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let len = SIDES[s.level] * SIDES[s.level];
        let set = |l: &[usize]| {
            l.iter()
                .try_fold(0, |s: Set, &i| (i < len).then(|| s | 1 << i))
        };
        let (bees, open, flags) = (set(&s.bees)?, set(&s.open)?, set(&s.flags)?);
        let odd = bees.count_ones() as usize > BEES[s.level]
            || (bees == 0) != (open == 0)
            || bees & open != 0
            || open & flags != 0
            || s.hit.is_some_and(|i| i >= len || !has(bees, i))
            || s.hinted.is_some_and(|i| i >= len);
        (!odd).then_some(Bees {
            level: s.level,
            bees,
            open,
            flags,
            flagging: s.flagging,
            hit: s.hit,
            hinted: s.hinted,
            rng: Rng::new(s.rng),
        })
    }

    fn side(&self) -> usize {
        SIDES[self.level]
    }

    fn grid(&self) -> Grid {
        let n = self.side();
        Grid::fit(Rect::new(BOARD.x, BOARD.y + 40, BOARD.w, 1240), n, n)
    }

    fn started(&self) -> bool {
        self.bees != 0
    }

    fn won(&self) -> bool {
        self.started() && self.hit.is_none() && self.open == all(self.side()) & !self.bees
    }

    fn over(&self) -> bool {
        self.hit.is_some() || self.won()
    }

    /// Looks under a hidden square.
    fn dig(&mut self, i: usize) {
        let n = self.side();
        if !self.started() {
            self.bees = place(self.level, i, &mut self.rng);
        }
        if has(self.bees, i) {
            self.hit = Some(i);
        } else {
            flood(n, self.bees, &mut self.open, i);
            self.flags &= !self.open;
        }
    }

    fn tap_square(&mut self, i: usize) -> Reply {
        let n = self.side();
        if self.over() {
            return Reply::Same;
        }
        if has(self.open, i) {
            let near = around(n, i);
            let k = count(n, self.bees, i);
            let rest = near & !self.open & !self.flags;
            if k == 0 || (near & self.flags).count_ones() != k || rest == 0 {
                return Reply::Same;
            }
            // A wrong flag leaves a bee among the rest.
            match each(rest & self.bees).next() {
                Some(bee) => self.hit = Some(bee),
                None => each(rest).for_each(|j| self.dig(j)),
            }
        } else if self.flagging {
            // There are no bees to mark before the first look.
            if !self.started() {
                return Reply::Same;
            }
            self.flags ^= 1 << i;
        } else if has(self.flags, i) {
            return Reply::Same;
        } else {
            self.dig(i);
        }
        self.hinted = None;
        Reply::All
    }

    /// Opens a safe square: one that can be worked out, if there is one.
    fn hint(&mut self) -> Reply {
        let n = self.side();
        if self.over() {
            return Reply::Same;
        }
        let at = if !self.started() {
            n * n / 2 + n / 2
        } else {
            let mut known = 0;
            let safe = loop {
                let (safe, found) = tell(n, self.bees, self.open, known);
                if safe != 0 || found == 0 {
                    break safe;
                }
                known |= found;
            };
            let any = all(n) & !self.open & !self.bees;
            match each(safe).chain(each(any)).next() {
                Some(i) => i,
                None => return Reply::Same,
            }
        };
        self.flags &= !(1 << at);
        self.dig(at);
        self.hinted = Some(at);
        Reply::All
    }
}

/// A bee about `s` px wide with its middle at (`x`, `y`).
fn bee(c: &mut Canvas, x: i32, y: i32, s: i32, ink: u8) {
    let paper = INK + PAPER - ink;
    let thick = (s / 18).max(3);
    // Wings.
    ring(c, x - s / 10, y - s * 2 / 9, s / 6, thick, ink);
    ring(c, x + s / 6, y - s * 2 / 9, s / 6, thick, ink);
    let (w, h) = (s as f32 * 0.66, s as f32 * 0.42);
    let (left, top) = (x as f32 - w * 0.42, y as f32 - h * 0.3);
    fill(c, &Path::rounded(left, top, w, h, h / 2.0), ink);
    for k in [0.36, 0.62] {
        let stripe = Rect::new(
            (left + w * k) as i32,
            top as i32 + 2,
            (s / 12).max(3),
            h as i32 - 4,
        );
        block(c, stripe, paper);
    }
    let (hx, hy) = (left as i32, (top + h / 2.0) as i32);
    disc(c, hx, hy, s / 7, ink);
    disc(c, hx - s / 28, hy - s / 28, (s / 36).max(2), paper);
}

fn flower(c: &mut Canvas, x: i32, y: i32, s: i32) {
    let (out, petal) = (s / 5, s * 2 / 15);
    for (dx, dy) in [(0, -10), (10, -3), (6, 8), (-6, 8), (-10, -3)] {
        ring(c, x + dx * out / 10, y + dy * out / 10, petal, 4, INK);
    }
    disc(c, x, y, s / 11, INK);
}

fn flag(c: &mut Canvas, x: i32, y: i32, s: i32) {
    let thick = (s / 16).max(5);
    let (left, top, foot) = (x - s / 6, y - s * 3 / 10, y + s * 3 / 10);
    line(c, (left, top), (left, foot), thick, INK);
    line(c, (left - s / 8, foot), (left + s / 8, foot), thick, INK);
    let cloth = [
        (left as f32, top as f32),
        ((left + s * 2 / 5) as f32, (top + s / 6) as f32),
        (left as f32, (top + s / 3) as f32),
    ];
    fill(c, &Path::poly(&cloth, true), INK);
}

impl Game for Bees {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let n = self.side();
        let g = self.grid();
        let over = self.over();
        for i in 0..n * n {
            let r = g.cell(i % n, i / n);
            let (x, y) = r.centre();
            if has(self.open, i) {
                let k = count(n, self.bees, i);
                if k > 0 {
                    let px = g.cell as f32 * 0.62;
                    centred(f, c, r, Face::SerifBold, px, &k.to_string(), INK);
                } else {
                    disc(c, x, y, 5, INK);
                }
            } else if over && has(self.bees, i) {
                if self.hit == Some(i) {
                    block(c, r, INK);
                    bee(c, x, y, g.cell * 4 / 5, PAPER);
                } else {
                    bee(c, x, y, g.cell * 4 / 5, INK);
                }
            } else if has(self.flags, i) {
                flag(c, x, y, g.cell);
                if over {
                    // No bee was here.
                    let d = g.cell / 3;
                    line(c, (x - d, y + d), (x + d, y - d), 8, INK);
                }
            } else {
                flower(c, x, y, g.cell);
            }
        }
        g.lines(c, 3, 8);
        if let Some(i) = self.hinted.filter(|_| !over) {
            crate::kit::shapes::outline(c, g.cell(i % n, i / n).grow(-3), 10, INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Tap(x, y) | Input::Up(x, y) => match self.grid().hit(x, y) {
                Some((col, row)) => self.tap_square(row * self.side() + col),
                None => Reply::Same,
            },
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match n {
            // There are no bees to mark before the first look.
            0 if self.started() && !self.over() => {
                self.flagging = !self.flagging;
                Reply::All
            }
            1 => self.hint(),
            _ => Reply::Same,
        }
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![
            GameButton::new("Flag")
                .on(self.flagging)
                .enabled(self.started() && !self.over()),
            GameButton::new("Hint").enabled(!self.over()),
        ]
    }

    fn status(&self) -> String {
        if self.hit.is_some() {
            return "Buzz!".into();
        }
        if self.won() {
            return "Every safe flower is open!".into();
        }
        if !self.started() {
            return format!("{} bees hide here. Tap any flower.", BEES[self.level]);
        }
        let mode = if self.flagging {
            "Tap to flag."
        } else {
            "Tap to look."
        };
        format!(
            "Bees: {}. Flags: {}. {mode}",
            self.bees.count_ones(),
            self.flags.count_ones()
        )
    }

    fn outcome(&self) -> Option<Outcome> {
        if self.hit.is_some() {
            return Some(Outcome::lost("The bees were here. One more?").title("Buzz!"));
        }
        self.won()
            .then(|| Outcome::won("You know where all the bees hide."))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            bees: each(self.bees).collect(),
            open: each(self.open).collect(),
            flags: each(self.flags).collect(),
            flagging: self.flagging,
            hit: self.hit,
            hinted: self.hinted,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// One big bee.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let (x, y) = r.centre();
    bee(c, x + 3, y + 8, r.w * 11 / 10, INK);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn centre(g: &Bees, i: usize) -> (i32, i32) {
        let n = g.side();
        g.grid().cell(i % n, i / n).centre()
    }

    fn tap(g: &mut Bees, i: usize) -> Reply {
        let (x, y) = centre(g, i);
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn the_first_tap_opens_a_patch_and_no_guess_is_ever_needed() {
        for level in 0..3 {
            let n = SIDES[level];
            let mut fewer = 0;
            for seed in 0..200 {
                let mut g = Bees::new(level, seed);
                let first = Rng::new(seed ^ 99).below(n * n);
                assert_eq!(tap(&mut g, first), Reply::All);
                assert!(g.hit.is_none());
                assert_eq!(count(n, g.bees, first), 0);
                assert!(g.open.count_ones() > 3);
                assert!(can_be_done(n, g.bees, first), "{level} {seed}");
                fewer += usize::from((g.bees.count_ones() as usize) < BEES[level]);
                assert!(g.grid().cell >= 90);
            }
            assert_eq!(fewer, 0, "level {level}");
        }
    }

    #[test]
    fn hints_win_and_a_bee_loses() {
        for level in 0..3 {
            let mut g = Bees::new(level, 3);
            for _ in 0..81 {
                g.act(1);
            }
            let o = g.outcome().unwrap();
            assert_eq!(o.heading(), "You won!");
            assert_eq!(g.act(1), Reply::Same);

            let mut g = Bees::new(level, 4);
            tap(&mut g, 0);
            let at = each(g.bees).next().unwrap();
            assert_eq!(tap(&mut g, at), Reply::All);
            assert_eq!(g.outcome().unwrap().heading(), "Buzz!");
            assert_eq!(tap(&mut g, at), Reply::Same);
        }
    }

    #[test]
    fn flags_guard_a_square_and_a_full_number_opens_around_it() {
        let n = 6;
        let mut g = Bees::new(0, 1);
        assert!(!g.buttons()[0].enabled, "nothing to flag yet");
        assert_eq!(g.act(0), Reply::Same);
        assert_eq!(tap(&mut g, 7), Reply::All, "the first tap opens");
        assert!(g.buttons()[0].enabled);
        let mut g = Bees::new(0, 1);
        // Two bees in the top right.
        g.bees = 1 << 4 | 1 << 5;
        g.open = 1 << 9;
        g.act(0);
        tap(&mut g, 4);
        assert_eq!(g.flags, 1 << 4);
        g.act(0);
        assert_eq!(tap(&mut g, 4), Reply::Same);
        // 9 touches one bee and has its one flag.
        assert_eq!(count(n, g.bees, 9), 1);
        assert_eq!(tap(&mut g, 9), Reply::All);
        assert!(has(g.open, 3) && g.hit.is_none() && g.won());

        let mut g = Bees::new(0, 1);
        g.bees = 1 << 4;
        g.open = 1 << 9;
        g.flags = 1 << 3;
        assert_eq!(tap(&mut g, 9), Reply::All);
        assert_eq!(g.hit, Some(4), "the flag was wrong");
    }

    #[test]
    fn a_slid_finger_is_a_tap_and_the_same_seed_the_same_garden() {
        let mut a = Bees::new(1, 8);
        let mut b = a.clone();
        tap(&mut a, 20);
        let (x, y) = centre(&b, 20);
        b.input(Input::Down(x - 40, y));
        b.input(Input::Up(x, y));
        assert_eq!(a.save(), b.save());
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let mut g = Bees::new(0, 2);
        tap(&mut g, 14);
        let good = g.save();
        assert!(Bees::load(good.clone()).is_some());
        let bee = each(g.bees).next().unwrap();
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("bees", serde_json::json!([36])),
            ("bees", serde_json::json!([])),
            ("bees", serde_json::json!((0..20).collect::<Vec<_>>())),
            ("open", serde_json::json!([bee])),
            ("flags", serde_json::json!([14])),
            ("hit", serde_json::json!(14)),
            ("hinted", serde_json::json!(200)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Bees::load(v).is_none(), "{key}");
        }
        assert!(Bees::load(Value::Null).is_none());
    }
}

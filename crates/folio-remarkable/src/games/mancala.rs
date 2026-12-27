//! Mancala (the Kalah way), against the tablet or a friend. The rules follow
//! PaperGames (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc};
use super::duel::{best, Duel, Skill, WIN};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{stroke, Path, Stroke};
use crate::kit::text::text_centre;
use crate::kit::{block, Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "mancala",
    name: "Mancala",
    rule: "Collect the most seeds in your store.",
    how_to: "Tap one of your bowls: its seeds go one by one into the next bowls and your store. \
             End in your store and you go again. \
             End in an empty bowl of yours and you win the seeds across from it. \
             When one side is empty, the most seeds wins.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Mancala::new(level, seed)),
    load: |v| Mancala::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 200,
        slips: 4,
    },
    Skill {
        depth: 3,
        boards: 1500,
        slips: 1,
    },
    Skill {
        depth: 10,
        boards: 14_000,
        slips: 0,
    },
];

/// Bowls 0 to 5 and store 6 are the first player's, 7 to 12 and 13 the
/// other's; seeds go up and round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bowls {
    n: [u8; 14],
    turn: usize,
}

const ALL: u32 = 48;

impl Bowls {
    fn mine(turn: usize) -> std::ops::Range<usize> {
        turn * 7..turn * 7 + 6
    }
    fn store(turn: usize) -> usize {
        turn * 7 + 6
    }
    fn empty(&self, side: usize) -> bool {
        self.n[Self::mine(side)].iter().all(|&v| v == 0)
    }
    /// Seeds in the bowls and the store of a side.
    fn sum(&self, side: usize) -> i32 {
        self.n[side * 7..side * 7 + 7]
            .iter()
            .map(|&v| i32::from(v))
            .sum()
    }
}

impl Duel for Bowls {
    type Move = usize;
    fn side(&self) -> usize {
        self.turn
    }
    fn moves(&self) -> Vec<usize> {
        // Those next to the store first: they often give another go.
        Self::mine(self.turn)
            .rev()
            .filter(|&i| self.n[i] > 0)
            .collect()
    }
    fn play(&mut self, m: usize) {
        let (me, skip) = (self.turn, Self::store(1 - self.turn));
        let mut seeds = std::mem::take(&mut self.n[m]);
        let mut i = m;
        while seeds > 0 {
            i = (i + 1) % 14;
            if i == skip {
                continue;
            }
            self.n[i] += 1;
            seeds -= 1;
        }
        if Self::mine(me).contains(&i) && self.n[i] == 1 && self.n[12 - i] > 0 {
            self.n[Self::store(me)] += 1 + self.n[12 - i];
            self.n[i] = 0;
            self.n[12 - i] = 0;
        }
        if i != Self::store(me) {
            self.turn = 1 - me;
        }
        if self.empty(0) || self.empty(1) {
            // What is left goes to its owner.
            for side in 0..2 {
                let all = self.sum(side);
                self.n[Self::mine(side)].fill(0);
                self.n[Self::store(side)] = all as u8;
            }
        }
    }
    fn over(&self) -> bool {
        self.empty(0) && self.empty(1)
    }
    fn worth(&self, me: usize) -> i32 {
        let store = |s: usize| i32::from(self.n[Self::store(s)]);
        let d = store(me) - store(1 - me);
        if self.over() {
            return WIN * d.signum() + d;
        }
        d * 10 + self.sum(me) - self.sum(1 - me)
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    n: Vec<u8>,
    turn: usize,
    /// The bowl sown last.
    last: Option<usize>,
    level: usize,
    two: bool,
    begun: bool,
    /// The tablet's moves since the child's.
    moved: u8,
    rng: u64,
}

pub struct Mancala {
    b: Bowls,
    last: Option<usize>,
    level: usize,
    two: bool,
    begun: bool,
    moved: u8,
    rng: Rng,
}

const START: [u8; 14] = [4, 4, 4, 4, 4, 4, 0, 4, 4, 4, 4, 4, 4, 0];

/// The place of a bowl or store. The first player sits at the bottom, with
/// the store on the right.
fn bowl(i: usize) -> Rect {
    const W: i32 = 154;
    let (x0, y0) = (BOARD.x + 158, BOARD.y + 210);
    match i {
        6 => Rect::new(BOARD.right() - 148, y0, 140, 860),
        13 => Rect::new(BOARD.x + 8, y0, 140, 860),
        i if i < 6 => Rect::new(x0 + i as i32 * W, y0 + 440, W - 8, 420),
        i => Rect::new(x0 + (12 - i as i32) * W, y0, W - 8, 420),
    }
}

impl Mancala {
    pub fn new(level: usize, seed: u64) -> Mancala {
        Mancala {
            b: Bowls { n: START, turn: 0 },
            last: None,
            level: level.min(2),
            two: false,
            begun: false,
            moved: 0,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Mancala> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n: [u8; 14] = s.n.try_into().ok()?;
        let b = Bowls { n, turn: s.turn };
        let odd = n.iter().map(|&v| u32::from(v)).sum::<u32>() != ALL
            || s.turn > 1
            || s.level > 2
            || s.last.is_some_and(|i| i > 12 || i == 6)
            || (!b.over() && (b.empty(s.turn) || !s.two && s.turn == 1));
        (!odd).then_some(Mancala {
            b,
            last: s.last,
            level: s.level,
            two: s.two,
            begun: s.begun,
            moved: s.moved,
            rng: Rng::new(s.rng),
        })
    }

    fn sow(&mut self, i: usize) {
        self.begun = true;
        self.b.play(i);
        self.last = Some(i);
    }

    fn names(&self) -> [&'static str; 2] {
        if self.two {
            ["Bottom", "Top"]
        } else {
            ["You", "Tablet"]
        }
    }
}

/// Seeds in a bowl: rows of three, from the bottom.
fn seeds(c: &mut Canvas, r: Rect, n: u8, size: i32) {
    let step = size * 5 / 2;
    let cols = (r.w / step).clamp(1, 3);
    let most = cols * ((r.h - 20) / step);
    for k in 0..i32::from(n).min(most) {
        let (col, row) = (k % cols, k / cols);
        let in_row = (i32::from(n).min(most) - row * cols).min(cols);
        let x = r.x + r.w / 2 + (2 * col - in_row + 1) * step / 2;
        // Every second row a little to the side, as seeds lie.
        let x = x + if row % 2 == 0 { -3 } else { 4 };
        disc(c, x, r.bottom() - 16 - size - row * step, size, INK);
    }
}

impl Game for Mancala {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let over = self.b.over();
        for (side, y) in [(1, BOARD.y + 96), (0, BOARD.y + 1190)] {
            let s = self.names()[side];
            text_centre(f, c, Face::SerifBold, 52.0, 702.0, y as f32, 70.0, s, INK);
            if self.b.turn == side && !over {
                // An arrow the way this side sows.
                let d = if side == 0 { 1 } else { -1 };
                let (a, b) = (702 - d * 150, 702 + d * 150);
                let y = if side == 0 { y + 104 } else { y - 34 };
                block(c, Rect::new(a.min(b), y - 4, 300, 8), INK);
                let tip = [(b - d * 34, y - 28), (b, y), (b - d * 34, y + 28)];
                let tip = tip.map(|(x, y)| (x as f32, y as f32));
                stroke(c, &Path::poly(&tip, false), Stroke::round(9.0), INK);
            }
        }
        for i in 0..14 {
            let r = bowl(i);
            let can = !over && Bowls::mine(self.b.turn).contains(&i) && self.b.n[i] > 0;
            let thick = if can { 9.0 } else { 4.0 };
            let (x, y) = ((r.x + 5) as f32, (r.y + 5) as f32);
            let p = Path::rounded(x, y, r.w as f32 - 10.0, r.h as f32 - 10.0, 60.0);
            stroke(c, &p, Stroke::round(thick), INK);
            let n = self.b.n[i];
            let store = i == 6 || i == 13;
            let head = Rect::new(r.x, r.y + 22, r.w, 80);
            let face = if store {
                Face::SerifBold
            } else {
                Face::SansBold
            };
            let px = if store { 76.0 } else { 56.0 };
            centred(f, c, head, face, px, &n.to_string(), INK);
            let low = Rect::new(r.x + 8, r.y + 110, r.w - 16, r.h - 130);
            seeds(c, low, n, if store { 14 } else { 17 });
            if self.last == Some(i) {
                // The bowl sown last.
                let p = Path::rounded(
                    x + 14.0,
                    y + 14.0,
                    r.w as f32 - 38.0,
                    r.h as f32 - 38.0,
                    48.0,
                );
                stroke(c, &p, Stroke::dashed(4.0, 16.0, 12.0), INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.b.over() {
            return Reply::Same;
        }
        let mut mine = Bowls::mine(self.b.turn);
        let Some(m) = mine.find(|&i| self.b.n[i] > 0 && bowl(i).contains(x, y)) else {
            return Reply::Same;
        };
        self.sow(m);
        self.moved = 0;
        while !self.two && self.b.turn == 1 && !self.b.over() {
            let Some(m) = best(&self.b, SKILL[self.level], &mut self.rng) else {
                break;
            };
            self.sow(m);
            self.moved += 1;
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.begun {
            return Reply::Same;
        }
        self.two = !self.two;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Two players")
            .on(self.two)
            .enabled(!self.begun)]
    }

    fn status(&self) -> String {
        if self.b.over() {
            return "No seeds left to sow.".into();
        }
        let who = self.names()[self.b.turn];
        // The same side again after its own move.
        let again = self
            .last
            .is_some_and(|l| Bowls::mine(self.b.turn).contains(&l));
        match (self.two, again, self.moved) {
            (false, true, _) => "In your store! Go again.".into(),
            (false, _, 0) => "Your turn. Tap a bowl at the bottom.".into(),
            (false, _, 1) => "The tablet sowed one bowl. Your turn.".into(),
            (false, _, n) => format!("The tablet sowed {n} bowls. Your turn."),
            (true, true, _) => format!("In the store! {who}, go again."),
            (true, _, _) => format!("{who}, tap a bowl."),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.b.over() {
            return None;
        }
        let (a, b) = (self.b.n[6], self.b.n[13]);
        let text = format!("{a} seeds to {b}.");
        let o = match a.cmp(&b) {
            std::cmp::Ordering::Equal => Outcome::draw(format!("{text} The same for both.")),
            _ if self.two => Outcome::won(format!("{text} Well played, both of you."))
                .title(if a > b { "Bottom wins!" } else { "Top wins!" }),
            std::cmp::Ordering::Greater => Outcome::won(format!("{text} A fine harvest!")),
            std::cmp::Ordering::Less => Outcome::lost(format!("{text} The tablet has more.")),
        };
        Some(if self.two { o.uncounted() } else { o })
    }

    fn save(&self) -> Value {
        let s = Saved {
            n: self.b.n.to_vec(),
            turn: self.b.turn,
            last: self.last,
            level: self.level,
            two: self.two,
            begun: self.begun,
            moved: self.moved,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let w = r.w / 5;
    let h = r.h * 7 / 10;
    let y = r.y + (r.h - h) / 2;
    let oval = |c: &mut Canvas, r: Rect| {
        let (x, y) = ((r.x + 3) as f32, (r.y + 3) as f32);
        let p = Path::rounded(x, y, r.w as f32 - 6.0, r.h as f32 - 6.0, 14.0);
        stroke(c, &p, Stroke::round(5.0), INK);
    };
    for x in [0, 4] {
        oval(c, Rect::new(r.x + x * w, y, w, h));
    }
    for k in 0..6 {
        let q = Rect::new(r.x + (k % 3 + 1) * w, y + (k / 3) * h / 2, w, h / 2);
        oval(c, q);
        let (x, y) = q.centre();
        for d in 0..=(k % 3) {
            disc(c, x, y + 12 - d * 12, 5, INK);
        }
    }
    for d in 0..5 {
        disc(c, r.x + 4 * w + w / 2, y + h - 18 - d * 14, 5, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sowing_skips_the_other_store_goes_again_and_captures() {
        let mut b = Bowls { n: START, turn: 0 };
        b.play(2);
        assert_eq!((b.n[6], b.turn), (1, 0), "ended in the store");
        b.play(5);
        assert_eq!((b.n[6], b.n[7], b.turn), (2, 5, 1));
        let mut b = Bowls {
            n: [0, 0, 0, 0, 0, 9, 20, 1, 1, 1, 1, 1, 1, 13],
            turn: 0,
        };
        b.play(5);
        assert_eq!(b.n[13], 13, "not in the other store");
        // 1 seed into the empty bowl 1 takes the 6 across, in bowl 11.
        let mut b = Bowls {
            n: [1, 0, 3, 0, 0, 0, 10, 2, 0, 0, 0, 6, 0, 26],
            turn: 0,
        };
        b.play(0);
        assert_eq!((b.n[6], b.n[11], b.n[1]), (17, 0, 0));
    }

    #[test]
    fn games_end_with_48_seeds_and_hard_beats_easy() {
        let mut won = 0;
        for seed in 0..10 {
            let mut b = Bowls { n: START, turn: 0 };
            let mut rng = Rng::new(seed);
            let hard = seed as usize % 2;
            while !b.over() {
                let skill = SKILL[if b.turn == hard { 2 } else { 0 }];
                b.play(best(&b, skill, &mut rng).unwrap());
                assert_eq!(b.n.iter().map(|&v| u32::from(v)).sum::<u32>(), ALL);
            }
            won += usize::from(b.worth(hard) > 0);
        }
        assert!(won >= 9, "{won}");
    }
}

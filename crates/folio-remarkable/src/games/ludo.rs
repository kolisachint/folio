//! Ludo for two to four, one of them the tablet if wanted. The rules follow
//! PaperGames (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, Grid};
use super::party::{die, name, seats, star, token, SEATS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::text_centre;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "ludo",
    name: "Ludo",
    rule: "Bring all your counters home.",
    how_to: "Tap the die to roll it, then tap the counter to move. \
             A 6 brings a counter out and gives another roll. \
             Land on another player and they start again, but not on a star. \
             The first with every counter in the middle wins.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Ludo::new(level, seed)),
    load: |v| Ludo::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Steps from the first square to the middle.
const HOME: i32 = 56;
const RING: i32 = 52;
/// In the yard.
const YARD: i32 = -1;

fn grid() -> Grid {
    Grid {
        x: BOARD.x + 20,
        y: BOARD.y + 1,
        cell: 80,
        cols: 15,
        rows: 15,
    }
}

const DIE: Rect = Rect::new(BOARD.x + 540, BOARD.y + 1208, 156, 156);

/// The square of the ring number `i`, from the first square of player 0.
fn ring(i: i32) -> (i32, i32) {
    match i.rem_euclid(RING) {
        i @ 0..=4 => (1 + i, 6),
        i @ 5..=10 => (6, 10 - i),
        11 => (7, 0),
        i @ 12..=17 => (8, i - 12),
        i @ 18..=23 => (i - 9, 6),
        24 => (14, 7),
        i @ 25..=30 => (39 - i, 8),
        i @ 31..=36 => (8, i - 22),
        37 => (7, 14),
        i @ 38..=43 => (6, 52 - i),
        i @ 44..=49 => (49 - i, 8),
        50 => (0, 7),
        _ => (0, 6),
    }
}

/// A star: nobody is sent home there. The first squares have one too.
fn safe(i: i32) -> bool {
    matches!(i.rem_euclid(13), 0 | 8)
}

/// The corner of the board player `p` of `n` sits in: two sit opposite.
fn corner(p: usize, n: usize) -> i32 {
    if n == 2 {
        p as i32 * 2
    } else {
        p as i32
    }
}

/// The square after `at` steps for the player in `corner`.
fn place(corner: i32, at: i32) -> (i32, i32) {
    if at <= 50 {
        return ring(corner * 13 + at);
    }
    let k = at - 50;
    match corner {
        0 => (k, 7),
        1 => (7, k),
        2 => (14 - k, 7),
        _ => (7, 14 - k),
    }
}

/// The middle of place `k` in the yard of a corner, in page pixels.
fn yard(corner: i32, k: usize) -> (i32, i32) {
    let g = grid();
    let (cx, cy) = [(3, 3), (12, 3), (12, 12), (3, 12)][corner as usize & 3];
    let (dx, dy) = [(-1, -1), (1, -1), (-1, 1), (1, 1)][k & 3];
    (
        g.x + cx * g.cell + dx * g.cell * 9 / 10,
        g.y + cy * g.cell + dy * g.cell * 9 / 10,
    )
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    seats: usize,
    /// Two counters each, not four.
    short: bool,
    at: Vec<Vec<i32>>,
    turn: usize,
    die: u8,
    /// The die is to be used: a counter is to be chosen.
    choose: bool,
    sixes: u8,
    told: String,
    begun: bool,
    rng: u64,
}

pub struct Ludo {
    level: usize,
    seats: usize,
    short: bool,
    at: Vec<Vec<i32>>,
    turn: usize,
    die: u8,
    choose: bool,
    sixes: u8,
    /// What just happened.
    told: String,
    begun: bool,
    rng: Rng,
}

impl Ludo {
    pub fn new(level: usize, seed: u64) -> Ludo {
        let mut g = Ludo {
            level: level.min(2),
            seats: 0,
            short: true,
            at: Vec::new(),
            turn: 0,
            die: 0,
            choose: false,
            sixes: 0,
            told: String::new(),
            begun: false,
            rng: Rng::new(seed),
        };
        g.deal();
        g
    }

    fn deal(&mut self) {
        let mut one = vec![YARD; if self.short { 2 } else { 4 }];
        // One counter waits on its first square, so that all can start.
        one[0] = 0;
        self.at = vec![one; seats(self.seats).0];
    }

    pub fn load(v: Value) -> Option<Ludo> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n = seats(s.seats).0;
        let each = if s.short { 2 } else { 4 };
        let mut g = Ludo {
            level: s.level,
            seats: s.seats,
            short: s.short,
            at: s.at,
            turn: s.turn,
            die: s.die,
            choose: s.choose,
            sixes: s.sixes,
            told: s.told,
            begun: s.begun,
            rng: Rng::new(s.rng),
        };
        let odd = s.level > 2
            || s.seats >= SEATS.len()
            || g.at.len() != n
            || g.at.iter().any(|p| p.len() != each)
            || g.at.iter().flatten().any(|a| !(YARD..=HOME).contains(a))
            || g.turn >= n
            || g.die > 6
            || g.sixes > 2
            || g.told.chars().count() > 80;
        if odd {
            return None;
        }
        // A choice there is none of would stop the game.
        g.choose &= !g.movable().is_empty();
        Some(g)
    }

    fn players(&self) -> usize {
        self.at.len()
    }
    fn tablet(&self) -> bool {
        seats(self.seats).1
    }
    fn winner(&self) -> Option<usize> {
        self.at.iter().position(|p| p.iter().all(|&a| a == HOME))
    }

    /// Where counter `k` of the one to move would go.
    fn target(&self, k: usize) -> Option<i32> {
        let a = self.at[self.turn][k];
        let to = if a == YARD {
            if self.die != 6 {
                return None;
            }
            0
        } else {
            a + i32::from(self.die)
        };
        (self.die > 0 && a != HOME && to <= HOME).then_some(to)
    }

    fn movable(&self) -> Vec<usize> {
        (0..self.at[self.turn].len())
            .filter(|&k| self.target(k).is_some())
            .collect()
    }

    /// The counters of others that a counter landing there would send home.
    fn hits(&self, to: i32) -> Vec<(usize, usize)> {
        let n = self.players();
        let on = corner(self.turn, n) * 13 + to;
        if to > 50 || safe(on) {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (p, all) in self.at.iter().enumerate().filter(|(p, _)| *p != self.turn) {
            for (k, &a) in all.iter().enumerate() {
                let there = corner(p, n) * 13 + a;
                if (0..=50).contains(&a) && (there - on).rem_euclid(RING) == 0 {
                    out.push((p, k));
                }
            }
        }
        out
    }

    fn next(&mut self) {
        self.choose = false;
        self.sixes = 0;
        self.turn = (self.turn + 1) % self.players();
    }

    fn who(&self) -> &'static str {
        name(self.turn, self.tablet())
    }

    fn roll(&mut self) {
        self.begun = true;
        self.die = self.rng.below(6) as u8 + 1;
        self.sixes = if self.die == 6 { self.sixes + 1 } else { 0 };
        let who = self.who();
        if self.sixes == 3 {
            self.told = format!("{who}: a third 6 does not count.");
            self.next();
            return;
        }
        let can = self.movable();
        let mut targets: Vec<i32> = can.iter().filter_map(|&k| self.target(k)).collect();
        targets.sort_unstable();
        targets.dedup();
        if can.is_empty() {
            self.told = format!("{who}: {}. No counter can move.", self.die);
            if self.die != 6 {
                self.next();
            }
        } else if self.tablet() && self.turn == 1 {
            let k = self.think(&can);
            self.go(k);
        } else if targets.len() == 1 {
            // Nothing to choose.
            self.go(can[0]);
        } else {
            self.told = format!("{who}: {}. Tap a counter.", self.die);
            self.choose = true;
        }
    }

    /// The tablet's counter.
    fn think(&mut self, can: &[usize]) -> usize {
        if self.level == 0 || self.level == 1 && self.rng.chance(1, 4) {
            return can[self.rng.below(can.len())];
        }
        let n = self.players();
        let mine = corner(self.turn, n) * 13;
        // How many of the others stand one to six squares behind.
        let danger = |to: i32| {
            if to > 50 || safe(mine + to) {
                return 0;
            }
            let mut d = 0;
            for (p, all) in self.at.iter().enumerate().filter(|(p, _)| *p != self.turn) {
                for &a in all.iter().filter(|a| (0..=50).contains(*a)) {
                    let gap = (mine + to - corner(p, n) * 13 - a).rem_euclid(RING);
                    d += i32::from((1..=6).contains(&gap));
                }
            }
            d
        };
        let worth = |k: usize| {
            let from = self.at[self.turn][k];
            let to = self.target(k).unwrap_or(from);
            let sent: i32 = self
                .hits(to)
                .into_iter()
                .map(|(p, k)| 40 + self.at[p][k])
                .sum();
            let mut s = to / 4 + sent;
            s += if to == HOME { 60 } else { 0 };
            s += if from == YARD { 30 } else { 0 };
            s += if from <= 50 && to > 50 { 25 } else { 0 };
            s += (if from >= 0 { danger(from) } else { 0 } - danger(to)) * (12 + to / 3);
            s
        };
        can.iter()
            .copied()
            .max_by_key(|&k| worth(k))
            .unwrap_or(can[0])
    }

    fn go(&mut self, k: usize) {
        let Some(to) = self.target(k) else { return };
        let who = self.who();
        let hits = self.hits(to);
        for &(p, k) in &hits {
            self.at[p][k] = YARD;
        }
        self.at[self.turn][k] = to;
        let what = if !hits.is_empty() {
            " Sent one home!"
        } else if to == HOME {
            " One is home!"
        } else {
            ""
        };
        self.told = format!("{who}: {}.{what}", self.die);
        self.choose = false;
        if self.winner().is_some() {
            return;
        }
        if self.die != 6 {
            self.next();
        }
    }

    /// Where counter `k` of player `p` is drawn, and how large.
    fn spot(&self, p: usize, k: usize) -> (i32, i32, i32) {
        let n = self.players();
        let a = self.at[p][k];
        let g = grid();
        if a == YARD {
            let (x, y) = yard(corner(p, n), k);
            return (x, y, 44);
        }
        let (col, row) = place(corner(p, n), a);
        let (mut x, mut y) = (
            g.x + col * g.cell + g.cell / 2,
            g.y + row * g.cell + g.cell / 2,
        );
        // All on this square, in one order.
        let with: Vec<(usize, usize)> = (0..n)
            .flat_map(|q| (0..self.at[q].len()).map(move |j| (q, j)))
            .filter(|&(q, j)| {
                let b = self.at[q][j];
                b != YARD && place(corner(q, n), b) == (col, row)
            })
            .collect();
        if with.len() == 1 {
            return (x, y, 36);
        }
        let i = with.iter().position(|&w| w == (p, k)).unwrap_or(0) as i32;
        if with.len() <= 4 {
            x += (i % 2 * 2 - 1) * 18;
            y += (i / 2 * 2 - 1) * 18;
            return (x, y, 21);
        }
        x += (i % 3 - 1) * 26;
        y += (i / 3 - 1) * 26;
        (x, y, 15)
    }
}

impl Game for Ludo {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let g = grid();
        let n = self.players();
        let at = |(col, row): (i32, i32)| g.cell(col as usize, row as usize);
        for i in 0..RING {
            let r = at(ring(i));
            outline(c, Rect::new(r.x - 1, r.y - 1, r.w + 3, r.h + 3), 3, INK);
            if safe(i) {
                let (x, y) = r.centre();
                let p = star(x as f32, y as f32 + 2.0, 32.0);
                stroke(c, &p, Stroke::round(4.0), INK);
            }
        }
        // The middle.
        let mid = Rect::new(g.x + 6 * g.cell, g.y + 6 * g.cell, 3 * g.cell, 3 * g.cell);
        outline(c, mid, 6, INK);
        let (x, y) = mid.centre();
        fill(c, &star(x as f32, y as f32 + 6.0, 100.0), INK);
        for p in 0..4 {
            let who = (0..n).find(|&q| corner(q, n) == p);
            for k in 51..HOME {
                let r = at(place(p, k));
                outline(c, Rect::new(r.x - 1, r.y - 1, r.w + 3, r.h + 3), 3, INK);
                if let Some(q) = who {
                    let (x, y) = r.centre();
                    token(c, x, y, 14, q);
                }
            }
            let (cx, cy) = [(0, 0), (9, 0), (9, 9), (0, 9)][p as usize];
            let r = Rect::new(g.x + cx * g.cell, g.y + cy * g.cell, 6 * g.cell, 6 * g.cell);
            let r = r.grow(-10);
            let Some(q) = who else {
                outline(c, r, 3, INK);
                continue;
            };
            let on = q == self.turn && self.winner().is_none();
            outline(c, r, if on { 16 } else { 5 }, INK);
            let s = name(q, self.tablet());
            let x = r.centre().0 as f32;
            let y = r.y as f32 + 22.0;
            text_centre(f, c, Face::SerifBold, 46.0, x, y, 60.0, s, INK);
            for k in 0..self.at[q].len() {
                let (x, y) = yard(p, k);
                let ring = Path::circle(x as f32, y as f32, 56.0);
                stroke(c, &ring, Stroke::round(4.0), INK);
            }
            let home = self.at[q].iter().filter(|&&a| a == HOME).count();
            let s = format!("{home} of {} home", self.at[q].len());
            let y = r.bottom() as f32 - 66.0;
            text_centre(f, c, Face::Sans, 32.0, x, y, 44.0, &s, INK);
        }
        let can = if self.choose {
            self.movable()
        } else {
            Vec::new()
        };
        for p in 0..n {
            for k in 0..self.at[p].len() {
                if self.at[p][k] == HOME {
                    continue;
                }
                let (x, y, r) = self.spot(p, k);
                if p == self.turn && can.contains(&k) {
                    // It may be moved: a thick ring.
                    let ring = Path::circle(x as f32, y as f32, r as f32 + 12.0);
                    fill(c, &ring, PAPER);
                    stroke(c, &ring, Stroke::round(10.0), INK);
                }
                token(c, x, y, r, p);
            }
        }
        die(c, DIE, self.die);
        if self.die == 0 {
            centred(f, c, DIE, Face::SansBold, 44.0, "Roll", INK);
        }
        // The one to roll, beside the die.
        if self.winner().is_none() {
            let y = DIE.y + DIE.h / 2;
            token(c, DIE.x - 110, y, 52, self.turn);
            if !self.choose {
                let r = Rect::new(DIE.x - 44, y - 5, 30, 10);
                block(c, r, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.winner().is_some() {
            return Reply::Same;
        }
        if !self.choose {
            if !DIE.grow(24).contains(x, y) {
                return Reply::Same;
            }
            self.roll();
            return Reply::All;
        }
        let near = |k: &usize| {
            let (sx, sy, _) = self.spot(self.turn, *k);
            (sx - x).pow(2) + (sy - y).pow(2)
        };
        let Some(k) = self.movable().into_iter().min_by_key(near) else {
            return Reply::Same;
        };
        if near(&k) > 90 * 90 {
            return Reply::Same;
        }
        self.go(k);
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.begun {
            return Reply::Same;
        }
        match n {
            0 => self.seats = (self.seats + 1) % SEATS.len(),
            1 => self.short = !self.short,
            _ => return Reply::Same,
        }
        self.deal();
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let counters = if self.short {
            "2 counters each"
        } else {
            "4 counters each"
        };
        vec![
            GameButton::new(SEATS[self.seats]).enabled(!self.begun),
            GameButton::new(counters).enabled(!self.begun),
        ]
    }

    fn status(&self) -> String {
        if self.winner().is_some() {
            return "Everybody home!".into();
        }
        if self.choose {
            return self.told.clone();
        }
        let next = match (self.tablet(), self.turn) {
            (true, 0) => "Your roll.".to_string(),
            (true, _) => "Roll for the tablet.".to_string(),
            (false, p) => format!("{}, roll.", name(p, false)),
        };
        if self.told.is_empty() {
            format!("{next} Tap the die.")
        } else {
            format!("{} {next}", self.told)
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        const WINS: [&str; 4] = [
            "Circle wins!",
            "Square wins!",
            "Triangle wins!",
            "Star wins!",
        ];
        let w = self.winner()?;
        Some(match (self.tablet(), w) {
            (true, 0) => Outcome::won("All your counters are home!"),
            (true, _) => Outcome::lost("The tablet’s counters were home first."),
            (false, w) => Outcome::won("Everybody home. Good game!")
                .title(WINS[w])
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            seats: self.seats,
            short: self.short,
            at: self.at.clone(),
            turn: self.turn,
            die: self.die,
            choose: self.choose,
            sixes: self.sixes,
            told: self.told.clone(),
            begun: self.begun,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w * 2 / 5;
    let far = r.w - s;
    for (p, (dx, dy)) in [(0, 0), (far, 0), (far, far), (0, far)]
        .into_iter()
        .enumerate()
    {
        let q = Rect::new(r.x + dx, r.y + dy, s, s);
        outline(c, q, 5, INK);
        let (x, y) = q.centre();
        token(c, x, y, s / 3, p);
    }
    let (x, y) = r.centre();
    fill(c, &star(x as f32, y as f32, r.w as f32 / 9.0), INK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_has_52_squares_side_by_side_and_leads_into_the_middle() {
        for i in 0..RING {
            let (a, b) = (ring(i), ring(i + 1));
            let far = (a.0 - b.0).abs().max((a.1 - b.1).abs());
            assert_eq!(far, 1, "{i}: {a:?} {b:?}");
            assert!((0..i).all(|j| ring(j) != a));
        }
        for p in 0..4 {
            for at in 0..HOME {
                let (a, b) = (place(p, at), place(p, at + 1));
                assert_eq!((a.0 - b.0).abs().max((a.1 - b.1).abs()), 1, "{p} {at}");
            }
        }
        assert_eq!(place(0, HOME), (6, 7));
        assert_eq!(place(2, HOME), (8, 7));
    }

    #[test]
    fn landing_on_another_sends_it_home_but_not_on_a_star() {
        let mut g = Ludo::new(0, 1);
        g.act(0);
        assert_eq!(g.players(), 2);
        // Player 1 sits opposite: its square 0 is the ring's 26.
        g.at[0][0] = 28;
        g.at[1][0] = 5;
        g.die = 3;
        g.go(0);
        assert_eq!((g.at[0][0], g.at[1][0], g.turn), (31, YARD, 1));
        g.turn = 0;
        g.at = vec![vec![31, YARD], vec![8, YARD]];
        g.go(0);
        assert_eq!((g.at[0][0], g.at[1][0]), (34, 8), "a star");
    }

    #[test]
    fn whole_games_end_for_two_to_four() {
        for choice in 0..4 {
            for short in [true, false] {
                for level in 0..3 {
                    let mut g = Ludo::new(level, 9 + level as u64);
                    for _ in 0..choice {
                        g.act(0);
                    }
                    if !short {
                        g.act(1);
                    }
                    let mut n = 0;
                    while g.outcome().is_none() {
                        let at = if g.choose {
                            let k = g.movable()[0];
                            let (x, y, _) = g.spot(g.turn, k);
                            (x, y)
                        } else {
                            DIE.centre()
                        };
                        assert_eq!(g.input(Input::Tap(at.0, at.1)), Reply::All);
                        assert!(Ludo::load(g.save()).is_some());
                        n += 1;
                        assert!(n < 5000);
                    }
                }
            }
        }
    }

    #[test]
    fn a_thinking_tablet_wins_more_often() {
        let mut won = [0; 2];
        for (i, level) in [0, 2].into_iter().enumerate() {
            for seed in 0..150 {
                let mut g = Ludo::new(level, seed);
                g.act(1);
                while g.outcome().is_none() {
                    if g.choose {
                        let can = g.movable();
                        let k = can[g.rng.below(can.len())];
                        g.go(k);
                    } else {
                        g.roll();
                    }
                }
                won[i] += usize::from(g.winner() == Some(1));
            }
        }
        assert!(won[1] > won[0] + 10, "{won:?}");
    }
}

//! Sea battle on 8 x 8, against the tablet or a friend: two at one tablet
//! hand it over, and a cover hides the sea in between. The rules follow
//! PaperGames (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, Grid};
use super::party::{key, token};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::{text_centre, text_mid};
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "seabattle",
    name: "Sea battle",
    rule: "Find all the hidden ships.",
    how_to: "Tap Move ships until you like their places, then Start. \
             Tap a square of the big sea to look for a ship there: a cross is a hit, a dot is water. \
             Find every ship before the other side finds yours. \
             Two players hand the tablet over after each turn.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Sea::new(level, seed)),
    load: |v| Sea::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const N: usize = 8;
const FLEET: [usize; 5] = [4, 3, 3, 2, 2];

/// The first square, the length and whether it lies across.
type Ship = (u8, u8, bool);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fleet {
    ships: Vec<Ship>,
    /// The squares looked at.
    shots: Vec<bool>,
}

fn squares(s: Ship) -> impl Iterator<Item = usize> {
    let step = if s.2 { 1 } else { N };
    (0..usize::from(s.1)).map(move |k| usize::from(s.0) + k * step)
}

fn around(i: usize) -> impl Iterator<Item = usize> {
    let (x, y) = ((i % N) as i32, (i / N) as i32);
    (-1..=1).flat_map(move |dy| {
        (-1..=1).filter_map(move |dx| {
            let (x, y) = (x + dx, y + dy);
            let inside = (0..N as i32).contains(&x) && (0..N as i32).contains(&y);
            inside.then(|| (y * N as i32 + x) as usize)
        })
    })
}

/// The ship with its first square at `i`, if it fits on the board.
fn lay(i: usize, len: usize, across: bool) -> Option<Ship> {
    let room = if across { N - i % N } else { N - i / N };
    (len <= room).then_some((i as u8, len as u8, across))
}

impl Fleet {
    /// Ships at random that do not touch, not even at a corner.
    fn random(rng: &mut Rng) -> Fleet {
        loop {
            let mut taken = [false; N * N];
            let mut ships = Vec::new();
            for len in FLEET {
                let mut fits: Vec<Ship> = Vec::new();
                for i in 0..N * N {
                    for across in [true, false] {
                        fits.extend(lay(i, len, across).filter(|&s| squares(s).all(|q| !taken[q])));
                    }
                }
                if fits.is_empty() {
                    break;
                }
                let s = fits[rng.below(fits.len())];
                for q in squares(s).flat_map(around) {
                    taken[q] = true;
                }
                ships.push(s);
            }
            if ships.len() == FLEET.len() {
                return Fleet {
                    ships,
                    shots: vec![false; N * N],
                };
            }
        }
    }

    fn good(&self) -> bool {
        let mut taken = [false; N * N];
        if self.ships.len() != FLEET.len() || self.shots.len() != N * N {
            return false;
        }
        for (&s, len) in self.ships.iter().zip(FLEET) {
            let whole = usize::from(s.0) < N * N
                && usize::from(s.1) == len
                && lay(usize::from(s.0), len, s.2).is_some();
            if !whole || squares(s).any(|q| taken[q]) {
                return false;
            }
            for q in squares(s).flat_map(around) {
                taken[q] = true;
            }
        }
        true
    }

    fn ship_at(&self, i: usize) -> Option<Ship> {
        self.ships
            .iter()
            .copied()
            .find(|&s| squares(s).any(|q| q == i))
    }
    fn found(&self, s: Ship) -> bool {
        squares(s).all(|q| self.shots[q])
    }
    fn all_found(&self) -> bool {
        self.ships.iter().all(|&s| self.found(s))
    }

    /// Looks at a square. When a ship is found whole the water around it is
    /// clear, so it is marked too.
    fn shoot(&mut self, i: usize) -> Shot {
        self.shots[i] = true;
        let Some(s) = self.ship_at(i) else {
            return Shot::Water;
        };
        if !self.found(s) {
            return Shot::Hit;
        }
        for q in squares(s).flat_map(around) {
            self.shots[q] = true;
        }
        Shot::Found
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Shot {
    Water,
    Hit,
    Found,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    /// The one at the tablet lays the ships.
    Lay,
    /// Nothing is shown until the other one has the tablet.
    Cover,
    /// To look for a ship.
    Look,
    /// Two players: the last look is shown, then the tablet goes over.
    Done,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    two: bool,
    fleets: Vec<Fleet>,
    turn: usize,
    phase: Phase,
    /// How many have laid their ships.
    laid: usize,
    /// The last look of each side, at the sea of the other.
    last: Vec<Option<(u8, Shot)>>,
    rng: u64,
}

pub struct Sea {
    level: usize,
    two: bool,
    /// `fleets[p]` belongs to player `p` and is looked at by the other.
    fleets: [Fleet; 2],
    turn: usize,
    phase: Phase,
    laid: usize,
    last: [Option<(u8, Shot)>; 2],
    rng: Rng,
}

/// The sea looked at.
fn big() -> Grid {
    Grid {
        x: BOARD.x + 172,
        y: BOARD.y + 4,
        cell: 112,
        cols: N,
        rows: N,
    }
}

/// One's own sea below it.
fn small() -> Grid {
    Grid {
        x: BOARD.x + 408,
        y: BOARD.y + 956,
        cell: 50,
        cols: N,
        rows: N,
    }
}

/// One's own sea while the ships are laid.
fn laying() -> Grid {
    Grid {
        x: BOARD.x + 92,
        y: BOARD.y + 110,
        cell: 132,
        cols: N,
        rows: N,
    }
}

const READY: Rect = Rect::new(BOARD.x + 320, BOARD.y + 940, 600, 170);
const NAMES: [&str; 2] = ["Circle", "Square"];

impl Sea {
    pub fn new(level: usize, seed: u64) -> Sea {
        let mut rng = Rng::new(seed);
        let fleets = [Fleet::random(&mut rng), Fleet::random(&mut rng)];
        Sea {
            level: level.min(2),
            two: false,
            fleets,
            turn: 0,
            phase: Phase::Lay,
            laid: 0,
            last: [None; 2],
            rng,
        }
    }

    pub fn load(v: Value) -> Option<Sea> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let fleets: [Fleet; 2] = s.fleets.try_into().ok()?;
        let last: [Option<(u8, Shot)>; 2] = s.last.try_into().ok()?;
        let phase_fits = match s.phase {
            Phase::Lay => s.laid < 2 && s.turn == s.laid && (s.two || s.turn == 0),
            Phase::Cover => s.two,
            Phase::Look => s.laid == 2 && (s.two || s.turn == 0),
            Phase::Done => s.two && s.laid == 2 && last[s.turn].is_some(),
        };
        let odd = s.level > 2
            || s.turn > 1
            || s.laid > 2
            || !phase_fits
            || !fleets.iter().all(Fleet::good)
            || last.iter().flatten().any(|l| usize::from(l.0) >= N * N);
        (!odd).then_some(Sea {
            level: s.level,
            two: s.two,
            fleets,
            turn: s.turn,
            phase: s.phase,
            laid: s.laid,
            last,
            rng: Rng::new(s.rng),
        })
    }

    fn winner(&self) -> Option<usize> {
        (0..2).find(|&p| self.fleets[1 - p].all_found())
    }

    /// The square the tablet looks at.
    fn think(&mut self) -> usize {
        let sea = &self.fleets[0];
        let open: Vec<usize> = (0..N * N).filter(|&i| !sea.shots[i]).collect();
        if self.level == 0 && self.rng.chance(2, 5) {
            return open[self.rng.below(open.len())];
        }
        // What it knows: hits of ships that are not found whole.
        let hit = |i: usize| sea.shots[i] && sea.ship_at(i).is_some_and(|s| !sea.found(s));
        let water = |i: usize| sea.shots[i] && !hit(i);
        let any_hit = (0..N * N).any(hit);
        // In how many ways can a ship that is left lie over each square?
        let mut ways = [0u32; N * N];
        for &s in sea.ships.iter().filter(|&&s| !sea.found(s)) {
            for i in 0..N * N {
                for across in [true, false] {
                    let Some(t) = lay(i, usize::from(s.1), across) else {
                        continue;
                    };
                    if squares(t).any(water) {
                        continue;
                    }
                    let hits = squares(t).filter(|&q| hit(q)).count() as u32;
                    if any_hit && hits == 0 {
                        continue;
                    }
                    for q in squares(t).filter(|&q| !sea.shots[q]) {
                        ways[q] += 1 + 20 * hits * hits;
                    }
                }
            }
        }
        // Medium goes on from a hit but looks anywhere else.
        if self.level < 2 && !any_hit {
            return open[self.rng.below(open.len())];
        }
        let most = open.iter().map(|&i| ways[i]).max().unwrap_or(0);
        let good: Vec<usize> = open.into_iter().filter(|&i| ways[i] == most).collect();
        good[self.rng.below(good.len())]
    }

    fn look(&mut self, i: usize) {
        let shot = self.fleets[1 - self.turn].shoot(i);
        self.last[self.turn] = Some((i as u8, shot));
    }

    fn who(&self) -> &'static str {
        NAMES[self.turn]
    }
}

fn boat(c: &mut Canvas, g: &Grid, s: Ship) {
    let (a, b) = (usize::from(s.0), squares(s).last().unwrap_or(0));
    let r = g.cell(a % N, a / N).union(g.cell(b % N, b / N));
    let d = g.cell / 8;
    let (w, h) = ((r.w - 2 * d) as f32, (r.h - 2 * d) as f32);
    let p = Path::rounded((r.x + d) as f32, (r.y + d) as f32, w, h, w.min(h) * 0.45);
    fill(c, &p, PAPER);
    stroke(c, &p, Stroke::round((g.cell / 14).max(4) as f32), INK);
}

/// A sea: its ships (all, or only those found), and what was looked at.
fn sea(c: &mut Canvas, g: &Grid, f: &Fleet, open: bool, last: Option<u8>) {
    g.lines(c, 3, 6);
    for &s in f.ships.iter().filter(|&&s| open || f.found(s)) {
        boat(c, g, s);
    }
    for i in (0..N * N).filter(|&i| f.shots[i]) {
        let r = g.cell(i % N, i / N);
        let (x, y) = r.centre();
        if f.ship_at(i).is_some() {
            let d = g.cell * 2 / 9;
            let t = (g.cell / 9).max(6);
            line(c, (x - d, y - d), (x + d, y + d), t, INK);
            line(c, (x - d, y + d), (x + d, y - d), t, INK);
        } else {
            disc(c, x, y, (g.cell / 10).max(5), INK);
        }
        if last == Some(i as u8) {
            outline(c, r.grow(-(g.cell / 20).max(3)), (g.cell / 18).max(4), INK);
        }
    }
}

/// The ships still to find, small, one under the other.
fn left(c: &mut Canvas, x: i32, y: i32, f: &Fleet) {
    for (k, &s) in f.ships.iter().enumerate() {
        let g = Grid {
            x,
            y: y + k as i32 * 58,
            cell: 44,
            cols: N,
            rows: 1,
        };
        boat(c, &g, (0, s.1, true));
        if f.found(s) {
            let w = i32::from(s.1) * 44;
            line(c, (x - 4, g.y + 22), (x + w + 4, g.y + 22), 8, INK);
        }
    }
}

impl Game for Sea {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        match self.phase {
            Phase::Lay => {
                let g = laying();
                let s = if self.two {
                    format!("The sea of {}", self.who())
                } else {
                    "Your sea".into()
                };
                let y = BOARD.y as f32 + 14.0;
                text_centre(f, c, Face::SerifBold, 52.0, 702.0, y, 70.0, &s, INK);
                sea(c, &g, &self.fleets[self.turn], true, None);
                let y = g.rect().bottom() as f32 + 24.0;
                let s = "The other side must not see this.";
                if self.two {
                    text_centre(f, c, Face::Serif, 40.0, 702.0, y, 60.0, s, INK);
                }
            }
            Phase::Cover => {
                outline(c, BOARD, 10, INK);
                token(c, 702, BOARD.y + 420, 150, self.turn);
                let s = format!("Give the tablet to {}.", self.who());
                let y = BOARD.y as f32 + 640.0;
                text_centre(f, c, Face::SerifBold, 60.0, 702.0, y, 80.0, &s, INK);
                let s = "The other one looks away.";
                text_centre(f, c, Face::Serif, 44.0, 702.0, y + 96.0, 60.0, s, INK);
                key(f, c, READY, "I have it", 60.0, true);
            }
            Phase::Look | Phase::Done => {
                let (me, you) = (self.turn, 1 - self.turn);
                let over = self.winner().is_some();
                let at = |p: usize| self.last[p].map(|l| l.0);
                sea(c, &big(), &self.fleets[you], over, at(me));
                sea(c, &small(), &self.fleets[me], true, at(you));
                left(c, BOARD.x + 860, BOARD.y + 1012, &self.fleets[you]);
                let y = BOARD.y as f32 + 976.0;
                let x = (BOARD.x + 860) as f32;
                text_mid(f, c, Face::SansBold, 32.0, x, y, "To find", INK);
                let s = if self.two { self.who() } else { "Your sea" };
                let x = (BOARD.x + 120) as f32;
                text_mid(f, c, Face::SerifBold, 48.0, x, y + 24.0, s, INK);
                if self.two {
                    token(c, BOARD.x + 190, BOARD.y + 1130, 56, me);
                }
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
        match self.phase {
            Phase::Cover if READY.contains(x, y) => {
                self.phase = if self.laid < 2 {
                    Phase::Lay
                } else {
                    Phase::Look
                };
                Reply::All
            }
            Phase::Look => {
                let Some((col, row)) = big().hit(x, y) else {
                    return Reply::Same;
                };
                let at = row * N + col;
                if self.fleets[1 - self.turn].shots[at] {
                    return Reply::Same;
                }
                self.look(at);
                if self.winner().is_some() {
                    return Reply::All;
                }
                if self.two {
                    self.phase = Phase::Done;
                } else {
                    let at = self.think();
                    self.turn = 1;
                    self.look(at);
                    self.turn = 0;
                }
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match (self.phase, n) {
            // Two players: only before anything was laid.
            (Phase::Lay, 0) if self.laid == 0 => self.two = !self.two,
            (Phase::Lay, 1) => self.fleets[self.turn] = Fleet::random(&mut self.rng),
            (Phase::Lay, 2) if !self.two => {
                self.laid = 2;
                self.phase = Phase::Look;
            }
            (Phase::Lay, 2) => {
                self.laid += 1;
                self.turn = self.laid % 2;
                self.phase = Phase::Cover;
            }
            (Phase::Done, 0) => {
                self.turn = 1 - self.turn;
                self.phase = Phase::Cover;
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        match self.phase {
            Phase::Lay => vec![
                GameButton::new("Two players")
                    .on(self.two)
                    .enabled(self.laid == 0),
                GameButton::new("Move ships"),
                GameButton::new(if self.two && self.laid == 0 {
                    "Done"
                } else {
                    "Start"
                }),
            ],
            Phase::Done => vec![GameButton::new("Hand it over")],
            _ => Vec::new(),
        }
    }

    fn status(&self) -> String {
        if self.winner().is_some() {
            return "Every ship is found!".into();
        }
        let said = |l: Option<(u8, Shot)>| match l {
            Some((_, Shot::Water)) => "water",
            Some((_, Shot::Hit)) => "a hit",
            _ => "a whole ship",
        };
        match self.phase {
            Phase::Lay => "Lay your ships where you like them.".into(),
            Phase::Cover => "No peeking!".into(),
            Phase::Done => format!(
                "{}: {}. Now hand it over.",
                self.who(),
                said(self.last[self.turn])
            ),
            Phase::Look => match (self.two, self.last[0], self.last[1 - self.turn]) {
                (false, Some(_), Some(_)) => {
                    let (a, b) = (said(self.last[0]), said(self.last[1]));
                    format!("You: {a}. Tablet: {b}. Look again.")
                }
                (false, _, _) => "Tap a square of the big sea.".into(),
                (true, _, _) => format!("{}, tap a square of the big sea.", self.who()),
            },
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        let w = self.winner()?;
        Some(match (self.two, w) {
            (false, 0) => Outcome::won("You found every ship, captain!"),
            (false, _) => Outcome::lost("The tablet found your ships first."),
            (true, w) => Outcome::won("Every ship is found. Well played, both.")
                .title(if w == 0 {
                    "Circle wins!"
                } else {
                    "Square wins!"
                })
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            two: self.two,
            fleets: self.fleets.to_vec(),
            turn: self.turn,
            phase: self.phase,
            laid: self.laid,
            last: self.last.to_vec(),
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x as f32 + x * s, r.y as f32 + y * s);
    let hull = [
        at(4.0, 58.0),
        at(96.0, 58.0),
        at(82.0, 80.0),
        at(16.0, 80.0),
    ];
    fill(c, &Path::poly(&hull, true), INK);
    let deck = [
        at(26.0, 58.0),
        at(26.0, 42.0),
        at(66.0, 42.0),
        at(66.0, 58.0),
    ];
    fill(c, &Path::poly(&deck, true), INK);
    let tower = [
        at(36.0, 42.0),
        at(36.0, 22.0),
        at(50.0, 22.0),
        at(50.0, 42.0),
    ];
    fill(c, &Path::poly(&tower, true), INK);
    let gun = Path::line(at(64.0, 48.0), at(88.0, 38.0));
    stroke(c, &gun, Stroke::round(6.0 * s), INK);
    for k in 0..4 {
        let x = 6.0 + k as f32 * 24.0;
        let (a, b, d) = (at(x, 92.0), at(x + 8.0, 86.0), at(x + 16.0, 92.0));
        stroke(
            c,
            &Path::poly(&[a, b, d], false),
            Stroke::round(3.5 * s),
            INK,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(i: usize) -> Input {
        let (x, y) = big().cell(i % N, i / N).centre();
        Input::Tap(x, y)
    }

    #[test]
    fn fleets_are_good_and_a_found_ship_clears_the_water() {
        for seed in 0..200 {
            assert!(Fleet::random(&mut Rng::new(seed)).good());
        }
        let mut f = Fleet {
            ships: vec![
                (0, 4, true),
                (16, 3, true),
                (32, 3, true),
                (48, 2, true),
                (6, 2, false),
            ],
            shots: vec![false; 64],
        };
        assert!(f.good());
        assert_eq!(f.shoot(5), Shot::Water);
        for i in 0..3 {
            assert_eq!(f.shoot(i), Shot::Hit);
        }
        assert_eq!(f.shoot(3), Shot::Found);
        assert!(f.shots[4] && f.shots[8] && f.shots[12] && !f.shots[16]);
    }

    #[test]
    fn two_players_hand_the_tablet_over_and_see_only_their_own_ships() {
        let mut g = Sea::new(0, 3);
        g.act(0);
        assert_eq!((g.phase, g.turn), (Phase::Lay, 0));
        g.act(2);
        assert_eq!((g.phase, g.turn), (Phase::Cover, 1));
        assert_eq!(g.input(tap(0)), Reply::Same, "nothing to see");
        let ready = Input::Tap(READY.centre().0, READY.centre().1);
        g.input(ready);
        assert_eq!(g.phase, Phase::Lay);
        g.act(2);
        assert_eq!((g.phase, g.turn), (Phase::Cover, 0));
        g.input(ready);
        assert_eq!(g.phase, Phase::Look);
        let mut turns = 0;
        while g.outcome().is_none() {
            let sea = &g.fleets[1 - g.turn];
            let at = (0..64).find(|&i| !sea.shots[i]).unwrap();
            g.input(tap(at));
            assert!(Sea::load(g.save()).is_some());
            if g.outcome().is_some() {
                break;
            }
            assert_eq!(g.input(tap(63)), Reply::Same, "one look a turn");
            g.act(0);
            g.input(ready);
            turns += 1;
            assert!(turns < 200);
        }
    }

    #[test]
    fn a_better_tablet_needs_fewer_looks() {
        let mut looks = [0; 3];
        for level in [0, 1, 2] {
            for seed in 0..60 {
                let mut g = Sea::new(level, seed);
                g.turn = 1;
                while !g.fleets[0].all_found() {
                    let at = g.think();
                    assert!(!g.fleets[0].shots[at]);
                    g.look(at);
                    looks[level] += 1;
                }
            }
        }
        assert!(looks[0] > looks[1] && looks[1] > looks[2], "{looks:?}");
    }
}

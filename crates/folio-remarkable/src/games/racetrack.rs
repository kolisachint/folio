//! The race on squared paper: each turn the car goes as far as the last
//! time, one square more or less. A pencil game; the tablet's look ahead
//! follows the idea of OpenMove's paper race (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, ring, Grid};
use super::party::{lineup, name, seats, token, SEATS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::{dashed, outline};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "racetrack",
    name: "Race track",
    rule: "Once round the track. Brake before the bends!",
    how_to: "Tap an arrow in the middle: your car goes as far as the last time, and one square more that way. \
             The rings on the track show where each arrow takes you, and a cross means a crash. \
             After a crash you start again from standing. \
             The first car once round and over the line wins.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Race::new(level, 0, seed as usize % MAPS.len(), seed)),
    load: |v| Race::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const N: usize = 20;

/// The tracks. The middle, columns and rows 7 to 12, holds the arrows. The
/// line is between columns 9 and 10 at the top, and the race goes right.
const MAPS: [[&str; N]; 3] = [
    [
        "##................##",
        "#..................#",
        "....................",
        "....................",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....############....",
        "....................",
        "....................",
        "#..................#",
        "##................##",
    ],
    [
        "####............####",
        "##................##",
        "#..................#",
        "....................",
        "....##########......",
        "....############....",
        "....############....",
        "#....###########...#",
        "##....##########...#",
        "###...#########....#",
        "###...#########...##",
        "##....#########...##",
        "#....##########....#",
        "....############....",
        "....####....####....",
        "....##........##....",
        "....................",
        "........####........",
        "#......######......#",
        "##....########....##",
    ],
    [
        "##.......###........",
        "#.........#.........",
        "....................",
        "....#..........#....",
        "...###........###...",
        "...#####....#####...",
        "...##############...",
        "....############....",
        "#....###########....",
        "##....##########...#",
        "#....###########...#",
        "....############...#",
        "...############....#",
        "...############...##",
        "...#####...####...##",
        "...####.....###....#",
        "....##.......##.....",
        "...........#........",
        "#.........####......",
        "##......########...#",
    ],
];

/// The line is on the left of this column, above this row.
const LINE: i32 = 10;
const LINE_END: i32 = 7;
/// Far away: no way to the line.
const FAR: u16 = u16::MAX;

fn road(map: usize, x: i32, y: i32) -> bool {
    let row = usize::try_from(y).ok().and_then(|y| MAPS[map].get(y));
    let cell = usize::try_from(x).ok().and_then(|x| row?.as_bytes().get(x));
    cell == Some(&b'.')
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Car {
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
}

/// Where a move ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Fine(Car),
    /// Off the road; the car stands at the last square on it.
    Crash(Car),
    /// Over the line, so many squares beyond it.
    Home(Car, i32),
}

/// Drives with the speed changed by `(ax, ay)`.
fn drive(map: usize, c: Car, ax: i32, ay: i32) -> Way {
    let (vx, vy) = (c.vx + ax, c.vy + ay);
    let n = vx.abs().max(vy.abs());
    let mut last = Car { vx: 0, vy: 0, ..c };
    let mut home = false;
    for k in 1..=n {
        // To the nearest square, halves away from the start.
        let step = |v: i32| (2 * v.abs() * k + n) / (2 * n) * v.signum();
        let (x, y) = (c.x + step(vx), c.y + step(vy));
        let line = y < LINE_END;
        let back = line && last.x == LINE && x == LINE - 1;
        if !road(map, x, y) || back {
            return if home {
                Way::Home(last, last.x - LINE)
            } else {
                Way::Crash(last)
            };
        }
        home |= line && last.x == LINE - 1 && x == LINE;
        (last.x, last.y) = (x, y);
    }
    let there = Car {
        x: c.x + vx,
        y: c.y + vy,
        vx,
        vy,
    };
    if home {
        Way::Home(there, there.x - LINE)
    } else {
        Way::Fine(there)
    }
}

/// Of each square the steps to the line.
fn distances(map: usize) -> Vec<u16> {
    let mut d = vec![FAR; N * N];
    let mut now: Vec<(i32, i32)> = (0..LINE_END)
        .map(|y| (LINE - 1, y))
        .filter(|&(x, y)| road(map, x, y) && road(map, x + 1, y))
        .collect();
    let mut n = 1;
    while !now.is_empty() {
        let mut later = Vec::new();
        for (x, y) in now {
            let at = y as usize * N + x as usize;
            if d[at] != FAR {
                continue;
            }
            d[at] = n;
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    // One comes from there to here: not back over the line.
                    let over = x == LINE - 1 && nx == LINE && y.min(ny) < LINE_END;
                    if road(map, nx, ny) && !over {
                        later.push((nx, ny));
                    }
                }
            }
        }
        now = later;
        n += 1;
    }
    d
}

/// The tablet: how far it looks, how many ways it keeps in mind, its top
/// speed and how often it does not look at all (in ten).
const SKILL: [(usize, usize, i32, usize); 3] = [(2, 9, 2, 2), (4, 20, 3, 0), (9, 60, 6, 0)];

#[derive(Serialize, Deserialize)]
struct Saved {
    map: usize,
    seats: usize,
    cars: Vec<Car>,
    trails: Vec<Vec<(i32, i32)>>,
    home: Vec<Option<i32>>,
    crashed: Vec<bool>,
    turn: usize,
    over: bool,
    level: usize,
    rng: u64,
}

pub struct Race {
    map: usize,
    seats: usize,
    cars: Vec<Car>,
    /// The squares each car stood on.
    trails: Vec<Vec<(i32, i32)>>,
    /// How far beyond the line, when it is over it.
    home: Vec<Option<i32>>,
    crashed: Vec<bool>,
    turn: usize,
    over: bool,
    level: usize,
    rng: Rng,
}

const PAPER_GRID: Grid = Grid {
    x: BOARD.x,
    y: BOARD.y + 126,
    cell: 62,
    cols: N,
    rows: N,
};

/// The nine arrows, in the middle of the track.
fn arrow(k: usize) -> Rect {
    let g = PAPER_GRID;
    let (col, row) = (k as i32 % 3, k as i32 / 3);
    let s = 2 * g.cell;
    Rect::new(
        g.x + 7 * g.cell + col * s + 4,
        g.y + 7 * g.cell + row * s + 4,
        s - 8,
        s - 8,
    )
}

fn change(k: usize) -> (i32, i32) {
    (k as i32 % 3 - 1, k as i32 / 3 - 1)
}

impl Race {
    pub fn new(level: usize, seats_: usize, map: usize, seed: u64) -> Race {
        let n = seats(seats_).0;
        let starts = (LINE..LINE + 3)
            .flat_map(|x| (0..LINE_END).map(move |y| (x, y)))
            .filter(|&(x, y)| road(map, x, y) && road(map, x - 1, y));
        let cars: Vec<Car> = starts
            .take(n)
            .map(|(x, y)| Car { x, y, vx: 0, vy: 0 })
            .collect();
        Race {
            map,
            seats: seats_,
            trails: cars.iter().map(|c| vec![(c.x, c.y)]).collect(),
            home: vec![None; n],
            crashed: vec![false; n],
            cars,
            turn: 0,
            over: false,
            level: level.min(2),
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Race> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.map >= MAPS.len() || s.seats >= SEATS.len() || s.level > 2 {
            return None;
        }
        let (n, tablet) = seats(s.seats);
        let lens = [s.cars.len(), s.trails.len(), s.home.len(), s.crashed.len()];
        let on = |x: i32, y: i32| road(s.map, x, y);
        let odd = lens != [n; 4]
            || s.turn >= n
            || (tablet && s.turn != 0)
            || s.cars
                .iter()
                .any(|c| !on(c.x, c.y) || c.vx.abs() > 20 || c.vy.abs() > 20)
            || s.trails
                .iter()
                .any(|t| t.is_empty() || t.iter().any(|&(x, y)| !on(x, y)))
            || s.trails
                .iter()
                .zip(&s.cars)
                .any(|(t, c)| t.last() != Some(&(c.x, c.y)))
            || s.over != s.home.iter().any(Option::is_some) && s.turn == 0;
        (!odd).then_some(Race {
            map: s.map,
            seats: s.seats,
            cars: s.cars,
            trails: s.trails,
            home: s.home,
            crashed: s.crashed,
            turn: s.turn,
            over: s.over,
            level: s.level,
            rng: Rng::new(s.rng),
        })
    }

    fn begun(&self) -> bool {
        self.trails.iter().any(|t| t.len() > 1)
    }
    fn tablet(&self) -> bool {
        seats(self.seats).1
    }
    fn taken(&self, x: i32, y: i32) -> bool {
        let at = |(p, c): (usize, &Car)| p != self.turn && (c.x, c.y) == (x, y);
        self.cars.iter().enumerate().any(at)
    }
    /// Where arrow `k` takes the car; `None` when another car stands there.
    fn way(&self, k: usize) -> Option<Way> {
        let (ax, ay) = change(k);
        let w = drive(self.map, self.cars[self.turn], ax, ay);
        match w {
            Way::Fine(c) | Way::Crash(c) if self.taken(c.x, c.y) => None,
            w => Some(w),
        }
    }

    fn go(&mut self, w: Way) {
        let p = self.turn;
        let (c, crash) = match w {
            Way::Fine(c) => (c, false),
            Way::Crash(c) => (c, true),
            Way::Home(c, far) => {
                self.home[p] = Some(far);
                (c, false)
            }
        };
        self.cars[p] = c;
        self.crashed[p] = crash;
        self.trails[p].push((c.x, c.y));
        self.turn = (p + 1) % self.cars.len();
        // Everybody has the same number of turns.
        self.over = self.turn == 0 && self.home.iter().any(Option::is_some);
    }

    /// The tablet's arrow: it follows the best few ways a while.
    fn think(&mut self) -> Option<Way> {
        let (deep, keep, top, slips) = SKILL[self.level];
        let ways: Vec<(usize, Way)> = (0..9).filter_map(|k| Some((k, self.way(k)?))).collect();
        let fine = |w: &Way| !matches!(w, Way::Crash(_));
        let slow = |w: &Way| match w {
            Way::Fine(c) => c.vx.abs().max(c.vy.abs()) <= top,
            _ => true,
        };
        if self.rng.chance(slips, 10) {
            let some: Vec<Way> = ways.iter().map(|w| w.1).filter(fine).filter(slow).collect();
            if !some.is_empty() {
                return Some(some[self.rng.below(some.len())]);
            }
        }
        if let Some(w) = ways
            .iter()
            .map(|w| w.1)
            .find(|w| matches!(w, Way::Home(..)))
        {
            return Some(w);
        }
        let d = distances(self.map);
        // Small is good: the way left, seen from where the speed leads.
        let cost = |c: &Car| {
            let here = i32::from(d[c.y as usize * N + c.x as usize]);
            let ahead = match drive(self.map, *c, 0, 0) {
                Way::Fine(n) => i32::from(d[n.y as usize * N + n.x as usize]),
                Way::Home(..) => 0,
                Way::Crash(_) => here + 3,
            };
            here + 2 * ahead
        };
        let mut now: Vec<(i32, usize, Car)> = Vec::new();
        for &(k, w) in &ways {
            if let (Way::Fine(c), true) = (w, slow(&w)) {
                now.push((cost(&c), k, c));
            }
        }
        let mut chosen = now.iter().min().map(|n| n.1);
        for _ in 1..deep {
            let mut later: Vec<(i32, usize, Car)> = Vec::new();
            let mut home = None;
            for &(_, k, c) in &now {
                for a in 0..9 {
                    let (ax, ay) = change(a);
                    match drive(self.map, c, ax, ay) {
                        Way::Fine(n) if slow(&Way::Fine(n)) => {
                            if !later.iter().any(|l| l.2 == n) {
                                later.push((cost(&n), k, n));
                            }
                        }
                        Way::Home(_, far) => home = home.max(Some((far, k))),
                        _ => {}
                    }
                }
            }
            if let Some((_, k)) = home {
                chosen = Some(k);
                break;
            }
            if later.is_empty() {
                break;
            }
            later.sort_by_key(|l| l.0);
            later.truncate(keep);
            chosen = Some(later[0].1);
            now = later;
        }
        let by = |k: usize| ways.iter().find(|w| w.0 == k).map(|w| w.1);
        chosen.and_then(by).or(ways.first().map(|w| w.1))
    }

    fn winners(&self) -> Vec<usize> {
        let far = self.home.iter().flatten().max();
        (0..self.cars.len())
            .filter(|&p| self.home[p].is_some() && self.home[p].as_ref() == far)
            .collect()
    }
}

impl PartialOrd for Car {
    fn partial_cmp(&self, o: &Car) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Car {
    fn cmp(&self, o: &Car) -> std::cmp::Ordering {
        (self.x, self.y, self.vx, self.vy).cmp(&(o.x, o.y, o.vx, o.vy))
    }
}

fn centre(x: i32, y: i32) -> (i32, i32) {
    let g = PAPER_GRID;
    (g.x + x * g.cell + g.cell / 2, g.y + y * g.cell + g.cell / 2)
}

fn cross(c: &mut Canvas, x: i32, y: i32, d: i32, thick: i32) {
    line(c, (x - d, y - d), (x + d, y + d), thick, INK);
    line(c, (x - d, y + d), (x + d, y - d), thick, INK);
}

impl Game for Race {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let g = PAPER_GRID;
        let names: Vec<&str> = (0..self.cars.len())
            .map(|p| name(p, self.tablet()))
            .collect();
        lineup(
            f,
            c,
            BOARD.y + 56,
            &names,
            (!self.over).then_some(self.turn),
        );
        for y in 0..N as i32 {
            for x in 0..N as i32 {
                let (cx, cy) = centre(x, y);
                let here = road(self.map, x, y);
                let pad = (7..13).contains(&x) && (7..13).contains(&y);
                if here {
                    disc(c, cx, cy, 3, INK);
                } else if !pad {
                    // Grass.
                    for (dx, dy) in [(-14, 8), (12, -10)] {
                        let (x, y) = (cx + dx, cy + dy);
                        line(c, (x - 6, y), (x - 9, y - 11), 3, INK);
                        line(c, (x, y), (x, y - 14), 3, INK);
                        line(c, (x + 6, y), (x + 9, y - 11), 3, INK);
                    }
                }
                let (l, t) = (g.x + x * g.cell, g.y + y * g.cell);
                // The edge of the road, inside the paper.
                let wall = |x, y| road(self.map, x, y) != here;
                if wall(x + 1, y) || (here && x == N as i32 - 1) {
                    let l = (l + g.cell - 4).min(BOARD.right() - 8);
                    let h = (t + g.cell + 4).min(BOARD.bottom()) - t + 4;
                    block(c, Rect::new(l, t - 4, 8, h), INK);
                }
                if wall(x, y + 1) || (here && y == N as i32 - 1) {
                    let t = (t + g.cell - 4).min(BOARD.bottom() - 8);
                    block(c, Rect::new(l.max(BOARD.x + 4) - 4, t, g.cell + 4, 8), INK);
                }
                if here && x == 0 {
                    block(c, Rect::new(l, t, 8, g.cell), INK);
                }
                if here && y == 0 {
                    block(c, Rect::new(l, t, g.cell, 8), INK);
                }
            }
        }
        // The line: two rows of checks.
        for y in 0..LINE_END {
            if !road(self.map, LINE, y) || !road(self.map, LINE - 1, y) {
                continue;
            }
            let (x, y) = (g.x + LINE * g.cell, g.y + y * g.cell);
            for k in 0..6 {
                let side = if k % 2 == 0 { -11 } else { 0 };
                block(c, Rect::new(x + side, y + k * 62 / 6, 11, 11), INK);
            }
        }
        for (p, t) in self.trails.iter().enumerate() {
            for w in t.windows(2) {
                let (a, b) = (centre(w[0].0, w[0].1), centre(w[1].0, w[1].1));
                line(c, a, b, if p % 2 == 0 { 7 } else { 3 }, INK);
            }
            for &(x, y) in t {
                let (x, y) = centre(x, y);
                disc(c, x, y, 7, INK);
            }
        }
        if !self.over {
            for k in 0..9 {
                let r = arrow(k);
                let (x, y) = r.centre();
                let (ax, ay) = change(k);
                let way = self.way(k);
                match way {
                    None => {
                        dashed(c, r, 4.0, 8.0, 8.0, INK);
                        continue;
                    }
                    Some(Way::Crash(at)) => {
                        outline(c, r, 4, INK);
                        cross(c, x + 34, y + 34, 11, 6);
                        let moved =
                            (at.x, at.y) != (self.cars[self.turn].x, self.cars[self.turn].y);
                        if moved {
                            let (x, y) = centre(at.x, at.y);
                            cross(c, x, y, 12, 6);
                        }
                    }
                    Some(Way::Fine(at) | Way::Home(at, _)) => {
                        outline(c, r, 4, INK);
                        let (x, y) = centre(at.x, at.y);
                        disc(c, x, y, 19, PAPER);
                        ring(c, x, y, 18, 6, INK);
                    }
                }
                if (ax, ay) == (0, 0) {
                    disc(c, x, y, 13, INK);
                    continue;
                }
                let l = if ax != 0 && ay != 0 { 26 } else { 36 };
                let (tx, ty) = (x + ax * l, y + ay * l);
                line(c, (x - ax * l, y - ay * l), (tx, ty), 10, INK);
                let (bx, by) = if ax == 0 {
                    ((-20, -20 * ay), (20, -20 * ay))
                } else if ay == 0 {
                    ((-20 * ax, -20), (-20 * ax, 20))
                } else {
                    ((-28 * ax, 0), (0, -28 * ay))
                };
                line(c, (tx, ty), (tx + bx.0, ty + bx.1), 10, INK);
                line(c, (tx, ty), (tx + by.0, ty + by.1), 10, INK);
            }
        }
        for (p, car) in self.cars.iter().enumerate() {
            let (x, y) = centre(car.x, car.y);
            token(c, x, y, 27, p);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over {
            return Reply::Same;
        }
        let pad = (0..9).find(|&k| arrow(k).contains(x, y));
        // A ring on the track does it too: the nearest one.
        let near = || {
            (0..9)
                .filter_map(|k| match self.way(k)? {
                    Way::Fine(c) | Way::Home(c, _) => {
                        let (cx, cy) = centre(c.x, c.y);
                        Some(((cx - x).pow(2) + (cy - y).pow(2), k))
                    }
                    Way::Crash(_) => None,
                })
                .min()
                .filter(|n| n.0 <= 45 * 45)
                .map(|n| n.1)
        };
        let Some(w) = pad.or_else(near).and_then(|k| self.way(k)) else {
            return Reply::Same;
        };
        self.go(w);
        if self.tablet() && self.turn == 1 {
            if let Some(w) = self.think() {
                self.go(w);
            }
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.begun() {
            return Reply::Same;
        }
        let (seats, map) = match n {
            0 => ((self.seats + 1) % SEATS.len(), self.map),
            1 => (self.seats, (self.map + 1) % MAPS.len()),
            _ => return Reply::Same,
        };
        *self = Race::new(self.level, seats, map, self.rng.state());
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let free = !self.begun();
        vec![
            GameButton::new(SEATS[self.seats]).enabled(free),
            GameButton::new("Other track").enabled(free),
        ]
    }

    fn status(&self) -> String {
        if self.over {
            return "Over the line!".into();
        }
        let c = self.cars[self.turn];
        let speed = c.vx.abs().max(c.vy.abs());
        let crash = self.crashed[self.turn];
        let who = if self.tablet() {
            String::new()
        } else {
            format!("{}: ", name(self.turn, false))
        };
        if crash {
            format!("{who}Bump! Off the road. Start again.")
        } else {
            format!("{who}Speed {speed}. Tap an arrow.")
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over {
            return None;
        }
        let w = self.winners();
        let turns = self.trails[0].len().saturating_sub(1);
        if self.tablet() {
            return Some(match w.as_slice() {
                [0] => Outcome::won(format!("Round the track in {turns} turns!")),
                [_] => Outcome::lost("The tablet was first over the line."),
                _ => Outcome::draw("Both over the line, side by side!"),
            });
        }
        let first = w.first().copied().unwrap_or(0);
        Some(if w.len() > 1 {
            Outcome::draw("Over the line side by side!").uncounted()
        } else {
            let title = [
                "Circle wins!",
                "Square wins!",
                "Triangle wins!",
                "Star wins!",
            ];
            Outcome::won(format!("Round the track in {turns} turns."))
                .title(title[first.min(3)])
                .uncounted()
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            map: self.map,
            seats: self.seats,
            cars: self.cars.clone(),
            trails: self.trails.clone(),
            home: self.home.clone(),
            crashed: self.crashed.clone(),
            turn: self.turn,
            over: self.over,
            level: self.level,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A racing car from the side.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x as f32 + x * s, r.y as f32 + y * s);
    let body = [
        at(4.0, 66.0),
        at(8.0, 50.0),
        at(34.0, 46.0),
        at(46.0, 32.0),
        at(62.0, 32.0),
        at(68.0, 48.0),
        at(94.0, 56.0),
        at(96.0, 66.0),
    ];
    fill(c, &Path::poly(&body, true), INK);
    stroke(
        c,
        &Path::line(at(6.0, 34.0), at(22.0, 34.0)),
        Stroke::round(7.0 * s),
        INK,
    );
    stroke(
        c,
        &Path::line(at(13.0, 34.0), at(15.0, 50.0)),
        Stroke::round(5.0 * s),
        INK,
    );
    for x in [25.0, 76.0] {
        let (x, y) = at(x, 68.0);
        fill(c, &Path::circle(x, y, 17.0 * s), PAPER);
        fill(c, &Path::circle(x, y, 14.0 * s), INK);
        fill(c, &Path::circle(x, y, 5.0 * s), PAPER);
    }
    for k in 0..6 {
        let (x, y) = at(4.0 + k as f32 * 16.0, 88.0);
        let d = (8.0 * s) as i32;
        block(c, Rect::new(x as i32, y as i32, d, (4.0 * s) as i32), INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_track_is_whole_and_leaves_room_for_the_arrows() {
        for (m, map) in MAPS.iter().enumerate() {
            assert!(map.iter().all(|r| r.len() == N));
            for y in 7..13 {
                for x in 7..13 {
                    assert!(!road(m, x, y), "track {m}: {x},{y}");
                }
            }
            let d = distances(m);
            for y in 0..N as i32 {
                for x in 0..N as i32 {
                    let at = d[y as usize * N + x as usize];
                    assert_eq!(at != FAR, road(m, x, y), "track {m}: {x},{y}");
                }
            }
            // Behind the line it is all the way round.
            let r = Race::new(0, 3, m, 1);
            assert_eq!(r.cars.len(), 4);
            for c in &r.cars {
                assert!(d[c.y as usize * N + c.x as usize] > 30, "track {m}");
            }
        }
    }

    #[test]
    fn a_car_speeds_up_crashes_and_does_not_cheat_at_the_line() {
        let car = |x, y, vx, vy| Car { x, y, vx, vy };
        assert_eq!(
            drive(0, car(10, 0, 0, 0), 1, 0),
            Way::Fine(car(11, 0, 1, 0))
        );
        assert_eq!(
            drive(0, car(11, 0, 1, 0), 1, 1),
            Way::Fine(car(13, 1, 2, 1))
        );
        assert_eq!(
            drive(0, car(10, 0, 0, 0), -1, 0),
            Way::Crash(car(10, 0, 0, 0))
        );
        assert_eq!(
            drive(0, car(15, 0, 3, 0), 0, 0),
            Way::Crash(car(17, 0, 0, 0))
        );
        assert_eq!(
            drive(0, car(8, 1, 3, 0), 0, 0),
            Way::Home(car(11, 1, 3, 0), 1)
        );
        // Out at the inner side of a bend.
        assert_eq!(drive(0, car(3, 3, 0, 0), 1, 1), Way::Crash(car(3, 3, 0, 0)));
    }

    /// A player who drives like the tablet of that level.
    fn race(level: usize, other: usize, map: usize, seed: u64) -> (Vec<usize>, usize) {
        let mut g = Race::new(level, 1, map, seed);
        let mut n = 0;
        while !g.over {
            g.level = if g.turn == 0 { other } else { level };
            let w = g.think().unwrap();
            g.go(w);
            n += 1;
            assert!(n < 400, "track {map}, level {level}");
        }
        (g.winners(), n / 2)
    }

    #[test]
    fn the_tablet_comes_home_on_every_track_and_hard_is_faster() {
        for map in 0..MAPS.len() {
            let turns: Vec<usize> = (0..3).map(|l| race(l, l, map, 7).1).collect();
            assert!(turns[0] > turns[1] && turns[1] > turns[2], "{turns:?}");
            assert!(turns[2] < 30, "{turns:?}");
        }
    }

    #[test]
    fn a_game_by_taps_ends_and_can_be_loaded_all_the_way() {
        for seats in 0..4 {
            let mut g = Race::new(1, seats, seats % 3, 4);
            let mut n = 0;
            while g.outcome().is_none() {
                let w = g.think().unwrap();
                let k = (0..9).find(|&k| g.way(k) == Some(w)).unwrap();
                let (x, y) = arrow(k).centre();
                assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
                assert!(Race::load(g.save()).is_some(), "{}", g.save());
                n += 1;
                assert!(n < 400);
            }
        }
    }
}

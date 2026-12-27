//! Paper soccer: one ball, one line at a time. A ball that comes to a line
//! or to the edge bounces, and the same side goes on. The rules are the
//! ones of the pencil game; OpenMove (MIT, see `THIRD_PARTY.md`) has it too.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, ring};
use super::duel::{best, Duel, Skill, WIN};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::text::{text_centre, text_mid, text_right};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "soccer",
    name: "Paper soccer",
    rule: "One ball, one line at a time, into the goal.",
    how_to: "Tap a ring next to the ball, or drag the ball there: it leaves a line. \
             No line can be used twice. \
             When the ball comes to a line or to the edge it bounces, and you go again. \
             Bring it into the goal the other side guards.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Soccer::new(level, seed)),
    load: |v| Soccer::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 200,
        slips: 4,
    },
    Skill {
        depth: 3,
        boards: 900,
        slips: 1,
    },
    Skill {
        depth: 8,
        boards: 5000,
        slips: 0,
    },
];

/// Points across and down; the first and the last row are in the goals.
const W: usize = 9;
const H: usize = 13;
const START: usize = 6 * W + 4;

/// Up, then round to the right.
const WAYS: [(i32, i32); 8] = [
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
];

#[derive(Debug, Clone)]
struct Pitch {
    /// Of each point the ways that are used or closed.
    shut: [u8; W * H],
    /// Points where the ball bounces.
    hard: [bool; W * H],
    ball: usize,
    turn: usize,
    /// The ball just bounced.
    again: bool,
}

fn next(i: usize, way: usize) -> Option<usize> {
    let (dx, dy) = WAYS[way];
    let (x, y) = ((i % W) as i32 + dx, (i / W) as i32 + dy);
    let inside = (0..W as i32).contains(&x) && (0..H as i32).contains(&y);
    inside.then(|| y as usize * W + x as usize)
}

/// The pitch without the goals.
fn grass(i: usize) -> bool {
    (1..H - 1).contains(&(i / W))
}

/// The points in the goals: the mouth is two squares wide.
fn goal(i: usize) -> bool {
    !grass(i) && (3..=5).contains(&(i % W))
}

fn edge(i: usize) -> bool {
    let (x, y) = (i % W, i / W);
    let mouth = x == 4;
    grass(i) && (x == 0 || x == W - 1 || ((y == 1 || y == H - 2) && !mouth))
}

impl Pitch {
    fn new() -> Pitch {
        let mut p = Pitch {
            shut: [0; W * H],
            hard: [false; W * H],
            ball: START,
            turn: 0,
            again: false,
        };
        for i in 0..W * H {
            p.hard[i] = edge(i) || i == START;
            for way in 0..8 {
                let open = next(i, way).is_some_and(|n| {
                    let along = |a: usize, b: usize| edge(a) && edge(b);
                    // Along the edge there is no way, nor along the goal line.
                    let straight = way % 2 == 0;
                    let line = straight
                        && (along(i, n)
                            || (i / W == n / W && (i / W == 1 || i / W == H - 2))
                            || (i % W == n % W && (i % W == 0 || i % W == W - 1)));
                    let post = straight && goal(n) && i % W != 4;
                    grass(i) && (grass(n) || goal(n)) && !line && !post
                });
                if !open {
                    p.shut[i] |= 1 << way;
                }
            }
        }
        p
    }

    fn open(&self, way: usize) -> bool {
        self.shut[self.ball] & 1 << way == 0
    }

    /// Who won, if the ball is in a goal or cannot move.
    fn winner(&self) -> Option<usize> {
        if goal(self.ball) {
            return Some(usize::from(self.ball / W != 0));
        }
        (self.shut[self.ball] == 0xff).then_some(1 - self.turn)
    }
}

impl Duel for Pitch {
    type Move = usize;
    fn side(&self) -> usize {
        self.turn
    }
    fn moves(&self) -> Vec<usize> {
        // Towards the other goal first.
        let order = if self.turn == 0 {
            [0, 1, 7, 2, 6, 3, 5, 4]
        } else {
            [4, 5, 3, 6, 2, 7, 1, 0]
        };
        order.into_iter().filter(|&w| self.open(w)).collect()
    }
    fn play(&mut self, way: usize) {
        let Some(to) = next(self.ball, way) else {
            return;
        };
        self.shut[self.ball] |= 1 << way;
        self.shut[to] |= 1 << ((way + 4) % 8);
        self.ball = to;
        self.again = self.hard[to];
        self.hard[to] = true;
        if !self.again {
            self.turn = 1 - self.turn;
        }
    }
    fn over(&self) -> bool {
        self.winner().is_some()
    }
    fn worth(&self, me: usize) -> i32 {
        if let Some(w) = self.winner() {
            return if w == me { WIN } else { -WIN };
        }
        // Steps to each goal, a little more from the side.
        let (x, y) = ((self.ball % W) as i32, (self.ball / W) as i32);
        let side = (x - 4).abs();
        let to = |rows: i32| rows.max(side - 1) * 10 + side * 2;
        let v = to(H as i32 - 1 - y) - to(y);
        if me == 0 {
            v
        } else {
            -v
        }
    }
    fn loud(&self) -> Vec<usize> {
        if self.again {
            self.moves()
        } else {
            Vec::new()
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    /// The ways the ball took, from the middle.
    ways: Vec<u8>,
    level: usize,
    two: bool,
    rng: u64,
}

pub struct Soccer {
    p: Pitch,
    /// Every way and who sent the ball there.
    ways: Vec<(u8, u8)>,
    level: usize,
    two: bool,
    rng: Rng,
}

const CELL: i32 = 108;
const LEFT: i32 = BOARD.x + (BOARD.w - 8 * CELL) / 2;
const TOP: i32 = BOARD.y + 34;

fn at(i: usize) -> (i32, i32) {
    (LEFT + (i % W) as i32 * CELL, TOP + (i / W) as i32 * CELL)
}

impl Soccer {
    pub fn new(level: usize, seed: u64) -> Soccer {
        Soccer {
            p: Pitch::new(),
            ways: Vec::new(),
            level: level.min(2),
            two: false,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Soccer> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let mut g = Soccer::new(s.level, 0);
        (g.two, g.rng) = (s.two, Rng::new(s.rng));
        for w in s.ways {
            if w > 7 || g.p.over() || !g.p.open(usize::from(w)) {
                return None;
            }
            g.kick(usize::from(w));
        }
        let waits = !g.two && g.p.turn == 1 && !g.p.over();
        (!waits).then_some(g)
    }

    fn kick(&mut self, way: usize) {
        self.ways.push((way as u8, self.p.turn as u8));
        self.p.play(way);
    }

    fn names(&self) -> [&'static str; 2] {
        if self.two {
            ["Black", "White"]
        } else {
            ["You", "Tablet"]
        }
    }
}

/// The badge of a side.
fn badge(c: &mut Canvas, x: i32, y: i32, who: usize) {
    if who == 0 {
        disc(c, x, y, 26, INK);
    } else {
        ring(c, x, y, 26, 8, INK);
    }
}

impl Game for Soccer {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        for i in 0..W * H {
            let (x, y) = at(i);
            if grass(i) {
                disc(c, x, y, 5, INK);
            }
        }
        // The edge and the goals.
        let pt = |x: usize, y: usize| at(y * W + x);
        let round = [
            pt(3, 1),
            pt(0, 1),
            pt(0, H - 2),
            pt(3, H - 2),
            pt(3, H - 1),
            pt(5, H - 1),
            pt(5, H - 2),
            pt(W - 1, H - 2),
            pt(W - 1, 1),
            pt(5, 1),
            pt(5, 0),
            pt(3, 0),
        ];
        let round: Vec<(f32, f32)> = round.map(|(x, y)| (x as f32, y as f32)).into();
        stroke(c, &Path::poly(&round, true), Stroke::round(11.0), INK);
        // Who scores where.
        let [a, b] = self.names();
        for (who, s, y) in [(0, a, pt(0, 0).1 + 44), (1, b, pt(0, H - 1).1 - 44)] {
            let x = LEFT + 26;
            badge(c, x, y, who);
            let on = self.p.turn == who && !self.p.over();
            let wide = text_mid(
                f,
                c,
                Face::SerifBold,
                44.0,
                (x + 44) as f32,
                y as f32,
                s,
                INK,
            );
            if on {
                block(c, Rect::new(x + 44, y + 32, wide as i32, 6), INK);
            }
            let right = pt(W - 1, 0).0 as f32;
            let say = if s == "You" {
                "score here"
            } else {
                "scores here"
            };
            text_right(
                f,
                c,
                Face::Serif,
                38.0,
                right,
                (y - 26) as f32,
                50.0,
                say,
                INK,
            );
        }
        let mut i = START;
        for &(way, who) in &self.ways {
            let Some(n) = next(i, usize::from(way)) else {
                break;
            };
            line(c, at(i), at(n), if who == 0 { 12 } else { 5 }, INK);
            i = n;
        }
        if !self.p.over() {
            for w in self.p.moves() {
                if let Some(n) = next(self.p.ball, w) {
                    let (x, y) = at(n);
                    disc(c, x, y, 20, PAPER);
                    ring(c, x, y, 19, 6, INK);
                }
            }
        }
        let (x, y) = at(self.p.ball);
        disc(c, x, y, 33, PAPER);
        ball(c, x as f32, y as f32, 30.0);
        if self.p.over() {
            let mid = pt(4, 6);
            let s = if goal(self.p.ball) { "Goal!" } else { "Stuck!" };
            let r = Rect::new(mid.0 - 190, mid.1 - 70, 380, 140);
            block(c, r, PAPER);
            let y = r.y as f32 + 15.0;
            text_centre(f, c, Face::SerifBold, 96.0, mid.0 as f32, y, 110.0, s, INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.p.over() {
            return Reply::Same;
        }
        let way = self.p.moves().into_iter().find(|&w| {
            next(self.p.ball, w).is_some_and(|n| {
                let (px, py) = at(n);
                (x - px).abs() <= CELL / 2 && (y - py).abs() <= CELL / 2
            })
        });
        let Some(way) = way else {
            return Reply::Same;
        };
        self.kick(way);
        while !self.two && self.p.turn == 1 && !self.p.over() {
            let Some(w) = best(&self.p, SKILL[self.level], &mut self.rng) else {
                break;
            };
            self.kick(w);
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || !self.ways.is_empty() {
            return Reply::Same;
        }
        self.two = !self.two;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Two players")
            .on(self.two)
            .enabled(self.ways.is_empty())]
    }

    fn status(&self) -> String {
        if self.p.over() {
            return "The game is over.".into();
        }
        let bounced = self.p.again && self.ways.last().is_some();
        match (self.two, bounced) {
            (false, true) => "It bounced! Kick again.".into(),
            (false, false) => "Your kick, to the top goal.".into(),
            (true, b) => {
                let who = self.names()[self.p.turn];
                let s = if b {
                    "it bounced, kick again"
                } else {
                    "your kick"
                };
                format!("{who}, {s}.")
            }
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        let w = self.p.winner()?;
        let stuck = !goal(self.p.ball);
        Some(match (self.two, w, stuck) {
            (false, 0, false) => Outcome::won("Goal! What a shot."),
            (false, 0, true) => Outcome::won("The tablet has no way to go."),
            (false, _, false) => Outcome::lost("The ball is in your goal."),
            (false, _, true) => Outcome::lost("The ball could not go anywhere."),
            (true, w, _) => Outcome::won(if stuck {
                "The other side is stuck."
            } else {
                "Goal! Well played, both."
            })
            .title(if w == 0 { "Black wins!" } else { "White wins!" })
            .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            ways: self.ways.iter().map(|w| w.0).collect(),
            level: self.level,
            two: self.two,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A ball with a black patch in the middle and lines to its rim.
fn ball(c: &mut Canvas, x: f32, y: f32, r: f32) {
    fill(c, &Path::circle(x, y, r), INK);
    fill(c, &Path::circle(x, y, r * 0.86), PAPER);
    let at = |k: f32, r: f32| {
        let t = k * std::f32::consts::TAU / 5.0;
        (x + r * t.sin(), y - r * t.cos())
    };
    let patch: Vec<(f32, f32)> = (0..5).map(|k| at(k as f32, r * 0.42)).collect();
    fill(c, &Path::poly(&patch, true), INK);
    for k in 0..5 {
        let l = Path::line(at(k as f32, r * 0.42), at(k as f32, r * 0.88));
        stroke(c, &l, Stroke::round((r * 0.12).max(3.0)), INK);
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x as f32 + x * s, r.y as f32 + y * s);
    let post = Path::poly(
        &[at(8.0, 60.0), at(8.0, 10.0), at(92.0, 10.0), at(92.0, 60.0)],
        false,
    );
    stroke(c, &post, Stroke::round(8.0 * s), INK);
    for k in 1..5 {
        let x = 8.0 + 16.8 * k as f32;
        stroke(
            c,
            &Path::line(at(x, 10.0), at(x, 40.0)),
            Stroke::round(2.5 * s),
            INK,
        );
    }
    for y in [22.0, 34.0] {
        stroke(
            c,
            &Path::line(at(8.0, y), at(92.0, y)),
            Stroke::round(2.5 * s),
            INK,
        );
    }
    let (x, y) = at(50.0, 68.0);
    fill(c, &Path::circle(x, y, 33.0 * s), PAPER);
    ball(c, x, y, 28.0 * s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(p: &mut Pitch, ways: &[usize]) {
        for &w in ways {
            assert!(p.open(w), "{w} at {}", p.ball);
            p.play(w);
        }
    }

    #[test]
    fn the_ball_bounces_at_lines_and_at_the_edge_and_scores() {
        let mut p = Pitch::new();
        go(&mut p, &[0]);
        assert_eq!((p.turn, p.again), (1, false));
        assert!(!p.open(4), "no line twice");
        go(&mut p, &[2, 5]);
        // Back at the start: a bounce for the first side.
        assert_eq!((p.ball, p.turn, p.again), (START, 0, true));
        // Straight up from there the way is used.
        assert!(!p.open(0) && p.open(7));
        let mut p = Pitch::new();
        go(&mut p, &[0, 0, 0, 0]);
        assert_eq!(p.ball / W, 2);
        go(&mut p, &[0]);
        assert_eq!((p.again, p.over()), (false, false), "the mouth is open");
        go(&mut p, &[1]);
        assert_eq!(p.winner(), Some(0));
        let mut p = Pitch::new();
        go(&mut p, &[2, 2, 2, 2]);
        assert!(p.again && !p.open(0) && !p.open(2) && !p.open(4) && p.open(6 + 1));
    }

    #[test]
    fn posts_and_corners_are_closed() {
        let p = Pitch::new();
        let post = W + 3;
        assert!(edge(post) && !edge(W + 4) && goal(4) && !goal(2));
        let open = |i: usize| (0..8).filter(|w| p.shut[i] & 1 << w == 0).count();
        // Into the goal and three ways down.
        assert_eq!(open(post), 4);
        assert_eq!(open(W), 1, "a corner has one way");
        assert_eq!(open(W + 4), 6);
    }

    #[test]
    fn every_game_ends_and_harder_wins_more() {
        let mut won = [0; 3];
        for (level, won) in won.iter_mut().enumerate() {
            for seed in 0..40 {
                let mut g = Soccer::new(level, seed);
                let mut rng = Rng::new(seed + 9);
                let mut n = 0;
                while !g.p.over() {
                    // The player looks two lines ahead.
                    let me = Skill {
                        depth: 2,
                        boards: 300,
                        slips: 1,
                    };
                    let w = best(&g.p, me, &mut rng).unwrap();
                    let (x, y) = at(next(g.p.ball, w).unwrap());
                    assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
                    assert!(Soccer::load(g.save()).is_some());
                    n += 1;
                    assert!(n < 200);
                }
                *won += i32::from(g.p.winner() == Some(1));
            }
        }
        assert!(won[0] < won[1] && won[1] < won[2], "{won:?}");
        assert!(won[0] < 20 && won[2] > 25, "{won:?}");
    }
}

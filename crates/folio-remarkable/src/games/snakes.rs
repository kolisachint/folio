//! Snakes and ladders for one to four: pure luck and no reading. The rules
//! follow PaperGames (MIT, see `THIRD_PARTY.md`); the boards are Folio's.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, line, Grid};
use super::party::{die, name, seats, token, SEATS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::text::{text_centre, text_mid};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "snakes",
    name: "Snakes and ladders",
    rule: "Be the first at the flag.",
    how_to: "Tap the die to roll it. Your counter walks that many squares. \
             A ladder takes you up, and a snake’s head takes you down. \
             The first to reach the flag wins.",
    levels: &["Short", "Long"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Snakes::new(level, seed)),
    load: |v| Snakes::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

struct Course {
    side: usize,
    /// From the lower square to the higher one.
    ladders: &'static [(usize, usize)],
    /// From the head down to the tail.
    snakes: &'static [(usize, usize)],
}

const COURSES: [Course; 2] = [
    Course {
        side: 6,
        ladders: &[(3, 15), (8, 17), (20, 32)],
        snakes: &[(19, 6), (28, 14), (34, 23)],
    },
    Course {
        side: 10,
        ladders: &[
            (4, 25),
            (9, 31),
            (21, 42),
            (28, 73),
            (51, 72),
            (63, 81),
            (71, 91),
        ],
        snakes: &[
            (19, 2),
            (38, 18),
            (54, 34),
            (64, 36),
            (75, 46),
            (87, 67),
            (93, 89),
            (96, 78),
            (98, 83),
        ],
    },
];

impl Course {
    fn last(&self) -> usize {
        self.side * self.side
    }
    fn grid(&self) -> Grid {
        Grid::fit(
            Rect::new(BOARD.x, BOARD.y, BOARD.w, 1126),
            self.side,
            self.side,
        )
    }
    /// The place of square `n` (1 at the bottom left, then to and fro).
    fn cell(&self, n: usize) -> Rect {
        let (row, k) = ((n - 1) / self.side, (n - 1) % self.side);
        let col = if row % 2 == 0 { k } else { self.side - 1 - k };
        self.grid().cell(col, self.side - 1 - row)
    }
    fn jump(&self, n: usize) -> Option<usize> {
        let all = self.ladders.iter().chain(self.snakes);
        all.into_iter().find(|j| j.0 == n).map(|j| j.1)
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    seats: usize,
    at: Vec<usize>,
    turn: usize,
    die: u8,
    /// Who rolled last, from where, and where the die led before a jump.
    told: Option<(usize, usize, usize)>,
    rng: u64,
}

pub struct Snakes {
    level: usize,
    seats: usize,
    /// Squares of the players; 0 is beside the board.
    at: Vec<usize>,
    turn: usize,
    die: u8,
    told: Option<(usize, usize, usize)>,
    rng: Rng,
}

const DIE: Rect = Rect::new(BOARD.x + 510, BOARD.y + 1142, 220, 220);

impl Snakes {
    pub fn new(level: usize, seed: u64) -> Snakes {
        Snakes {
            level: level.min(1),
            seats: 0,
            at: vec![0; 2],
            turn: 0,
            die: 0,
            told: None,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Snakes> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let last = COURSES.get(s.level)?.last();
        let n = seats(s.seats).0;
        let odd = s.seats >= SEATS.len()
            || s.at.len() != n
            || s.at.iter().any(|&a| a > last)
            || s.turn >= n
            || s.die > 6
            || (s.die == 0) != s.told.is_none()
            || s.told
                .is_some_and(|(w, a, b)| w >= n || a > last || b > last || b == 0);
        (!odd).then_some(Snakes {
            level: s.level,
            seats: s.seats,
            at: s.at,
            turn: s.turn,
            die: s.die,
            told: s.told,
            rng: Rng::new(s.rng),
        })
    }

    fn course(&self) -> &'static Course {
        &COURSES[self.level]
    }

    fn winner(&self) -> Option<usize> {
        self.at.iter().position(|&a| a == self.course().last())
    }

    fn tablet(&self) -> bool {
        seats(self.seats).1
    }

    fn roll(&mut self) {
        self.die = self.rng.below(6) as u8 + 1;
        let from = self.at[self.turn];
        // What is over the flag is not lost: it is still the flag.
        let to = (from + usize::from(self.die)).min(self.course().last());
        self.told = Some((self.turn, from, to));
        self.at[self.turn] = self.course().jump(to).unwrap_or(to);
        if self.winner().is_none() {
            self.turn = (self.turn + 1) % self.at.len();
        }
    }
}

fn ladder(c: &mut Canvas, a: (i32, i32), b: (i32, i32), w: f32) {
    let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let n = dx.hypot(dy).max(1.0);
    let (ox, oy) = (-dy / n * w, dx / n * w);
    let rail = |s: f32| {
        let p = |q: (i32, i32)| (q.0 as f32 + s * ox, q.1 as f32 + s * oy);
        Path::line(p(a), p(b))
    };
    let thick = w / 4.0;
    for s in [-1.0, 1.0] {
        stroke(c, &rail(s), Stroke::round(thick + 7.0), PAPER);
    }
    let rungs = (n / (w * 1.5)) as i32;
    for k in 1..rungs {
        let t = k as f32 / rungs as f32;
        let (x, y) = (a.0 as f32 + dx * t, a.1 as f32 + dy * t);
        stroke(
            c,
            &Path::line((x - ox, y - oy), (x + ox, y + oy)),
            Stroke::round(thick * 0.8),
            INK,
        );
    }
    for s in [-1.0, 1.0] {
        stroke(c, &rail(s), Stroke::round(thick), INK);
    }
}

/// A snake from its head at `a` to its tail at `b`.
fn snake(c: &mut Canvas, a: (i32, i32), b: (i32, i32), w: f32) {
    let (ax, ay) = (a.0 as f32, a.1 as f32);
    let (dx, dy) = (b.0 as f32 - ax, b.1 as f32 - ay);
    let n = dx.hypot(dy).max(1.0);
    let (ox, oy) = (-dy / n, dx / n);
    let waves = (n / (w * 7.0)).round().max(1.0);
    let steps = 48;
    let at = |k: i32| {
        let t = k as f32 / steps as f32;
        let s = (t * waves * std::f32::consts::TAU).sin() * w * 1.1 * (1.0 - t * 0.4);
        (ax + dx * t + ox * s, ay + dy * t + oy * s)
    };
    let points: Vec<(f32, f32)> = (0..=steps).map(at).collect();
    let body = Path::poly(&points, false);
    stroke(c, &body, Stroke::round(w + 7.0), PAPER);
    stroke(c, &body, Stroke::round(w), INK);
    // Its back has white spots.
    for k in (5..steps - 4).step_by(4) {
        let p = at(k);
        fill(c, &Path::circle(p.0, p.1, w * 0.2), PAPER);
    }
    fill(c, &Path::circle(ax, ay, w * 1.0 + 3.0), PAPER);
    fill(c, &Path::circle(ax, ay, w * 0.95), INK);
    for s in [-1.0, 1.0] {
        let e = (ax + ox * s * w * 0.4, ay + oy * s * w * 0.4);
        fill(c, &Path::circle(e.0, e.1, w * 0.22), PAPER);
    }
}

pub(super) fn flag(c: &mut Canvas, r: Rect) {
    let s = r.w.min(r.h);
    let (x, y) = (r.x + s * 3 / 10, r.y + s * 2 / 10);
    let points = [(0, 0), (s / 2, s * 17 / 100), (0, s * 34 / 100)];
    let points = points.map(|(dx, dy)| ((x + dx) as f32, (y + dy) as f32));
    fill(c, &Path::poly(&points, true), INK);
    line(c, (x, y), (x, r.y + s * 8 / 10), (s / 16).max(4), INK);
}

impl Game for Snakes {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let course = self.course();
        let g = course.grid();
        g.lines(c, 3, 8);
        let last = course.last();
        for n in 1..=last {
            let r = course.cell(n);
            if n == last {
                flag(c, r);
                continue;
            }
            let px = if self.level == 0 { 40.0 } else { 26.0 };
            let (x, y) = ((r.x + 10) as f32, (r.y + 6) as f32 + px * 0.6);
            text_mid(f, c, Face::Sans, px, x, y, &n.to_string(), INK);
        }
        let w = g.cell as f32;
        for &(a, b) in course.ladders {
            let (a, b) = (course.cell(a).centre(), course.cell(b).centre());
            ladder(c, a, b, w * 0.17);
        }
        for &(a, b) in course.snakes {
            snake(
                c,
                course.cell(a).centre(),
                course.cell(b).centre(),
                w * 0.17,
            );
        }
        // Where the last one came from.
        if let Some((_, from, _)) = self.told {
            if from > 0 {
                let (x, y) = course.cell(from).centre();
                let r = Path::circle(x as f32, y as f32, w * 0.3);
                stroke(c, &r, Stroke::round(11.0), PAPER);
                stroke(c, &r, Stroke::dashed(5.0, 14.0, 12.0), INK);
            }
        }
        // Several on one square stand side by side.
        let r = g.cell * 30 / 100;
        for (p, &n) in self.at.iter().enumerate().filter(|(_, &n)| n > 0) {
            let with: Vec<usize> = (0..self.at.len()).filter(|&q| self.at[q] == n).collect();
            let k = with.iter().position(|&q| q == p).unwrap_or(0) as i32;
            let (x, y) = course.cell(n).centre();
            let (dx, dy) = match with.len() {
                1 => (0, 0),
                _ => ((k % 2 * 2 - 1) * r * 3 / 4, (k / 2 * 2 - 1) * r * 3 / 4),
            };
            token(
                c,
                x + dx,
                y + dy,
                if with.len() == 1 { r } else { r * 3 / 4 },
                p,
            );
        }
        // Who plays, and the die in the middle.
        let over = self.winner().is_some();
        for p in 0..self.at.len() {
            let x = [110, 330, 850, 1070][if self.at.len() == 2 { p * 2 } else { p }] + BOARD.x;
            let y = BOARD.y + 1220;
            if p == self.turn && !over {
                block(c, Rect::new(x - 95, BOARD.y + 1146, 190, 208), INK);
                block(c, Rect::new(x - 87, BOARD.y + 1154, 174, 192), PAPER);
            }
            token(c, x, y, 52, p);
            let s = name(p, self.tablet());
            let y = y as f32 + 62.0;
            text_centre(f, c, Face::SansBold, 32.0, x as f32, y, 44.0, s, INK);
        }
        die(c, DIE, self.die);
        if self.die == 0 {
            centred(f, c, DIE, Face::SansBold, 54.0, "Roll", INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if !DIE.grow(30).contains(x, y) || self.winner().is_some() {
            return Reply::Same;
        }
        self.roll();
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.told.is_some() {
            return Reply::Same;
        }
        self.seats = (self.seats + 1) % SEATS.len();
        self.at = vec![0; seats(self.seats).0];
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new(SEATS[self.seats]).enabled(self.told.is_none())]
    }

    fn status(&self) -> String {
        let t = self.tablet();
        let next = match (t, self.turn) {
            (true, 0) => "Your roll.".to_string(),
            (true, _) => "Roll for the tablet.".to_string(),
            (false, p) => format!("{}, roll.", name(p, false)),
        };
        let Some((who, _, to)) = self.told else {
            return format!("{next} Tap the die.");
        };
        let what = match self.course().jump(to) {
            Some(n) if n > to => " Up the ladder!",
            Some(_) => " Down the snake!",
            None => "",
        };
        if self.winner().is_some() {
            return "At the flag!".into();
        }
        format!("{}: {}.{what} {next}", name(who, t), self.die)
    }

    fn outcome(&self) -> Option<Outcome> {
        let w = self.winner()?;
        const WINS: [&str; 4] = [
            "Circle wins!",
            "Square wins!",
            "Triangle wins!",
            "Star wins!",
        ];
        Some(match (self.tablet(), w) {
            (true, 0) => Outcome::won("You were first at the flag!"),
            (true, _) => Outcome::lost("The tablet was first at the flag."),
            (false, w) => Outcome::won("First at the flag. Good game!")
                .title(WINS[w])
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            seats: self.seats,
            at: self.at.clone(),
            turn: self.turn,
            die: self.die,
            told: self.told,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w;
    let at = |x: i32, y: i32| (r.x + s * x / 100, r.y + s * y / 100);
    ladder(c, at(20, 95), at(38, 6), s as f32 * 0.09);
    snake(c, at(62, 16), at(86, 88), s as f32 * 0.10);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boards_are_sound() {
        for c in &COURSES {
            let mut ends: Vec<usize> = Vec::new();
            for &(a, b) in c.ladders {
                assert!(b > a && a > 1 && b < c.last());
                ends.extend([a, b]);
            }
            for &(a, b) in c.snakes {
                assert!(b < a && b > 1 && a < c.last());
                ends.extend([a, b]);
            }
            let n = ends.len();
            ends.sort_unstable();
            ends.dedup();
            assert_eq!(ends.len(), n, "no square is the end of two");
            // Every ladder and snake goes to another row.
            for &(a, b) in c.ladders.iter().chain(c.snakes) {
                assert_ne!((a - 1) / c.side, (b - 1) / c.side);
            }
        }
        assert_eq!(COURSES[0].cell(1).x, COURSES[0].cell(12).x);
    }

    #[test]
    fn a_game_ends_and_everybody_wins_sometimes() {
        for level in 0..2 {
            let mut wins = [0; 4];
            let mut rolls = 0;
            for seed in 0..80 {
                let mut g = Snakes::new(level, seed);
                for _ in 0..3 {
                    g.act(0);
                }
                let (x, y) = DIE.centre();
                while g.outcome().is_none() {
                    assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
                    rolls += 1;
                    assert!(rolls < 100_000);
                }
                wins[g.winner().unwrap()] += 1;
            }
            assert!(wins.iter().all(|&w| w > 5), "{wins:?}");
        }
    }
}

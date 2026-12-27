//! Build a beetle: roll the die and draw the part it shows. For one to four,
//! and nothing to read.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::centred;
use super::party::{die, name, seats, token, SEATS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::text_mid;
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "beetle",
    name: "Build a beetle",
    rule: "Be the first with a whole beetle.",
    how_to:
        "Tap the die to roll it. Each number is a part of the beetle: look at the row of parts. \
             The body comes first, and the head before the eyes and feelers. \
             A new part gives another roll.",
    levels: &["One beetle"],
    ready: true,
    icon,
    new: |_, seed| Box::new(Beetle::new(seed)),
    load: |v| Beetle::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// How many of each part a beetle has, by the number on the die: body, head,
/// pairs of legs, eyes, feelers, tail.
const NEED: [u8; 6] = [1, 1, 3, 2, 2, 1];

type Parts = [u8; 6];

/// Can a part with this number be added?
fn fits(p: &Parts, n: usize) -> bool {
    let body = p[0] > 0;
    let head = p[1] > 0;
    p[n] < NEED[n]
        && match n {
            0 => true,
            3 | 4 => head,
            _ => body,
        }
}

fn whole(p: &Parts) -> bool {
    *p == NEED
}

#[derive(Serialize, Deserialize)]
struct Saved {
    seats: usize,
    parts: Vec<Parts>,
    turn: usize,
    die: u8,
    /// The last roll: who, and whether it gave a part.
    told: Option<(usize, bool)>,
    rng: u64,
}

pub struct Beetle {
    seats: usize,
    parts: Vec<Parts>,
    turn: usize,
    die: u8,
    told: Option<(usize, bool)>,
    rng: Rng,
}

const DIE: Rect = Rect::new(BOARD.x + 520, BOARD.y + 1160, 200, 200);

impl Beetle {
    pub fn new(seed: u64) -> Beetle {
        Beetle {
            seats: 0,
            parts: vec![[0; 6]; 2],
            turn: 0,
            die: 0,
            told: None,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Beetle> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n = seats(s.seats).0;
        let bad = |p: &Parts| {
            let many = p.iter().zip(NEED).any(|(&a, b)| a > b);
            let loose = p[0] == 0 && p[1..].iter().any(|&a| a > 0);
            many || loose || p[1] == 0 && p[3] + p[4] > 0
        };
        let odd = s.seats >= SEATS.len()
            || s.parts.len() != n
            || s.parts.iter().any(bad)
            || s.turn >= n
            || s.die > 6
            || (s.die == 0) != s.told.is_none()
            || s.told.is_some_and(|(w, _)| w >= n);
        (!odd).then_some(Beetle {
            seats: s.seats,
            parts: s.parts,
            turn: s.turn,
            die: s.die,
            told: s.told,
            rng: Rng::new(s.rng),
        })
    }

    fn winner(&self) -> Option<usize> {
        self.parts.iter().position(whole)
    }
    fn tablet(&self) -> bool {
        seats(self.seats).1
    }

    fn roll(&mut self) {
        self.die = self.rng.below(6) as u8 + 1;
        let n = usize::from(self.die) - 1;
        let p = &mut self.parts[self.turn];
        let good = fits(p, n);
        self.told = Some((self.turn, good));
        if good {
            p[n] += 1;
        } else {
            self.turn = (self.turn + 1) % self.parts.len();
        }
    }
}

/// The beetle seen from above in a box of 100 x 100, head up. A part that is
/// missing is dashed when `plan`, and left out otherwise.
fn beetle(c: &mut Canvas, r: Rect, p: &Parts, plan: bool) {
    let s = r.w.min(r.h) as f32 / 100.0;
    let (ox, oy) = (
        r.x as f32 + (r.w as f32 - 100.0 * s) / 2.0,
        r.y as f32 + (r.h as f32 - 100.0 * s) / 2.0,
    );
    let at = |x: f32, y: f32| (ox + x * s, oy + y * s);
    let oval = |x: f32, y: f32, rx: f32, ry: f32| {
        let pts: Vec<(f32, f32)> = (0..60)
            .map(|k| {
                let t = k as f32 / 60.0 * std::f32::consts::TAU;
                at(x + rx * t.cos(), y + ry * t.sin())
            })
            .collect();
        Path::poly(&pts, true)
    };
    let thick = Stroke::round((2.6 * s).max(4.0));
    let dash = Stroke::dashed(3.0, 10.0, 9.0);
    let mut put = |path: Path, have: bool, black: bool| {
        if have {
            if black {
                fill(c, &path, INK);
            }
            stroke(c, &path, thick, INK);
        } else if plan {
            stroke(c, &path, dash, INK);
        }
    };
    for (k, y) in [48.0f32, 60.0, 72.0].into_iter().enumerate() {
        let have = usize::from(p[2]) > k;
        for side in [-1.0f32, 1.0] {
            let bend = (k as f32 - 1.0) * 9.0;
            let pts = [
                at(50.0 + side * 22.0, y),
                at(50.0 + side * 35.0, y + bend * 0.4 - 3.0),
                at(50.0 + side * 43.0, y + bend + 5.0),
            ];
            put(Path::poly(&pts, false), have, false);
        }
    }
    // The tail, under the body.
    let tail = [at(43.0, 82.0), at(50.0, 98.0), at(57.0, 82.0)];
    put(Path::poly(&tail, true), p[5] > 0, true);
    for (k, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        let pts = [
            at(50.0 + side * 5.0, 20.0),
            at(50.0 + side * 10.0, 9.0),
            at(50.0 + side * 18.0, 4.0),
        ];
        put(Path::poly(&pts, false), usize::from(p[4]) > k, false);
    }
    if p[1] > 0 {
        fill(c, &oval(50.0, 26.0, 13.0, 11.0), PAPER);
        stroke(c, &oval(50.0, 26.0, 13.0, 11.0), thick, INK);
    } else if plan {
        stroke(c, &oval(50.0, 26.0, 13.0, 11.0), dash, INK);
    }
    for (k, x) in [44.0f32, 56.0].into_iter().enumerate() {
        let eye = oval(x, 23.0, 2.6, 2.6);
        if usize::from(p[3]) > k {
            fill(c, &eye, INK);
        } else if plan {
            stroke(c, &eye, Stroke::round(2.0), INK);
        }
    }
    let body = oval(50.0, 60.0, 23.0, 25.0);
    if p[0] > 0 {
        fill(c, &body, PAPER);
        stroke(c, &body, thick, INK);
        stroke(c, &Path::line(at(50.0, 36.0), at(50.0, 84.0)), thick, INK);
        for (x, y) in [(39.0, 52.0), (61.0, 52.0), (38.0, 68.0), (62.0, 68.0)] {
            fill(c, &oval(x, y, 4.0, 4.0), INK);
        }
    } else if plan {
        stroke(c, &body, dash, INK);
    }
}

/// The part with this number alone, in a small picture.
fn part(c: &mut Canvas, r: Rect, n: usize) {
    let mut p = [0; 6];
    p[n] = NEED[n];
    // Each part is drawn where the whole beetle has it, but larger.
    let (x, y, w) = [
        (22, 32, 56),
        (34, 10, 32),
        (4, 30, 92),
        (36, 14, 18),
        (28, 0, 44),
        (38, 76, 24),
    ][n];
    let k = r.w * 100 / w;
    if n == 3 {
        // Two eyes.
        for dx in [r.w / 4, r.w * 3 / 4] {
            let (x, y) = ((r.x + dx) as f32, (r.y + r.h / 2) as f32);
            fill(c, &Path::circle(x, y, r.w as f32 * 0.13), INK);
        }
        return;
    }
    let big = Rect::new(r.x - x * k / 100, r.y - y * k / 100, k, k);
    beetle(c, big, &p, false);
}

impl Game for Beetle {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        // What each number gives.
        for n in 0..6 {
            let r = Rect::new(BOARD.x + 6 + n as i32 * 206, BOARD.y + 2, 196, 220);
            outline(c, r, 4, INK);
            die(c, Rect::new(r.x + 14, r.y + 14, 64, 64), n as u8 + 1);
            part(c, Rect::new(r.x + 66, r.y + 82, 116, 116), n);
        }
        let n = self.parts.len();
        let two = n == 2;
        for (p, parts) in self.parts.iter().enumerate() {
            let (w, h) = if two { (606, 880) } else { (606, 434) };
            let (col, row) = (p as i32 % 2, p as i32 / 2);
            let r = Rect::new(BOARD.x + col * 634, BOARD.y + 248 + row * 450, w, h);
            let on = p == self.turn && self.winner().is_none();
            outline(c, r, if on { 14 } else { 4 }, INK);
            token(c, r.x + 66, r.y + 66, 36, p);
            let s = name(p, self.tablet());
            let (x, y) = ((r.x + 116) as f32, (r.y + 66) as f32);
            text_mid(f, c, Face::SerifBold, 44.0, x, y, s, INK);
            let inner = if two {
                Rect::new(r.x + 24, r.y + 130, w - 48, h - 150)
            } else {
                Rect::new(r.x + 190, r.y + 24, w - 200, h - 44)
            };
            beetle(c, inner, parts, true);
        }
        die(c, DIE, self.die);
        if self.die == 0 {
            centred(f, c, DIE, Face::SansBold, 50.0, "Roll", INK);
        }
        if self.winner().is_none() {
            token(c, DIE.x - 120, DIE.y + 100, 60, self.turn);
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
        self.parts = vec![[0; 6]; seats(self.seats).0];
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
        if self.winner().is_some() {
            return "A whole beetle!".into();
        }
        const PARTS: [&str; 6] = ["body", "head", "two legs", "an eye", "a feeler", "tail"];
        match self.told {
            None => format!("{next} Tap the die."),
            Some((who, good)) => {
                let what = if good {
                    PARTS[usize::from(self.die).clamp(1, 6) - 1]
                } else {
                    "nothing new"
                };
                format!("{}: {}, {what}. {next}", name(who, t), self.die)
            }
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
            (true, 0) => Outcome::won("Your beetle is ready to crawl!"),
            (true, _) => Outcome::lost("The tablet’s beetle was ready first."),
            (false, w) => Outcome::won("What a fine beetle!")
                .title(WINS[w])
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            seats: self.seats,
            parts: self.parts.clone(),
            turn: self.turn,
            die: self.die,
            told: self.told,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    beetle(c, r, &NEED, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_come_in_order() {
        let mut p = [0; 6];
        assert_eq!((0..6).filter(|&n| fits(&p, n)).collect::<Vec<_>>(), [0]);
        p[0] = 1;
        assert_eq!(
            (0..6).filter(|&n| fits(&p, n)).collect::<Vec<_>>(),
            [1, 2, 5]
        );
        p[1] = 1;
        assert!(fits(&p, 3) && fits(&p, 4) && !fits(&p, 1));
        assert!(whole(&NEED));
    }

    #[test]
    fn a_game_is_not_too_long() {
        let mut rolls = Vec::new();
        for seed in 0..60 {
            let mut g = Beetle::new(seed);
            let mut n = 0;
            while g.outcome().is_none() {
                g.input(Input::Tap(DIE.centre().0, DIE.centre().1));
                assert!(Beetle::load(g.save()).is_some());
                n += 1;
            }
            rolls.push(n);
        }
        rolls.sort_unstable();
        assert!(rolls[30] < 80, "{rolls:?}");
    }
}

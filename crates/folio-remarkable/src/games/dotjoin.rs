//! Join the dots: from one number to the next, until a picture stands
//! there. Good for counting. The pictures were drawn for Folio.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, hoop, line};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, At, Path, Stroke};
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "dotjoin",
    name: "Join the dots",
    rule: "Count from dot to dot and see what it is.",
    how_to: "Start at dot 1 and go to 2, then to 3, and on. \
             Draw from dot to dot without lifting, or tap one after the other. \
             The last line closes by itself, and you see what it is.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Dots::new(level, seed)),
    load: |v| Dots::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// A picture on a square of 100: the dots in turn, and the lines and black
/// spots that come when it is done.
struct Shape {
    name: &'static str,
    dots: &'static [(i32, i32)],
    lines: &'static str,
    spots: &'static str,
}

const EASY: [Shape; 6] = [
    Shape {
        name: "A house",
        dots: &[(15, 90), (15, 48), (50, 14), (62, 26), (62, 12), (74, 12), (74, 38), (85, 48), (85, 90)],
        lines: "M42 90V64H58V90 M24 56H36V68H24Z M30 56V68 M24 62H36 M64 56H76V68H64Z M70 56V68 M64 62H76",
        spots: "",
    },
    Shape {
        name: "A star",
        dots: &[(50, 4), (61, 35), (94, 36), (68, 56), (77, 87), (50, 69), (23, 87), (32, 56), (6, 36), (39, 35)],
        lines: "M42 56Q50 64 58 56",
        spots: "M42 46a3 3 0 1 0 .1 0Z M58 46a3 3 0 1 0 .1 0Z",
    },
    Shape {
        name: "A fish",
        dots: &[(92, 50), (76, 34), (52, 28), (30, 42), (10, 26), (16, 50), (10, 74), (30, 58), (52, 72), (76, 66)],
        lines: "M64 38Q56 50 64 62 M50 42Q44 50 50 58",
        spots: "M78 43a3.5 3.5 0 1 0 .1 0Z",
    },
    Shape {
        name: "A boat",
        dots: &[(8, 68), (46, 68), (46, 12), (84, 58), (54, 58), (54, 68), (92, 68), (76, 90), (24, 90)],
        lines: "M4 96Q12 90 20 96T36 96T52 96T68 96T84 96T100 96",
        spots: "",
    },
    Shape {
        name: "A heart",
        dots: &[(50, 90), (22, 64), (8, 42), (10, 22), (26, 12), (42, 16), (50, 30), (58, 16), (74, 12), (90, 22), (92, 42), (78, 64)],
        lines: "M18 38Q18 24 28 22",
        spots: "",
    },
    Shape {
        name: "A mushroom",
        dots: &[(10, 50), (16, 28), (34, 12), (50, 8), (66, 12), (84, 28), (90, 50), (62, 52), (66, 90), (34, 90), (38, 52)],
        lines: "M30 28a6 6 0 1 0 .1 0Z M54 20a7 7 0 1 0 .1 0Z M74 32a5 5 0 1 0 .1 0Z",
        spots: "",
    },
];

const MEDIUM: [Shape; 6] = [
    Shape {
        name: "A fir tree",
        dots: &[(50, 6), (70, 32), (60, 32), (80, 58), (66, 58), (90, 82), (56, 82), (56, 96), (44, 96), (44, 82), (10, 82), (34, 58), (20, 58), (40, 32), (30, 32)],
        lines: "",
        spots: "M50 22a3 3 0 1 0 .1 0Z M42 46a3 3 0 1 0 .1 0Z M60 48a3 3 0 1 0 .1 0Z M34 72a3 3 0 1 0 .1 0Z M52 68a3 3 0 1 0 .1 0Z M70 72a3 3 0 1 0 .1 0Z",
    },
    Shape {
        name: "A rocket",
        dots: &[(50, 4), (62, 20), (68, 40), (68, 62), (86, 82), (66, 78), (60, 88), (40, 88), (34, 78), (14, 82), (32, 62), (32, 40), (38, 20)],
        lines: "M50 34a9 9 0 1 0 .1 0Z M44 91L46 98 M50 91V100 M56 91L54 98 M38 22H62",
        spots: "",
    },
    Shape {
        name: "A cat",
        dots: &[(16, 8), (36, 24), (50, 22), (64, 24), (84, 8), (88, 36), (90, 58), (80, 78), (62, 90), (50, 92), (38, 90), (20, 78), (10, 58), (12, 36)],
        lines: "M50 66Q50 74 40 74 M50 66Q50 74 60 74 M28 62L2 56 M28 68L4 72 M72 62L98 56 M72 68L96 72",
        spots: "M34 44a5 5 0 1 0 .1 0Z M66 44a5 5 0 1 0 .1 0Z M45 61H55L50 67Z",
    },
    Shape {
        name: "A car",
        dots: &[(6, 66), (8, 50), (24, 46), (36, 26), (66, 26), (80, 46), (94, 50), (96, 66), (86, 66), (82, 76), (74, 76), (70, 66), (32, 66), (28, 76), (20, 76), (16, 66)],
        lines: "M32 46L40 32H50V46Z M56 32H63L72 46H56Z M24 60a10 10 0 1 0 .1 0Z M78 60a10 10 0 1 0 .1 0Z",
        spots: "M24 67a3 3 0 1 0 .1 0Z M78 67a3 3 0 1 0 .1 0Z",
    },
    Shape {
        name: "An apple",
        dots: &[(50, 28), (64, 20), (80, 22), (90, 38), (90, 56), (80, 76), (66, 90), (50, 86), (34, 90), (20, 76), (10, 56), (10, 38), (20, 22), (36, 20)],
        lines: "M50 28Q50 14 56 6 M56 14Q66 2 78 8Q70 20 56 14Z M20 42Q20 32 28 30",
        spots: "",
    },
    Shape {
        name: "A duck",
        dots: &[(8, 38), (20, 33), (22, 20), (33, 10), (46, 13), (52, 26), (48, 40), (54, 50), (72, 52), (92, 40), (90, 62), (78, 80), (56, 88), (34, 84), (22, 70), (24, 54), (28, 44)],
        lines: "M46 62Q60 56 76 62Q66 78 48 72Z M2 92Q12 86 22 92T42 92T62 92T82 92T100 92",
        spots: "M36 20a3 3 0 1 0 .1 0Z",
    },
];

const HARD: [Shape; 6] = [
    Shape {
        name: "A castle",
        dots: &[(5, 92), (5, 18), (15, 18), (15, 28), (25, 28), (25, 18), (35, 18), (35, 48), (50, 36), (65, 48), (65, 18), (75, 18), (75, 28), (85, 28), (85, 18), (95, 18), (95, 92), (62, 92), (62, 74), (50, 64), (38, 74), (38, 92)],
        lines: "M20 28V4L34 9L20 14 M80 28V4L94 9L80 14",
        spots: "M17 40H23V50H17Z M77 40H83V50H77Z M17 64H23V74H17Z M77 64H83V74H77Z",
    },
    Shape {
        name: "A butterfly",
        dots: &[(50, 26), (60, 12), (76, 6), (90, 12), (94, 28), (88, 44), (72, 52), (86, 62), (88, 76), (78, 88), (64, 86), (54, 72), (50, 82), (46, 72), (36, 86), (22, 88), (12, 76), (14, 62), (28, 52), (12, 44), (6, 28), (10, 12), (24, 6), (40, 12)],
        lines: "M50 26V82 M50 26Q46 12 40 2 M50 26Q54 12 60 2 M76 20a8 8 0 1 0 .1 0Z M24 20a8 8 0 1 0 .1 0Z M72 66a6 6 0 1 0 .1 0Z M28 66a6 6 0 1 0 .1 0Z",
        spots: "",
    },
    Shape {
        name: "A dinosaur",
        dots: &[(6, 20), (16, 9), (28, 11), (34, 22), (34, 40), (42, 50), (56, 42), (70, 44), (80, 54), (97, 72), (82, 70), (76, 76), (76, 92), (64, 92), (64, 79), (46, 79), (46, 92), (34, 92), (34, 74), (26, 60), (22, 42), (20, 29), (9, 29)],
        lines: "M8 24Q14 26 18 23",
        spots: "M20 15a2.5 2.5 0 1 0 .1 0Z M44 60a3 3 0 1 0 .1 0Z M56 52a4 4 0 1 0 .1 0Z M68 56a3 3 0 1 0 .1 0Z",
    },
    Shape {
        name: "An elephant",
        dots: &[(10, 88), (5, 72), (7, 52), (13, 34), (26, 22), (40, 21), (52, 28), (67, 24), (82, 30), (92, 44), (93, 64), (90, 92), (77, 92), (76, 74), (58, 74), (57, 92), (43, 92), (42, 71), (31, 66), (22, 60), (17, 73), (19, 86)],
        lines: "M38 30Q56 28 56 44Q54 60 42 58Q34 48 38 30 M92 44Q98 52 96 62 M24 58Q26 68 16 66",
        spots: "M24 36a3 3 0 1 0 .1 0Z",
    },
    Shape {
        name: "The sun",
        dots: &[(50, 4), (58, 20), (73, 10), (72, 28), (90, 27), (80, 42), (96, 50), (80, 58), (90, 73), (72, 72), (73, 90), (58, 80), (50, 96), (42, 80), (27, 90), (28, 72), (10, 73), (20, 58), (4, 50), (20, 42), (10, 27), (28, 28), (27, 10), (42, 20)],
        lines: "M38 56Q50 70 62 56",
        spots: "M40 40a4 4 0 1 0 .1 0Z M60 40a4 4 0 1 0 .1 0Z",
    },
    Shape {
        name: "A flower",
        dots: &[(50, 26), (61, 10), (73, 10), (79, 21), (71, 38), (90, 39), (96, 50), (90, 61), (71, 62), (79, 79), (73, 90), (61, 90), (50, 74), (39, 90), (27, 90), (21, 79), (29, 62), (10, 61), (4, 50), (10, 39), (29, 38), (21, 21), (27, 10), (39, 10)],
        lines: "M50 38a12 12 0 1 0 .1 0Z",
        spots: "M46 45a2.5 2.5 0 1 0 .1 0Z M54 45a2.5 2.5 0 1 0 .1 0Z M50 53a2.5 2.5 0 1 0 .1 0Z",
    },
];

const SHAPES: [&[Shape; 6]; 3] = [&EASY, &MEDIUM, &HARD];

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    shape: usize,
    /// Dots joined so far.
    done: usize,
    show: bool,
    wrong: bool,
}

pub struct Dots {
    level: usize,
    shape: usize,
    done: usize,
    /// The next dot has a ring round it.
    show: bool,
    /// The last tap was on another dot.
    wrong: bool,
}

const FIELD: Rect = Rect::new(BOARD.x + 50, BOARD.y + 114, 1140, 1140);

/// How far from a dot counts as on it.
const NEAR: i32 = 60;

fn place(p: (i32, i32)) -> (i32, i32) {
    (FIELD.x + p.0 * FIELD.w / 100, FIELD.y + p.1 * FIELD.h / 100)
}

impl Dots {
    pub fn new(level: usize, seed: u64) -> Dots {
        Dots {
            level: level.min(2),
            shape: Rng::new(seed).below(6),
            done: 0,
            show: false,
            wrong: false,
        }
    }

    pub fn load(v: Value) -> Option<Dots> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n = SHAPES.get(s.level)?.get(s.shape)?.dots.len();
        (s.done <= n).then_some(Dots {
            level: s.level,
            shape: s.shape,
            done: s.done,
            show: s.show,
            wrong: s.wrong,
        })
    }

    fn shape(&self) -> &'static Shape {
        &SHAPES[self.level][self.shape]
    }
    fn over(&self) -> bool {
        self.done == self.shape().dots.len()
    }
    fn dot(&self, i: usize) -> (i32, i32) {
        place(self.shape().dots[i])
    }

    /// Joins the next dot if `(x, y)` is on it.
    fn join(&mut self, x: i32, y: i32) -> bool {
        if self.over() {
            return false;
        }
        let far = |i: usize| {
            let (a, b) = self.dot(i);
            (a - x).pow(2) + (b - y).pow(2)
        };
        let n = self.shape().dots.len();
        let nearest = (0..n).min_by_key(|&i| (far(i), i != self.done));
        let hit = far(self.done) <= NEAR * NEAR && nearest == Some(self.done);
        if hit {
            self.done += 1;
            (self.show, self.wrong) = (false, false);
        }
        hit
    }
}

/// Where the numbers stand: each close to its dot, as far as can be from
/// the other dots, the numbers before it and the lines at its own dot.
fn numbers(dots: &[(i32, i32)]) -> Vec<Rect> {
    let n = dots.len();
    let at: Vec<(f32, f32)> = dots
        .iter()
        .map(|&p| place(p))
        .map(|(x, y)| (x as f32, y as f32))
        .collect();
    let mut out: Vec<(f32, f32)> = Vec::new();
    for i in 0..n {
        let (x, y) = at[i];
        let ends = [at[(i + n - 1) % n], at[(i + 1) % n]];
        let mut best = (f32::MIN, (x, y));
        for k in 0..16 {
            let t = k as f32 * std::f32::consts::TAU / 16.0;
            // The box is wide, so its middle is further away at the sides.
            let (px, py) = (x + 54.0 * t.sin(), y - 46.0 * t.cos());
            if px < 116.0 || px > 1288.0 || py < 262.0 || py > 1576.0 {
                continue;
            }
            let far = |q: (f32, f32)| (px - q.0).hypot((py - q.1) * 1.3);
            let dots = (0..n).filter(|&k| k != i).map(|k| far(at[k]));
            let mut score = dots
                .chain(out.iter().map(|q| far(*q)))
                .fold(120.0, f32::min);
            // A line that runs through the number is worse than a dot near.
            for e in ends {
                let l = (e.0 - x).hypot(e.1 - y).max(1.0);
                let along = ((px - x) * (e.0 - x) + (py - y) * (e.1 - y)) / l;
                let aside = ((px - x) * (e.1 - y) - (py - y) * (e.0 - x)).abs() / l;
                if along > 0.0 && aside < 34.0 {
                    score -= 34.0 - aside;
                }
            }
            if score > best.0 {
                best = (score, (px, py));
            }
        }
        out.push(best.1);
    }
    out.iter()
        .map(|&(x, y)| Rect::new(x as i32 - 26, y as i32 - 19, 52, 38))
        .collect()
}

impl Game for Dots {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let s = self.shape();
        let n = s.dots.len();
        if self.over() {
            let round: Vec<(f32, f32)> = (0..n)
                .map(|i| self.dot(i))
                .map(|(x, y)| (x as f32, y as f32))
                .collect();
            stroke(c, &Path::poly(&round, true), Stroke::round(14.0), INK);
            let at = At::new(FIELD.w as f32 / 100.0, FIELD.x as f32, FIELD.y as f32);
            stroke(c, &Path::parse(s.lines, at), Stroke::round(10.0), INK);
            fill(c, &Path::parse(s.spots, at), INK);
            return;
        }
        for i in 1..self.done {
            line(c, self.dot(i - 1), self.dot(i), 12, INK);
        }
        for i in 0..n {
            let (x, y) = self.dot(i);
            disc(c, x, y, 18, PAPER);
            disc(c, x, y, 13, INK);
            // The dot the line has come to is bigger.
            if i + 1 == self.done {
                hoop(c, x, y, 24, 7, INK);
            }
            if i == self.done && (self.show || i == 0) {
                hoop(c, x, y, 34, 8, INK);
            }
        }
        let numbers = numbers(s.dots);
        for (i, &r) in numbers.iter().enumerate().skip(self.done.saturating_sub(1)) {
            centred(f, c, r, Face::SansBold, 38.0, &(i + 1).to_string(), INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match i {
            Input::Down(x, y) | Input::Move(x, y) | Input::Up(x, y) => {
                if self.join(x, y) {
                    Reply::All
                } else {
                    Reply::Same
                }
            }
            Input::Tap(x, y) => {
                // Its Down has joined the dot already.
                let (a, b) = self
                    .done
                    .checked_sub(1)
                    .map_or((-999, -999), |i| self.dot(i));
                let on = (a - x).pow(2) + (b - y).pow(2) <= NEAR * NEAR;
                let other = (0..self.shape().dots.len()).any(|i| {
                    let (a, b) = self.dot(i);
                    (a - x).pow(2) + (b - y).pow(2) <= NEAR * NEAR
                });
                if on || !other || self.wrong {
                    return Reply::Same;
                }
                self.wrong = true;
                Reply::All
            }
            Input::Cancel => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.over() || self.show {
            return Reply::Same;
        }
        self.show = true;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Show the next").enabled(!self.over() && !self.show)]
    }

    fn status(&self) -> String {
        if self.over() {
            return format!("{}!", self.shape().name);
        }
        match (self.done, self.wrong) {
            (0, _) => "Start at 1.".into(),
            (n, true) => format!("Look for {}.", n + 1),
            (n, false) => format!("{n}! Now {}.", n + 1),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over().then(|| {
            let n = self.shape().dots.len();
            let name = self.shape().name;
            Outcome::won(format!("{name}, and you counted to {n}!")).title("Well done!")
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            shape: self.shape,
            done: self.done,
            show: self.show,
            wrong: self.wrong,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x + (x * s) as i32, r.y + (y * s) as i32);
    let dots = [
        (14.0, 82.0),
        (24.0, 30.0),
        (62.0, 14.0),
        (84.0, 52.0),
        (62.0, 84.0),
    ];
    for w in dots[..4].windows(2) {
        line(
            c,
            at(w[0].0, w[0].1),
            at(w[1].0, w[1].1),
            (5.0 * s) as i32,
            INK,
        );
    }
    for (i, (x, y)) in dots.into_iter().enumerate() {
        let (px, py) = at(x, y);
        disc(c, px, py, (7.0 * s) as i32, INK);
        let (dx, dy) = [
            (16.0, 2.0),
            (16.0, 8.0),
            (15.0, 0.0),
            (-16.0, 2.0),
            (-15.0, -4.0),
        ][i];
        let (tx, ty) = at(x + dx, y + dy);
        let d = (11.0 * s) as i32;
        let q = Rect::new(tx - d, ty - d, 2 * d, 2 * d);
        centred(f, c, q, Face::SansBold, 20.0 * s, &(i + 1).to_string(), INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> impl Iterator<Item = Dots> {
        (0..18).map(|k| Dots {
            level: k / 6,
            shape: k % 6,
            done: 0,
            show: false,
            wrong: false,
        })
    }

    #[test]
    fn dots_and_numbers_stand_clear_of_each_other() {
        for g in all() {
            let s = g.shape();
            let n = s.dots.len();
            assert!(
                [7..=12, 13..=18, 19..=30][g.level].contains(&n),
                "{}",
                s.name
            );
            let at = numbers(s.dots);
            for i in 0..n {
                let r = at[i];
                assert!(
                    r.x >= BOARD.x && r.right() <= BOARD.right(),
                    "{} {i}",
                    s.name
                );
                assert!(r.y >= BOARD.y && r.bottom() <= BOARD.bottom());
                for k in 0..n {
                    let (x, y) = g.dot(k);
                    let (a, b) = g.dot(i);
                    let far = (a - x).pow(2) + (b - y).pow(2);
                    assert!(i == k || far >= 66 * 66, "{}: {i} {k}", s.name);
                    let clear = !r.grow(12).contains(x, y);
                    assert!(clear, "{}: the number of {i} on dot {k}", s.name);
                    let q = at[k];
                    let apart = r.right() <= q.x
                        || q.right() <= r.x
                        || r.bottom() <= q.y
                        || q.bottom() <= r.y;
                    assert!(i == k || apart, "{}: numbers {i} {k}", s.name);
                }
            }
        }
    }

    #[test]
    fn every_picture_can_be_drawn_and_tapped() {
        for (k, mut g) in all().enumerate() {
            let n = g.shape().dots.len();
            let start = g.dot(0);
            if k % 2 == 0 {
                g.input(Input::Down(start.0, start.1));
            }
            for i in k % 2..n {
                // Another dot does nothing.
                assert!(Dots::load(g.save()).is_some() || g.over());
                let (x, y) = g.dot(i);
                if k % 2 == 0 {
                    g.input(Input::Move(x, y));
                } else {
                    g.input(Input::Down(x, y));
                    g.input(Input::Tap(x, y));
                }
            }
            if k % 2 == 1 {
                assert_eq!(g.done, 0, "not from the middle");
                assert_eq!(g.status(), "Start at 1.");
                for i in 0..n {
                    let (x, y) = g.dot(i);
                    g.input(Input::Down(x, y));
                    g.input(Input::Tap(x, y));
                    assert_eq!(g.done, i + 1);
                }
            }
            assert!(g.outcome().is_some(), "{}", g.shape().name);
        }
    }
}

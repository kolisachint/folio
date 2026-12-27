//! SOS on 6 x 6: write an S or an O; who spells SOS gets a point and moves
//! again. Against the tablet or a friend.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, line, ring, Grid};
use super::duel::{best, Duel, Skill};
use super::party::versus;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "sos",
    name: "SOS",
    rule: "Spell SOS more often than the other side.",
    how_to: "Pick S or O, then tap a square to write it. \
             When you spell SOS across, down or slanted, you get a point and another go. \
             The most points wins when the board is full.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Sos::new(level, seed)),
    load: |v| Sos::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const N: usize = 6;
const S: u8 = 1;
const O: u8 = 2;

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 500,
        slips: 5,
    },
    Skill {
        depth: 1,
        boards: 500,
        slips: 1,
    },
    Skill {
        depth: 3,
        boards: 9000,
        slips: 0,
    },
];

/// Two ends of an SOS and who spelled it.
type Made = (u8, u8, u8);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sheet {
    cells: [u8; N * N],
    score: [i32; 2],
    turn: usize,
}

/// The SOS lines that a letter put at `i` completes, as their two ends.
fn spelled(c: &[u8; N * N], i: usize) -> Vec<(usize, usize)> {
    let (x, y) = ((i % N) as i32, (i / N) as i32);
    let at = |x: i32, y: i32| {
        let inside = (0..N as i32).contains(&x) && (0..N as i32).contains(&y);
        inside.then(|| (y * N as i32 + x) as usize)
    };
    let is = |p: Option<usize>, v: u8| p.filter(|&p| c[p] == v);
    let mut out = Vec::new();
    for (dx, dy) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
        if c[i] == O {
            if let (Some(a), Some(b)) = (is(at(x - dx, y - dy), S), is(at(x + dx, y + dy), S)) {
                out.push((a, b));
            }
        } else if c[i] == S {
            for s in [1, -1] {
                let (o, e) = (
                    at(x + s * dx, y + s * dy),
                    at(x + 2 * s * dx, y + 2 * s * dy),
                );
                if let (Some(_), Some(e)) = (is(o, O), is(e, S)) {
                    out.push((i, e));
                }
            }
        }
    }
    out
}

impl Sheet {
    /// Writes a letter and gives the lines it made.
    fn write(&mut self, i: usize, v: u8) -> Vec<(usize, usize)> {
        self.cells[i] = v;
        let made = spelled(&self.cells, i);
        self.score[self.turn] += made.len() as i32;
        if made.is_empty() {
            self.turn = 1 - self.turn;
        }
        made
    }
}

impl Duel for Sheet {
    type Move = (usize, u8);
    fn side(&self) -> usize {
        self.turn
    }
    fn moves(&self) -> Vec<(usize, u8)> {
        let mut out = Vec::new();
        let mut c = self.cells;
        // The squares that make a point first.
        let mut rest = Vec::new();
        for i in (0..N * N).filter(|&i| self.cells[i] == 0) {
            for v in [S, O] {
                c[i] = v;
                let good = !spelled(&c, i).is_empty();
                if good {
                    out.push((i, v));
                } else {
                    rest.push((i, v));
                }
            }
            c[i] = 0;
        }
        out.append(&mut rest);
        out
    }
    fn play(&mut self, (i, v): (usize, u8)) {
        self.write(i, v);
    }
    fn over(&self) -> bool {
        !self.cells.contains(&0)
    }
    fn worth(&self, me: usize) -> i32 {
        (self.score[me] - self.score[1 - me]) * 10
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    cells: Vec<u8>,
    made: Vec<Made>,
    turn: usize,
    letter: u8,
    last: Option<usize>,
    level: usize,
    two: bool,
    rng: u64,
}

pub struct Sos {
    b: Sheet,
    made: Vec<Made>,
    /// The letter a tap writes.
    letter: u8,
    last: Option<usize>,
    level: usize,
    two: bool,
    rng: Rng,
}

fn grid() -> Grid {
    Grid::fit(Rect::new(BOARD.x, BOARD.y + 140, BOARD.w, 1026), N, N)
}

fn letter_key(i: usize) -> Rect {
    Rect::new(BOARD.x + 260 + i as i32 * 380, BOARD.y + 1196, 340, 160)
}

fn letter(v: u8) -> &'static str {
    if v == S {
        "S"
    } else {
        "O"
    }
}

impl Sos {
    pub fn new(level: usize, seed: u64) -> Sos {
        Sos {
            b: Sheet {
                cells: [0; N * N],
                score: [0; 2],
                turn: 0,
            },
            made: Vec::new(),
            letter: S,
            last: None,
            level: level.min(2),
            two: false,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Sos> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let cells: [u8; N * N] = s.cells.try_into().ok()?;
        let end = |i: u8| cells.get(usize::from(i)) == Some(&S);
        let odd = cells.iter().any(|&v| v > O)
            || s.made.iter().any(|&(a, b, w)| !end(a) || !end(b) || w > 1)
            || s.turn > 1
            || !matches!(s.letter, S | O)
            || s.level > 2
            || s.last.is_some_and(|i| i >= N * N || cells[i] == 0)
            || (!s.two && s.turn == 1 && cells.contains(&0));
        if odd {
            return None;
        }
        let n = |w| s.made.iter().filter(|m| m.2 == w).count() as i32;
        Some(Sos {
            b: Sheet {
                cells,
                score: [n(0), n(1)],
                turn: s.turn,
            },
            made: s.made,
            letter: s.letter,
            last: s.last,
            level: s.level,
            two: s.two,
            rng: Rng::new(s.rng),
        })
    }

    fn write(&mut self, i: usize, v: u8) {
        let who = self.b.turn as u8;
        for (a, b) in self.b.write(i, v) {
            self.made.push((a as u8, b as u8, who));
        }
        self.last = Some(i);
    }
}

fn piece(c: &mut Canvas, x: i32, y: i32, who: usize) {
    if who == 0 {
        disc(c, x, y, 36, INK);
    } else {
        ring(c, x, y, 36, 12, INK);
    }
}

/// The line through a spelled SOS: whole for the first player, two thin
/// lines for the second.
fn strike(c: &mut Canvas, a: (i32, i32), b: (i32, i32), who: u8) {
    if who == 0 {
        line(c, a, b, 9, INK);
        return;
    }
    let (dx, dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
    let n = dx.hypot(dy).max(1.0);
    let (ox, oy) = ((-dy / n * 9.0) as i32, (dx / n * 9.0) as i32);
    line(c, (a.0 + ox, a.1 + oy), (b.0 + ox, b.1 + oy), 4, INK);
    line(c, (a.0 - ox, a.1 - oy), (b.0 - ox, b.1 - oy), 4, INK);
}

impl Game for Sos {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let [a, b] = self.b.score;
        let names = if self.two {
            [format!("Black {a}"), format!("White {b}")]
        } else {
            [format!("You {a}"), format!("Tablet {b}")]
        };
        let turn = (!self.b.over()).then_some(self.b.turn);
        let names = [names[0].as_str(), names[1].as_str()];
        versus(f, c, BOARD.y + 66, names, turn, piece);
        let g = grid();
        g.lines(c, 4, 8);
        for (i, &v) in self.b.cells.iter().enumerate() {
            let r = g.cell(i % N, i / N);
            if self.last == Some(i) {
                outline(c, r.grow(-8), 6, INK);
            }
            if v != 0 {
                centred(f, c, r, Face::SansBold, 104.0, letter(v), INK);
            }
        }
        for &(a, b, who) in &self.made {
            let at = |i: u8| g.cell(usize::from(i) % N, usize::from(i) / N).centre();
            strike(c, at(a), at(b), who);
        }
        for (i, v) in [S, O].into_iter().enumerate() {
            let r = letter_key(i);
            let on = self.letter == v;
            if on {
                block(c, r, INK);
            } else {
                outline(c, r, 6, INK);
            }
            let ink = if on { PAPER } else { INK };
            centred(f, c, r, Face::SansBold, 110.0, letter(v), ink);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.b.over() {
            return Reply::Same;
        }
        if let Some(k) = (0..2).find(|&k| letter_key(k).contains(x, y)) {
            let v = [S, O][k];
            if self.letter == v {
                return Reply::Same;
            }
            self.letter = v;
            return Reply::Dirty(letter_key(0).union(letter_key(1)));
        }
        let Some((col, row)) = grid().hit(x, y) else {
            return Reply::Same;
        };
        let at = row * N + col;
        if self.b.cells[at] != 0 {
            return Reply::Same;
        }
        self.write(at, self.letter);
        while !self.two && self.b.turn == 1 && !self.b.over() {
            let Some((i, v)) = best(&self.b, SKILL[self.level], &mut self.rng) else {
                break;
            };
            self.write(i, v);
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.last.is_some() {
            return Reply::Same;
        }
        self.two = !self.two;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Two players")
            .on(self.two)
            .enabled(self.last.is_none())]
    }

    fn status(&self) -> String {
        if self.b.over() {
            return "The board is full.".into();
        }
        match (self.two, self.b.turn, self.last) {
            (false, _, None) => "Your turn. Pick S or O and tap a square.",
            (false, _, _) => "Your turn.",
            (true, 0, _) => "Black’s turn.",
            (true, _, _) => "White’s turn.",
        }
        .into()
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.b.over() {
            return None;
        }
        let [a, b] = self.b.score;
        let text = format!("{a} to {b}.");
        let o = match a.cmp(&b) {
            std::cmp::Ordering::Equal => Outcome::draw(format!("{text} Even all the way.")),
            _ if self.two => Outcome::won(format!("{text} Well played, both of you."))
                .title(if a > b { "Black wins!" } else { "White wins!" }),
            std::cmp::Ordering::Greater => Outcome::won(format!("{text} You spelled more!")),
            std::cmp::Ordering::Less => Outcome::lost(format!("{text} The tablet spelled more.")),
        };
        Some(if self.two { o.uncounted() } else { o })
    }

    fn save(&self) -> Value {
        let s = Saved {
            cells: self.b.cells.to_vec(),
            made: self.made.clone(),
            turn: self.b.turn,
            letter: self.letter,
            last: self.last,
            level: self.level,
            two: self.two,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    g.lines(c, 3, 5);
    let px = g.cell as f32 * 0.8;
    for (i, s) in [(0, "S"), (4, "O"), (8, "S"), (2, "O"), (3, "S")] {
        centred(f, c, g.cell(i % 3, i / 3), Face::SansBold, px, s, INK);
    }
    line(c, g.cell(0, 0).centre(), g.cell(2, 2).centre(), 6, INK);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_may_spell_several_and_gives_another_go() {
        let mut b = Sos::new(0, 1).b;
        for i in [0, 2, 12, 14] {
            b.cells[i] = S;
        }
        assert_eq!(b.write(7, O).len(), 2);
        assert_eq!((b.score, b.turn), ([2, 0], 0));
        assert_eq!(b.write(30, S).len(), 0);
        assert_eq!(b.turn, 1);
        // An S at the end of S O.
        b.cells[31] = O;
        assert_eq!(b.write(32, S), vec![(32, 30)]);
    }

    #[test]
    fn the_tablet_takes_a_point_and_hard_does_not_give_one() {
        let mut b = Sos::new(0, 1).b;
        b.cells[0] = S;
        b.cells[2] = S;
        for seed in 0..5 {
            let m = best(&b, SKILL[1], &mut Rng::new(seed + 40));
            if let Some(m) = m.filter(|_| seed > 0) {
                assert!(b.cells[m.0] == 0);
            }
            assert_eq!(best(&b, SKILL[2], &mut Rng::new(seed)), Some((1, O)));
        }
        b.cells[2] = 0;
        for seed in 0..5 {
            let mut n = b.clone();
            n.play(best(&b, SKILL[2], &mut Rng::new(seed)).unwrap());
            let gives = n.moves().into_iter().any(|m| {
                let mut t = n.clone();
                !t.write(m.0, m.1).is_empty()
            });
            assert!(!gives, "{seed}");
        }
    }
}

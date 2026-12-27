//! Big tic tac toe: nine small boards in a large one, against the tablet or
//! a friend. The rules and the tablet's judgement follow OpenMove (MIT, see
//! `THIRD_PARTY.md`).

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{line, Grid};
use super::duel::{best, Duel, Skill, WIN};
use super::party::{mark, versus};
use super::rng::Rng;
use super::tictac::{three, LINES};
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "bigtic",
    name: "Big tic tac toe",
    rule: "Win three small boards in a line.",
    how_to: "Three in a line wins a small board. \
             The square you tap says where the other side plays next: \
             a corner square sends them to that corner board. \
             The thick frame shows where you may play.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(BigTic::new(level, seed)),
    load: |v| BigTic::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 500,
        slips: 4,
    },
    Skill {
        depth: 2,
        boards: 2000,
        slips: 1,
    },
    Skill {
        depth: 6,
        boards: 7000,
        slips: 0,
    },
];

/// Square `i` of small board `b` is `cells[b][i]`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Boards {
    cells: [[u8; 9]; 9],
    /// Who has each small board; 3 is nobody, and full.
    won: [u8; 9],
    turn: usize,
    /// The board to play in.
    next: Option<usize>,
}

impl Boards {
    fn open(&self, b: usize) -> bool {
        self.won[b] == 0 && self.next.is_none_or(|n| n == b)
    }
}

impl Duel for Boards {
    type Move = (usize, usize);
    fn side(&self) -> usize {
        self.turn
    }
    fn moves(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for b in (0..9).filter(|&b| self.open(b)) {
            out.extend(
                [4, 0, 2, 6, 8, 1, 3, 5, 7]
                    .into_iter()
                    .filter(|&i| self.cells[b][i] == 0)
                    .map(|i| (b, i)),
            );
        }
        out
    }
    fn play(&mut self, (b, i): (usize, usize)) {
        self.cells[b][i] = self.turn as u8 + 1;
        if three(&self.cells[b]).is_some() {
            self.won[b] = self.turn as u8 + 1;
        } else if !self.cells[b].contains(&0) {
            self.won[b] = 3;
        }
        self.turn = 1 - self.turn;
        self.next = (self.won[i] == 0).then_some(i);
    }
    fn over(&self) -> bool {
        three(&self.won).is_some() || !self.won.contains(&0)
    }
    fn worth(&self, me: usize) -> i32 {
        let mine = me as u8 + 1;
        if let Some(l) = three(&self.won) {
            return if self.won[l[0]] == mine { WIN } else { -WIN };
        }
        if self.over() {
            return 0;
        }
        const PLACE: [i32; 9] = [3, 2, 3, 2, 4, 2, 3, 2, 3];
        let pairs = |c: &[u8; 9]| {
            let mut s = 0;
            for l in LINES {
                let n = |p: u8| l.iter().filter(|&&i| c[i] == p).count();
                let (a, b) = (n(mine), n(3 - mine));
                let none = l.iter().filter(|&&i| c[i] == 0).count();
                s += match (a, b, none) {
                    (2, 0, 1) => 4,
                    (1, 0, 2) => 1,
                    (0, 2, 1) => -4,
                    (0, 1, 2) => -1,
                    _ => 0,
                };
            }
            s
        };
        let mut s = pairs(&self.won) * 30;
        for (b, &place) in PLACE.iter().enumerate() {
            s += match self.won[b] {
                0 => pairs(&self.cells[b]) * place / 2,
                3 => 0,
                w if w == mine => 30 * place,
                _ => -30 * place,
            };
        }
        // To choose any board is worth something.
        if self.next.is_none() {
            s += if self.turn == me { 12 } else { -12 };
        }
        s
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    cells: Vec<Vec<u8>>,
    next: Option<usize>,
    last: Option<(usize, usize)>,
    level: usize,
    two: bool,
    rng: u64,
}

pub struct BigTic {
    b: Boards,
    last: Option<(usize, usize)>,
    level: usize,
    two: bool,
    rng: Rng,
    /// A tap in a board that is not the one to play in.
    elsewhere: bool,
}

fn big() -> Grid {
    Grid::fit(Rect::new(BOARD.x, BOARD.y + 150, BOARD.w, 1212), 3, 3)
}

fn small(b: usize) -> Grid {
    Grid::fit(big().cell(b % 3, b / 3).grow(-20), 3, 3)
}

impl BigTic {
    pub fn new(level: usize, seed: u64) -> BigTic {
        BigTic {
            b: Boards {
                cells: [[0; 9]; 9],
                won: [0; 9],
                turn: 0,
                next: None,
            },
            last: None,
            level: level.min(2),
            two: false,
            rng: Rng::new(seed),
            elsewhere: false,
        }
    }

    pub fn load(v: Value) -> Option<BigTic> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let mut cells = [[0u8; 9]; 9];
        if s.cells.len() != 9 || s.level > 2 {
            return None;
        }
        for (to, from) in cells.iter_mut().zip(&s.cells) {
            *to = from.as_slice().try_into().ok()?;
        }
        let n = |p| cells.iter().flatten().filter(|&&v| v == p).count();
        if cells.iter().flatten().any(|&v| v > 2) || !(n(1) == n(2) || n(1) == n(2) + 1) {
            return None;
        }
        let won = std::array::from_fn(|b| match three(&cells[b]) {
            Some(l) => cells[b][l[0]],
            None if cells[b].contains(&0) => 0,
            None => 3,
        });
        let odd = s.next.is_some_and(|b| b > 8 || won[b] != 0)
            || s.last
                .is_some_and(|(b, i)| b > 8 || i > 8 || cells[b][i] == 0);
        (!odd).then_some(BigTic {
            b: Boards {
                cells,
                won,
                turn: n(1) - n(2),
                next: s.next,
            },
            last: s.last,
            level: s.level,
            two: s.two,
            rng: Rng::new(s.rng),
            elsewhere: false,
        })
    }

    fn put(&mut self, m: (usize, usize)) {
        self.b.play(m);
        self.last = Some(m);
    }
}

impl Game for BigTic {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let names = if self.two {
            ["Cross", "Circle"]
        } else {
            ["You", "Tablet"]
        };
        let turn = (!self.b.over()).then_some(self.b.turn);
        versus(f, c, BOARD.y + 66, names, turn, |c, x, y, who| {
            mark(c, Rect::new(x - 50, y - 50, 100, 100), who, 14);
        });
        let g = big();
        g.lines(c, 10, 10);
        for b in 0..9 {
            let place = g.cell(b % 3, b / 3);
            let s = small(b);
            if matches!(self.b.won[b], 1 | 2) {
                mark(c, place, usize::from(self.b.won[b]) - 1, 44);
                continue;
            }
            for i in 1..3 {
                let d = i * s.cell;
                block(c, Rect::new(s.x + d - 2, s.y + 6, 4, 3 * s.cell - 12), INK);
                block(c, Rect::new(s.x + 6, s.y + d - 2, 3 * s.cell - 12, 4), INK);
            }
            for (i, &v) in self.b.cells[b].iter().enumerate() {
                let r = s.cell(i % 3, i / 3);
                if v != 0 {
                    mark(c, r, usize::from(v) - 1, 14);
                }
                if self.last == Some((b, i)) {
                    outline(c, r.grow(-6), 5, INK);
                }
            }
            if !self.b.over() && self.b.open(b) {
                outline(c, place.grow(-5), 5, PAPER);
                outline(c, place.grow(-10), 10, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        let Some((col, row)) = big().hit(x, y) else {
            return Reply::Same;
        };
        let b = row * 3 + col;
        if self.b.over() {
            return Reply::Same;
        }
        if !self.b.open(b) {
            let told = std::mem::replace(&mut self.elsewhere, true);
            return if told { Reply::Same } else { Reply::All };
        }
        let Some((col, row)) = small(b).hit(x, y) else {
            return Reply::Same;
        };
        let at = row * 3 + col;
        if self.b.cells[b][at] != 0 {
            return Reply::Same;
        }
        self.elsewhere = false;
        self.put((b, at));
        if !self.two && !self.b.over() {
            if let Some(m) = best(&self.b, SKILL[self.level], &mut self.rng) {
                self.put(m);
            }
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
            return match three(&self.b.won) {
                Some(_) => "Three boards in a line!".into(),
                None => "All the boards are done.".into(),
            };
        }
        if self.elsewhere {
            return "Play in the board with the thick frame.".into();
        }
        let who = match (self.two, self.b.turn) {
            (false, _) => "Your turn",
            (true, 0) => "Cross",
            (true, _) => "Circle",
        };
        match self.b.next {
            Some(_) => format!("{who}: play in the framed board."),
            None => format!("{who}: play in any framed board."),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.b.over() {
            return None;
        }
        let Some(l) = three(&self.b.won) else {
            let o = Outcome::draw("Nobody has three boards in a line.");
            return Some(if self.two { o.uncounted() } else { o });
        };
        Some(match (self.two, self.b.won[l[0]]) {
            (false, 1) => Outcome::won("Three boards in a line. Clever!"),
            (false, _) => Outcome::lost("The tablet has three boards in a line."),
            (true, w) => Outcome::won("Well played, both of you.")
                .title(if w == 1 {
                    "Cross wins!"
                } else {
                    "Circle wins!"
                })
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            cells: self.b.cells.iter().map(|b| b.to_vec()).collect(),
            next: self.b.next,
            last: self.last,
            level: self.level,
            two: self.two,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    g.lines(c, 5, 5);
    for b in 0..9 {
        let place = g.cell(b % 3, b / 3);
        match b {
            0 | 4 => mark(c, place, 0, 9),
            2 => mark(c, place, 1, 9),
            _ => {
                let s = place.grow(-9);
                for i in 1..3 {
                    let d = s.w * i / 3;
                    line(c, (s.x + d, s.y), (s.x + d, s.bottom()), 3, INK);
                    line(c, (s.x, s.y + d), (s.right(), s.y + d), 3, INK);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_sends_the_other_side_to_its_board() {
        let mut b = BigTic::new(0, 1).b;
        assert_eq!(b.moves().len(), 81);
        b.play((4, 0));
        assert_eq!(b.next, Some(0));
        assert!(b.moves().iter().all(|m| m.0 == 0));
        // Three in board 0 wins it; who is sent there may play anywhere.
        b.cells[0] = [0, 2, 2, 0, 0, 0, 0, 0, 0];
        b.play((0, 0));
        assert_eq!(b.won[0], 2);
        assert_eq!(b.next, None);
        assert!(b.moves().iter().all(|m| m.0 != 0));
    }

    #[test]
    fn hard_beats_easy_nearly_always() {
        let mut won = 0;
        for seed in 0..12 {
            let mut b = BigTic::new(0, 1).b;
            let mut rng = Rng::new(seed);
            let hard = seed as usize % 2;
            while !b.over() {
                let skill = SKILL[if b.turn == hard { 2 } else { 0 }];
                let m = best(&b, skill, &mut rng).unwrap();
                assert!(b.moves().contains(&m));
                b.play(m);
            }
            won += usize::from(b.worth(hard) > 0);
        }
        assert!(won >= 10, "{won} of 12");
    }
}

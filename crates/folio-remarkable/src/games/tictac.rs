//! Tic tac toe, against the tablet or a friend. The rules and the levels
//! follow PaperGames (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{line, Grid};
use super::duel::{best, Duel, Skill, WIN};
use super::party::{mark, versus};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::{Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "tictac",
    name: "Tic tac toe",
    rule: "Get three in a line.",
    how_to: "Tap a square to put your X there. \
             Three in a line wins: across, down or slanted. \
             To play with a friend, tap Two players first.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(TicTac::new(level, seed)),
    load: |v| TicTac::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The lines of three on a board of nine.
pub const LINES: [[usize; 3]; 8] = [
    [0, 1, 2],
    [3, 4, 5],
    [6, 7, 8],
    [0, 3, 6],
    [1, 4, 7],
    [2, 5, 8],
    [0, 4, 8],
    [2, 4, 6],
];

/// The line of three equal marks (1 or 2) on nine squares.
pub fn three(c: &[u8; 9]) -> Option<[usize; 3]> {
    LINES
        .into_iter()
        .find(|l| matches!(c[l[0]], 1 | 2) && c[l[0]] == c[l[1]] && c[l[1]] == c[l[2]])
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Nine([u8; 9]);

impl Duel for Nine {
    type Move = usize;
    fn side(&self) -> usize {
        self.0.iter().filter(|&&v| v != 0).count() % 2
    }
    fn moves(&self) -> Vec<usize> {
        (0..9).filter(|&i| self.0[i] == 0).collect()
    }
    fn play(&mut self, m: usize) {
        self.0[m] = self.side() as u8 + 1;
    }
    fn over(&self) -> bool {
        three(&self.0).is_some() || !self.0.contains(&0)
    }
    fn worth(&self, me: usize) -> i32 {
        match three(&self.0) {
            Some(l) if usize::from(self.0[l[0]]) == me + 1 => WIN,
            Some(_) => -WIN,
            None => 0,
        }
    }
}

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 1000,
        slips: 5,
    },
    Skill {
        depth: 2,
        boards: 1000,
        slips: 1,
    },
    Skill {
        depth: 9,
        boards: 30_000,
        slips: 0,
    },
];

#[derive(Serialize, Deserialize)]
struct Saved {
    cells: Vec<u8>,
    level: usize,
    two: bool,
    rng: u64,
}

pub struct TicTac {
    b: Nine,
    level: usize,
    two: bool,
    rng: Rng,
}

fn grid() -> Grid {
    Grid::fit(Rect::new(BOARD.x, BOARD.y + 200, BOARD.w, 1110), 3, 3)
}

impl TicTac {
    pub fn new(level: usize, seed: u64) -> TicTac {
        TicTac {
            b: Nine([0; 9]),
            level: level.min(2),
            two: false,
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<TicTac> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let cells: [u8; 9] = s.cells.try_into().ok()?;
        let n = |p| cells.iter().filter(|&&v| v == p).count();
        let fair = n(1) == n(2) || n(1) == n(2) + 1;
        let odd = cells.iter().any(|&v| v > 2) || !fair || s.level > 2;
        (!odd).then_some(TicTac {
            b: Nine(cells),
            level: s.level,
            two: s.two,
            rng: Rng::new(s.rng),
        })
    }

    fn started(&self) -> bool {
        self.b.0 != [0; 9]
    }
}

impl Game for TicTac {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let names = if self.two {
            ["Cross", "Circle"]
        } else {
            ["You", "Tablet"]
        };
        let turn = (!self.b.over()).then(|| self.b.side());
        versus(f, c, BOARD.y + 90, names, turn, |c, x, y, who| {
            mark(c, Rect::new(x - 56, y - 56, 112, 112), who, 16);
        });
        let g = grid();
        let r = g.rect();
        for i in 1..3 {
            let d = i * g.cell;
            line(c, (r.x + d, r.y + 10), (r.x + d, r.bottom() - 10), 12, INK);
            line(c, (r.x + 10, r.y + d), (r.right() - 10, r.y + d), 12, INK);
        }
        for (i, &v) in self.b.0.iter().enumerate() {
            if v != 0 {
                mark(c, g.cell(i % 3, i / 3), usize::from(v) - 1, 34);
            }
        }
        if let Some(l) = three(&self.b.0) {
            let at = |i: usize| g.cell(i % 3, i / 3).centre();
            let (a, b) = (at(l[0]), at(l[2]));
            let (dx, dy) = ((b.0 - a.0).signum() * 120, (b.1 - a.1).signum() * 120);
            line(c, (a.0 - dx, a.1 - dy), (b.0 + dx, b.1 + dy), 14, INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        let Some((col, row)) = grid().hit(x, y) else {
            return Reply::Same;
        };
        let at = row * 3 + col;
        if self.b.over() || self.b.0[at] != 0 {
            return Reply::Same;
        }
        self.b.play(at);
        if !self.two && !self.b.over() {
            if let Some(m) = best(&self.b, SKILL[self.level], &mut self.rng) {
                self.b.play(m);
            }
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.started() {
            return Reply::Same;
        }
        self.two = !self.two;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Two players")
            .on(self.two)
            .enabled(!self.started())]
    }

    fn status(&self) -> String {
        if let Some(l) = three(&self.b.0) {
            return match (self.two, self.b.0[l[0]]) {
                (false, 1) => "Three in a line!",
                (false, _) => "The tablet made three.",
                (true, 1) => "Cross made three!",
                (true, _) => "Circle made three!",
            }
            .into();
        }
        match (self.b.over(), self.two, self.b.side()) {
            (true, _, _) => "The board is full.",
            (_, false, _) => "Your turn. Tap a square.",
            (_, _, 0) => "Cross, tap a square.",
            _ => "Circle, tap a square.",
        }
        .into()
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.b.over() {
            return None;
        }
        let Some(l) = three(&self.b.0) else {
            let o = Outcome::draw("Nobody made three. Well played.");
            return Some(if self.two { o.uncounted() } else { o });
        };
        Some(match (self.two, self.b.0[l[0]]) {
            (false, 1) => Outcome::won("Three in a line. Well done!"),
            (false, _) => Outcome::lost("The tablet made three this time."),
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
            cells: self.b.0.to_vec(),
            level: self.level,
            two: self.two,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    for i in 1..3 {
        let d = i * g.cell;
        line(
            c,
            (g.x + d, g.y + 4),
            (g.x + d, g.y + 3 * g.cell - 4),
            6,
            INK,
        );
        line(
            c,
            (g.x + 4, g.y + d),
            (g.x + 3 * g.cell - 4, g.y + d),
            6,
            INK,
        );
    }
    for (i, who) in [(0, 0), (4, 0), (8, 0), (1, 1), (6, 1)] {
        mark(c, g.cell(i % 3, i / 3), who, 8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(i: usize) -> Input {
        let (x, y) = grid().cell(i % 3, i / 3).centre();
        Input::Tap(x, y)
    }

    #[test]
    fn two_players_make_three_and_a_taken_square_does_nothing() {
        let mut g = TicTac::new(0, 1);
        g.act(0);
        for i in [0, 3, 1, 4] {
            assert_eq!(g.input(tap(i)), Reply::All);
        }
        assert_eq!(g.input(tap(0)), Reply::Same);
        g.input(tap(2));
        assert_eq!(g.outcome().unwrap().heading(), "Cross wins!");
        assert_eq!(g.input(tap(8)), Reply::Same);
    }

    #[test]
    fn the_tablet_never_loses_on_hard_and_can_be_beaten_on_easy() {
        let mut lost = [0; 3];
        for level in [0, 1, 2] {
            for seed in 0..60 {
                let mut g = TicTac::new(level, seed);
                let mut rng = Rng::new(seed + 7);
                while g.outcome().is_none() {
                    let m = best(&g.b, SKILL[1], &mut rng).unwrap();
                    g.input(tap(m));
                }
                let won = three(&g.b.0).is_some_and(|l| g.b.0[l[0]] == 1);
                lost[level] += usize::from(won);
            }
        }
        assert!(
            lost[2] == 0 && lost[0] > 20 && lost[0] > lost[1],
            "{lost:?}"
        );
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = TicTac::new(1, 2).save();
        assert!(TicTac::load(good.clone()).is_some());
        for bad in [vec![1u8; 9], vec![3; 9], vec![0; 8]] {
            let mut v = good.clone();
            v["cells"] = bad.into();
            assert!(TicTac::load(v).is_none());
        }
    }
}

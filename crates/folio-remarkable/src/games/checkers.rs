//! Checkers (English draughts), against the tablet or a friend. The rules
//! follow PaperGames (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, ring, Grid};
use super::duel::{best, Duel, Skill, WIN};
use super::party::{hatch, star, versus};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "checkers",
    name: "Checkers",
    rule: "Take all the other side’s pieces.",
    how_to:
        "Tap a piece, then the square to move it to. Pieces go forward and slanted, one square. \
             Jump over a piece to take it; if you can jump, you must, and go on while you can. \
             At the far end a piece gets a star and may go back too.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Checkers::new(level, seed)),
    load: |v| Checkers::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 500,
        slips: 4,
    },
    Skill {
        depth: 3,
        boards: 2500,
        slips: 0,
    },
    Skill {
        depth: 7,
        boards: 9000,
        slips: 0,
    },
];

/// Moves without a jump or a man moved until the game is a draw.
const QUIET: u16 = 80;

/// 0 empty, 1 and 2 the men of the two sides, 3 and 4 their kings. Row 0 is
/// the top; side 0 begins at the bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Men {
    c: [u8; 64],
    turn: usize,
    /// The piece that jumped and must jump on.
    chain: Option<usize>,
    quiet: u16,
}

fn side_of(v: u8) -> Option<usize> {
    (v > 0).then(|| usize::from(v - 1) % 2)
}

impl Men {
    fn start() -> Men {
        let c = std::array::from_fn(|i| {
            let (x, y) = (i % 8, i / 8);
            match ((x + y) % 2, y) {
                (1, 0..=2) => 2,
                (1, 5..=7) => 1,
                _ => 0,
            }
        });
        Men {
            c,
            turn: 0,
            chain: None,
            quiet: 0,
        }
    }

    /// Steps (`far` 1) or jumps (`far` 2) of the piece at `i`.
    fn from(&self, i: usize, far: i32, out: &mut Vec<(usize, usize)>) {
        let v = self.c[i];
        let Some(me) = side_of(v) else { return };
        let ahead = if me == 0 { -1 } else { 1 };
        let (x, y) = ((i % 8) as i32, (i / 8) as i32);
        for dy in [ahead, -ahead] {
            if dy != ahead && v < 3 {
                continue;
            }
            for dx in [-1, 1] {
                let (tx, ty) = (x + far * dx, y + far * dy);
                if !(0..8).contains(&tx) || !(0..8).contains(&ty) {
                    continue;
                }
                let to = (ty * 8 + tx) as usize;
                let over = ((y + dy) * 8 + x + dx) as usize;
                let free = self.c[to] == 0;
                if free && (far == 1 || side_of(self.c[over]) == Some(1 - me)) {
                    out.push((i, to));
                }
            }
        }
    }

    fn jumps(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        match self.chain {
            Some(i) => self.from(i, 2, &mut out),
            None => {
                for i in (0..64).filter(|&i| side_of(self.c[i]) == Some(self.turn)) {
                    self.from(i, 2, &mut out);
                }
            }
        }
        out
    }
}

impl Duel for Men {
    type Move = (usize, usize);
    fn side(&self) -> usize {
        self.turn
    }
    fn moves(&self) -> Vec<(usize, usize)> {
        let mut out = self.jumps();
        if out.is_empty() {
            for i in (0..64).filter(|&i| side_of(self.c[i]) == Some(self.turn)) {
                self.from(i, 1, &mut out);
            }
        }
        out
    }
    fn play(&mut self, (a, b): (usize, usize)) {
        let mut v = std::mem::take(&mut self.c[a]);
        let jump = a.abs_diff(b) > 9;
        if jump {
            self.c[(a + b) / 2] = 0;
        }
        self.quiet = if jump || v < 3 { 0 } else { self.quiet + 1 };
        let last = if self.turn == 0 { b < 8 } else { b >= 56 };
        let crowned = v < 3 && last;
        if crowned {
            v += 2;
        }
        self.c[b] = v;
        self.chain = None;
        if jump && !crowned {
            let mut on = Vec::new();
            self.from(b, 2, &mut on);
            if !on.is_empty() {
                self.chain = Some(b);
                return;
            }
        }
        self.turn = 1 - self.turn;
    }
    fn over(&self) -> bool {
        self.quiet >= QUIET || self.moves().is_empty()
    }
    fn worth(&self, me: usize) -> i32 {
        if self.quiet >= QUIET {
            return 0;
        }
        // The side to move is stuck or has nothing left.
        if self.moves().is_empty() {
            return if self.turn == me { -WIN } else { WIN };
        }
        let mut s = 0;
        for (i, &v) in self.c.iter().enumerate() {
            let Some(p) = side_of(v) else { continue };
            let (x, y) = ((i % 8) as i32, (i / 8) as i32);
            let far = if p == 0 { 7 - y } else { y };
            let middle = 3 - (2 * x - 7).abs() / 2;
            let w = if v > 2 {
                170 + 2 * middle + 2 * (3 - (2 * y - 7).abs() / 2)
            } else {
                // The back row keeps kings away.
                100 + 3 * far + middle + if far == 0 { 8 } else { 0 }
            };
            s += if p == me { w } else { -w };
        }
        s
    }
    fn loud(&self) -> Vec<(usize, usize)> {
        self.jumps()
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    c: Vec<u8>,
    turn: usize,
    chain: Option<usize>,
    quiet: u16,
    /// The last whole move: where it began and ended.
    last: Option<(usize, usize)>,
    held: Option<usize>,
    level: usize,
    two: bool,
    rng: u64,
}

pub struct Checkers {
    b: Men,
    /// The piece picked up.
    held: Option<usize>,
    last: Option<(usize, usize)>,
    level: usize,
    two: bool,
    rng: Rng,
    /// A piece was tapped that cannot move while another must jump.
    must: bool,
}

/// The board of 8 x 8, for chess too.
pub fn grid() -> Grid {
    Grid {
        x: BOARD.x,
        y: BOARD.y + 124,
        cell: 155,
        cols: 8,
        rows: 8,
    }
}

/// The empty board: the dark squares are hatched.
pub fn squares(c: &mut Canvas, g: &Grid) {
    for i in 0..g.cols * g.rows {
        let (x, y) = (i % g.cols, i / g.cols);
        if (x + y) % 2 == 1 {
            hatch(c, g.cell(x, y));
        }
    }
    outline(c, g.rect(), 7, INK);
}

/// A dot where the piece in hand may go.
pub fn dot(c: &mut Canvas, r: Rect) {
    let (x, y) = r.centre();
    disc(c, x, y, r.w / 5, PAPER);
    disc(c, x, y, r.w * 3 / 20, INK);
}

/// A frame around a square, that shows on light and dark ones.
pub fn frame(c: &mut Canvas, r: Rect, thick: i32) {
    outline(c, r.grow(-3), thick + 6, PAPER);
    outline(c, r.grow(-6), thick, INK);
}

impl Checkers {
    pub fn new(level: usize, seed: u64) -> Checkers {
        Checkers {
            b: Men::start(),
            held: None,
            last: None,
            level: level.min(2),
            two: false,
            rng: Rng::new(seed),
            must: false,
        }
    }

    pub fn load(v: Value) -> Option<Checkers> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let c: [u8; 64] = s.c.try_into().ok()?;
        let n = |side| c.iter().filter(|&&v| side_of(v) == Some(side)).count();
        let light = |i: usize| (i % 8 + i / 8).is_multiple_of(2);
        let odd = c
            .iter()
            .enumerate()
            .any(|(i, &v)| v > 4 || v > 0 && light(i))
            || n(0) > 12
            || n(1) > 12
            || s.turn > 1
            || s.level > 2
            || s.quiet > QUIET
            || s.last.is_some_and(|(a, b)| a > 63 || b > 63)
            || s.chain
                .is_some_and(|i| i > 63 || side_of(c[i]) != Some(s.turn));
        if odd {
            return None;
        }
        let mut b = Men {
            c,
            turn: s.turn,
            chain: s.chain,
            quiet: s.quiet,
        };
        if b.jumps().is_empty() {
            b.chain = None;
        }
        // The tablet never waits.
        if !s.two && b.turn == 1 && !b.over() {
            return None;
        }
        let held = s.held.filter(|&i| b.moves().iter().any(|m| m.0 == i));
        Some(Checkers {
            held: b.chain.or(held),
            b,
            last: s.last,
            level: s.level,
            two: s.two,
            rng: Rng::new(s.rng),
            must: false,
        })
    }

    /// One step or jump, joined to the last one while a piece jumps on.
    fn go(&mut self, m: (usize, usize)) {
        let on = self.b.chain.is_some();
        self.b.play(m);
        self.last = match self.last {
            Some((a, _)) if on => Some((a, m.1)),
            _ => Some(m),
        };
        self.held = self.b.chain;
        self.must = false;
    }

    fn answer(&mut self) {
        while !self.two && self.b.turn == 1 && !self.b.over() {
            let Some(m) = best(&self.b, SKILL[self.level], &mut self.rng) else {
                break;
            };
            self.go(m);
        }
    }

    fn at(x: i32, y: i32) -> Option<usize> {
        grid().hit(x, y).map(|(x, y)| y * 8 + x)
    }

    fn put(&mut self, i: usize) -> Reply {
        if self.b.over() {
            return Reply::Same;
        }
        let moves = self.b.moves();
        if let Some(a) = self.held.filter(|&a| moves.contains(&(a, i))) {
            self.go((a, i));
            self.answer();
            return Reply::All;
        }
        if self.b.chain.is_some() || self.held == Some(i) {
            return Reply::Same;
        }
        let mine = side_of(self.b.c[i]) == Some(self.b.turn);
        if moves.iter().any(|m| m.0 == i) {
            self.held = Some(i);
            self.must = false;
            return Reply::All;
        }
        if mine && !self.b.jumps().is_empty() && !self.must {
            self.must = true;
            return Reply::All;
        }
        Reply::Same
    }
}

fn piece(c: &mut Canvas, x: i32, y: i32, r: i32, v: u8) {
    let Some(side) = side_of(v) else { return };
    disc(c, x, y, r + 5, PAPER);
    if side == 0 {
        disc(c, x, y, r, INK);
        let groove = Path::circle(x as f32, y as f32, r as f32 * 0.72);
        stroke(c, &groove, Stroke::round((r / 14).max(2) as f32), PAPER);
    } else {
        ring(c, x, y, r, (r / 8).max(4), INK);
        let groove = Path::circle(x as f32, y as f32, r as f32 * 0.66);
        stroke(c, &groove, Stroke::round((r / 18).max(2) as f32), INK);
    }
    if v > 2 {
        let p = star(x as f32, y as f32 + r as f32 * 0.04, r as f32 * 0.56);
        fill(c, &p, if side == 0 { PAPER } else { INK });
    }
}

impl Game for Checkers {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let names = if self.two {
            ["Black", "White"]
        } else {
            ["You", "Tablet"]
        };
        let over = self.b.over();
        let turn = (!over).then_some(self.b.turn);
        versus(f, c, BOARD.y + 58, names, turn, |c, x, y, who| {
            piece(c, x, y, 42, who as u8 + 1);
        });
        let g = grid();
        squares(c, &g);
        let cell = |i: usize| g.cell(i % 8, i / 8);
        if let Some((a, b)) = self.last {
            frame(c, cell(a), 5);
            frame(c, cell(b), 5);
        }
        for (i, &v) in self.b.c.iter().enumerate() {
            let (x, y) = cell(i).centre();
            piece(c, x, y, 58, v);
        }
        if over {
            return;
        }
        if let Some(a) = self.held {
            frame(c, cell(a), 12);
            for (_, to) in self.b.moves().into_iter().filter(|m| m.0 == a) {
                dot(c, cell(to));
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Tap(x, y) => Self::at(x, y).map_or(Reply::Same, |i| self.put(i)),
            // A drag: picked up here, put down there.
            Input::Down(x, y) => {
                let Some(i) = Self::at(x, y) else {
                    return Reply::Same;
                };
                let can = !self.b.over() && self.b.moves().iter().any(|m| m.0 == i);
                if can && self.held != Some(i) {
                    self.held = Some(i);
                    self.must = false;
                    return Reply::All;
                }
                Reply::Same
            }
            Input::Up(x, y) => {
                let to = Self::at(x, y);
                match (self.held, to) {
                    (Some(a), Some(b)) if a != b && self.b.moves().contains(&(a, b)) => self.put(b),
                    _ => Reply::Same,
                }
            }
            _ => Reply::Same,
        }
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
            return "No more moves.".into();
        }
        let who = match (self.two, self.b.turn) {
            (false, _) => "Your turn",
            (true, 0) => "Black’s turn",
            (true, _) => "White’s turn",
        };
        if self.b.chain.is_some() {
            return "Jump again with the same piece!".into();
        }
        if self.must || !self.b.jumps().is_empty() {
            return format!("{who}. There is a jump, so you must jump.");
        }
        match self.held {
            Some(_) => format!("{who}. Tap a dot to go there."),
            None => format!("{who}. Tap a piece."),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.b.over() {
            return None;
        }
        if self.b.quiet >= QUIET {
            let o = Outcome::draw("Nobody took a piece for a long time.");
            return Some(if self.two { o.uncounted() } else { o });
        }
        // The one who cannot move has lost.
        Some(match (self.two, self.b.turn) {
            (false, 1) => Outcome::won("The tablet cannot move any more!"),
            (false, _) => Outcome::lost("You cannot move any more."),
            (true, lost) => Outcome::won("Well played, both of you.")
                .title(if lost == 1 {
                    "Black wins!"
                } else {
                    "White wins!"
                })
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            c: self.b.c.to_vec(),
            turn: self.b.turn,
            chain: self.b.chain,
            quiet: self.b.quiet,
            last: self.last,
            held: self.held,
            level: self.level,
            two: self.two,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    squares(c, &g);
    for (x, y, v) in [(1, 0, 2), (0, 1, 2), (2, 1, 3), (1, 2, 1)] {
        let (x, y) = g.cell(x, y).centre();
        piece(c, x, y, g.cell * 3 / 8, v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn men(at: &[(usize, u8)]) -> Men {
        let mut m = Men::start();
        m.c = [0; 64];
        for &(i, v) in at {
            m.c[i] = v;
        }
        m
    }

    #[test]
    fn the_first_moves_are_known() {
        // Black has 7 first moves; 2 and 3 half-moves deep: 49 and 302.
        fn count(m: &Men, depth: u32) -> usize {
            if depth == 0 {
                return 1;
            }
            m.moves()
                .into_iter()
                .map(|v| {
                    let mut n = m.clone();
                    n.play(v);
                    // A chain is one move.
                    count(&n, if n.chain.is_some() { depth } else { depth - 1 })
                })
                .sum()
        }
        let m = Men::start();
        let known = [7, 49, 302, 1469, 7361, 36768];
        for (d, n) in known.into_iter().enumerate() {
            assert_eq!(count(&m, d as u32 + 1), n, "{d}");
        }
    }

    #[test]
    fn a_jump_must_be_made_goes_on_and_stops_at_a_crown() {
        let mut m = men(&[(42, 1), (33, 2), (17, 2), (62, 1)]);
        assert_eq!(m.moves(), vec![(42, 24)]);
        m.play((42, 24));
        assert_eq!(m.chain, Some(24));
        assert_eq!(m.moves(), vec![(24, 10)]);
        m.play((24, 10));
        assert_eq!(m.turn, 1);
        assert!(m.over(), "nothing left");
        assert_eq!(m.worth(0), WIN);
        let mut m = men(&[(19, 1), (10, 2), (12, 2), (3, 2), (46, 2)]);
        m.c[3] = 0;
        m.play((19, 1));
        assert_eq!((m.c[1], m.chain, m.turn), (3, None, 1));
    }

    #[test]
    fn hard_beats_easy() {
        let mut won = 0;
        for seed in 0..6 {
            let mut b = Men::start();
            let mut rng = Rng::new(seed);
            let hard = seed as usize % 2;
            while !b.over() {
                let skill = SKILL[if b.turn == hard { 2 } else { 0 }];
                b.play(best(&b, skill, &mut rng).unwrap());
            }
            won += usize::from(b.worth(hard) > 0);
        }
        assert!(won >= 5, "{won}");
    }
}

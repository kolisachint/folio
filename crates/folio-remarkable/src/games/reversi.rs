//! Reversi, against the tablet or a friend. The child is the black disc and
//! moves first; the tablet (or the friend) is the ring. Easy is on 6 x 6,
//! Medium and Hard on 8 x 8, where Hard looks much further ahead.
//!
//! The board is two sets of bits, 8 to a row; the small board is its top left
//! 6 x 6.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, ring, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::text::text_mid;
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "reversi",
    name: "Reversi",
    rule: "Turn over discs and end with the most.",
    how_to: "Tap a small dot to put your black disc there. \
             White discs caught between your discs turn black. \
             The most discs at the end wins. To play with a friend, tap Two players first.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Reversi::new(level, seed)),
    load: |v| Reversi::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Cells a side, by level.
const SIZE: [usize; 3] = [6, 8, 8];
const BLACK: u8 = 1;
const WHITE: u8 = 2;
/// Positions Hard may look at for one move: under 300 ms on the tablet.
const NODES: u32 = 60_000;
/// Entries of Hard's table of positions.
const TABLE: usize = 1 << 14;
/// Medium looks this many moves ahead.
const MEDIUM_DEPTH: u32 = 3;
/// The worth of one disc when the game is over.
const WON: i32 = 10_000;

const COL_FIRST: u64 = 0x0101_0101_0101_0101;
const COL_LAST: u64 = 0x8080_8080_8080_8080;

/// The cells of the board.
fn mask(n: usize) -> u64 {
    let row = (1u64 << n) - 1;
    (0..n).fold(0, |m, r| m | row << (8 * r))
}

/// Every cell one step on in direction `d` of 8.
fn step(x: u64, d: usize) -> u64 {
    match d {
        0 => (x << 1) & !COL_FIRST,
        1 => (x >> 1) & !COL_LAST,
        2 => x << 8,
        3 => x >> 8,
        4 => (x << 9) & !COL_FIRST,
        5 => (x >> 9) & !COL_LAST,
        6 => (x << 7) & !COL_LAST,
        _ => (x >> 7) & !COL_FIRST,
    }
}

/// Where the side with `me` may play.
fn moves(me: u64, opp: u64, m: u64) -> u64 {
    let empty = m & !(me | opp);
    let mut out = 0;
    for d in 0..8 {
        let mut run = step(me, d) & opp;
        for _ in 0..5 {
            run |= step(run, d) & opp;
        }
        out |= step(run, d) & empty;
    }
    out
}

/// What a disc of `me` at `bit` turns over.
fn flips(me: u64, opp: u64, bit: u64) -> u64 {
    let mut out = 0;
    for d in 0..8 {
        let mut run = 0;
        let mut at = step(bit, d);
        while at & opp != 0 {
            run |= at;
            at = step(at, d);
        }
        if at & me != 0 {
            out |= run;
        }
    }
    out
}

fn bits(mut x: u64) -> impl Iterator<Item = u64> {
    std::iter::from_fn(move || {
        (x != 0).then(|| {
            let bit = 1 << x.trailing_zeros();
            x ^= bit;
            bit
        })
    })
}

/// The corners, and the cells beside each.
fn corners(n: usize) -> [(u64, u64); 4] {
    let at = |c: usize, r: usize| 1u64 << (8 * r + c);
    let l = n - 1;
    [(0, 0), (l, 0), (0, l), (l, l)].map(|(c, r)| {
        let c1 = if c == 0 { 1 } else { c - 1 };
        let r1 = if r == 0 { 1 } else { r - 1 };
        (at(c, r), at(c1, r) | at(c, r1) | at(c1, r1))
    })
}

/// How good a position is for `me`, who is to move.
fn worth(me: u64, opp: u64, n: usize) -> i32 {
    let m = mask(n);
    let mut s = 0;
    let count = |x: u64| x.count_ones() as i32;
    for (corner, beside) in corners(n) {
        if me & corner != 0 {
            s += 100;
        } else if opp & corner != 0 {
            s -= 100;
        } else {
            s -= 20 * (count(me & beside) - count(opp & beside));
        }
    }
    s + 8 * (count(moves(me, opp, m)) - count(moves(opp, me, m)))
}

/// What the table of positions remembers.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    me: u64,
    opp: u64,
    depth: u32,
    value: i32,
    /// -1: at most `value`; 1: at least; 0: just that.
    bound: i8,
    best: u64,
}

struct Search {
    n: usize,
    table: Vec<Seen>,
    nodes: u32,
    budget: u32,
    out: bool,
}

impl Search {
    fn new(n: usize, budget: u32) -> Search {
        Search {
            n,
            table: vec![Seen::default(); TABLE],
            nodes: 0,
            budget,
            out: false,
        }
    }

    fn slot(me: u64, opp: u64) -> usize {
        let h = me.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ opp.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        (h >> 40) as usize % TABLE
    }

    /// Negamax with alpha and beta: the worth for `me`, who is to move.
    fn value(&mut self, me: u64, opp: u64, depth: u32, mut a: i32, b: i32, passed: bool) -> i32 {
        if self.nodes >= self.budget {
            self.out = true;
            return 0;
        }
        self.nodes += 1;
        if me | opp == mask(self.n) {
            return (me.count_ones() as i32 - opp.count_ones() as i32) * WON;
        }
        if depth == 0 {
            return worth(me, opp, self.n);
        }
        let slot = Self::slot(me, opp);
        let seen = self.table[slot];
        let known = seen.me == me && seen.opp == opp;
        if known && seen.depth >= depth {
            let enough = match seen.bound {
                0 => true,
                1 => seen.value >= b,
                _ => seen.value <= a,
            };
            if enough {
                return seen.value;
            }
        }
        let can = moves(me, opp, mask(self.n));
        if can == 0 {
            if passed {
                return (me.count_ones() as i32 - opp.count_ones() as i32) * WON;
            }
            return -self.value(opp, me, depth, -b, -a, true);
        }
        let from = a;
        let (mut best, mut at) = (i32::MIN + 1, 0);
        // The remembered move first, then the corners.
        let first = if known { can & seen.best } else { 0 };
        let held = corners(self.n).iter().fold(0, |m, c| m | c.0);
        let good = can & held & !first;
        let rest = can & !(first | good);
        for bit in bits(first).chain(bits(good)).chain(bits(rest)) {
            let turned = flips(me, opp, bit);
            let v = -self.value(opp ^ turned, me | bit | turned, depth - 1, -b, -a, false);
            if self.out {
                return 0;
            }
            if v > best {
                (best, at) = (v, bit);
            }
            a = a.max(v);
            if a >= b {
                break;
            }
        }
        self.table[slot] = Seen {
            me,
            opp,
            depth,
            value: best,
            bound: i8::from(best >= b) - i8::from(best <= from),
            best: at,
        };
        best
    }

    /// The best of the moves in `can` at this depth, the first of equals in
    /// the order given; `None` when the budget ran out.
    fn best(&mut self, me: u64, opp: u64, can: &[u64], depth: u32) -> Option<u64> {
        let (mut best, mut at) = (i32::MIN + 1, 0);
        for &bit in can {
            let turned = flips(me, opp, bit);
            let v = -self.value(
                opp ^ turned,
                me | bit | turned,
                depth - 1,
                i32::MIN + 1,
                -best,
                false,
            );
            if self.out {
                return None;
            }
            if v > best {
                (best, at) = (v, bit);
            }
        }
        Some(at)
    }
}

/// The tablet's move, one bit, and the positions it looked at. There must be
/// a move.
fn choose(me: u64, opp: u64, level: usize, rng: &mut Rng) -> (u64, u32) {
    let n = SIZE[level];
    let mut can: Vec<u64> = bits(moves(me, opp, mask(n))).collect();
    // Equal moves are not always the same one.
    rng.shuffle(&mut can);
    if can.len() == 1 {
        return (can[0], 0);
    }
    let mut s = Search::new(n, NODES);
    let best = match level {
        0 => {
            // Easy takes the most discs, and often anything.
            if rng.chance(1, 2) {
                return (can[0], 0);
            }
            let most = can.iter().copied();
            return (
                most.max_by_key(|&b| flips(me, opp, b).count_ones())
                    .unwrap_or(can[0]),
                0,
            );
        }
        1 => s.best(me, opp, &can, MEDIUM_DEPTH).unwrap_or(can[0]),
        _ => {
            // Deeper and deeper until the budget is spent; near the end this
            // reaches the last disc.
            let empty = (mask(n) & !(me | opp)).count_ones();
            let mut best = can[0];
            for depth in 1..=empty {
                let Some(b) = s.best(me, opp, &can, depth) else {
                    break;
                };
                best = b;
                // Look at it first next time.
                can.retain(|&m| m != b);
                can.insert(0, b);
            }
            best
        }
    };
    (best, s.nodes)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    two: bool,
    discs: [u64; 2],
    turn: u8,
    last: Option<u32>,
    passed: u8,
    rng: u64,
}

#[derive(Debug, Clone)]
pub struct Reversi {
    level: usize,
    two: bool,
    /// Black's and White's.
    discs: [u64; 2],
    turn: u8,
    /// The bit number of the latest disc.
    last: Option<u32>,
    /// Who had to pass after the latest move, or 0.
    passed: u8,
    rng: Rng,
    /// A cell was tapped where one may not play.
    wrong: bool,
}

impl Reversi {
    pub fn new(level: usize, seed: u64) -> Reversi {
        let level = level.min(2);
        let h = SIZE[level] / 2;
        let at = |c: usize, r: usize| 1u64 << (8 * r + c);
        Reversi {
            level,
            two: false,
            discs: [at(h, h - 1) | at(h - 1, h), at(h - 1, h - 1) | at(h, h)],
            turn: BLACK,
            last: None,
            passed: 0,
            rng: Rng::new(seed),
            wrong: false,
        }
    }

    pub fn load(v: Value) -> Option<Reversi> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 || !(s.turn == BLACK || s.turn == WHITE) {
            return None;
        }
        let n = SIZE[s.level];
        let [b, w] = s.discs;
        let start = Reversi::new(s.level, 0);
        let centre = start.discs[0] | start.discs[1];
        let g = Reversi {
            level: s.level,
            two: s.two,
            discs: s.discs,
            turn: s.turn,
            last: s.last,
            passed: s.passed,
            rng: Rng::new(s.rng),
            wrong: false,
        };
        let odd = b & w != 0
            || (b | w) & !mask(n) != 0
            || (b | w) & centre != centre
            || s.passed > WHITE
            || s.last.is_some_and(|i| i >= 64 || (b | w) & (1 << i) == 0)
            || (!g.over() && g.can() == 0)
            || (!g.over() && !g.two && g.turn != BLACK);
        (!odd).then_some(g)
    }

    fn n(&self) -> usize {
        SIZE[self.level]
    }

    fn of(&self, who: u8) -> u64 {
        self.discs[usize::from(who == WHITE)]
    }

    fn count(&self, who: u8) -> u32 {
        self.of(who).count_ones()
    }

    /// Where the side to move may play.
    fn can(&self) -> u64 {
        moves(self.of(self.turn), self.of(3 - self.turn), mask(self.n()))
    }

    fn over(&self) -> bool {
        let [b, w] = self.discs;
        let m = mask(self.n());
        moves(b, w, m) == 0 && moves(w, b, m) == 0
    }

    fn started(&self) -> bool {
        self.last.is_some()
    }

    /// Puts a disc for the side to move, which may play at `bit`, and finds
    /// who is next.
    fn put(&mut self, bit: u64) {
        let turned = flips(self.of(self.turn), self.of(3 - self.turn), bit);
        let me = usize::from(self.turn == WHITE);
        self.discs[me] |= bit | turned;
        self.discs[1 - me] &= !turned;
        self.last = Some(bit.trailing_zeros());
        self.turn = 3 - self.turn;
        if self.can() == 0 && !self.over() {
            self.passed = self.turn;
            self.turn = 3 - self.turn;
        }
    }

    fn play(&mut self, bit: u64) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        if self.can() & bit == 0 {
            let told = std::mem::replace(&mut self.wrong, true);
            return if told { Reply::Same } else { Reply::All };
        }
        self.wrong = false;
        self.passed = 0;
        self.put(bit);
        // The tablet answers at once, twice over if the child must pass.
        while !self.two && self.turn == WHITE && !self.over() {
            let (b, _) = choose(self.of(WHITE), self.of(BLACK), self.level, &mut self.rng);
            self.put(b);
        }
        Reply::All
    }

    fn grid(&self) -> Grid {
        let area = Rect::new(BOARD.x, BOARD.y + 192, BOARD.w, BOARD.h - 196);
        Grid::fit(area, self.n(), self.n())
    }

    fn names(&self) -> [&'static str; 2] {
        if self.two {
            ["Black", "White"]
        } else {
            ["You", "Tablet"]
        }
    }
}

fn piece(c: &mut Canvas, x: i32, y: i32, r: i32, who: u8) {
    if who == BLACK {
        disc(c, x, y, r, INK);
    } else {
        ring(c, x, y, r, r / 4, INK);
    }
}

impl Game for Reversi {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        // Who is who, and how many each has.
        for (i, name) in self.names().into_iter().enumerate() {
            let who = i as u8 + 1;
            let x = BOARD.x + 200 + i as i32 * 620;
            let y = BOARD.y + 90;
            piece(c, x, y, 40, who);
            let text = format!("{name}  {}", self.count(who));
            let at = (x + 68) as f32;
            text_mid(f, c, Face::SerifBold, 64.0, at, y as f32, &text, INK);
        }
        let g = self.grid();
        g.lines(c, 4, 8);
        let can = if self.over() { 0 } else { self.can() };
        for row in 0..g.rows {
            for col in 0..g.cols {
                let i = (8 * row + col) as u32;
                let bit = 1u64 << i;
                let (x, y) = g.cell(col, row).centre();
                let r = g.cell * 3 / 8;
                let who = if self.discs[0] & bit != 0 {
                    BLACK
                } else if self.discs[1] & bit != 0 {
                    WHITE
                } else {
                    if can & bit != 0 {
                        disc(c, x, y, g.cell / 10, INK);
                    }
                    continue;
                };
                piece(c, x, y, r, who);
                if self.last == Some(i) {
                    disc(c, x, y, r / 3, if who == BLACK { PAPER } else { INK });
                }
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        match self.grid().hit(x, y) {
            Some((col, row)) => self.play(1 << (8 * row + col)),
            None => Reply::Same,
        }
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
        if self.over() {
            let full = self.discs[0] | self.discs[1] == mask(self.n());
            return if full {
                "The board is full."
            } else {
                "Nobody can move. The game is over."
            }
            .into();
        }
        if self.wrong {
            return "You can only play on a small dot.".into();
        }
        let black = self.turn == BLACK;
        let s = if self.two {
            match (self.passed, black) {
                (0, true) => "Black’s turn.",
                (0, false) => "White’s turn.",
                (_, true) => "White has no move. Black goes again.",
                (_, false) => "Black has no move. White goes again.",
            }
        } else {
            match self.passed {
                BLACK => "You had no move, so the tablet played again.",
                WHITE => "The tablet has no move. Go again!",
                _ if !self.started() => "Your turn. Tap a small dot.",
                _ => "Your turn.",
            }
        };
        s.into()
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let (a, b) = (self.count(BLACK), self.count(WHITE));
        let o = if self.two {
            let text = format!("Black {a}, White {b}. Well played, both of you.");
            match a.cmp(&b) {
                std::cmp::Ordering::Greater => Outcome::won(text).title("Black wins!"),
                std::cmp::Ordering::Less => Outcome::won(text).title("White wins!"),
                std::cmp::Ordering::Equal => Outcome::draw(text),
            }
            .uncounted()
        } else {
            match a.cmp(&b) {
                std::cmp::Ordering::Greater => {
                    Outcome::won(format!("{a} discs to {b}. Brilliant!"))
                }
                std::cmp::Ordering::Less => {
                    Outcome::lost(format!("You got {a}, the tablet {b}. You can beat it!"))
                }
                std::cmp::Ordering::Equal => Outcome::draw(format!("{a} discs each. Well played.")),
            }
        };
        Some(o)
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            two: self.two,
            discs: self.discs,
            turn: self.turn,
            last: self.last,
            passed: self.passed,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// The four discs of the start.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 2, 2);
    g.lines(c, 5, 8);
    for (col, row, who) in [(0, 0, WHITE), (1, 0, BLACK), (0, 1, BLACK), (1, 1, WHITE)] {
        let (x, y) = g.cell(col, row).centre();
        piece(c, x, y, g.cell * 3 / 8, who);
    }
}

#[cfg(test)]
mod tests {
    use super::super::End;
    use super::*;

    fn tap(g: &Reversi, bit: u64) -> Input {
        let i = bit.trailing_zeros() as usize;
        let (x, y) = g.grid().cell(i % 8, i / 8).centre();
        Input::Tap(x, y)
    }

    /// The moves and flips as the rules say them, cell by cell.
    fn slow(me: u64, opp: u64, n: i32, x: i32, y: i32) -> u64 {
        let at = |x: i32, y: i32| 1u64 << (8 * y + x);
        let mut out = 0;
        if (me | opp) & at(x, y) != 0 {
            return 0;
        }
        for (dx, dy) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (-1, -1),
            (-1, 1),
            (1, -1),
        ] {
            let (mut px, mut py, mut run) = (x + dx, y + dy, 0);
            while (0..n).contains(&px) && (0..n).contains(&py) {
                if opp & at(px, py) != 0 {
                    run |= at(px, py);
                } else {
                    if me & at(px, py) != 0 {
                        out |= run;
                    }
                    break;
                }
                (px, py) = (px + dx, py + dy);
            }
        }
        out
    }

    #[test]
    fn moves_and_flips_are_those_of_the_rules() {
        for level in 0..3 {
            for seed in 0..30 {
                let mut g = Reversi::new(level, seed);
                let mut rng = Rng::new(seed);
                let n = g.n() as i32;
                while !g.over() {
                    let (me, opp) = (g.of(g.turn), g.of(3 - g.turn));
                    let mut can = 0;
                    for y in 0..n {
                        for x in 0..n {
                            let bit = 1u64 << (8 * y + x);
                            let f = slow(me, opp, n, x, y);
                            if (me | opp) & bit == 0 {
                                assert_eq!(flips(me, opp, bit), f);
                            }
                            if f != 0 {
                                can |= bit;
                            }
                        }
                    }
                    assert_eq!(g.can(), can);
                    let l: Vec<u64> = bits(can).collect();
                    g.put(l[rng.below(l.len())]);
                }
            }
        }
    }

    #[test]
    fn a_tap_and_a_slid_finger_play_alike_and_a_wrong_cell_is_said() {
        for level in 0..3 {
            let g = Reversi::new(level, 5);
            assert_eq!(g.can().count_ones(), 4);
            let bit = bits(g.can()).next().unwrap();
            let (mut a, mut b) = (g.clone(), g.clone());
            assert_eq!(a.input(tap(&g, bit)), Reply::All);
            let Input::Tap(x, y) = tap(&g, bit) else {
                unreachable!()
            };
            assert_eq!(b.input(Input::Down(x - 100, y)), Reply::Same);
            assert_eq!(b.input(Input::Up(x, y)), Reply::All);
            assert_eq!(a.save(), b.save());
            assert_eq!(a.turn, BLACK, "the tablet answered");
            assert!(!a.buttons()[0].enabled);
            let mut w = g.clone();
            assert_eq!(w.input(tap(&g, 1)), Reply::All);
            assert!(w.status().contains("dot"));
            assert_eq!(w.input(tap(&g, 1)), Reply::Same);
        }
    }

    #[test]
    fn a_pass_is_said() {
        let mut seen = false;
        for seed in 0..300 {
            let mut g = Reversi::new(0, seed);
            g.act(0);
            let mut rng = Rng::new(seed);
            while !g.over() {
                g.passed = 0;
                let l: Vec<u64> = bits(g.can()).collect();
                let who = g.turn;
                g.put(l[rng.below(l.len())]);
                if g.passed != 0 && !g.over() {
                    assert_eq!(g.turn, who);
                    assert!(g.status().contains("no move"));
                    assert!(Reversi::load(g.save()).is_some());
                    seen = true;
                }
            }
            if seen {
                break;
            }
        }
        assert!(seen);
    }

    #[test]
    fn games_are_won_and_lost_by_playing() {
        for level in 0..3 {
            let (mut won, mut lost) = (false, false);
            for seed in 0..40 {
                let mut g = Reversi::new(level, seed);
                let mut rng = Rng::new(seed + 7);
                // The child plays at random, or, every other game, well.
                while g.outcome().is_none() {
                    let l: Vec<u64> = bits(g.can()).collect();
                    let bit = if seed % 2 == 1 {
                        let skill = if level == 0 { 1 } else { 2 };
                        let n_fits = SIZE[skill] == g.n();
                        if n_fits {
                            choose(g.of(BLACK), g.of(WHITE), skill, &mut rng).0
                        } else {
                            let mut s = Search::new(g.n(), NODES);
                            s.best(g.of(BLACK), g.of(WHITE), &l, 4).unwrap()
                        }
                    } else {
                        l[rng.below(l.len())]
                    };
                    assert_eq!(g.input(tap(&g, bit)), Reply::All);
                    assert!(Reversi::load(g.save()).is_some());
                }
                match g.outcome().map(|o| o.end) {
                    Some(End::Won) => won = true,
                    Some(End::Lost) => lost = true,
                    _ => {}
                }
                if won && lost {
                    break;
                }
            }
            assert!(won && lost, "{level}: {won} {lost}");
        }
    }

    #[test]
    fn hard_stays_within_its_budget() {
        let mut longest = std::time::Duration::ZERO;
        let mut most = 0;
        for seed in 0..4 {
            let mut g = Reversi::new(2, seed);
            g.act(0);
            let mut rng = Rng::new(seed);
            while !g.over() {
                let t = std::time::Instant::now();
                let (bit, nodes) = choose(g.of(g.turn), g.of(3 - g.turn), 2, &mut rng);
                longest = longest.max(t.elapsed());
                most = most.max(nodes);
                assert!(g.can() & bit != 0);
                g.put(bit);
            }
        }
        assert!(most <= NODES);
        println!("reversi hard: {most} nodes, longest move {longest:?}");
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Reversi::new(0, 1).save();
        assert!(Reversi::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(5)),
            ("discs", serde_json::json!([1, 1])),
            ("discs", serde_json::json!([u64::MAX, 0])),
            ("discs", serde_json::json!([0, 0])),
            ("turn", serde_json::json!(0)),
            ("turn", serde_json::json!(2)),
            ("last", serde_json::json!(99)),
            ("passed", serde_json::json!(9)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Reversi::load(v).is_none(), "{key}");
        }
        assert!(Reversi::load(Value::Null).is_none());
    }
}

//! Chess, against the tablet or a friend. The rules are Inkboard's; how the
//! tablet weighs a position follows OpenMove (both MIT, see
//! `THIRD_PARTY.md`).

mod pieces;
mod rules;

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::rules::{Color, Move, PieceKind, Position, Square};
use super::board::Grid;
use super::checkers::{dot, frame, grid, squares};
use super::duel::{best, Duel, Skill, WIN};
use super::party::versus;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "chess",
    name: "Chess",
    rule: "Catch the other king.",
    how_to: "Tap a piece: dots show where it can go. Tap a dot to move there. \
             A king that is under attack is in check and must be saved. \
             When it cannot be saved it is mate, and the game is won.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Chess::new(level, seed)),
    load: |v| Chess::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SKILL: [Skill; 3] = [
    Skill {
        depth: 1,
        boards: 400,
        slips: 4,
    },
    Skill {
        depth: 2,
        boards: 3000,
        slips: 1,
    },
    Skill {
        depth: 4,
        boards: 9000,
        slips: 0,
    },
];

/// Half-moves kept to take back and to see a position come again.
const KEEP: usize = 200;

fn number(c: Color) -> usize {
    usize::from(c == Color::Black)
}

fn price(k: PieceKind) -> i32 {
    match k {
        PieceKind::Pawn => 100,
        PieceKind::Knight => 320,
        PieceKind::Bishop => 330,
        PieceKind::Rook => 500,
        PieceKind::Queen => 900,
        PieceKind::King => 0,
    }
}

/// What the tablet looks through. Below the first move it uses moves that
/// may leave the king alone: taking a king then ends the game, which costs
/// far less than looking for check at every board.
#[derive(Clone)]
struct Think {
    p: Position,
    first: bool,
    /// The king that was taken.
    taken: Option<Color>,
}

impl Think {
    fn takes(&self, m: &Move) -> i32 {
        self.p.piece_at(m.to).map_or(0, |t| {
            price(t.kind) + 1000 * i32::from(t.kind == PieceKind::King)
        })
    }
}

impl Duel for Think {
    type Move = Move;
    fn side(&self) -> usize {
        number(self.p.side_to_move)
    }
    fn moves(&self) -> Vec<Move> {
        if self.first {
            return self.p.legal_moves();
        }
        let mut all = self.p.pseudo_legal_moves();
        all.retain(|m| matches!(m.promotion, None | Some(PieceKind::Queen)));
        all.sort_by_key(|m| {
            let by = self.p.piece_at(m.from).map_or(0, |p| price(p.kind) / 100);
            by - 10 * self.takes(m) - 500 * i32::from(m.promotion.is_some())
        });
        all
    }
    fn play(&mut self, m: Move) {
        self.first = false;
        let king = self.p.piece_at(m.to);
        self.taken = king.filter(|t| t.kind == PieceKind::King).map(|t| t.color);
        self.p = self.p.apply_unchecked(m);
    }
    fn over(&self) -> bool {
        self.taken.is_some()
    }
    fn worth(&self, me: usize) -> i32 {
        if let Some(lost) = self.taken {
            return if number(lost) == me { -WIN } else { WIN };
        }
        let mut all = [0; 2];
        let mut late = 0;
        for i in 0..64u8 {
            if let Some(p) = self.p.piece_at(Square(i)) {
                late += price(p.kind);
            }
        }
        // Without most of the pieces the king comes out.
        let late = late < 2700;
        for i in 0..64u8 {
            let Some(p) = self.p.piece_at(Square(i)) else {
                continue;
            };
            let (f, r) = (i32::from(i % 8), i32::from(i / 8));
            let ahead = if p.color == Color::White { r } else { 7 - r };
            let middle = 6 - (2 * f - 7).abs().max((2 * r - 7).abs());
            let place = match p.kind {
                PieceKind::Pawn => {
                    let wide = (2 * f - 7).abs();
                    ahead * if late { 14 } else { 4 } + if wide <= 1 && ahead > 2 { 18 } else { 0 }
                }
                PieceKind::Knight => middle * 6 - if ahead == 0 { 14 } else { 0 },
                PieceKind::Bishop => middle * 3 - if ahead == 0 { 12 } else { 0 },
                PieceKind::Rook => i32::from(ahead == 6) * 20 + middle.min(2) * 2,
                PieceKind::Queen => middle,
                PieceKind::King if late => middle * 6,
                PieceKind::King => -ahead * 25 + if (2..=5).contains(&f) { -12 } else { 18 },
            };
            all[number(p.color)] += price(p.kind) + place;
        }
        all[me] - all[1 - me]
    }
    fn loud(&self) -> Vec<Move> {
        let mut all = self.p.pseudo_legal_moves();
        all.retain(|m| self.p.piece_at(m.to).is_some());
        all.sort_by_key(|m| {
            let by = self.p.piece_at(m.from).map_or(0, |p| price(p.kind) / 100);
            by - 10 * self.takes(m)
        });
        all
    }
}

/// The tablet's move.
fn choose(p: &Position, level: usize, rng: &mut Rng) -> Option<Move> {
    let t = Think {
        p: p.clone(),
        first: true,
        taken: None,
    };
    let m = best(&t, SKILL[level], rng)?;
    // Not a stalemate when another move would do.
    let stale = |m: Move| {
        let n = p.apply_unchecked(m);
        n.legal_moves().is_empty() && !n.is_in_check()
    };
    let me = number(p.side_to_move);
    if stale(m) && t.worth(me) > 0 {
        return p.legal_moves().into_iter().find(|&m| !stale(m)).or(Some(m));
    }
    // A mate in one is always seen above Easy.
    if level > 0 {
        let mate = p.legal_moves().into_iter().find(|&m| {
            let n = p.apply_unchecked(m);
            n.is_in_check() && n.legal_moves().is_empty()
        });
        return mate.or(Some(m));
    }
    Some(m)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    On,
    Mate,
    Stale,
    /// Nobody can win, or nothing happens any more.
    Drawn,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    /// Every position from the first one kept, as FEN.
    past: Vec<String>,
    /// From and to of the last move.
    last: Option<(u8, u8)>,
    held: Option<u8>,
    /// Where a pawn is to become something else.
    promote: Option<u8>,
    level: usize,
    two: bool,
    rng: u64,
}

pub struct Chess {
    p: Position,
    /// The positions before this one.
    past: Vec<Position>,
    last: Option<(u8, u8)>,
    held: Option<Square>,
    /// A pawn at the far end: what shall it be?
    promote: Option<(Square, Square)>,
    level: usize,
    two: bool,
    rng: Rng,
    /// The moves from here, and how the game stands.
    legal: Vec<Move>,
    state: State,
}

const GIFTS: [PieceKind; 4] = [
    PieceKind::Queen,
    PieceKind::Rook,
    PieceKind::Bishop,
    PieceKind::Knight,
];

fn gift(i: usize) -> Rect {
    let g = grid().rect();
    Rect::new(g.x + 216 + i as i32 * 202, g.y + 520, 202, 202)
}

/// The place of a square; White sits at the bottom.
fn cell(g: &Grid, s: Square) -> Rect {
    g.cell(s.file() as usize, 7 - s.rank() as usize)
}

impl Chess {
    pub fn new(level: usize, seed: u64) -> Chess {
        let mut g = Chess {
            p: Position::start(),
            past: Vec::new(),
            last: None,
            held: None,
            promote: None,
            level: level.min(2),
            two: false,
            rng: Rng::new(seed),
            legal: Vec::new(),
            state: State::On,
        };
        g.look();
        g
    }

    pub fn load(v: Value) -> Option<Chess> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 || s.past.len() > KEEP + 1 {
            return None;
        }
        let mut past: Vec<Position> = s
            .past
            .iter()
            .map(|f| Position::parse(f))
            .collect::<Option<_>>()?;
        let p = past.pop()?;
        let odd = s.last.is_some_and(|(a, b)| a > 63 || b > 63);
        if odd {
            return None;
        }
        let mut g = Chess {
            p,
            past,
            last: s.last,
            held: None,
            promote: None,
            level: s.level,
            two: s.two,
            rng: Rng::new(s.rng),
            legal: Vec::new(),
            state: State::On,
        };
        g.look();
        // The tablet never waits.
        let waits = !g.two && g.p.side_to_move == Color::Black && g.state == State::On;
        if waits {
            return None;
        }
        let held = s.held.map(Square);
        g.held = held.filter(|&h| g.legal.iter().any(|m| m.from == h));
        if let (Some(from), Some(to)) = (g.held, s.promote.map(Square)) {
            let mut there = g.legal.iter().filter(|m| m.from == from && m.to == to);
            if there.any(|m| m.promotion.is_some()) {
                g.promote = Some((from, to));
            }
        }
        Some(g)
    }

    /// Finds the moves from here and how the game stands.
    fn look(&mut self) {
        self.legal = self.p.legal_moves();
        let same = |q: &&Position| {
            (0..64).all(|i| q.piece_at(Square(i)) == self.p.piece_at(Square(i)))
                && q.side_to_move == self.p.side_to_move
                && q.castling == self.p.castling
        };
        self.state = if self.legal.is_empty() {
            if self.p.is_in_check() {
                State::Mate
            } else {
                State::Stale
            }
        } else if self.p.too_few()
            || self.p.halfmove_clock >= 100
            || self.past.iter().filter(same).count() >= 2
        {
            State::Drawn
        } else {
            State::On
        };
    }

    fn go(&mut self, m: Move) {
        let next = self.p.apply_unchecked(m);
        self.past.push(std::mem::replace(&mut self.p, next));
        if self.past.len() > KEEP {
            self.past.remove(0);
        }
        self.last = Some((m.from.0, m.to.0));
        self.held = None;
        self.promote = None;
        self.look();
    }

    /// The child's move, and the tablet's answer.
    fn play(&mut self, m: Move) {
        self.go(m);
        if !self.two && self.state == State::On {
            if let Some(m) = choose(&self.p, self.level, &mut self.rng) {
                self.go(m);
            }
        }
    }

    fn put(&mut self, to: Square) -> Reply {
        if let Some(from) = self.held {
            let found: Vec<Move> = self
                .legal
                .iter()
                .copied()
                .filter(|m| m.from == from && m.to == to)
                .collect();
            match found[..] {
                [] => {}
                [m] => {
                    self.play(m);
                    return Reply::All;
                }
                _ => {
                    self.promote = Some((from, to));
                    return Reply::All;
                }
            }
        }
        self.pick(to)
    }

    fn pick(&mut self, s: Square) -> Reply {
        if self.held == Some(s) || !self.legal.iter().any(|m| m.from == s) {
            return Reply::Same;
        }
        self.held = Some(s);
        Reply::All
    }

    fn at(x: i32, y: i32) -> Option<Square> {
        let (col, row) = grid().hit(x, y)?;
        Some(Square(((7 - row) * 8 + col) as u8))
    }

    fn who(&self) -> &'static str {
        match (self.two, self.p.side_to_move) {
            (false, Color::White) => "Your turn",
            (false, Color::Black) => "The tablet’s turn",
            (true, Color::White) => "White’s turn",
            (true, Color::Black) => "Black’s turn",
        }
    }
}

impl Game for Chess {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let names = if self.two {
            ["White", "Black"]
        } else {
            ["You", "Tablet"]
        };
        let on = self.state == State::On;
        let turn = on.then_some(number(self.p.side_to_move));
        versus(f, c, BOARD.y + 58, names, turn, |c, x, y, who| {
            let r = Rect::new(x - 54, y - 58, 108, 108);
            pieces::draw(c, r, PieceKind::King, who == 0);
        });
        let g = grid();
        squares(c, &g);
        if let Some((a, b)) = self.last {
            frame(c, cell(&g, Square(a)), 5);
            frame(c, cell(&g, Square(b)), 5);
        }
        for i in 0..64u8 {
            if let Some(p) = self.p.piece_at(Square(i)) {
                pieces::draw(c, cell(&g, Square(i)), p.kind, p.color == Color::White);
            }
        }
        if self.p.is_in_check() {
            if let Some(k) = self.p.king_square(self.p.side_to_move) {
                frame(c, cell(&g, k), 16);
            }
        }
        if let Some(from) = self.held {
            frame(c, cell(&g, from), 11);
            for m in self.legal.iter().filter(|m| m.from == from) {
                let r = cell(&g, m.to);
                if self.p.piece_at(m.to).is_some() {
                    frame(c, r, 9);
                }
                dot(c, r);
            }
        }
        if self.promote.is_some() {
            let all = gift(0).union(gift(3)).grow(26);
            block(c, all, PAPER);
            outline(c, all, 10, INK);
            for (i, k) in GIFTS.into_iter().enumerate() {
                outline(c, gift(i).grow(-6), 4, INK);
                let white = self.p.side_to_move == Color::White;
                pieces::draw(c, gift(i).grow(-14), k, white);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.state != State::On {
            return Reply::Same;
        }
        if let Some((from, to)) = self.promote {
            let Input::Tap(x, y) = i else {
                return Reply::Same;
            };
            let kind = (0..4).find(|&i| gift(i).contains(x, y)).map(|i| GIFTS[i]);
            let m = self
                .legal
                .iter()
                .copied()
                .find(|m| m.from == from && m.to == to && m.promotion == kind);
            match (kind, m) {
                (Some(_), Some(m)) => self.play(m),
                // Beside the pieces: the pawn stays where it was.
                _ => self.promote = None,
            }
            return Reply::All;
        }
        match i {
            Input::Tap(x, y) => Self::at(x, y).map_or(Reply::Same, |s| self.put(s)),
            // A drag: picked up here, put down there.
            Input::Down(x, y) => match (Self::at(x, y), self.held) {
                (Some(s), Some(h)) if self.legal.iter().any(|m| m.from == h && m.to == s) => {
                    Reply::Same
                }
                (Some(s), _) => self.pick(s),
                _ => Reply::Same,
            },
            Input::Up(x, y) => match (Self::at(x, y), self.held) {
                (Some(s), Some(h)) if self.legal.iter().any(|m| m.from == h && m.to == s) => {
                    self.put(s)
                }
                _ => Reply::Same,
            },
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match n {
            0 if self.last.is_none() && self.past.is_empty() => {
                self.two = !self.two;
                Reply::All
            }
            1 if !self.past.is_empty() => {
                // Against the tablet its answer goes too.
                let mut steps = if self.two { 1 } else { 2 };
                while steps > 0 {
                    let Some(p) = self.past.pop() else { break };
                    self.p = p;
                    steps -= 1;
                }
                (self.held, self.promote, self.last) = (None, None, None);
                self.look();
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    fn buttons(&self) -> Vec<GameButton> {
        let begun = self.last.is_some() || !self.past.is_empty();
        let back = if self.two {
            !self.past.is_empty()
        } else {
            self.past.len() > 1
        };
        vec![
            GameButton::new("Two players").on(self.two).enabled(!begun),
            GameButton::new("Take back").enabled(back),
        ]
    }

    fn status(&self) -> String {
        match self.state {
            State::Mate => return "Checkmate!".into(),
            State::Stale => return "No move is left, but no check: a draw.".into(),
            State::Drawn => return "A draw.".into(),
            State::On => {}
        }
        if self.promote.is_some() {
            return "Your pawn is across! What shall it be?".into();
        }
        let who = self.who();
        if self.p.is_in_check() {
            return format!("{who}. Check! Save the king.");
        }
        match self.held {
            Some(_) => format!("{who}. Tap a dot to go there."),
            None => format!("{who}. Tap a piece."),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        let o = match self.state {
            State::On => return None,
            State::Stale => Outcome::draw("The king is safe but nothing can move."),
            State::Drawn => Outcome::draw("Neither side can win this one."),
            State::Mate => match (self.two, self.p.side_to_move) {
                (false, Color::Black) => Outcome::won("Checkmate. You caught the king!"),
                (false, Color::White) => Outcome::lost("The tablet caught your king."),
                (true, lost) => Outcome::won("Checkmate. Well played, both of you.").title(
                    if lost == Color::Black {
                        "White wins!"
                    } else {
                        "Black wins!"
                    },
                ),
            },
        };
        Some(if self.two { o.uncounted() } else { o })
    }

    fn save(&self) -> Value {
        let past = self.past.iter().chain([&self.p]);
        let s = Saved {
            past: past.map(Position::fen).collect(),
            last: self.last,
            held: self.held.map(|s| s.0),
            promote: self.promote.map(|(_, to)| to.0),
            level: self.level,
            two: self.two,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    pieces::draw(
        c,
        Rect::new(r.x - r.w / 8, r.y, r.w * 7 / 8, r.h),
        PieceKind::Knight,
        false,
    );
    pieces::draw(
        c,
        Rect::new(r.x + r.w * 3 / 8, r.y + r.h / 5, r.w * 4 / 5, r.h * 4 / 5),
        PieceKind::Pawn,
        true,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(p: &Position, depth: u32) -> usize {
        if depth == 0 {
            return 1;
        }
        p.legal_moves()
            .into_iter()
            .map(|m| count(&p.apply_unchecked(m), depth - 1))
            .sum()
    }

    /// Known numbers of positions: castling, en passant, promotion, pins.
    #[test]
    fn every_legal_move_is_found() {
        for (fen, known) in [
            (
                "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
                &[20, 400, 8902][..],
            ),
            (
                "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
                &[48, 2039],
            ),
            (
                "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
                &[14, 191, 2812],
            ),
            (
                "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
                &[6, 264],
            ),
        ] {
            let p = Position::parse(fen).unwrap();
            assert_eq!(p.fen(), fen);
            for (d, n) in known.iter().enumerate() {
                assert_eq!(count(&p, d as u32 + 1), *n, "{fen} {d}");
            }
        }
    }

    fn at(fen: &str, two: bool) -> Chess {
        let mut g = Chess::new(2, 1);
        g.p = Position::parse(fen).unwrap();
        g.two = two;
        g.look();
        g
    }

    fn tap(g: &mut Chess, s: &str) -> Reply {
        let b = s.as_bytes();
        let sq = Square((b[1] - b'1') * 8 + b[0] - b'a');
        let (x, y) = cell(&grid(), sq).centre();
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn mate_stalemate_and_a_piece_of_ones_choice() {
        let mut g = Chess::new(0, 1);
        g.act(0);
        for m in ["f2", "f3", "e7", "e5", "g2", "g4", "d8", "h4"] {
            tap(&mut g, m);
        }
        assert_eq!(g.outcome().unwrap().heading(), "Black wins!");
        let g = at("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", true);
        assert_eq!(g.state, State::Stale);
        let mut g = at("8/P6k/8/8/8/8/8/K7 w - - 0 1", true);
        tap(&mut g, "a7");
        tap(&mut g, "a8");
        assert!(g.promote.is_some());
        let (x, y) = gift(3).centre();
        g.input(Input::Tap(x, y));
        assert_eq!(g.state, State::Drawn, "a knight alone cannot win");
        g.act(1);
        assert_eq!(g.p.fen(), "8/P6k/8/8/8/8/8/K7 w - - 0 1", "taken back");
    }

    #[test]
    fn the_same_position_three_times_is_a_draw() {
        let mut g = Chess::new(0, 1);
        g.act(0);
        for _ in 0..2 {
            for m in ["g1", "f3", "g8", "f6", "f3", "g1", "f6", "g8"] {
                assert_eq!(g.state, State::On);
                tap(&mut g, m);
            }
        }
        assert_eq!(g.state, State::Drawn);
    }

    #[test]
    fn the_tablet_mates_and_takes_what_hangs() {
        for seed in 0..5 {
            let p = Position::parse("6k1/5ppp/8/8/8/8/8/K2R4 w - - 0 1").unwrap();
            for level in 1..3 {
                let m = choose(&p, level, &mut Rng::new(seed)).unwrap();
                assert_eq!((m.from.0, m.to.0), (3, 59), "a mate in one");
            }
            let p = Position::parse("4k3/8/8/3q4/4P3/8/8/4K3 w - - 0 1").unwrap();
            let m = choose(&p, 2, &mut Rng::new(seed)).unwrap();
            assert_eq!((m.from.0, m.to.0), (28, 35), "takes the queen");
        }
    }

    #[test]
    fn hard_beats_easy() {
        for seed in 0..2 {
            let mut g = Chess::new(0, seed);
            g.two = true;
            let mut rng = Rng::new(seed);
            let hard = if seed == 0 {
                Color::White
            } else {
                Color::Black
            };
            let mut n = 0;
            while g.state == State::On && n < 160 {
                let level = if g.p.side_to_move == hard { 2 } else { 0 };
                let m = choose(&g.p, level, &mut rng).unwrap();
                assert!(g.legal.contains(&m));
                g.go(m);
                n += 1;
            }
            let t = Think {
                p: g.p.clone(),
                first: false,
                taken: None,
            };
            let ahead = t.worth(number(hard));
            assert!(g.state == State::Mate && g.p.side_to_move != hard || ahead > 800);
        }
    }

    #[test]
    fn a_position_that_cannot_be_is_refused() {
        for bad in [
            "",
            "8/8/8/8/8/8/8/8 w - - 0 1",
            "k7/8/8/8/8/8/8/K6P w - - 0 1",
            "k7/8/8/8/8/8/8/K8 w - - 0 1",
            "kR6/8/8/8/8/8/8/K7 w - - 0 1",
            "k7/8/8/8/8/8/8/K7 x - - 0 1",
        ] {
            assert!(Position::parse(bad).is_none(), "{bad}");
        }
    }
}

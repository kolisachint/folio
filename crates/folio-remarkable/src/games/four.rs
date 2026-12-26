//! Four in a row on 7 x 6, against the tablet or a friend. The child is the
//! black disc and moves first; the tablet (or the friend) is the ring.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, ring, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::text::text_mid;
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "four",
    name: "Four in a row",
    rule: "Get four of your discs in a line.",
    how_to:
        "Tap a column to drop your black disc. Four in a line wins: across, up or slanted. \
             Stop the other side before it gets four. To play with a friend, tap Two players first.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Four::new(level, seed)),
    load: |v| Four::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const COLS: usize = 7;
const ROWS: usize = 6;
/// Plies the tablet looks ahead, by level.
const DEPTH: [u32; 3] = [1, 3, 5];
/// The child's discs and the other side's.
const BLACK: u8 = 1;
const WHITE: u8 = 2;
const WIN: i32 = 1_000_000;

/// Row 0 is the top one.
type Cells = [u8; COLS * ROWS];

fn grid() -> Grid {
    let area = Rect::new(BOARD.x, BOARD.y + 200, BOARD.w, BOARD.h - 208);
    Grid::fit(area, COLS, ROWS)
}

/// Where a disc dropped in `col` comes to lie.
fn landing(c: &Cells, col: usize) -> Option<usize> {
    (0..ROWS).rev().map(|r| r * COLS + col).find(|&i| c[i] == 0)
}

/// All 69 lines of four cells.
fn lines() -> impl Iterator<Item = [usize; 4]> {
    [(1i32, 0i32), (0, 1), (1, 1), (1, -1)]
        .into_iter()
        .flat_map(|(dx, dy)| {
            (0..ROWS as i32).flat_map(move |y| {
                (0..COLS as i32).filter_map(move |x| {
                    let (ex, ey) = (x + 3 * dx, y + 3 * dy);
                    let inside = (0..COLS as i32).contains(&ex) && (0..ROWS as i32).contains(&ey);
                    inside.then(|| {
                        std::array::from_fn(|k| {
                            let k = k as i32;
                            ((y + k * dy) * COLS as i32 + x + k * dx) as usize
                        })
                    })
                })
            })
        })
}

fn four_of(c: &Cells) -> Option<[usize; 4]> {
    lines().find(|l| c[l[0]] != 0 && l.iter().all(|&i| c[i] == c[l[0]]))
}

fn full(c: &Cells) -> bool {
    c.iter().all(|&v| v != 0)
}

/// How good the board is for `me`.
fn worth(c: &Cells, me: u8, all: &[[usize; 4]]) -> i32 {
    let mut s = 0;
    for l in all {
        let mine = l.iter().filter(|&&i| c[i] == me).count();
        let theirs = l.iter().filter(|&&i| c[i] != 0 && c[i] != me).count();
        s += match (mine, theirs) {
            (1, 0) => 1,
            (2, 0) => 8,
            (3, 0) => 40,
            (0, 1) => -1,
            (0, 2) => -8,
            (0, 3) => -60,
            _ => 0,
        };
    }
    s + (0..ROWS)
        .map(|r| match c[r * COLS + COLS / 2] {
            0 => 0,
            v if v == me => 3,
            _ => -3,
        })
        .sum::<i32>()
}

/// Did the disc just put at `i` make four?
fn won_at(c: &Cells, i: usize) -> bool {
    let (x, y) = ((i % COLS) as i32, (i / COLS) as i32);
    let v = c[i];
    [(1, 0), (0, 1), (1, 1), (1, -1)]
        .into_iter()
        .any(|(dx, dy)| {
            let mut n = 1;
            for s in [1, -1] {
                for k in 1..4 {
                    let (px, py) = (x + s * k * dx, y + s * k * dy);
                    let inside = (0..COLS as i32).contains(&px) && (0..ROWS as i32).contains(&py);
                    if !inside || c[py as usize * COLS + px as usize] != v {
                        break;
                    }
                    n += 1;
                }
            }
            n >= 4
        })
}

/// Middle columns first: they are better, so more is cut off.
const ORDER: [usize; COLS] = [3, 2, 4, 1, 5, 0, 6];

/// Negamax with alpha and beta: the worth of the board for `me` to move.
fn search(c: &mut Cells, me: u8, depth: u32, mut a: i32, b: i32, all: &[[usize; 4]]) -> i32 {
    let mut any = false;
    let mut best = -WIN * 2;
    for col in ORDER {
        let Some(i) = landing(c, col) else { continue };
        any = true;
        c[i] = me;
        let v = if won_at(c, i) {
            WIN + depth as i32
        } else if depth <= 1 {
            worth(c, me, all)
        } else {
            -search(c, 3 - me, depth - 1, -b, -a, all)
        };
        c[i] = 0;
        best = best.max(v);
        a = a.max(v);
        if a >= b {
            break;
        }
    }
    if any {
        best
    } else {
        0
    }
}

/// The tablet's column. The board must not be full.
fn choose(cells: &Cells, me: u8, level: usize, rng: &mut Rng) -> usize {
    let mut c = *cells;
    let legal: Vec<usize> = ORDER
        .into_iter()
        .filter(|&col| landing(&c, col).is_some())
        .collect();
    let fours = |who| {
        legal.iter().copied().find(|&col| {
            landing(&c, col).is_some_and(|i| {
                let mut t = c;
                t[i] = who;
                won_at(&t, i)
            })
        })
    };
    if let Some(col) = fours(me) {
        return col;
    }
    // Above Easy a four of the other side is always stopped, even when a
    // second one cannot be.
    if let Some(col) = fours(3 - me).filter(|_| level > 0) {
        return col;
    }
    // Easy moves without thinking one time in three.
    if level == 0 && rng.chance(1, 3) {
        return legal[rng.below(legal.len())];
    }
    let all: Vec<[usize; 4]> = lines().collect();
    let depth = DEPTH[level.min(2)];
    let mut best = -WIN * 2;
    let mut same = Vec::new();
    for &col in &legal {
        let Some(i) = landing(&c, col) else { continue };
        c[i] = me;
        let v = if depth <= 1 {
            worth(&c, me, &all)
        } else {
            // One below the best, so that equal moves show as equal.
            -search(&mut c, 3 - me, depth - 1, -WIN * 2, 1 - best, &all)
        };
        c[i] = 0;
        if v > best {
            (best, same) = (v, Vec::new());
        }
        if v == best {
            same.push(col);
        }
    }
    same[rng.below(same.len())]
}

#[derive(Serialize, Deserialize)]
struct Saved {
    cells: Vec<u8>,
    level: usize,
    two: bool,
    last: Option<usize>,
    rng: u64,
}

#[derive(Debug, Clone)]
pub struct Four {
    cells: Cells,
    level: usize,
    two: bool,
    last: Option<usize>,
    rng: Rng,
    /// The column tapped was full.
    full_tap: bool,
}

impl Four {
    pub fn new(level: usize, seed: u64) -> Four {
        Four {
            cells: [0; COLS * ROWS],
            level: level.min(2),
            two: false,
            last: None,
            rng: Rng::new(seed),
            full_tap: false,
        }
    }

    pub fn load(v: Value) -> Option<Four> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let cells: Cells = s.cells.try_into().ok()?;
        let n = |p| cells.iter().filter(|&&v| v == p).count();
        let (black, white) = (n(BLACK), n(WHITE));
        let floating = (0..cells.len() - COLS).any(|i| cells[i] != 0 && cells[i + COLS] == 0);
        let odd = cells.iter().any(|&v| v > WHITE)
            || !(black == white || black == white + 1)
            || floating
            || s.level > 2
            || s.last.is_some_and(|i| i >= cells.len() || cells[i] == 0);
        (!odd).then_some(Four {
            cells,
            level: s.level,
            two: s.two,
            last: s.last,
            rng: Rng::new(s.rng),
            full_tap: false,
        })
    }

    fn started(&self) -> bool {
        self.cells.iter().any(|&v| v != 0)
    }

    fn turn(&self) -> u8 {
        let n = |p| self.cells.iter().filter(|&&v| v == p).count();
        if n(BLACK) > n(WHITE) {
            WHITE
        } else {
            BLACK
        }
    }

    fn over(&self) -> bool {
        four_of(&self.cells).is_some() || full(&self.cells)
    }

    fn put(&mut self, col: usize, who: u8) -> bool {
        let at = landing(&self.cells, col);
        if let Some(i) = at {
            self.cells[i] = who;
            self.last = Some(i);
        }
        at.is_some()
    }

    fn drop_in(&mut self, col: usize) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        if !self.put(col, self.turn()) {
            let told = std::mem::replace(&mut self.full_tap, true);
            return if told { Reply::Same } else { Reply::All };
        }
        self.full_tap = false;
        // The tablet answers at once.
        if !self.two && !self.over() {
            let col = choose(&self.cells, WHITE, self.level, &mut self.rng);
            self.put(col, WHITE);
        }
        Reply::All
    }
}

fn piece(c: &mut Canvas, x: i32, y: i32, r: i32, who: u8) {
    if who == BLACK {
        disc(c, x, y, r, INK);
    } else {
        ring(c, x, y, r, r / 3, INK);
    }
}

impl Game for Four {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let g = grid();
        // Who is who.
        let names = if self.two {
            ["Black", "White"]
        } else {
            ["You", "Tablet"]
        };
        let y = (BOARD.y + g.y) / 2;
        for (i, name) in names.into_iter().enumerate() {
            let x = BOARD.x + 260 + i as i32 * 560;
            piece(c, x, y, 44, i as u8 + 1);
            let at = (x + 72) as f32;
            text_mid(f, c, Face::SerifBold, 52.0, at, y as f32, name, INK);
        }
        g.lines(c, 3, 8);
        for (i, &v) in self.cells.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let (x, y) = g.cell(i % COLS, i / COLS).centre();
            piece(c, x, y, 66, v);
            if self.last == Some(i) {
                disc(c, x, y, 18, if v == BLACK { PAPER } else { INK });
            }
        }
        if let Some(l) = four_of(&self.cells) {
            for i in l {
                outline(c, g.cell(i % COLS, i / COLS).grow(-4), 14, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            // Anywhere in the column; a disc may also be dragged over it.
            Input::Tap(x, _) | Input::Up(x, _) => {
                let g = grid();
                match g.hit(x, g.y) {
                    Some((col, _)) => self.drop_in(col),
                    None => Reply::Same,
                }
            }
            _ => Reply::Same,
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
        let turn = self.turn();
        if let Some(l) = four_of(&self.cells) {
            return match (self.two, self.cells[l[0]]) {
                (false, BLACK) => "Four in a row!",
                (false, _) => "The tablet made four.",
                (true, BLACK) => "Black made four!",
                (true, _) => "White made four!",
            }
            .into();
        }
        if full(&self.cells) {
            return "The board is full.".into();
        }
        if self.full_tap {
            return "That column is full. Try another.".into();
        }
        match (self.two, turn) {
            (false, _) if self.started() => "Your turn.",
            (false, _) => "Your turn. Tap a column.",
            (true, BLACK) => "Black’s turn.",
            (true, _) => "White’s turn.",
        }
        .into()
    }

    fn outcome(&self) -> Option<Outcome> {
        let Some(l) = four_of(&self.cells) else {
            return full(&self.cells).then(|| {
                let o = Outcome::draw("The board is full. Well played.");
                if self.two {
                    o.uncounted()
                } else {
                    o
                }
            });
        };
        Some(match (self.two, self.cells[l[0]]) {
            (false, BLACK) => Outcome::won("Four in a row. Brilliant!"),
            (false, _) => Outcome::lost("The tablet made four. You can beat it!"),
            (true, w) => Outcome::won("Well played, both of you.")
                .title(if w == BLACK {
                    "Black wins!"
                } else {
                    "White wins!"
                })
                .uncounted(),
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            cells: self.cells.to_vec(),
            level: self.level,
            two: self.two,
            last: self.last,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Discs in a corner of the board, a slanting line of black ones.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    g.lines(c, 3, 6);
    for (col, row, who) in [
        (0, 2, BLACK),
        (1, 1, BLACK),
        (2, 0, BLACK),
        (1, 2, WHITE),
        (2, 2, WHITE),
        (2, 1, WHITE),
    ] {
        let (x, y) = g.cell(col, row).centre();
        piece(c, x, y, g.cell * 3 / 8, who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Discs dropped in these columns in turn, between two players.
    fn played(cols: &[usize]) -> Four {
        let mut g = Four::new(2, 1);
        g.act(0);
        for &c in cols {
            assert_eq!(g.drop_in(c), Reply::All);
        }
        g
    }

    fn tap(col: usize) -> Input {
        let (x, _) = grid().cell(col, 0).centre();
        Input::Tap(x, BOARD.y + 5)
    }

    #[test]
    fn there_are_69_lines() {
        assert_eq!(lines().count(), 69);
    }

    #[test]
    fn four_wins_in_every_direction() {
        for cols in [
            &[0, 0, 1, 1, 2, 2, 3][..],
            &[0, 1, 0, 1, 0, 1, 0],
            &[0, 1, 1, 2, 2, 3, 2, 3, 3, 6, 3],
            &[6, 5, 5, 4, 4, 3, 4, 3, 3, 0, 3],
        ] {
            let g = played(cols);
            assert!(four_of(&g.cells).is_some(), "{cols:?}");
            assert!(won_at(&g.cells, g.last.unwrap()));
            let o = g.outcome().unwrap();
            assert_eq!((o.heading(), o.counted), ("Black wins!", false));
            let mut after = g.clone();
            assert_eq!(after.input(tap(6)), Reply::Same, "the game is over");
        }
        assert!(played(&[0, 0, 1, 1, 2, 2]).outcome().is_none());
    }

    #[test]
    fn the_tablet_takes_a_win_at_every_level_and_blocks_from_medium() {
        for seed in 0..30 {
            // Three of the tablet's in column 0, and three of the child's in
            // the bottom row beside it.
            let mut g = played(&[1, 0, 2, 0, 3, 0]);
            for level in 0..3 {
                assert_eq!(choose(&g.cells, WHITE, level, &mut Rng::new(seed)), 0);
            }
            // The child to move takes column 4 too.
            assert_eq!(choose(&g.cells, BLACK, 2, &mut Rng::new(seed)), 4);
            // Only the child threatens: column 6 next to 3,4,5.
            g = played(&[3, 3, 4, 4, 5]);
            g.cells[COLS * (ROWS - 1) + 6] = 0;
            for level in 1..3 {
                let col = choose(&g.cells, WHITE, level, &mut Rng::new(seed));
                assert!(col == 2 || col == 6, "{level}: {col}");
            }
            let g = played(&[0, 6, 1, 6, 2]);
            for level in 1..3 {
                assert_eq!(choose(&g.cells, WHITE, level, &mut Rng::new(seed)), 3);
            }
        }
    }

    #[test]
    fn whole_games_end_and_every_move_is_legal() {
        for level in 0..3 {
            for seed in 0..4 {
                let mut g = Four::new(level, seed);
                let mut rng = Rng::new(seed + 100);
                for _ in 0..22 {
                    if g.outcome().is_some() {
                        break;
                    }
                    let open: Vec<usize> = (0..COLS)
                        .filter(|&c| landing(&g.cells, c).is_some())
                        .collect();
                    let before = g.cells.iter().filter(|&&v| v != 0).count();
                    assert_eq!(g.input(tap(open[rng.below(open.len())])), Reply::All);
                    let after = g.cells.iter().filter(|&&v| v != 0).count();
                    assert!(after == before + 2 || after == before + 1 && g.over());
                    assert!(Four::load(g.save()).is_some());
                }
                assert!(g.outcome().is_some(), "{level} {seed}");
            }
        }
    }

    #[test]
    fn a_full_column_says_so_and_two_players_only_before_the_first_move() {
        let mut g = played(&[0, 0, 0, 0, 0, 0]);
        assert_eq!(g.input(tap(0)), Reply::All);
        assert_eq!(g.input(tap(0)), Reply::Same);
        assert!(g.status().contains("full"));
        assert!(!g.buttons()[0].enabled);
        assert_eq!(g.act(0), Reply::Same);
        assert!(Four::new(0, 1).buttons()[0].enabled);
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = played(&[3, 4]).save();
        assert!(Four::load(good.clone()).is_some());
        for (key, bad) in [
            ("cells", serde_json::json!([1, 2])),
            ("cells", serde_json::json!(vec![7; 42])),
            ("level", serde_json::json!(9)),
            ("last", serde_json::json!(99)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Four::load(v).is_none(), "{key}");
        }
        assert!(Four::load(Value::Null).is_none());
    }
}

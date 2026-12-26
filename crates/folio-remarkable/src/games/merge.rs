//! Double up: slide all the tiles; two that are the same join into one of
//! twice the number. Easy makes 256, Medium 512, Hard 2048.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, line, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::{Rect, INK, PAPER, RULE};

pub const ENTRY: Entry = Entry {
    id: "merge",
    name: "Double up",
    rule: "Join same numbers to make a big one.",
    how_to: "Swipe, or tap an arrow, and all the tiles slide that way. \
             Two tiles with the same number join and double. \
             Make the goal number before the board is full. \
             Undo takes back one move.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Merge::new(level, seed)),
    load: |v| Merge::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The tile to make, as a power of two: 256, 512, 2048.
const GOAL: [u8; 3] = [8, 9, 11];
/// The greatest tile a 4 x 4 board can hold.
const TOP: u8 = 17;
/// A swipe shorter than this is a slipped tap.
const SWIPE: i32 = 60;

/// Exponents of two; 0 is empty. Row 0 is the top one.
type Cells = [u8; 16];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Left,
    Up,
    Down,
    Right,
}

const DIRS: [Dir; 4] = [Dir::Left, Dir::Up, Dir::Down, Dir::Right];

/// The cells of line `n`, the side slid towards first.
fn line_of(d: Dir, n: usize) -> [usize; 4] {
    std::array::from_fn(|k| match d {
        Dir::Left => n * 4 + k,
        Dir::Right => n * 4 + 3 - k,
        Dir::Up => k * 4 + n,
        Dir::Down => (3 - k) * 4 + n,
    })
}

/// The board slid one way and the points it gave.
fn slide(c: &Cells, d: Dir) -> (Cells, u32) {
    let mut out = [0; 16];
    let mut points = 0;
    for n in 0..4 {
        let at = line_of(d, n);
        let (mut len, mut open) = (0, false);
        for v in at.map(|i| c[i]).into_iter().filter(|&v| v != 0) {
            if open && out[at[len - 1]] == v && v < TOP {
                out[at[len - 1]] = v + 1;
                points += 1 << (v + 1);
                open = false;
            } else {
                out[at[len]] = v;
                len += 1;
                open = true;
            }
        }
    }
    (out, points)
}

fn stuck(c: &Cells) -> bool {
    DIRS.iter().all(|&d| slide(c, d).0 == *c)
}

/// A new 2 (nine times in ten) or 4 on an empty cell.
fn add(c: &mut Cells, rng: &mut Rng) {
    let empty: Vec<usize> = (0..16).filter(|&i| c[i] == 0).collect();
    if !empty.is_empty() {
        let i = empty[rng.below(empty.len())];
        c[i] = if rng.chance(1, 10) { 2 } else { 1 };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Before {
    cells: Cells,
    score: u32,
    rng: u64,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    cells: Cells,
    score: u32,
    rng: u64,
    undo: Option<Before>,
    finished: bool,
}

#[derive(Debug, Clone)]
pub struct Merge {
    level: usize,
    cells: Cells,
    score: u32,
    rng: Rng,
    undo: Option<Before>,
    /// "Finish" was pressed after the goal.
    finished: bool,
    /// Where the finger came down.
    from: Option<(i32, i32)>,
    /// The last swipe moved nothing.
    blocked: bool,
}

fn grid() -> Grid {
    Grid::fit(Rect::new(BOARD.x, BOARD.y + 100, BOARD.w, 1000), 4, 4)
}

/// The arrow keys under the board.
fn arrow(i: usize) -> Rect {
    Rect::new(BOARD.x + i as i32 * 313, 1404, 301, 190)
}

fn arrow_at(x: i32, y: i32) -> Option<Dir> {
    (0..4).find(|&i| arrow(i).contains(x, y)).map(|i| DIRS[i])
}

impl Merge {
    pub fn new(level: usize, seed: u64) -> Merge {
        let mut rng = Rng::new(seed);
        let mut cells = [0; 16];
        add(&mut cells, &mut rng);
        add(&mut cells, &mut rng);
        Merge {
            level: level.min(2),
            cells,
            score: 0,
            rng,
            undo: None,
            finished: false,
            from: None,
            blocked: false,
        }
    }

    pub fn load(v: Value) -> Option<Merge> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let fine = |c: &Cells| c.iter().all(|&v| v <= TOP) && c.iter().any(|&v| v != 0);
        if s.level > 2 || !fine(&s.cells) || s.undo.as_ref().is_some_and(|u| !fine(&u.cells)) {
            return None;
        }
        let g = Merge {
            level: s.level,
            cells: s.cells,
            score: s.score,
            rng: Rng::new(s.rng),
            undo: s.undo,
            finished: s.finished,
            from: None,
            blocked: false,
        };
        (!g.finished || g.reached()).then_some(g)
    }

    fn reached(&self) -> bool {
        self.cells.iter().any(|&v| v >= GOAL[self.level])
    }

    fn goal(&self) -> u32 {
        1 << GOAL[self.level]
    }

    fn over(&self) -> bool {
        self.finished || stuck(&self.cells)
    }

    fn turn(&mut self, d: Dir) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        let (mut cells, points) = slide(&self.cells, d);
        if cells == self.cells {
            let told = std::mem::replace(&mut self.blocked, true);
            return if told { Reply::Same } else { Reply::All };
        }
        self.undo = Some(Before {
            cells: self.cells,
            score: self.score,
            rng: self.rng.state(),
        });
        add(&mut cells, &mut self.rng);
        self.cells = cells;
        self.score = self.score.saturating_add(points);
        self.blocked = false;
        Reply::All
    }
}

/// A square with cut corners.
fn tile_path(r: Rect) -> Path {
    Path::rounded(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 20.0)
}

/// White for 2, darker with each doubling, black from 2048.
fn shade(v: u8) -> u8 {
    const SHADES: [u8; 11] = [255, 238, 221, 204, 187, 170, 102, 85, 68, 34, 0];
    SHADES[usize::from(v.clamp(1, 11)) - 1]
}

impl Game for Merge {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let g = grid();
        let head = Rect::new(BOARD.x, BOARD.y, BOARD.w / 2, 80);
        let s = format!("Score: {}", self.score);
        centred(f, c, head, Face::SerifBold, 52.0, &s, INK);
        let head = Rect::new(BOARD.x + BOARD.w / 2, BOARD.y, BOARD.w / 2, 80);
        let s = format!("Goal: {}", self.goal());
        centred(f, c, head, Face::SerifBold, 52.0, &s, INK);
        outline(c, g.rect().grow(12), 8, INK);
        for (i, &v) in self.cells.iter().enumerate() {
            let cell = g.cell(i % 4, i / 4);
            if v == 0 {
                let (x, y) = cell.centre();
                disc(c, x, y, 9, RULE);
                continue;
            }
            let r = cell.grow(-10);
            let p = tile_path(r);
            let bg = shade(v);
            fill(c, &p, bg);
            stroke(c, &p, Stroke::round(7.0), INK);
            let s = (1u32 << v).to_string();
            let px = [110.0, 104.0, 90.0, 74.0, 62.0, 52.0][s.len().min(6) - 1];
            let ink = if bg >= 150 { INK } else { PAPER };
            centred(f, c, r, Face::SansBold, px, &s, ink);
        }
        for (i, &d) in DIRS.iter().enumerate() {
            let r = arrow(i).grow(-3);
            stroke(c, &tile_path(r), Stroke::round(5.0), INK);
            let (x, y) = r.centre();
            let (dx, dy) = match d {
                Dir::Left => (-1, 0),
                Dir::Up => (0, -1),
                Dir::Down => (0, 1),
                Dir::Right => (1, 0),
            };
            let tip = (x + 56 * dx, y + 56 * dy);
            line(c, (x - 56 * dx, y - 56 * dy), tip, 18, INK);
            for side in [1, -1] {
                let back = (
                    tip.0 - 44 * dx + side * 44 * dy,
                    tip.1 - 44 * dy + side * 44 * dx,
                );
                line(c, tip, back, 18, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Down(x, y) => {
                self.from = Some((x, y));
                Reply::Same
            }
            Input::Tap(x, y) => {
                self.from = None;
                match arrow_at(x, y) {
                    Some(d) => self.turn(d),
                    None => Reply::Same,
                }
            }
            Input::Up(x, y) => {
                let Some((fx, fy)) = self.from.take() else {
                    return Reply::Same;
                };
                let (dx, dy) = (x - fx, y - fy);
                let d = if dx.abs().max(dy.abs()) < SWIPE {
                    return self.input(Input::Tap(fx, fy));
                } else if dx.abs() > dy.abs() {
                    if dx < 0 {
                        Dir::Left
                    } else {
                        Dir::Right
                    }
                } else if dy < 0 {
                    Dir::Up
                } else {
                    Dir::Down
                };
                self.turn(d)
            }
            Input::Cancel => {
                self.from = None;
                Reply::Same
            }
            Input::Move(..) => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        match n {
            0 if !self.over() => {
                let Some(u) = self.undo.take() else {
                    return Reply::Same;
                };
                // The same move gives the same new tile again.
                self.cells = u.cells;
                self.score = u.score;
                self.rng = Rng::new(u.rng);
                self.blocked = false;
                Reply::All
            }
            1 if !self.over() && self.reached() => {
                self.finished = true;
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    fn buttons(&self) -> Vec<GameButton> {
        let going = !self.over();
        vec![
            GameButton::new("Undo").enabled(going && self.undo.is_some()),
            GameButton::new("Finish").enabled(going && self.reached()),
        ]
    }

    fn status(&self) -> String {
        if stuck(&self.cells) {
            "No more moves.".into()
        } else if self.finished {
            "Finished!".into()
        } else if self.blocked {
            "Nothing moves that way. Try another.".into()
        } else if self.reached() {
            format!("You made {}! Go on, or press Finish.", self.goal())
        } else {
            "Swipe the board, or tap an arrow.".into()
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let o = if self.reached() {
            Outcome::won(format!("You made {}. Brilliant!", self.goal()))
        } else {
            Outcome::lost("The board is full. That was good sliding!")
        };
        Some(o.score(self.score))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            cells: self.cells,
            score: self.score,
            rng: self.rng.state(),
            undo: self.undo.clone(),
            finished: self.finished,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Four tiles, white to black.
fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 2, 2);
    for (i, (s, bg)) in [("2", 255), ("4", 204), ("8", 102), ("16", 0)]
        .into_iter()
        .enumerate()
    {
        let t = g.cell(i % 2, i / 2).grow(-4);
        let p = tile_path(t);
        fill(c, &p, bg);
        stroke(c, &p, Stroke::round(5.0), INK);
        let ink = if bg >= 150 { INK } else { PAPER };
        centred(f, c, t, Face::SansBold, 44.0, s, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::End;

    fn row(a: [u8; 4]) -> Cells {
        let mut c = [0; 16];
        c[..4].copy_from_slice(&a);
        c
    }

    fn tap(g: &mut Merge, d: usize) -> Reply {
        let (x, y) = arrow(d).centre();
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn tiles_slide_and_join_once() {
        for (from, to, points) in [
            ([1, 1, 1, 1], [2, 2, 0, 0], 8),
            ([1, 0, 0, 1], [2, 0, 0, 0], 4),
            ([2, 1, 1, 0], [2, 2, 0, 0], 4),
            ([1, 1, 1, 0], [2, 1, 0, 0], 4),
            ([1, 2, 3, 4], [1, 2, 3, 4], 0),
        ] {
            assert_eq!(slide(&row(from), Dir::Left), (row(to), points), "{from:?}");
        }
        assert_eq!(slide(&row([1, 1, 0, 0]), Dir::Right).0, row([0, 0, 0, 2]));
        let mut c = [0; 16];
        (c[0], c[12]) = (3, 3);
        assert_eq!(slide(&c, Dir::Down).0[12], 4);
        assert_eq!(slide(&c, Dir::Up).0[0], 4);
    }

    #[test]
    fn swipes_and_arrows_are_the_same_moves() {
        for level in 0..3 {
            let mut a = Merge::new(level, 3);
            let mut b = a.clone();
            for (d, dx, dy) in [(0, -300, 40), (1, 30, -90), (2, 0, 200), (3, 61, 0)]
                .into_iter()
                .cycle()
                .take(40)
            {
                tap(&mut a, d);
                b.input(Input::Down(500, 600));
                b.input(Input::Move(500 + dx, 600 + dy));
                b.input(Input::Up(500 + dx, 600 + dy));
                assert_eq!(a.save(), b.save());
                assert!(Merge::load(a.save()).is_some() || a.over());
            }
        }
    }

    #[test]
    fn undo_takes_back_one_move_and_the_same_tile_comes_again() {
        let mut g = Merge::new(0, 9);
        assert!(!g.buttons()[0].enabled);
        let start = (g.cells, g.score);
        let d = (0..4).find(|&d| slide(&g.cells, DIRS[d]).0 != g.cells);
        let d = d.unwrap();
        tap(&mut g, d);
        let after = g.cells;
        assert_eq!(g.act(0), Reply::All);
        assert_eq!((g.cells, g.score), start);
        assert_eq!(g.act(0), Reply::Same, "one move only");
        tap(&mut g, d);
        assert_eq!(g.cells, after);
    }

    #[test]
    fn after_the_goal_one_may_go_on_or_finish() {
        for (level, goal) in GOAL.into_iter().enumerate() {
            let mut g = Merge::new(level, 1);
            g.cells = row([goal - 1, goal - 1, 0, 0]);
            assert!(!g.buttons()[1].enabled);
            assert_eq!(g.act(1), Reply::Same);
            tap(&mut g, 0);
            assert!(g.reached() && g.outcome().is_none());
            assert!(g.buttons()[1].enabled);
            assert_eq!(g.score, g.goal());
            assert_eq!(g.act(1), Reply::All);
            let o = g.outcome().unwrap();
            assert_eq!((o.end, o.score), (End::Won, Some(g.goal())));
            assert_eq!(tap(&mut g, 3), Reply::Same);
        }
    }

    #[test]
    fn a_full_board_ends_the_game_kindly() {
        let mut g = Merge::new(0, 1);
        g.cells = [1, 2, 1, 2, 2, 1, 2, 1, 1, 2, 1, 2, 2, 1, 2, 1];
        assert!(stuck(&g.cells));
        assert_eq!(g.outcome().unwrap().end, End::Lost);
        g.cells[0] = 9;
        assert_eq!(g.outcome().unwrap().end, End::Won);
        // Random play ends.
        for seed in 0..5 {
            let mut g = Merge::new(2, seed);
            let mut rng = Rng::new(seed);
            for _ in 0..5000 {
                tap(&mut g, rng.below(4));
                if g.over() {
                    break;
                }
            }
            assert!(g.outcome().is_some(), "{seed}");
        }
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Merge::new(1, 1).save();
        assert!(Merge::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(4)),
            ("cells", serde_json::json!([1, 2])),
            ("cells", serde_json::json!(vec![0; 16])),
            ("cells", serde_json::json!(vec![40; 16])),
            ("finished", serde_json::json!(true)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Merge::load(v).is_none(), "{key}");
        }
        assert!(Merge::load(Value::Null).is_none());
    }
}

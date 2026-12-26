//! Picture grid (a nonogram): the numbers say how long the black runs of each
//! row and column are. The pictures are drawn by hand and each can be found
//! line by line, so there is one answer (see the tests).

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, line, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::shapes::outline;
use crate::kit::{block, Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "picture_grid",
    name: "Picture grid",
    rule: "Find the hidden picture.",
    how_to: "The numbers tell how many squares in a row are black, in order. \
             Tap a square to fill it, or drag to fill a line. \
             Choose Cross to mark squares that stay white. \
             Numbers are struck out when their line is right.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(PictureGrid::new(level, seed)),
    load: |v| PictureGrid::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// A name and its rows, `#` black.
type Picture = (&'static str, &'static str);

const SMALL: &[Picture] = &[
    ("a heart", ".#.#. ##### ##### .###. ..#.."),
    ("a cat", "#...# ##### #.#.# ##### .###."),
    ("a house", "..#.. .###. ##### ##.## ##.##"),
    ("a boat", ".#... .##.. .###. ##### .###."),
    ("a tree", "..#.. .###. ##### ..#.. ..#.."),
    ("a rocket", "..#.. .###. .###. ##### #.#.#"),
    ("an umbrella", ".###. ##### ..#.. #.#.. ###.."),
    ("a mushroom", ".###. ##### ##### .#.#. .###."),
    ("a cup", "####. #..## #..## #..#. ####."),
    ("a bell", "..#.. .###. .###. ##### ..#.."),
    ("a key", ".###. .#.#. .###. ..#.. ..##."),
];

const MIDDLE: &[Picture] = &[
    (
        "a heart",
        ".##..##. ######## ######## ######## .######. ..####.. ...##... ........",
    ),
    (
        "a cat",
        "#......# ##....## ######## #.####.# ######## ###..### .######. ..####..",
    ),
    (
        "a house",
        "...##... ..####.. .######. ######## .######. .#.##.#. .#.##.#. .####.#.",
    ),
    (
        "a boat",
        "...#.... ...##... ...###.. ...####. ...#.... ######## .######. ..####..",
    ),
    (
        "a tree",
        "...##... ..####.. .######. ..####.. .######. ######## ...##... ...##...",
    ),
    (
        "a rocket",
        "...##... ..####.. ..#..#.. ..####.. ..####.. .######. ######## #.#..#.#",
    ),
    (
        "a fish",
        "........ ..###... .#####.# ##.##### ######## .#####.# ..###... ........",
    ),
    (
        "a duck",
        "..###... .##.#... ####.... ..##.... ..####.# .####### .######. ..####..",
    ),
    (
        "a mushroom",
        "..####.. .##..##. ##.##.## ######## ######## ..#..#.. ..#..#.. ..####..",
    ),
    (
        "an apple",
        "....#... ...#.... .##.##.. ######## ######## ######## .######. ..#..#..",
    ),
];

const BIG: &[Picture] = &[
    (
        "a heart",
        ".###..###. ########## ########## ########## ########## .########. ..######.. \
         ...####... ....##.... ..........",
    ),
    (
        "a cat",
        "#.......#. ##.....##. #########. #.##.##.#. #########. ####.####. .#######.. \
         ..#####..# ..#####..# .########.",
    ),
    (
        "a house",
        "....##.... ...####... ..######.. .########. ########## .########. .#..##..#. \
         .########. .###..###. .###..###.",
    ),
    (
        "a boat",
        "....#..... ....##.... ....###... ....####.. ....#####. ....#..... ########## \
         .########. ..######.. ##.##.##.#",
    ),
    (
        "a tree",
        "....##.... ...####... ..######.. ...####... ..######.. .########. ########## \
         ....##.... ....##.... ..######..",
    ),
    (
        "a rocket",
        "....##.... ...####... ..######.. ..##..##.. ..##..##.. ..######.. ..######.. \
         .########. ########## ##.####.##",
    ),
    (
        "a snowman",
        "...####... ...#..#... ...####... ....##.... ..######.. .###..###. .########. \
         ###.##.### .########. ..######..",
    ),
    (
        "a flower",
        "...###.... ..#####... ..##.##... ..#####... ...###.... ....#..... ##..#..##. \
         .##.#.##.. ..#####... ....#.....",
    ),
    (
        "a crown",
        ".......... #...##...# ##..##..## ###.##.### ########## ########## ##.#..#.## \
         ########## ########## ..........",
    ),
    (
        "a fir tree",
        "....##.... ...####... ..######.. .########. ...####... ..######.. .########. \
         ########## ....##.... ....##....",
    ),
    (
        "a car",
        ".......... ...####... ..##.##... .###.###.. ########## ########## ########## \
         .##....##. .##....##. ..........",
    ),
];

const PICTURES: [&[Picture]; 3] = [SMALL, MIDDLE, BIG];
const SIDES: [usize; 3] = [5, 8, 10];

const EMPTY: u8 = 0;
const FILL: u8 = 1;
const CROSS: u8 = 2;

/// Room for one number of a clue.
const PITCH: i32 = 54;
const CLUE_PX: f32 = 46.0;

fn solution(level: usize, pic: usize) -> Vec<bool> {
    let rows = PICTURES[level][pic].1;
    rows.split_whitespace()
        .flat_map(|r| r.chars().map(|c| c == '#'))
        .collect()
}

/// The lengths of the black runs of a line.
fn runs(cells: impl Iterator<Item = bool>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut n = 0;
    for black in cells.chain([false]) {
        if black {
            n += 1;
        } else if n > 0 {
            out.push(n);
            n = 0;
        }
    }
    out
}

/// The cells of row `k`, or of column `k`.
fn line_of(n: usize, column: bool, k: usize) -> impl Iterator<Item = usize> {
    (0..n).map(move |i| if column { i * n + k } else { k * n + i })
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    pic: usize,
    cells: Vec<u8>,
    crossing: bool,
}

/// A finger on the grid.
#[derive(Debug, Clone)]
struct Drag {
    from: (usize, usize),
    /// What the line gets, and what it may overwrite.
    paint: u8,
    over: u8,
    before: Vec<u8>,
    /// Along a column, once the finger has left the first cell.
    column: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct PictureGrid {
    level: usize,
    pic: usize,
    cells: Vec<u8>,
    crossing: bool,
    drag: Option<Drag>,
}

impl PictureGrid {
    pub fn new(level: usize, seed: u64) -> PictureGrid {
        let level = level.min(2);
        let pic = Rng::new(seed).below(PICTURES[level].len());
        PictureGrid {
            level,
            pic,
            cells: vec![EMPTY; SIDES[level] * SIDES[level]],
            crossing: false,
            drag: None,
        }
    }

    pub fn load(v: Value) -> Option<PictureGrid> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let odd = s.level > 2
            || s.pic >= PICTURES[s.level].len()
            || s.cells.len() != SIDES[s.level] * SIDES[s.level]
            || s.cells.iter().any(|&v| v > CROSS);
        (!odd).then_some(PictureGrid {
            level: s.level,
            pic: s.pic,
            cells: s.cells,
            crossing: s.crossing,
            drag: None,
        })
    }

    fn side(&self) -> usize {
        SIDES[self.level]
    }

    /// The runs a line should have.
    fn clue(&self, column: bool, k: usize) -> Vec<usize> {
        let s = solution(self.level, self.pic);
        runs(line_of(self.side(), column, k).map(|i| s[i]))
    }

    fn line_right(&self, column: bool, k: usize) -> bool {
        let cells = line_of(self.side(), column, k).map(|i| self.cells[i] == FILL);
        runs(cells) == self.clue(column, k)
    }

    fn solved(&self) -> bool {
        (0..self.side()).all(|k| self.line_right(false, k) && self.line_right(true, k))
    }

    /// The grid, with room for the clues at its left and top; the block of
    /// both stands in the middle of the board.
    fn grid(&self) -> Grid {
        let n = self.side();
        let longest = |column| (0..n).map(|k| self.clue(column, k).len()).max();
        let room = |column| longest(column).unwrap_or(0).max(2) as i32 * PITCH + 24;
        let (left, top) = (room(false), room(true));
        let area = Rect::new(BOARD.x + left, BOARD.y + top, BOARD.w - left, BOARD.h - top);
        let mut g = Grid::fit(area, n, n);
        let r = g.rect();
        g.x = BOARD.x + (BOARD.w - left - r.w) / 2 + left;
        g
    }

    /// The cell nearest a point.
    fn nearest(&self, x: i32, y: i32) -> (usize, usize) {
        let g = self.grid();
        let at = |v: i32, from: i32| ((v - from) / g.cell).clamp(0, g.cols as i32 - 1) as usize;
        (at(x, g.x), at(y, g.y))
    }

    fn start(&mut self, x: i32, y: i32) {
        let n = self.side();
        self.drag = self.grid().hit(x, y).map(|from| {
            let over = self.cells[from.1 * n + from.0];
            let mode = if self.crossing { CROSS } else { FILL };
            Drag {
                from,
                paint: if over == mode { EMPTY } else { mode },
                over,
                before: self.cells.clone(),
                column: None,
            }
        });
    }

    /// Paints the line from where the finger came down to the cell nearest
    /// it; going back takes the paint off again.
    fn paint_to(&mut self, x: i32, y: i32) -> Reply {
        let to = self.nearest(x, y);
        let n = self.side();
        let Some(d) = &mut self.drag else {
            return Reply::Same;
        };
        let (col, row) = d.from;
        if d.column.is_none() && to != d.from {
            d.column = Some(to.1.abs_diff(row) > to.0.abs_diff(col));
        }
        let column = d.column.unwrap_or(false);
        let (a, b, k) = match column {
            true => (row, to.1, col),
            false => (col, to.0, row),
        };
        let mut cells = d.before.clone();
        for (i, at) in line_of(n, column, k).enumerate() {
            if i >= a.min(b) && i <= a.max(b) && cells[at] == d.over {
                cells[at] = d.paint;
            }
        }
        if cells == self.cells {
            return Reply::Same;
        }
        self.cells = cells;
        Reply::All
    }

    fn draw_clues(&self, f: &mut Fonts, c: &mut Canvas, g: &Grid, column: bool, k: usize) {
        let mut clue = self.clue(column, k);
        if clue.is_empty() {
            clue.push(0);
        }
        let done = self.line_right(column, k);
        let len = clue.len() as i32;
        for (i, v) in clue.iter().enumerate() {
            let back = (len - i as i32) * PITCH + 12;
            let r = match column {
                true => Rect::new(g.cell(k, 0).x, g.y - back, g.cell, PITCH),
                false => Rect::new(g.x - back, g.cell(0, k).y, PITCH, g.cell),
            };
            centred(f, c, r, Face::SansBold, CLUE_PX, &v.to_string(), INK);
            if done {
                let (x, y) = r.centre();
                line(c, (x - 20, y + 16), (x + 20, y - 16), 5, INK);
            }
        }
    }
}

impl Game for PictureGrid {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let n = self.side();
        let g = self.grid();
        let solved = self.solved();
        for k in 0..n {
            self.draw_clues(f, c, &g, false, k);
            self.draw_clues(f, c, &g, true, k);
        }
        for (i, &v) in self.cells.iter().enumerate() {
            let r = g.cell(i % n, i / n);
            if v == FILL {
                // The finished picture has no gaps.
                block(c, if solved { r } else { r.grow(-7) }, INK);
            } else if v == CROSS && !solved {
                let (x, y) = r.centre();
                let d = g.cell / 4;
                line(c, (x - d, y - d), (x + d, y + d), 8, INK);
                line(c, (x - d, y + d), (x + d, y - d), 8, INK);
            }
        }
        g.lines(c, 2, 8);
        let all = g.rect();
        for k in (5..n).step_by(5) {
            let at = k as i32 * g.cell - 4;
            block(c, Rect::new(all.x + at, all.y, 8, all.h), INK);
            block(c, Rect::new(all.x, all.y + at, all.w, 8), INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Down(x, y) => {
                self.start(x, y);
                Reply::Same
            }
            Input::Move(x, y) => self.paint_to(x, y),
            Input::Tap(x, y) => {
                if self.drag.is_none() {
                    self.start(x, y);
                }
                let reply = self.paint_to(x, y);
                self.drag = None;
                reply
            }
            Input::Up(x, y) => {
                let reply = self.paint_to(x, y);
                self.drag = None;
                reply
            }
            Input::Cancel => match self.drag.take() {
                Some(d) if d.before != self.cells => {
                    self.cells = d.before;
                    Reply::All
                }
                _ => Reply::Same,
            },
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        let crossing = match n {
            0 => false,
            1 => true,
            _ => return Reply::Same,
        };
        if crossing == self.crossing {
            return Reply::Same;
        }
        self.crossing = crossing;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![
            GameButton::new("Fill").on(!self.crossing),
            GameButton::new("Cross").on(self.crossing),
        ]
    }

    fn status(&self) -> String {
        if self.solved() {
            return format!("It is {}!", PICTURES[self.level][self.pic].0);
        }
        if self.crossing {
            "Cross out the squares that stay white.".into()
        } else {
            "Fill the black squares. Tap or drag.".into()
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.solved().then(|| {
            let name = PICTURES[self.level][self.pic].0;
            Outcome::won(format!("It is {name}. Lovely work!"))
        })
    }

    fn save(&self) -> Value {
        // While a finger is down the cells are what is seen.
        let s = Saved {
            level: self.level,
            pic: self.pic,
            cells: self.cells.clone(),
            crossing: self.crossing,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A little heart in a grid.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 5, 5);
    for (i, black) in solution(0, 0).into_iter().enumerate() {
        if black {
            block(c, g.cell(i % 5, i / 5), INK);
        }
    }
    outline(c, g.rect(), 5, INK);
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)] // rows and columns by number
mod tests {
    use super::*;

    /// Solves by what each line alone says, as a child does. `None` where it
    /// stays open.
    fn by_lines(n: usize, clues: &[Vec<usize>]) -> Vec<Option<bool>> {
        let mut g: Vec<Option<bool>> = vec![None; n * n];
        loop {
            let mut moved = false;
            for (l, clue) in clues.iter().enumerate() {
                let at: Vec<usize> = line_of(n, l >= n, l % n).collect();
                let (mut all, mut any) = ((1u32 << n) - 1, 0u32);
                for m in 0..1u32 << n {
                    let fits = runs((0..n).map(|i| m >> i & 1 > 0)) == *clue
                        && at
                            .iter()
                            .enumerate()
                            .all(|(i, &p)| g[p].is_none_or(|v| v == (m >> i & 1 > 0)));
                    if fits {
                        all &= m;
                        any |= m;
                    }
                }
                for (i, &p) in at.iter().enumerate() {
                    if g[p].is_none() && (all >> i & 1 > 0 || any >> i & 1 == 0) {
                        g[p] = Some(all >> i & 1 > 0);
                        moved = true;
                    }
                }
            }
            if !moved {
                return g;
            }
        }
    }

    fn new(level: usize, pic: usize) -> PictureGrid {
        let mut g = PictureGrid::new(level, 0);
        g.pic = pic;
        g
    }

    fn centre(g: &PictureGrid, col: usize, row: usize) -> (i32, i32) {
        g.grid().cell(col, row).centre()
    }

    fn tap(g: &mut PictureGrid, col: usize, row: usize) -> Reply {
        let (x, y) = centre(g, col, row);
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn every_picture_has_one_answer_found_line_by_line() {
        for level in 0..3 {
            let n = SIDES[level];
            assert!(PICTURES[level].len() >= 8);
            let mut names: Vec<&str> = PICTURES[level].iter().map(|p| p.0).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), PICTURES[level].len());
            for pic in 0..PICTURES[level].len() {
                let g = new(level, pic);
                let s = solution(level, pic);
                let name = PICTURES[level][pic].0;
                assert_eq!(s.len(), n * n, "{name} {n}");
                assert!(PICTURES[level][pic]
                    .1
                    .split_whitespace()
                    .all(|r| r.len() == n));
                let clues: Vec<Vec<usize>> = (0..2 * n).map(|l| g.clue(l >= n, l % n)).collect();
                let found = by_lines(n, &clues);
                let want: Vec<Option<bool>> = s.iter().map(|&v| Some(v)).collect();
                assert_eq!(found, want, "{name} {n}");
                let r = g.grid().rect();
                assert!(g.grid().cell >= 90, "{name} {n}: {}", g.grid().cell);
                assert!(r.right() <= BOARD.right() && r.bottom() <= BOARD.bottom());
            }
        }
    }

    #[test]
    fn filling_the_picture_wins_and_names_it() {
        for level in 0..3 {
            for pic in 0..PICTURES[level].len() {
                let mut g = new(level, pic);
                let n = g.side();
                let s = solution(level, pic);
                for i in 0..n * n {
                    if s[i] {
                        assert!(g.outcome().is_none());
                        assert_eq!(tap(&mut g, i % n, i / n), Reply::All);
                    }
                }
                let o = g.outcome().unwrap();
                assert!(o.text.contains(PICTURES[level][pic].0));
                assert!(g.status().contains(PICTURES[level][pic].0));
            }
        }
    }

    #[test]
    fn a_tap_goes_round_and_a_drag_paints_one_line() {
        let mut g = new(1, 0);
        tap(&mut g, 2, 2);
        assert_eq!(g.cells[18], FILL);
        g.act(1);
        tap(&mut g, 2, 2);
        assert_eq!(g.cells[18], CROSS);
        tap(&mut g, 2, 2);
        assert_eq!(g.cells[18], EMPTY);
        g.act(0);
        // A cross in the way of a fill stays.
        g.cells[3] = CROSS;
        let (x, y) = centre(&g, 1, 0);
        g.input(Input::Down(x, y));
        let (x, y) = centre(&g, 6, 1);
        assert_eq!(g.input(Input::Move(x, y)), Reply::All);
        assert_eq!(g.cells[..8], [0, 1, 1, 2, 1, 1, 1, 0]);
        assert_eq!(g.input(Input::Move(x, y)), Reply::Same);
        // Back again, and on below the board: still the same row.
        let (x, _) = centre(&g, 2, 0);
        g.input(Input::Move(x, 1800));
        assert_eq!(g.cells[..8], [0, 1, 1, 2, 0, 0, 0, 0]);
        g.input(Input::Up(x, 1800));
        assert_eq!(g.cells.iter().filter(|&&v| v == FILL).count(), 2);
        // A drag down, then taken back.
        let was = g.cells.clone();
        let (x, y) = centre(&g, 0, 0);
        g.input(Input::Down(x, y));
        let (x, y) = centre(&g, 0, 4);
        g.input(Input::Move(x, y));
        assert_eq!(g.cells.iter().filter(|&&v| v == FILL).count(), 7);
        assert_eq!(g.input(Input::Cancel), Reply::All);
        assert_eq!(g.cells, was);
    }

    #[test]
    fn a_drag_and_taps_give_the_same_grid() {
        let mut a = new(0, 0);
        let mut b = a.clone();
        for col in 0..5 {
            tap(&mut a, col, 1);
        }
        let (x, y) = centre(&b, 0, 1);
        b.input(Input::Down(x, y));
        let (x, y) = centre(&b, 4, 1);
        b.input(Input::Move(x, y));
        b.input(Input::Up(x, y));
        assert_eq!(a.save(), b.save());
        assert!(a.line_right(false, 1));
        // A finger that slid inside one square.
        let (x, y) = centre(&b, 0, 0);
        b.input(Input::Down(x, y));
        assert_eq!(b.input(Input::Up(x + 40, y)), Reply::All);
        assert_eq!(b.cells[0], FILL);
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = PictureGrid::new(1, 4).save();
        assert!(PictureGrid::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("level", serde_json::json!(0)),
            ("pic", serde_json::json!(99)),
            ("cells", serde_json::json!([0])),
            ("cells", serde_json::json!(vec![3; 64])),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(PictureGrid::load(v).is_none(), "{key}");
        }
        assert!(PictureGrid::load(Value::Null).is_none());
    }
}

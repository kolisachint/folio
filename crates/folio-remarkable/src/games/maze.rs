//! Maze: draw the way from the figure to the flag. There is one way through.
//! Easy 9x11, Medium 15x19, Hard 21x27.

use folio_layout::{Canvas, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, ring, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, Path};
use crate::kit::{block, Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "maze",
    name: "Maze",
    rule: "Find the way to the flag.",
    how_to: "Start your finger or pen on the little person and draw the way to the flag. \
             Go back along your trail to take it off. \
             You may lift and carry on from the big dot. \
             You can also tap a place straight along an open way.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Maze::new(level, seed)),
    load: |v| Maze::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SIZES: [(usize, usize); 3] = [(9, 11), (15, 19), (21, 27)];
/// How far ahead a hint shows.
const HINT: usize = 5;
/// A way this short round a corner is filled in when a drag skips it.
const CORNER: usize = 2;
const EAST: u8 = 1;
const SOUTH: u8 = 2;

/// The open ways of each cell: east and south.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Walls {
    w: usize,
    h: usize,
    open: Vec<u8>,
}

impl Walls {
    /// A maze with exactly one way between any two cells, dug depth first.
    fn dig(w: usize, h: usize, seed: u64) -> Walls {
        let mut rng = Rng::new(seed);
        let mut m = Walls {
            w,
            h,
            open: vec![0; w * h],
        };
        let mut seen = vec![false; w * h];
        let mut stack = vec![rng.below(w * h)];
        seen[stack[0]] = true;
        while let Some(&at) = stack.last() {
            let next: Vec<usize> = m.beside(at).filter(|&n| !seen[n]).collect();
            if next.is_empty() {
                stack.pop();
                continue;
            }
            let n = next[rng.below(next.len())];
            let (low, high) = (at.min(n), at.max(n));
            m.open[low] |= if high - low == 1 && low / w == high / w {
                EAST
            } else {
                SOUTH
            };
            seen[n] = true;
            stack.push(n);
        }
        m
    }

    /// The cells next to `i`, walls or not.
    fn beside(&self, i: usize) -> impl Iterator<Item = usize> {
        let (w, h) = (self.w, self.h);
        let (x, y) = (i % w, i / w);
        [
            (x > 0).then(|| i - 1),
            (x + 1 < w).then(|| i + 1),
            (y > 0).then(|| i - w),
            (y + 1 < h).then(|| i + w),
        ]
        .into_iter()
        .flatten()
    }

    /// No wall between two neighbours.
    fn joined(&self, a: usize, b: usize) -> bool {
        let (low, high) = (a.min(b), a.max(b));
        if high - low == 1 && low / self.w == high / self.w {
            self.open[low] & EAST != 0
        } else {
            high - low == self.w && self.open[low] & SOUTH != 0
        }
    }

    /// For each cell the next one on the way to `goal`.
    fn towards(&self, goal: usize) -> Vec<usize> {
        let mut next = vec![usize::MAX; self.open.len()];
        next[goal] = goal;
        let mut todo = vec![goal];
        while let Some(at) = todo.pop() {
            for n in self.beside(at) {
                if next[n] == usize::MAX && self.joined(at, n) {
                    next[n] = at;
                    todo.push(n);
                }
            }
        }
        next
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    seed: u64,
    trail: Vec<usize>,
    hint: bool,
}

#[derive(Debug, Clone)]
pub struct Maze {
    level: usize,
    seed: u64,
    walls: Walls,
    /// The way drawn, from the start; never a cell twice.
    trail: Vec<usize>,
    /// For each cell the next one towards the flag.
    next: Vec<usize>,
    hint: bool,
    /// The finger down has reached the end of the trail.
    drawing: Option<bool>,
}

impl Maze {
    pub fn new(level: usize, seed: u64) -> Maze {
        let level = level.min(2);
        let (w, h) = SIZES[level];
        let walls = Walls::dig(w, h, seed);
        let next = walls.towards(w * h - 1);
        Maze {
            level,
            seed,
            walls,
            trail: vec![0],
            next,
            hint: false,
            drawing: None,
        }
    }

    pub fn load(v: Value) -> Option<Maze> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let mut g = Maze::new(s.level, s.seed);
        let n = g.walls.open.len();
        let mut seen = vec![false; n];
        let fresh = s
            .trail
            .iter()
            .all(|&i| i < n && !std::mem::replace(&mut seen[i], true));
        let ok = fresh
            && s.trail.first() == Some(&0)
            && s.trail.windows(2).all(|p| g.walls.joined(p[0], p[1]));
        g.trail = s.trail;
        g.hint = s.hint;
        ok.then_some(g)
    }

    fn goal(&self) -> usize {
        self.walls.open.len() - 1
    }

    fn head(&self) -> usize {
        *self.trail.last().unwrap_or(&0)
    }

    fn over(&self) -> bool {
        self.head() == self.goal()
    }

    fn grid(&self) -> Grid {
        Grid::fit(BOARD.grow(-8), self.walls.w, self.walls.h)
    }

    fn cell(&self, i: usize) -> Rect {
        self.grid().cell(i % self.walls.w, i / self.walls.w)
    }

    fn cell_at(&self, x: i32, y: i32) -> Option<usize> {
        let (col, row) = self.grid().hit(x, y)?;
        Some(row * self.walls.w + col)
    }

    /// The cells from the end of the trail straight to `to`, when no wall
    /// is in the way.
    fn straight(&self, to: usize) -> Option<Vec<usize>> {
        let w = self.walls.w;
        let from = self.head();
        let step: isize = match () {
            _ if from / w == to / w => 1,
            _ if from % w == to % w => w as isize,
            _ => return None,
        };
        let step = if to < from { -step } else { step };
        let mut at = from;
        let mut out = Vec::new();
        while at != to {
            let n = (at as isize + step) as usize;
            if !self.walls.joined(at, n) {
                return None;
            }
            out.push(n);
            at = n;
        }
        Some(out)
    }

    /// The only way from the end of the trail to `to`.
    fn way(&self, to: usize) -> Vec<usize> {
        let to_goal = |mut at: usize| {
            let mut p = vec![at];
            while self.next[at] != at {
                at = self.next[at];
                p.push(at);
            }
            p
        };
        let (mut a, mut b) = (to_goal(self.head()), to_goal(to));
        // Both end at the flag: cut off what they share, keeping the fork.
        while a.len() > 1 && b.len() > 1 && a[a.len() - 2] == b[b.len() - 2] {
            a.pop();
            b.pop();
        }
        b.pop();
        a.extend(b.into_iter().rev());
        a.remove(0);
        a
    }

    /// Around the cells of the hint.
    fn hinted(&self) -> Vec<usize> {
        let mut at = self.head();
        let mut out = Vec::new();
        for _ in 0..HINT {
            if self.next[at] == at {
                break;
            }
            at = self.next[at];
            out.push(at);
        }
        out
    }

    /// Walks these cells from the end of the trail: back takes off.
    fn walk(&mut self, cells: &[usize]) -> Reply {
        if cells.is_empty() {
            return Reply::Same;
        }
        let mut dirty = self.cell(self.head());
        if self.hint {
            for i in self.hinted() {
                dirty = dirty.union(self.cell(i));
            }
            self.hint = false;
        }
        for &n in cells {
            if self.trail.len() > 1 && self.trail[self.trail.len() - 2] == n {
                self.trail.pop();
            } else {
                self.trail.push(n);
            }
            dirty = dirty.union(self.cell(n));
            if n == self.goal() {
                break;
            }
        }
        Reply::Dirty(dirty.grow(4))
    }

    /// A finger dragged to a cell: a straight open way, or round a corner.
    fn drag_to(&mut self, to: usize) -> Reply {
        let cells = self.straight(to).or_else(|| {
            let way = self.way(to);
            (way.len() <= CORNER).then_some(way)
        });
        match cells {
            Some(cells) => self.walk(&cells),
            None => Reply::Same,
        }
    }

    /// Is a finger here on the end of the trail? A little room is given.
    fn on_head(&self, x: i32, y: i32) -> bool {
        let (hx, hy) = self.cell(self.head()).centre();
        let near = (self.grid().cell * 3 / 4).max(50);
        (x - hx).abs() <= near && (y - hy).abs() <= near
    }
}

/// The little person of the start, in `r`.
fn person(c: &mut Canvas, r: Rect) {
    let (x, y) = r.centre();
    let s = r.w.min(r.h);
    let t = (s / 11).max(4);
    let at = |dx: i32, dy: i32| (x + s * dx / 100, y + s * dy / 100);
    disc(c, x, y - s * 24 / 100, s * 15 / 100, INK);
    line(c, at(0, -12), at(0, 14), t, INK);
    line(c, at(-22, -2), at(22, -2), t, INK);
    line(c, at(0, 14), at(-18, 36), t, INK);
    line(c, at(0, 14), at(18, 36), t, INK);
}

/// The flag of the end, in `r`.
fn flag(c: &mut Canvas, r: Rect) {
    let (x, y) = r.centre();
    let s = r.w.min(r.h);
    let at = |dx: i32, dy: i32| ((x + s * dx / 100) as f32, (y + s * dy / 100) as f32);
    let cloth = Path::poly(&[at(-18, -36), at(34, -18), at(-18, 0)], true);
    fill(c, &cloth, INK);
    let t = (s / 12).max(4);
    line(
        c,
        (x - s / 5, y - s * 36 / 100),
        (x - s / 5, y + s * 36 / 100),
        t,
        INK,
    );
    line(
        c,
        (x - s * 34 / 100, y + s * 36 / 100),
        (x, y + s * 36 / 100),
        t,
        INK,
    );
}

impl Game for Maze {
    fn draw(&self, _: &mut Fonts, c: &mut Canvas) {
        let g = self.grid();
        let s = g.cell;
        // The trail: a row of dots, so that it never looks like a wall.
        let dot = s * 17 / 100;
        for p in self.trail.windows(2) {
            let (a, b) = (self.cell(p[0]).centre(), self.cell(p[1]).centre());
            // None under the figure or the flag.
            let (start, end) = (p[0] == 0, p[1] == self.goal());
            // Between the two, pushed clear of the figure or the flag.
            let part = match () {
                _ if start => 6,
                _ if end => 4,
                _ => 5,
            };
            let mid = |a: i32, b: i32| a + (b - a) * part / 10;
            disc(c, mid(a.0, b.0), mid(a.1, b.1), dot, INK);
            if !start {
                disc(c, a.0, a.1, dot, INK);
            }
            if !end {
                disc(c, b.0, b.1, dot, INK);
            }
        }
        if self.trail.len() > 1 && !self.over() {
            let (x, y) = self.cell(self.head()).centre();
            disc(c, x, y, s * 36 / 100, INK);
            ring(c, x, y, s * 22 / 100, (s / 12).max(4), INK);
        }
        if self.hint {
            for i in self.hinted() {
                let (x, y) = self.cell(i).centre();
                ring(c, x, y, s * 30 / 100, (s / 12).max(4), INK);
            }
        }
        person(c, self.cell(0));
        flag(c, self.cell(self.goal()));
        // The walls.
        let t = (s / 10).max(6);
        for (i, &open) in self.walls.open.iter().enumerate() {
            let r = self.cell(i);
            if open & EAST == 0 && i % self.walls.w + 1 < self.walls.w {
                block(c, Rect::new(r.right() - t / 2, r.y - t / 2, t, s + t), INK);
            }
            if open & SOUTH == 0 && i / self.walls.w + 1 < self.walls.h {
                block(c, Rect::new(r.x - t / 2, r.bottom() - t / 2, s + t, t), INK);
            }
        }
        let r = g.rect().grow(t / 2);
        crate::kit::shapes::outline(c, r, t.min(8), INK);
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match i {
            Input::Down(x, y) => {
                self.drawing = Some(self.on_head(x, y));
                Reply::Same
            }
            Input::Move(x, y) | Input::Up(x, y) => {
                let Some(on) = self.drawing else {
                    return Reply::Same;
                };
                if let Input::Up(..) = i {
                    self.drawing = None;
                }
                let here = self.cell_at(x, y);
                if !on {
                    // The drag joins in when it comes to the end.
                    if here == Some(self.head()) {
                        self.drawing = self.drawing.map(|_| true);
                    }
                    return Reply::Same;
                }
                match here {
                    Some(to) => self.drag_to(to),
                    None => Reply::Same,
                }
            }
            Input::Tap(x, y) => {
                self.drawing = None;
                let Some(to) = self.cell_at(x, y) else {
                    return Reply::Same;
                };
                // A tap back on the trail cuts it there.
                if let Some(k) = self.trail.iter().position(|&i| i == to) {
                    let back: Vec<usize> = self.trail[k..].iter().rev().skip(1).copied().collect();
                    return self.walk(&back);
                }
                self.drag_to(to)
            }
            Input::Cancel => {
                self.drawing = None;
                Reply::Same
            }
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.over() || self.hint {
            return Reply::Same;
        }
        self.hint = true;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Hint").enabled(!self.over() && !self.hint)]
    }

    fn status(&self) -> String {
        if self.over() {
            "You found the way!".into()
        } else if self.hint {
            "Follow the little rings.".into()
        } else {
            "Draw the way to the flag.".into()
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over()
            .then(|| Outcome::won("You found the way through. Well done!"))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            seed: self.seed,
            trail: self.trail.clone(),
            hint: self.hint,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A few walls, the figure and the flag.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    crate::kit::shapes::outline(c, r, 8, INK);
    let at = |x: i32, y: i32| (r.x + r.w * x / 100, r.y + r.h * y / 100);
    for (a, b) in [
        ((36, 4), (36, 60)),
        ((36, 60), (66, 60)),
        ((68, 38), (96, 38)),
        ((68, 16), (68, 38)),
        ((18, 80), (84, 80)),
    ] {
        line(c, at(a.0, a.1), at(b.0, b.1), 8, INK);
    }
    person(
        c,
        Rect::new(r.x + 6, r.y + 8, r.w * 30 / 100, r.h * 40 / 100),
    );
    let side = r.w * 36 / 100;
    flag(
        c,
        Rect::new(
            r.right() - side - 4,
            r.y + r.h * 40 / 100,
            side,
            r.h * 38 / 100,
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way from the start to the flag.
    fn solution(g: &Maze) -> Vec<usize> {
        let mut p = vec![0];
        while g.next[p[p.len() - 1]] != p[p.len() - 1] {
            p.push(g.next[p[p.len() - 1]]);
        }
        p
    }

    fn at(g: &Maze, i: usize) -> (i32, i32) {
        g.cell(i).centre()
    }

    fn tap(g: &mut Maze, i: usize) -> Reply {
        let (x, y) = at(g, i);
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn every_maze_has_one_way_between_any_two_cells() {
        for (level, &(w, h)) in SIZES.iter().enumerate() {
            for seed in 0..100 {
                let g = Maze::new(level, seed);
                // All reached, with one passage fewer than cells: a tree.
                assert!(g.next.iter().all(|&n| n != usize::MAX));
                let open: u32 = g.walls.open.iter().map(|o| o.count_ones()).sum();
                assert_eq!(open as usize, w * h - 1);
                assert!(solution(&g).len() >= w + h - 1);
            }
        }
    }

    #[test]
    fn one_long_drag_and_taps_both_reach_the_flag() {
        for level in 0..3 {
            let mut dragged = Maze::new(level, 8);
            let mut tapped = dragged.clone();
            let way = solution(&dragged);
            let (x, y) = at(&dragged, 0);
            dragged.input(Input::Down(x, y));
            for &i in &way[1..] {
                let (x, y) = at(&dragged, i);
                assert!(matches!(dragged.input(Input::Move(x, y)), Reply::Dirty(_)));
                assert!(Maze::load(dragged.save()).is_some());
                if i != dragged.goal() {
                    assert!(matches!(tap(&mut tapped, i), Reply::Dirty(_)));
                    assert_eq!(dragged.trail, tapped.trail);
                }
            }
            let goal = tapped.goal();
            tap(&mut tapped, goal);
            assert_eq!(dragged.trail, way);
            assert_eq!(tapped.trail, way);
            assert!(dragged.outcome().is_some() && tapped.outcome().is_some());
            assert_eq!(tap(&mut dragged, 0), Reply::Same);
        }
    }

    #[test]
    fn going_back_takes_the_trail_off_and_walls_stop_it() {
        let mut g = Maze::new(1, 3);
        let way = solution(&g);
        for &i in &way[1..8] {
            tap(&mut g, i);
        }
        assert_eq!(g.trail, way[..8]);
        let (x, y) = at(&g, way[7]);
        g.input(Input::Down(x, y));
        for &i in way[3..7].iter().rev() {
            let (x, y) = at(&g, i);
            g.input(Input::Move(x, y));
        }
        assert_eq!(g.trail, way[..4]);
        g.input(Input::Up(at(&g, way[3]).0, at(&g, way[3]).1));
        // A tap on the trail cuts it there.
        tap(&mut g, way[1]);
        assert_eq!(g.trail, way[..2]);
        // Far cells with walls between do nothing.
        let far = g.goal();
        assert_eq!(g.drag_to(far), Reply::Same);
        // Every cell a drag reaches is joined to the one before.
        for to in 0..g.walls.open.len() {
            g.drag_to(to);
            assert!(g.trail.windows(2).all(|p| g.walls.joined(p[0], p[1])));
            assert!(Maze::load(g.save()).is_some());
        }
    }

    #[test]
    fn a_drag_is_picked_up_at_the_end_only() {
        let mut g = Maze::new(0, 5);
        let way = solution(&g);
        for &i in &way[1..5] {
            tap(&mut g, i);
        }
        // Down far from the end: nothing until the finger comes to it.
        let (x, y) = at(&g, g.goal());
        g.input(Input::Down(x, y));
        let (x, y) = at(&g, way[5]);
        assert_eq!(g.input(Input::Move(x, y)), Reply::Same);
        let (x, y) = at(&g, way[4]);
        g.input(Input::Move(x, y));
        let (x, y) = at(&g, way[5]);
        g.input(Input::Up(x, y));
        assert_eq!(g.trail, way[..6]);
    }

    #[test]
    fn a_hint_shows_the_way_on_and_goes_with_the_next_step() {
        let mut g = Maze::new(0, 2);
        let way = solution(&g);
        assert_eq!(g.act(0), Reply::All);
        assert_eq!(g.hinted(), way[1..=HINT]);
        assert_eq!(g.act(0), Reply::Same);
        assert!(!g.buttons()[0].enabled);
        let Reply::Dirty(r) = tap(&mut g, way[1]) else {
            panic!("not dirty");
        };
        for &i in &way[1..=HINT] {
            let (x, y) = at(&g, i);
            assert!(r.contains(x, y));
        }
        assert!(!g.hint);
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Maze::new(0, 1).save();
        assert!(Maze::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("trail", serde_json::json!([])),
            ("trail", serde_json::json!([5])),
            ("trail", serde_json::json!([0, 98])),
            ("trail", serde_json::json!([0, 100000])),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Maze::load(v).is_none(), "{key}");
        }
        assert!(Maze::load(Value::Null).is_none());
    }
}

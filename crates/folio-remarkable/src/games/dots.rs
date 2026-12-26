//! Dots and boxes, against the tablet or a friend. The child moves first and
//! marks boxes with a solid disc; the tablet (or the friend) with a ring.
//! A level is both the size (3, 4 or 5 boxes a side) and how the tablet plays.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, ring};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::text::text_mid;
use crate::kit::{Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "dots",
    name: "Dots and boxes",
    rule: "Close more boxes than the other side.",
    how_to: "Tap between two dots, or drag from dot to dot, to draw a line. \
             Draw the fourth side of a box to win it and go again. \
             The most boxes wins. To play with a friend, tap Two players first.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Dots::new(level, seed)),
    load: |v| Dots::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Boxes a side, by level.
const SIZE: [usize; 3] = [3, 4, 5];
/// The child and the other side.
const BLACK: u8 = 1;
const WHITE: u8 = 2;
/// From the first dot to the last.
const SIDE: i32 = 1040;

/// The lines of a board of `n` x `n` boxes: first the level ones, row by row,
/// then the upright ones. Bit `e` of a `u64` is line `e`.
#[derive(Debug, Clone, Copy)]
struct Shape {
    n: usize,
}

impl Shape {
    fn lines(self) -> usize {
        2 * self.n * (self.n + 1)
    }
    fn boxes(self) -> usize {
        self.n * self.n
    }
    fn level_line(self, row: usize, col: usize) -> usize {
        row * self.n + col
    }
    fn upright_line(self, row: usize, col: usize) -> usize {
        self.n * (self.n + 1) + row * (self.n + 1) + col
    }
    /// The two dots of a line, as (column, row).
    fn dots(self, e: usize) -> [(usize, usize); 2] {
        let level = self.n * (self.n + 1);
        if e < level {
            let (row, col) = (e / self.n, e % self.n);
            [(col, row), (col + 1, row)]
        } else {
            let (row, col) = ((e - level) / (self.n + 1), (e - level) % (self.n + 1));
            [(col, row), (col, row + 1)]
        }
    }
    /// The four sides of box `b`.
    fn sides(self, b: usize) -> u64 {
        let (row, col) = (b / self.n, b % self.n);
        [
            self.level_line(row, col),
            self.level_line(row + 1, col),
            self.upright_line(row, col),
            self.upright_line(row, col + 1),
        ]
        .into_iter()
        .fold(0, |m, e| m | 1 << e)
    }
    /// How many boxes line `e` closes when `drawn` are there already.
    fn closes(self, drawn: u64, e: usize) -> usize {
        let after = drawn | 1 << e;
        (0..self.boxes())
            .map(|b| self.sides(b))
            .filter(|&s| s & (1 << e) != 0 && s & after == s)
            .count()
    }
    /// Would line `e` give some box its third side?
    fn gives(self, drawn: u64, e: usize) -> bool {
        (0..self.boxes())
            .map(|b| self.sides(b))
            .any(|s| s & (1 << e) != 0 && (s & drawn).count_ones() == 2)
    }
    fn free(self, drawn: u64) -> impl Iterator<Item = usize> {
        (0..self.lines()).filter(move |&e| drawn & (1 << e) == 0)
    }
    /// The boxes the other side could take one after another once line `e` is
    /// drawn.
    fn handed_over(self, drawn: u64, e: usize) -> usize {
        let mut d = drawn | 1 << e;
        let mut got = 0;
        while let Some((e, n)) = self
            .free(d)
            .map(|e| (e, self.closes(d, e)))
            .find(|&(_, n)| n > 0)
        {
            d |= 1 << e;
            got += n;
        }
        got
    }
}

/// The tablet's line. Some line must be free.
fn choose(s: Shape, drawn: u64, level: usize, rng: &mut Rng) -> usize {
    let free: Vec<usize> = s.free(drawn).collect();
    let pick = |l: &[usize], rng: &mut Rng| l[rng.below(l.len())];
    let taking = free.iter().copied().find(|&e| s.closes(drawn, e) > 0);
    if level == 0 {
        return match taking {
            Some(e) if rng.chance(1, 2) => e,
            _ => pick(&free, rng),
        };
    }
    if let Some(e) = taking {
        return e;
    }
    let safe: Vec<usize> = free
        .iter()
        .copied()
        .filter(|&e| !s.gives(drawn, e))
        .collect();
    if !safe.is_empty() {
        return pick(&safe, rng);
    }
    if level == 1 {
        return pick(&free, rng);
    }
    let cost: Vec<usize> = free.iter().map(|&e| s.handed_over(drawn, e)).collect();
    let least = cost.iter().copied().min().unwrap_or(0);
    let short: Vec<usize> = free
        .iter()
        .zip(&cost)
        .filter(|(_, &c)| c == least)
        .map(|(&e, _)| e)
        .collect();
    pick(&short, rng)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    two: bool,
    drawn: u64,
    boxes: Vec<u8>,
    turn: u8,
    last: Vec<usize>,
    closed: usize,
    rng: u64,
}

#[derive(Debug, Clone)]
pub struct Dots {
    level: usize,
    two: bool,
    drawn: u64,
    /// Who has each box, 0 for nobody.
    boxes: Vec<u8>,
    turn: u8,
    /// The lines of the latest turn, shown bold.
    last: Vec<usize>,
    /// Boxes closed in that turn.
    closed: usize,
    rng: Rng,
    /// Where the touch in hand came down.
    from: Option<(i32, i32)>,
}

impl Dots {
    pub fn new(level: usize, seed: u64) -> Dots {
        let level = level.min(2);
        Dots {
            level,
            two: false,
            drawn: 0,
            boxes: vec![0; SIZE[level] * SIZE[level]],
            turn: BLACK,
            last: Vec::new(),
            closed: 0,
            rng: Rng::new(seed),
            from: None,
        }
    }

    pub fn load(v: Value) -> Option<Dots> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 {
            return None;
        }
        let shape = Shape { n: SIZE[s.level] };
        let is_drawn = |e: usize| e < shape.lines() && s.drawn & (1 << e) != 0;
        let full = s.drawn.count_ones() as usize == shape.lines();
        let odd = s.drawn >> shape.lines() != 0
            || s.boxes.len() != shape.boxes()
            || s.boxes.iter().enumerate().any(|(b, &who)| {
                let closed = shape.sides(b) & s.drawn == shape.sides(b);
                who > WHITE || closed != (who != 0)
            })
            || !(s.turn == BLACK || s.turn == WHITE)
            || (!s.two && !full && s.turn != BLACK)
            || s.last.len() > shape.lines()
            || !s.last.iter().all(|&e| is_drawn(e))
            || s.closed > shape.boxes();
        (!odd).then_some(Dots {
            level: s.level,
            two: s.two,
            drawn: s.drawn,
            boxes: s.boxes,
            turn: s.turn,
            last: s.last,
            closed: s.closed,
            rng: Rng::new(s.rng),
            from: None,
        })
    }

    fn shape(&self) -> Shape {
        Shape {
            n: SIZE[self.level],
        }
    }

    fn count(&self, who: u8) -> usize {
        self.boxes.iter().filter(|&&v| v == who).count()
    }

    fn over(&self) -> bool {
        self.boxes.iter().all(|&v| v != 0)
    }

    /// Draws line `e` for the side to move; a closed box keeps the turn.
    fn put(&mut self, e: usize) {
        let s = self.shape();
        self.drawn |= 1 << e;
        self.last.push(e);
        let mut got = 0;
        for b in 0..s.boxes() {
            if self.boxes[b] == 0 && s.sides(b) & self.drawn == s.sides(b) {
                self.boxes[b] = self.turn;
                got += 1;
            }
        }
        self.closed += got;
        if got == 0 {
            self.turn = 3 - self.turn;
        }
    }

    fn play(&mut self, e: usize) -> Reply {
        if self.over() || self.drawn & (1 << e) != 0 {
            return Reply::Same;
        }
        self.last.clear();
        self.closed = 0;
        self.put(e);
        // The tablet's whole run at once.
        if !self.two && self.turn == WHITE && !self.over() {
            self.last.clear();
            self.closed = 0;
            while self.turn == WHITE && !self.over() {
                let e = choose(self.shape(), self.drawn, self.level, &mut self.rng);
                self.put(e);
            }
        }
        Reply::All
    }

    /// The distance between two dots, and the first dot's place.
    fn layout(&self) -> (i32, i32, i32) {
        let n = SIZE[self.level] as i32;
        let cell = SIDE / n;
        let x = BOARD.x + (BOARD.w - cell * n) / 2;
        let y = BOARD.y + 240 + (SIDE - cell * n) / 2;
        (cell, x, y)
    }

    fn dot(&self, (col, row): (usize, usize)) -> (i32, i32) {
        let (cell, x, y) = self.layout();
        (x + col as i32 * cell, y + row as i32 * cell)
    }

    /// The line a tap means: the nearest, when it is near and clearly so.
    fn line_at(&self, x: i32, y: i32) -> Option<usize> {
        let (cell, ..) = self.layout();
        let mut near: Vec<(f32, usize)> = (0..self.shape().lines())
            .map(|e| {
                let [a, b] = self.shape().dots(e).map(|d| self.dot(d));
                let cx = x.clamp(a.0, b.0);
                let cy = y.clamp(a.1, b.1);
                (((x - cx) as f32).hypot((y - cy) as f32), e)
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (d, e) = near[0];
        (d < cell as f32 * 0.45 && near[1].0 - d >= 12.0).then_some(e)
    }

    /// The dot nearest a point, if the point is at the board at all.
    fn dot_at(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        let (cell, x0, y0) = self.layout();
        let n = SIZE[self.level] as i32;
        let col = (x - x0 + cell / 2).div_euclid(cell);
        let row = (y - y0 + cell / 2).div_euclid(cell);
        ((0..=n).contains(&col) && (0..=n).contains(&row)).then_some((col as usize, row as usize))
    }

    /// The line a drag means: from a dot to the next one, or a short slide
    /// that was meant as a tap.
    fn dragged(&self, a: (i32, i32), b: (i32, i32)) -> Option<usize> {
        if let (Some(p), Some(q)) = (self.dot_at(a.0, a.1), self.dot_at(b.0, b.1)) {
            let s = self.shape();
            let joined = (0..s.lines()).find(|&e| {
                let d = s.dots(e);
                d == [p, q] || d == [q, p]
            });
            if joined.is_some() {
                return joined;
            }
        }
        let (cell, ..) = self.layout();
        let short = (a.0 - b.0).abs() + (a.1 - b.1).abs() < cell / 2;
        short.then(|| self.line_at(a.0, a.1)).flatten()
    }

    fn names(&self) -> [&'static str; 2] {
        if self.two {
            ["Black", "White"]
        } else {
            ["You", "Tablet"]
        }
    }
}

fn mark(c: &mut Canvas, x: i32, y: i32, r: i32, who: u8) {
    if who == BLACK {
        disc(c, x, y, r, INK);
    } else {
        ring(c, x, y, r, r / 3, INK);
    }
}

fn boxes(n: usize) -> String {
    if n == 1 {
        "1 box".into()
    } else {
        format!("{n} boxes")
    }
}

impl Game for Dots {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let s = self.shape();
        // Who is who, and how many each has.
        for (i, name) in self.names().into_iter().enumerate() {
            let who = i as u8 + 1;
            let x = BOARD.x + 200 + i as i32 * 620;
            let y = BOARD.y + 90;
            mark(c, x, y, 40, who);
            let text = format!("{name}  {}", self.count(who));
            let at = (x + 68) as f32;
            text_mid(f, c, Face::SerifBold, 64.0, at, y as f32, &text, INK);
        }
        let (cell, ..) = self.layout();
        for (b, &who) in self.boxes.iter().enumerate() {
            if who != 0 {
                let (x, y) = self.dot((b % s.n, b / s.n));
                mark(c, x + cell / 2, y + cell / 2, cell / 4, who);
            }
        }
        for e in 0..s.lines() {
            if self.drawn & (1 << e) != 0 {
                let [a, b] = s.dots(e).map(|d| self.dot(d));
                let thick = if self.last.contains(&e) { 34 } else { 12 };
                line(c, a, b, thick, INK);
            }
        }
        for row in 0..=s.n {
            for col in 0..=s.n {
                let (x, y) = self.dot((col, row));
                disc(c, x, y, 22, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let e = match i {
            Input::Down(x, y) => {
                self.from = Some((x, y));
                None
            }
            Input::Tap(x, y) => {
                self.from = None;
                self.line_at(x, y)
            }
            Input::Up(x, y) => self.from.take().and_then(|a| self.dragged(a, (x, y))),
            Input::Cancel => {
                self.from = None;
                None
            }
            Input::Move(..) => None,
        };
        e.map_or(Reply::Same, |e| self.play(e))
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.drawn != 0 {
            return Reply::Same;
        }
        self.two = !self.two;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Two players")
            .on(self.two)
            .enabled(self.drawn == 0)]
    }

    fn status(&self) -> String {
        if self.over() {
            return "All the boxes are taken.".into();
        }
        if self.two {
            let name = self.names()[usize::from(self.turn == WHITE)];
            return match self.closed {
                0 => format!("{name}’s turn."),
                _ => format!("A box! {name} goes again."),
            };
        }
        if self.drawn == 0 {
            return "Your turn. Tap between two dots.".into();
        }
        match self.closed {
            0 => "Your turn.".into(),
            // The tablet's run that leaves a turn has more lines than one.
            _ if self.last.len() == 1 => "A box! Go again.".into(),
            n => format!("The tablet took {}. Your turn.", boxes(n)),
        }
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
                    Outcome::won(format!("{a} boxes to {b}. Brilliant!"))
                }
                std::cmp::Ordering::Less => {
                    Outcome::lost(format!("You got {a}, the tablet {b}. You can beat it!"))
                }
                std::cmp::Ordering::Equal => Outcome::draw(format!("{a} boxes each. Well played.")),
            }
        };
        Some(o)
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            two: self.two,
            drawn: self.drawn,
            boxes: self.boxes.clone(),
            turn: self.turn,
            last: self.last.clone(),
            closed: self.closed,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Nine dots, a closed box and two more lines.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let step = r.w.min(r.h) * 3 / 7;
    let (x0, y0) = (r.x + (r.w - 2 * step) / 2, r.y + (r.h - 2 * step) / 2);
    let at = |col: i32, row: i32| (x0 + col * step, y0 + row * step);
    for (a, b) in [
        ((0, 0), (1, 0)),
        ((0, 1), (1, 1)),
        ((0, 0), (0, 1)),
        ((1, 0), (1, 1)),
        ((1, 1), (2, 1)),
        ((2, 1), (2, 2)),
    ] {
        line(c, at(a.0, a.1), at(b.0, b.1), step / 6, INK);
    }
    let (x, y) = at(0, 0);
    disc(c, x + step / 2, y + step / 2, step / 4, INK);
    for row in 0..3 {
        for col in 0..3 {
            let (x, y) = at(col, row);
            disc(c, x, y, step / 6, INK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn middle(g: &Dots, e: usize) -> (i32, i32) {
        let [a, b] = g.shape().dots(e).map(|d| g.dot(d));
        ((a.0 + b.0) / 2, (a.1 + b.1) / 2)
    }

    fn tap(g: &mut Dots, e: usize) -> Reply {
        let (x, y) = middle(g, e);
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn every_line_can_be_tapped_and_dragged_alike() {
        for level in 0..3 {
            let g = Dots::new(level, 1);
            for e in 0..g.shape().lines() {
                let [a, b] = g.shape().dots(e).map(|d| g.dot(d));
                for (from, to) in [(a, b), (b, a)] {
                    let (mut t, mut d) = (g.clone(), g.clone());
                    assert_eq!(tap(&mut t, e), Reply::All);
                    assert_eq!(d.input(Input::Down(from.0 + 20, from.1 - 20)), Reply::Same);
                    d.input(Input::Move(to.0, to.1));
                    assert_eq!(d.input(Input::Up(to.0 - 30, to.1 + 25)), Reply::All);
                    assert_eq!(t.save(), d.save(), "{level} {e}");
                    assert_eq!(tap(&mut t, e), Reply::Same, "drawn already");
                }
            }
            // On a dot or in the middle of a box, nothing is meant.
            let (x, y) = g.dot((1, 1));
            assert_eq!(g.line_at(x, y), None);
            let cell = g.layout().0;
            assert_eq!(g.line_at(x + cell / 2, y + cell / 2), None);
        }
    }

    #[test]
    fn closing_a_box_gives_another_go() {
        let mut g = Dots::new(0, 1);
        g.act(0);
        let s = g.shape();
        let sides: Vec<usize> = (0..s.lines())
            .filter(|&e| s.sides(0) & (1 << e) != 0)
            .collect();
        for &e in &sides {
            tap(&mut g, e);
        }
        assert_eq!(g.boxes[0], WHITE, "the fourth side was White's");
        assert_eq!(g.turn, WHITE);
        assert!(g.status().contains("again"));
        assert!(!g.buttons()[0].enabled);
    }

    #[test]
    fn the_tablet_takes_boxes_avoids_giving_and_gives_the_short_chain() {
        let s = Shape { n: 3 };
        // Three sides of box 4.
        let three = s.sides(4) & !(1 << s.level_line(1, 1));
        for seed in 0..20 {
            for level in 1..3 {
                let e = choose(s, three, level, &mut Rng::new(seed));
                assert_eq!(e, s.level_line(1, 1));
                // Two sides: neither other side is drawn.
                let two = 1 << s.level_line(0, 0) | 1 << s.upright_line(0, 0);
                let e = choose(s, two, level, &mut Rng::new(seed));
                assert!(!s.gives(two, e));
            }
        }
        // Whenever no safe line is left, Hard gives as few boxes as any line.
        let mut seen = 0;
        for seed in 0..50 {
            let mut rng = Rng::new(seed);
            let mut drawn = 0u64;
            loop {
                let safe: Vec<usize> = s.free(drawn).filter(|&e| !s.gives(drawn, e)).collect();
                if safe.is_empty() {
                    break;
                }
                drawn |= 1 << safe[rng.below(safe.len())];
            }
            if s.free(drawn).any(|e| s.closes(drawn, e) > 0) {
                continue;
            }
            seen += 1;
            let least = s.free(drawn).map(|e| s.handed_over(drawn, e)).min();
            let e = choose(s, drawn, 2, &mut rng);
            assert_eq!(Some(s.handed_over(drawn, e)), least);
        }
        assert!(seen > 10);
    }

    #[test]
    fn games_are_won_and_lost_by_playing() {
        let (mut won, mut lost) = ([false; 3], [false; 3]);
        for level in 0..3 {
            for seed in 0..40 {
                let mut g = Dots::new(level, seed);
                let mut rng = Rng::new(seed + 1000);
                // The child plays well, or, every other game, badly.
                let skill = if seed % 2 == 0 { 2 } else { 0 };
                while g.outcome().is_none() {
                    let e = choose(g.shape(), g.drawn, skill, &mut rng);
                    assert_eq!(tap(&mut g, e), Reply::All);
                    assert!(Dots::load(g.save()).is_some());
                }
                match g.outcome().map(|o| o.end) {
                    Some(super::super::End::Won) => won[level] = true,
                    Some(super::super::End::Lost) => lost[level] = true,
                    _ => {}
                }
                if won[level] && lost[level] {
                    break;
                }
            }
        }
        assert_eq!((won, lost), ([true; 3], [true; 3]));
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let mut g = Dots::new(1, 3);
        tap(&mut g, 0);
        let good = g.save();
        assert!(Dots::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("drawn", serde_json::json!(u64::MAX)),
            ("boxes", serde_json::json!([1])),
            ("boxes", serde_json::json!(vec![1; 16])),
            ("turn", serde_json::json!(2)),
            ("last", serde_json::json!([99])),
            ("closed", serde_json::json!(99)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Dots::load(v).is_none(), "{key}");
        }
        assert!(Dots::load(Value::Null).is_none());
    }
}

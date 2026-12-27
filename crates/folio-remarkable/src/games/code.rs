//! Code breaker: guess the hidden row of shapes. A solid dot says a shape is
//! in its right place, a ring that it is in the code but somewhere else.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, line, ring};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, Path};
use crate::kit::shapes::outline;
use crate::kit::text::{text, text_centre};
use crate::kit::{block, Rect, INK, RULE};

pub const ENTRY: Entry = Entry {
    id: "code",
    name: "Code breaker",
    rule: "Find the hidden row of shapes.",
    how_to: "Tap shapes to fill a row, then tap Check. \
             A black dot means one shape is in the right place, a ring means one is right but in the wrong place. \
             On Easy no shape comes twice in the code. \
             With A friend’s code one of you hides the row for the other.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Code::new(level, seed)),
    load: |v| Code::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Places in the code, shapes to choose from and guesses, by level.
const PLACES: [usize; 3] = [3, 4, 4];
const SHAPES: [usize; 3] = [4, 5, 6];
const ROWS: [usize; 3] = [8, 10, 10];

/// The height of the key at the top, and of the shapes to choose at the foot.
const HEAD: i32 = 150;
const FOOT: i32 = 180;
/// The side of one shape to choose, and of one place.
const CHOICE: i32 = 160;
const PLACE_W: i32 = 150;

/// Draws shape `n` (1 to 6: disc, ring, square, triangle, star, cross) in a
/// circle of radius `r` about (`x`, `y`).
fn shape(c: &mut Canvas, x: i32, y: i32, r: i32, n: u8) {
    let at = |p: &[(f32, f32)]| {
        let p: Vec<(f32, f32)> = p
            .iter()
            .map(|&(a, b)| (x as f32 + a * r as f32, y as f32 + b * r as f32))
            .collect();
        Path::poly(&p, true)
    };
    match n {
        1 => disc(c, x, y, r, INK),
        2 => ring(c, x, y, r, r / 4, INK),
        3 => fill(
            c,
            &at(&[(-0.85, -0.85), (0.85, -0.85), (0.85, 0.85), (-0.85, 0.85)]),
            INK,
        ),
        4 => fill(c, &at(&[(0.0, -1.05), (1.08, 0.85), (-1.08, 0.85)]), INK),
        5 => {
            let points: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 5.0);
                    let k = if i % 2 == 0 { 1.15 } else { 0.48 };
                    (k * a.sin(), -k * a.cos())
                })
                .collect();
            fill(c, &at(&points), INK);
        }
        _ => {
            let d = r * 3 / 4;
            line(c, (x - d, y - d), (x + d, y + d), r / 3, INK);
            line(c, (x - d, y + d), (x + d, y - d), r / 3, INK);
        }
    }
}

/// Shapes of `guess` in the right place, and in the code but elsewhere.
fn score(secret: &[u8], guess: &[u8]) -> (usize, usize) {
    let right = secret.iter().zip(guess).filter(|(a, b)| a == b).count();
    let common: usize = (1..=6u8)
        .map(|s| {
            let n = |l: &[u8]| l.iter().filter(|&&v| v == s).count();
            n(secret).min(n(guess))
        })
        .sum();
    (right, common - right)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    secret: Vec<u8>,
    guesses: Vec<Vec<u8>>,
    row: Vec<u8>,
    #[serde(default)]
    friend: bool,
    #[serde(default)]
    hiding: bool,
}

#[derive(Debug, Clone)]
pub struct Code {
    level: usize,
    secret: Vec<u8>,
    /// The rows checked.
    guesses: Vec<Vec<u8>>,
    /// The row in hand, 0 for an empty place.
    row: Vec<u8>,
    /// Where the touch in hand came down.
    from: Option<(i32, i32)>,
    /// A friend hides the code, or has hidden it.
    friend: bool,
    hiding: bool,
}

impl Code {
    pub fn new(level: usize, seed: u64) -> Code {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        let mut all: Vec<u8> = (1..=SHAPES[level] as u8).collect();
        rng.shuffle(&mut all);
        let secret = match level {
            0 => all[..PLACES[0]].to_vec(),
            _ => (0..PLACES[level])
                .map(|_| all[rng.below(all.len())])
                .collect(),
        };
        Code {
            level,
            secret,
            guesses: Vec::new(),
            row: vec![0; PLACES[level]],
            from: None,
            friend: false,
            hiding: false,
        }
    }

    pub fn load(v: Value) -> Option<Code> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let places = *PLACES.get(s.level)?;
        let max = SHAPES[s.level] as u8;
        let whole = |l: &[u8]| l.len() == places && l.iter().all(|v| (1..=max).contains(v));
        let twice = (1..=max).any(|n| s.secret.iter().filter(|&&v| v == n).count() > 1);
        let odd = !whole(&s.secret)
            || (s.level == 0 && twice)
            || s.guesses.len() > ROWS[s.level]
            || !s.guesses.iter().all(|g| whole(g))
            // Nothing is guessed after the code is found.
            || s.guesses.iter().rev().skip(1).any(|g| *g == s.secret)
            || s.row.len() != places
            || s.row.iter().any(|&v| v > max)
            || (s.hiding && (!s.friend || !s.guesses.is_empty()));
        (!odd).then_some(Code {
            level: s.level,
            secret: s.secret,
            guesses: s.guesses,
            row: s.row,
            from: None,
            friend: s.friend,
            hiding: s.hiding,
        })
    }

    fn places(&self) -> usize {
        PLACES[self.level]
    }

    fn found(&self) -> bool {
        self.guesses.last() == Some(&self.secret)
    }

    fn over(&self) -> bool {
        self.found() || self.guesses.len() >= ROWS[self.level]
    }

    /// The row in hand can be the code.
    fn can_hide(&self) -> bool {
        let row = &self.row;
        let twice = (1..row.len()).any(|i| row[..i].contains(&row[i]));
        !row.contains(&0) && (self.level > 0 || !twice)
    }

    fn row_height(&self) -> i32 {
        ((BOARD.h - HEAD - FOOT) / ROWS[self.level] as i32).min(120)
    }

    /// The band of guess `i`.
    fn band(&self, i: usize) -> Rect {
        let h = self.row_height();
        Rect::new(BOARD.x, BOARD.y + HEAD + i as i32 * h, BOARD.w, h)
    }

    fn place(&self, row: usize, i: usize) -> Rect {
        let b = self.band(row);
        Rect::new(b.x + 150 + i as i32 * PLACE_W, b.y, PLACE_W, b.h)
    }

    /// The place of shape `n` (from 1) to choose.
    fn choice(&self, n: u8) -> Rect {
        let count = SHAPES[self.level] as i32;
        let gap = 30;
        let x = BOARD.x + (BOARD.w - count * CHOICE - (count - 1) * gap) / 2;
        let x = x + (i32::from(n) - 1) * (CHOICE + gap);
        Rect::new(x, BOARD.bottom() - CHOICE - 4, CHOICE, CHOICE)
    }

    fn choice_at(&self, x: i32, y: i32) -> Option<u8> {
        (1..=SHAPES[self.level] as u8).find(|&n| self.choice(n).contains(x, y))
    }

    fn place_at(&self, x: i32, y: i32) -> Option<usize> {
        let row = self.guesses.len();
        (0..self.places()).find(|&i| self.place(row, i).contains(x, y))
    }

    /// A shape for the next empty place.
    fn add(&mut self, n: u8) -> Reply {
        match self.row.iter().position(|&v| v == 0) {
            Some(i) => {
                self.row[i] = n;
                Reply::All
            }
            None => Reply::Same,
        }
    }

    fn tap(&mut self, x: i32, y: i32) -> Reply {
        if let Some(n) = self.choice_at(x, y) {
            return self.add(n);
        }
        match self.place_at(x, y) {
            Some(i) if self.row[i] != 0 => {
                self.row[i] = 0;
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    /// A finger slid: a shape carried to a place, or else a tap.
    fn drag(&mut self, from: (i32, i32), to: (i32, i32)) -> Reply {
        if let Some(n) = self.choice_at(from.0, from.1) {
            if let Some(i) = self.place_at(to.0, to.1) {
                if self.row[i] == n {
                    return Reply::Same;
                }
                self.row[i] = n;
                return Reply::All;
            }
            return match self.choice_at(to.0, to.1) == Some(n) {
                true => self.add(n),
                false => Reply::Same,
            };
        }
        match self.place_at(from.0, from.1) {
            Some(i) if self.place_at(to.0, to.1) == Some(i) => self.tap(to.0, to.1),
            _ => Reply::Same,
        }
    }
}

/// The marks of a checked row: dots first, then rings, then small dashes.
fn marks(c: &mut Canvas, x: i32, y: i32, places: usize, (right, moved): (usize, usize)) {
    for i in 0..places {
        let x = x + i as i32 * 72;
        if i < right {
            disc(c, x, y, 28, INK);
        } else if i < right + moved {
            ring(c, x, y, 28, 9, INK);
        } else {
            block(c, Rect::new(x - 12, y - 3, 24, 6), RULE);
        }
    }
}

impl Game for Code {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let places = self.places();
        if self.over() {
            let y = BOARD.y + HEAD / 2 - 6;
            let top = (y - 40) as f32;
            let s = "The code:";
            text(f, c, Face::SerifBold, 50.0, 160.0, top, 80.0, s, INK);
            for (i, &n) in self.secret.iter().enumerate() {
                shape(c, 520 + i as i32 * PLACE_W, y, 48, n);
            }
        } else {
            let y = BOARD.y + HEAD / 2 - 6;
            let top = (y - 40) as f32;
            disc(c, BOARD.x + 60, y, 28, INK);
            let s = "right place";
            text(f, c, Face::Sans, 42.0, 192.0, top, 80.0, s, INK);
            ring(c, BOARD.x + 560, y, 28, 9, INK);
            let s = "wrong place";
            text(f, c, Face::Sans, 42.0, 692.0, top, 80.0, s, INK);
        }
        block(c, Rect::new(BOARD.x, BOARD.y + HEAD - 12, BOARD.w, 6), INK);
        for row in 0..ROWS[self.level] {
            let b = self.band(row);
            let y = b.centre().1;
            let number = (row + 1).to_string();
            let top = b.y as f32;
            let h = b.h as f32;
            let cx = (b.x + 60) as f32;
            text_centre(f, c, Face::SansBold, 46.0, cx, top, h, &number, INK);
            let now = row == self.guesses.len() && !self.over();
            for i in 0..places {
                let p = self.place(row, i);
                let n = match self.guesses.get(row) {
                    Some(g) => g[i],
                    None if now => self.row[i],
                    None => 0,
                };
                let r = (b.h * 2 / 5).min(46);
                if now {
                    outline(c, Rect::new(p.x + 6, p.y + 3, p.w - 12, p.h - 6), 6, INK);
                }
                if n != 0 {
                    shape(c, p.centre().0, y, r - 6, n);
                } else if !now {
                    disc(c, p.centre().0, y, 8, RULE);
                }
            }
            if let Some(g) = self.guesses.get(row) {
                marks(c, BOARD.x + 870, y, places, score(&self.secret, g));
            }
        }
        for n in 1..=SHAPES[self.level] as u8 {
            let r = self.choice(n);
            outline(c, r, 6, INK);
            let (x, y) = r.centre();
            shape(c, x, y, 50, n);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match i {
            Input::Down(x, y) => {
                self.from = Some((x, y));
                Reply::Same
            }
            Input::Tap(x, y) => {
                self.from = None;
                self.tap(x, y)
            }
            Input::Up(x, y) => match self.from.take() {
                Some(from) => self.drag(from, (x, y)),
                None => Reply::Same,
            },
            Input::Cancel => {
                self.from = None;
                Reply::Same
            }
            Input::Move(..) => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        let empty = vec![0; PLACES[self.level]];
        match n {
            0 if self.hiding => {
                if !self.can_hide() {
                    return Reply::Same;
                }
                self.secret = std::mem::replace(&mut self.row, empty);
                self.hiding = false;
            }
            0 if !self.row.contains(&0) => {
                let guess = std::mem::replace(&mut self.row, empty);
                self.guesses.push(guess);
            }
            1 if self.guesses.is_empty() && !self.friend => {
                (self.friend, self.hiding) = (true, true);
                self.row = empty;
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        if self.hiding {
            return vec![GameButton::new("Hide it").enabled(self.can_hide())];
        }
        let check = GameButton::new("Check").enabled(!self.over() && !self.row.contains(&0));
        if self.guesses.is_empty() && !self.friend {
            return vec![check, GameButton::new("A friend’s code")];
        }
        vec![check]
    }

    fn status(&self) -> String {
        if self.hiding {
            return if self.row.contains(&0) {
                "Lay a secret row. The one who guesses looks away!".into()
            } else if self.can_hide() {
                "Now tap Hide it.".into()
            } else {
                "On Easy no shape comes twice.".into()
            };
        }
        if self.found() {
            return "You cracked the code!".into();
        }
        if self.over() {
            return "Here is the code at the top.".into();
        }
        if !self.row.contains(&0) {
            return "Now tap Check.".into();
        }
        match self.guesses.last() {
            Some(g) if self.row.iter().all(|&v| v == 0) => {
                let (right, moved) = score(&self.secret, g);
                match (right, moved) {
                    (0, 0) => "None of those shapes is in the code.".into(),
                    _ => format!("Right place: {right}. Wrong place: {moved}."),
                }
            }
            None if self.row.iter().all(|&v| v == 0) => "Tap the shapes below to guess.".into(),
            _ => "Fill the row. Tap a place to clear it.".into(),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if self.found() {
            let n = self.guesses.len();
            let text = match n {
                1 => "First guess! Amazing!".to_string(),
                _ => format!("You cracked it in {n} guesses. Clever!"),
            };
            let o = Outcome::won(text);
            return Some(if self.friend { o.uncounted() } else { o });
        }
        self.over().then(|| {
            let o = Outcome::lost("That was a tricky one. The code is shown above.");
            if self.friend {
                o.uncounted()
            } else {
                o
            }
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            secret: self.secret.clone(),
            guesses: self.guesses.clone(),
            row: self.row.clone(),
            friend: self.friend,
            hiding: self.hiding,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Three shapes over their marks.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let w = r.w / 3;
    let top = Rect::new(r.x, r.y + r.h / 8, r.w, r.h * 2 / 5);
    outline(c, top, 6, INK);
    for (i, n) in [4u8, 2, 5].into_iter().enumerate() {
        shape(c, r.x + i as i32 * w + w / 2, top.centre().1, w / 3, n);
    }
    let y = r.y + r.h * 3 / 4;
    let x = |i: i32| r.x + i * w + w / 2;
    disc(c, x(0), y, w / 4, INK);
    disc(c, x(1), y, w / 4, INK);
    ring(c, x(2), y, w / 4, w / 12, INK);
}

#[cfg(test)]
mod tests {
    use super::super::End;
    use super::*;

    fn tap(g: &mut Code, r: Rect) -> Reply {
        let (x, y) = r.centre();
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    fn guess(g: &mut Code, shapes: &[u8]) {
        for &n in shapes {
            let r = g.choice(n);
            assert_eq!(tap(g, r), Reply::All);
        }
        assert!(g.buttons()[0].enabled);
        assert_eq!(g.act(0), Reply::All);
    }

    #[test]
    fn marks_count_each_shape_once() {
        assert_eq!(score(&[1, 2, 3, 4], &[1, 2, 3, 4]), (4, 0));
        assert_eq!(score(&[1, 2, 3, 4], &[4, 3, 2, 1]), (0, 4));
        assert_eq!(score(&[1, 1, 2, 3], &[1, 4, 1, 1]), (1, 1));
        assert_eq!(score(&[2, 3, 4, 5], &[1, 1, 1, 1]), (0, 0));
        assert_eq!(score(&[5, 6, 6, 1], &[6, 6, 6, 6]), (2, 0));
    }

    #[test]
    fn every_code_is_made_of_its_level() {
        let mut twice = false;
        for (level, places) in PLACES.into_iter().enumerate() {
            for seed in 0..300 {
                let g = Code::new(level, seed);
                assert_eq!(g.secret.len(), places);
                assert!(Code::load(g.save()).is_some(), "{level} {seed}");
                let mut s = g.secret.clone();
                s.sort_unstable();
                s.dedup();
                twice |= s.len() < g.secret.len();
                if level == 0 {
                    assert_eq!(s.len(), 3);
                }
            }
        }
        assert!(twice);
    }

    #[test]
    fn rows_are_big_enough_and_above_the_shapes() {
        for level in 0..3 {
            let g = Code::new(level, 1);
            assert!(g.row_height() >= 90);
            assert!(g.band(ROWS[level] - 1).bottom() <= g.choice(1).y);
            assert!(g.choice(1).x >= BOARD.x);
            assert!(g.choice(SHAPES[level] as u8).right() <= BOARD.right());
        }
    }

    #[test]
    fn games_are_won_and_lost_by_playing() {
        for level in 0..3 {
            let mut g = Code::new(level, 4);
            let secret = g.secret.clone();
            guess(&mut g, &secret);
            let o = g.outcome().unwrap();
            assert_eq!(o.end, End::Won);
            let r = g.choice(1);
            assert_eq!(tap(&mut g, r), Reply::Same);
            assert_eq!(g.act(0), Reply::Same);

            let mut g = Code::new(level, 4);
            let mut wrong = secret.clone();
            wrong[0] = wrong[0] % SHAPES[level] as u8 + 1;
            for _ in 0..ROWS[level] {
                assert!(g.outcome().is_none());
                guess(&mut g, &wrong);
                assert!(Code::load(g.save()).is_some());
            }
            assert_eq!(g.outcome().unwrap().end, End::Lost);
            assert!(g.status().contains("code"));
        }
    }

    #[test]
    fn a_place_is_cleared_by_a_tap_and_filled_by_a_drag() {
        let mut g = Code::new(2, 1);
        let at = g.clone();
        tap(&mut g, at.choice(3));
        tap(&mut g, at.choice(4));
        assert_eq!(tap(&mut g, at.place(0, 0)), Reply::All);
        assert_eq!(g.row, [0, 4, 0, 0]);
        assert_eq!(tap(&mut g, at.place(0, 0)), Reply::Same);
        assert!(!g.buttons()[0].enabled);
        assert_eq!(g.act(0), Reply::Same);
        // Dragged to the place a tap would fill.
        let mut d = g.clone();
        tap(&mut g, at.choice(5));
        let (a, b) = (d.choice(5).centre(), d.place(0, 0).centre());
        d.input(Input::Down(a.0, a.1));
        d.input(Input::Move(b.0, b.1));
        assert_eq!(d.input(Input::Up(b.0, b.1)), Reply::All);
        assert_eq!(d.save(), g.save());
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Code::new(0, 1).save();
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("secret", serde_json::json!([1, 1, 2])),
            ("secret", serde_json::json!([1, 2, 9])),
            ("guesses", serde_json::json!([[1]])),
            ("guesses", serde_json::json!(vec![[1, 2, 3]; 9])),
            ("row", serde_json::json!([9, 0, 0])),
            ("row", serde_json::json!([])),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Code::load(v).is_none(), "{key}");
        }
        assert!(Code::load(Value::Null).is_none());
    }

    #[test]
    fn a_friend_hides_a_code() {
        let mut g = Code::new(0, 1);
        g.act(1);
        assert!(g.hiding && !g.buttons()[0].enabled);
        g.row = vec![2, 2, 1];
        assert_eq!(g.act(0), Reply::Same, "no shape twice on Easy");
        g.row = vec![2, 3, 1];
        assert!(Code::load(g.save()).is_some());
        assert_eq!(g.act(0), Reply::All);
        assert_eq!(
            (g.secret.as_slice(), g.hiding),
            ([2, 3, 1].as_slice(), false)
        );
        assert_eq!(g.row, [0, 0, 0]);
        g.row = vec![2, 3, 1];
        g.act(0);
        assert!(!g.outcome().unwrap().counted);
    }
}

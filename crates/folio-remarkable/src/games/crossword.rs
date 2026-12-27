//! Little crosswords: words from Word rocket and their clues, laid across
//! each other. Every new game lays a new one.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, line, Grid};
use super::party::{Letters, RUB};
use super::rng::Rng;
use super::word_guess::WORDS;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, Path};
use crate::kit::shapes::outline;
use crate::kit::text::{fit_size, text, text_centre};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "crossword",
    name: "Crossword",
    rule: "Read the clue and write the word.",
    how_to: "Tap a square to choose its word, and tap it again for the word that crosses it. \
             The clue stands below: write the word with the letters. \
             The arrows go to the next clue. \
             Check strikes out letters that are wrong.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Cross::new(level, seed)),
    load: |v| Cross::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The biggest grid.
const COLS: usize = 12;
const ROWS: usize = 9;
/// Words in a crossword, and the longest one.
const COUNT: [(usize, usize); 3] = [(5, 6), (7, 8), (8, 9)];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Placed {
    word: String,
    x: usize,
    y: usize,
    across: bool,
}

impl Placed {
    /// The squares of the word.
    fn cells(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.word.len()).map(|k| match self.across {
            true => (self.x + k, self.y),
            false => (self.x, self.y + k),
        })
    }
}

type Sheet = [[u8; COLS]; ROWS];

/// How many letters `p` would share with the words there; `None` when it
/// does not go there. Words never touch side by side or end to end.
fn crossings(s: &Sheet, p: &Placed) -> Option<usize> {
    let w = p.word.as_bytes();
    let (dx, dy) = if p.across { (1, 0) } else { (0, 1) };
    if p.x + dx * (w.len() - 1) >= COLS || p.y + dy * (w.len() - 1) >= ROWS {
        return None;
    }
    let at = |x: Option<usize>, y: Option<usize>| match (x, y) {
        (Some(x), Some(y)) if x < COLS && y < ROWS => s[y][x],
        _ => 0,
    };
    let before = at(p.x.checked_sub(dx), p.y.checked_sub(dy));
    let after = at(Some(p.x + dx * w.len()), Some(p.y + dy * w.len()));
    if (before != 0 && (dx, dy) != (0, 0)) || after != 0 {
        return None;
    }
    let mut n = 0;
    for (k, (x, y)) in p.cells().enumerate() {
        match s[y][x] {
            0 => {
                // The squares beside a new letter are empty.
                let a = at(x.checked_sub(dy), y.checked_sub(dx));
                let b = at(Some(x + dy), Some(y + dx));
                if a != 0 || b != 0 {
                    return None;
                }
            }
            l if l == w[k] => n += 1,
            _ => return None,
        }
    }
    (n < w.len()).then_some(n)
}

fn write(s: &mut Sheet, p: &Placed) {
    for ((x, y), l) in p.cells().zip(p.word.bytes()) {
        s[y][x] = l;
    }
}

/// Lays words across each other.
fn lay(level: usize, rng: &mut Rng) -> Vec<Placed> {
    let (count, longest) = COUNT[level];
    let mut best: Vec<Placed> = Vec::new();
    for _ in 0..80 {
        let mut words: Vec<&str> = WORDS[level]
            .iter()
            .map(|w| w.0)
            .filter(|w| w.len() <= longest)
            .collect();
        rng.shuffle(&mut words);
        words.truncate(count * 5);
        // A long word to start with gives many places to cross.
        if let Some(i) = (0..words.len()).max_by_key(|&i| words[i].len()) {
            words.swap(0, i);
        }
        let mut s: Sheet = [[0; COLS]; ROWS];
        let first = Placed {
            word: words[0].into(),
            x: (COLS - words[0].len()) / 2,
            y: ROWS / 2,
            across: true,
        };
        write(&mut s, &first);
        let mut placed = vec![first];
        for w in &words[1..] {
            if placed.len() == count {
                break;
            }
            let mut fits: Vec<(usize, Placed)> = Vec::new();
            for i in 0..COLS * ROWS * 2 {
                let p = Placed {
                    word: (*w).into(),
                    x: i / 2 % COLS,
                    y: i / 2 / COLS,
                    across: i % 2 == 0,
                };
                if let Some(n) = crossings(&s, &p).filter(|n| *n > 0) {
                    fits.push((n, p));
                }
            }
            let most = fits.iter().map(|f| f.0).max().unwrap_or(0);
            fits.retain(|f| f.0 == most);
            if fits.is_empty() {
                continue;
            }
            let p = fits.swap_remove(rng.below(fits.len())).1;
            write(&mut s, &p);
            placed.push(p);
        }
        if placed.len() > best.len() {
            best = placed;
        }
        if best.len() == count {
            break;
        }
    }
    // Moved to the corner, and in the order of the numbers.
    let left = best.iter().map(|p| p.x).min().unwrap_or(0);
    let top = best.iter().map(|p| p.y).min().unwrap_or(0);
    for p in &mut best {
        p.x -= left;
        p.y -= top;
    }
    best.sort_by_key(|p| (p.y, p.x, !p.across));
    best
}

#[derive(Serialize, Deserialize)]
struct Saved {
    words: Vec<Placed>,
    /// The letters written, row by row, a dot for none.
    typed: String,
    word: usize,
    cell: usize,
    checked: bool,
    helped: usize,
    level: usize,
}

pub struct Cross {
    words: Vec<Placed>,
    right: Sheet,
    typed: Sheet,
    /// The word chosen and the place in it.
    word: usize,
    cell: usize,
    /// Wrong letters are struck out.
    checked: bool,
    helped: usize,
    level: usize,
}

const CLUE: Rect = Rect::new(BOARD.x + 130, BOARD.y + 836, BOARD.w - 260, 140);
const BACK: Rect = Rect::new(BOARD.x, BOARD.y + 846, 110, 120);
const ON: Rect = Rect::new(BOARD.x + BOARD.w - 110, BOARD.y + 846, 110, 120);
const KEYS: Letters = Letters {
    area: Rect::new(BOARD.x, BOARD.y + 1000, BOARD.w, 364),
    erase: true,
};

impl Cross {
    pub fn new(level: usize, seed: u64) -> Cross {
        let level = level.min(2);
        Cross::with(level, lay(level, &mut Rng::new(seed)))
    }

    fn with(level: usize, words: Vec<Placed>) -> Cross {
        let mut right = [[0; COLS]; ROWS];
        for p in &words {
            write(&mut right, p);
        }
        Cross {
            words,
            right,
            typed: [[0; COLS]; ROWS],
            word: 0,
            cell: 0,
            checked: false,
            helped: 0,
            level,
        }
    }

    pub fn load(v: Value) -> Option<Cross> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let list = WORDS.get(s.level)?;
        let mut sheet: Sheet = [[0; COLS]; ROWS];
        if s.words.is_empty() || s.words.len() > COUNT[s.level].0 {
            return None;
        }
        for p in &s.words {
            let known = list.iter().any(|w| w.0 == p.word);
            let inside = p.x < COLS && p.y < ROWS && p.cells().all(|(x, y)| x < COLS && y < ROWS);
            if !known || !inside {
                return None;
            }
            for ((x, y), l) in p.cells().zip(p.word.bytes()) {
                if sheet[y][x] != 0 && sheet[y][x] != l {
                    return None;
                }
                sheet[y][x] = l;
            }
        }
        let mut g = Cross::with(s.level, s.words);
        let typed = s.typed.as_bytes();
        if typed.len() != COLS * ROWS || g.words.get(s.word)?.word.len() <= s.cell {
            return None;
        }
        for (i, &l) in typed.iter().enumerate() {
            let (x, y) = (i % COLS, i / COLS);
            match l {
                b'.' => {}
                b'A'..=b'Z' if g.right[y][x] != 0 => g.typed[y][x] = l,
                _ => return None,
            }
        }
        (g.word, g.cell) = (s.word, s.cell);
        (g.checked, g.helped) = (s.checked, s.helped);
        Some(g)
    }

    fn over(&self) -> bool {
        self.typed == self.right
    }
    fn full(&self) -> bool {
        self.typed
            .iter()
            .flatten()
            .zip(self.right.iter().flatten())
            .all(|(t, r)| (*t == 0) == (*r == 0))
    }
    fn size(&self) -> (usize, usize) {
        let cells = || self.words.iter().flat_map(Placed::cells);
        (
            cells().map(|c| c.0).max().unwrap_or(0) + 1,
            cells().map(|c| c.1).max().unwrap_or(0) + 1,
        )
    }
    fn grid(&self) -> Grid {
        let (cols, rows) = self.size();
        let cell = (BOARD.w / cols as i32).min(816 / rows as i32).min(124);
        Grid {
            x: BOARD.x + (BOARD.w - cell * cols as i32) / 2,
            y: BOARD.y + 4 + (816 - cell * rows as i32) / 2,
            cell,
            cols,
            rows,
        }
    }
    /// The number of a word: of the squares where words start.
    fn number(&self, i: usize) -> usize {
        let mut starts: Vec<(usize, usize)> = self.words.iter().map(|p| (p.y, p.x)).collect();
        starts.sort_unstable();
        starts.dedup();
        let at = (self.words[i].y, self.words[i].x);
        starts.iter().position(|s| *s == at).unwrap_or(0) + 1
    }
    fn here(&self) -> (usize, usize) {
        let p = &self.words[self.word];
        p.cells().nth(self.cell).unwrap_or((p.x, p.y))
    }

    /// To word `i`, at its first empty square.
    fn choose(&mut self, i: usize) {
        self.word = i;
        let free = self.words[i]
            .cells()
            .position(|(x, y)| self.typed[y][x] == 0);
        self.cell = free.unwrap_or(0);
    }

    fn put(&mut self, l: u8) {
        let (x, y) = self.here();
        self.typed[y][x] = l;
        self.checked = false;
        // On to the next empty square of the word, or just the next one.
        let p = &self.words[self.word];
        let next = p
            .cells()
            .enumerate()
            .skip(self.cell + 1)
            .find(|(_, (x, y))| self.typed[*y][*x] == 0)
            .map(|c| c.0);
        self.cell = next.unwrap_or((self.cell + 1).min(p.word.len() - 1));
    }
}

impl Game for Cross {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let g = self.grid();
        let over = self.over();
        let word = &self.words[self.word];
        for y in 0..g.rows {
            for x in 0..g.cols {
                if self.right[y][x] == 0 {
                    continue;
                }
                let r = g.cell(x, y);
                outline(c, Rect::new(r.x - 1, r.y - 1, r.w + 3, r.h + 3), 4, INK);
                let on = !over && word.cells().any(|p| p == (x, y));
                let here = on && self.here() == (x, y);
                if here {
                    block(c, r, INK);
                } else if on {
                    outline(c, r, 10, INK);
                }
                let ink = if here { PAPER } else { INK };
                let first = self.words.iter().position(|p| (p.x, p.y) == (x, y));
                if let Some(i) = first {
                    let n = self.number(i).to_string();
                    let (nx, ny) = ((r.x + 13) as f32, (r.y + 9) as f32);
                    text(f, c, Face::SansBold, 25.0, nx, ny, 28.0, &n, ink);
                }
                let l = self.typed[y][x];
                if l != 0 {
                    let s = char::from(l).to_string();
                    // Beside the number, if there is one.
                    let d = if first.is_some() { 6 } else { 0 };
                    let low = Rect::new(r.x + d, r.y + d, r.w, r.h);
                    centred(f, c, low, Face::SansBold, g.cell as f32 * 0.6, &s, ink);
                    if self.checked && l != self.right[y][x] {
                        let d = 16;
                        let (a, b) = ((r.x + d, r.bottom() - d), (r.right() - d, r.y + d));
                        line(c, a, b, 9, ink);
                    }
                }
            }
        }
        if over {
            return;
        }
        let way = if word.across { "across" } else { "down" };
        let list = WORDS[self.level];
        let clue = list.iter().find(|w| w.0 == word.word).map_or("", |w| w.1);
        let s = format!("{} {way}: {clue}", self.number(self.word));
        let sizes = [48.0, 44.0, 40.0, 36.0];
        let (px, lines) = fit_size(f, Face::SerifBold, &sizes, &s, CLUE.w as f32 - 20.0, 2);
        let lh = px * 1.3;
        let y = CLUE.centre().1 as f32 - lh * lines.len() as f32 / 2.0;
        for (k, l) in lines.iter().enumerate() {
            let y = y + k as f32 * lh;
            text_centre(f, c, Face::SerifBold, px, 702.0, y, lh, l, INK);
        }
        for (r, s) in [(BACK, -1.0), (ON, 1.0)] {
            outline(c, r, 5, INK);
            let (x, y) = r.centre();
            let (x, y) = (x as f32, y as f32);
            let p = [
                (x - 20.0 * s, y - 32.0),
                (x + 24.0 * s, y),
                (x - 20.0 * s, y + 32.0),
            ];
            fill(c, &Path::poly(&p, true), INK);
        }
        KEYS.draw(f, c, "");
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        let n = self.words.len();
        if BACK.contains(x, y) {
            self.choose((self.word + n - 1) % n);
            return Reply::All;
        }
        if ON.contains(x, y) {
            self.choose((self.word + 1) % n);
            return Reply::All;
        }
        if let Some(l) = KEYS.hit(x, y) {
            if l != RUB {
                let old = self.typed;
                let was = (self.cell, self.checked);
                self.put(l as u8);
                let same = old == self.typed && was == (self.cell, self.checked);
                return if same { Reply::Same } else { Reply::All };
            }
            let (cx, cy) = self.here();
            if self.typed[cy][cx] != 0 {
                self.typed[cy][cx] = 0;
            } else if self.cell > 0 {
                self.cell -= 1;
                let (cx, cy) = self.here();
                self.typed[cy][cx] = 0;
            } else {
                return Reply::Same;
            }
            self.checked = false;
            return Reply::All;
        }
        let Some(at) = self.grid().hit(x, y) else {
            return Reply::Same;
        };
        let hits: Vec<usize> = (0..n)
            .filter(|&i| self.words[i].cells().any(|c| c == at))
            .collect();
        // A square of the chosen word: the place moves; the same place
        // again: the word that crosses it.
        let keep = hits.contains(&self.word) && self.here() != at;
        let to = if keep {
            self.word
        } else {
            match hits.iter().find(|i| **i != self.word).or(hits.first()) {
                Some(&i) => i,
                None => return Reply::Same,
            }
        };
        let cell = self.words[to].cells().position(|c| c == at).unwrap_or(0);
        if (to, cell) == (self.word, self.cell) {
            return Reply::Same;
        }
        (self.word, self.cell) = (to, cell);
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match n {
            0 => {
                if self.checked {
                    return Reply::Same;
                }
                self.checked = true;
            }
            1 => {
                let (x, y) = self.here();
                let l = self.right[y][x];
                if self.typed[y][x] == l {
                    // This one is right: the next one that is not.
                    let p = &self.words[self.word];
                    let wrong = |(x, y): (usize, usize)| self.typed[y][x] != self.right[y][x];
                    let next = p.cells().position(wrong);
                    let Some(k) = next else {
                        let other = (0..self.words.len())
                            .find(|&i| self.words[i].cells().any(wrong))
                            .unwrap_or(0);
                        self.choose(other);
                        return Reply::All;
                    };
                    self.cell = k;
                }
                let (x, y) = self.here();
                self.helped += 1;
                self.put(self.right[y][x]);
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let any = self.typed.iter().flatten().any(|l| *l != 0);
        vec![
            GameButton::new("Check").enabled(any && !self.checked && !self.over()),
            GameButton::new("Show a letter").enabled(!self.over()),
        ]
    }

    fn status(&self) -> String {
        let done = self
            .words
            .iter()
            .filter(|p| p.cells().all(|(x, y)| self.typed[y][x] != 0))
            .count();
        let wrong = self
            .typed
            .iter()
            .flatten()
            .zip(self.right.iter().flatten())
            .any(|(t, r)| *t != 0 && t != r);
        match (self.checked, wrong) {
            _ if self.over() => "Every word is right!".into(),
            (true, false) => "All right so far!".into(),
            (true, true) => "The letters struck out are not right.".into(),
            _ if self.full() => "Something is not right yet. Tap Check.".into(),
            _ => format!("{done} of {} words written", self.words.len()),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over().then(|| {
            Outcome::won(match self.helped {
                0 => "Every word is right, all by yourself!".to_string(),
                1 => "Every word is right, with one letter shown.".into(),
                n => format!("Every word is right, with {n} letters shown."),
            })
        })
    }

    fn save(&self) -> Value {
        let typed = self
            .typed
            .iter()
            .flatten()
            .map(|l| if *l == 0 { '.' } else { char::from(*l) })
            .collect();
        let s = Saved {
            words: self.words.clone(),
            typed,
            word: self.word,
            cell: self.cell,
            checked: self.checked,
            helped: self.helped,
            level: self.level,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let d = r.w * 24 / 100;
    let (x0, y0) = (r.x + r.w * 2 / 100, r.y + r.w * 2 / 100);
    for (l, x, y) in [
        ('B', 1, 0),
        ('C', 0, 1),
        ('A', 1, 1),
        ('T', 2, 1),
        ('L', 1, 2),
        ('L', 1, 3),
        ('E', 2, 3),
        ('G', 3, 3),
    ] {
        let q = Rect::new(x0 + x * d, y0 + y * d, d + 4, d + 4);
        outline(c, q, 4, INK);
        centred(
            f,
            c,
            q,
            Face::SansBold,
            d as f32 * 0.72,
            &l.to_string(),
            INK,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(g: &mut Cross, l: char) -> Reply {
        let (_, r) = KEYS.keys().find(|k| k.0 == l).unwrap();
        let (x, y) = r.centre();
        g.input(Input::Tap(x, y))
    }

    #[test]
    fn words_are_laid_well_and_big_enough_to_tap() {
        for level in [0, 1, 2] {
            for seed in 0..60 {
                let g = Cross::new(level, seed);
                // Long words may leave no room for the last one.
                assert!(g.words.len() + 1 >= COUNT[level].0, "{level} {seed}");
                assert!(g.grid().cell >= 90, "{level} {seed}");
                // Every run of two or more letters is one of the words.
                let mut runs = 0;
                for (rows, cols, turn) in [(ROWS, COLS, false), (COLS, ROWS, true)] {
                    for a in 0..rows {
                        let row: String = (0..cols)
                            .map(|b| if turn { g.right[b][a] } else { g.right[a][b] })
                            .map(|l| if l == 0 { ' ' } else { char::from(l) })
                            .collect();
                        for w in row.split_whitespace().filter(|w| w.len() > 1) {
                            assert!(g.words.iter().any(|p| p.word == w), "{w}");
                            runs += 1;
                        }
                    }
                }
                assert_eq!(runs, g.words.len());
            }
        }
    }

    #[test]
    fn writing_every_word_wins() {
        for level in [0, 1, 2] {
            let mut g = Cross::new(level, 11);
            for i in 0..g.words.len() {
                if g.outcome().is_some() {
                    break;
                }
                g.choose(i);
                loop {
                    let (x, y) = g.here();
                    if g.typed[y][x] != 0 {
                        break;
                    }
                    let l = char::from(g.right[y][x]);
                    assert_eq!(key(&mut g, l), Reply::All);
                    assert!(Cross::load(g.save()).is_some());
                    if g.outcome().is_some() {
                        break;
                    }
                }
            }
            assert!(g.outcome().unwrap().text.contains("yourself"));
        }
    }

    #[test]
    fn a_wrong_letter_is_struck_out_and_letters_can_be_shown() {
        let mut g = Cross::new(0, 2);
        let wrong = if g.right[g.here().1][g.here().0] == b'Q' {
            'X'
        } else {
            'Q'
        };
        key(&mut g, wrong);
        assert_eq!(g.act(0), Reply::All);
        assert!(g.status().contains("struck out"));
        assert_eq!(g.act(0), Reply::Same);
        key(&mut g, RUB);
        assert!(!g.checked);
        let mut n = 0;
        while g.outcome().is_none() {
            g.act(1);
            n += 1;
            assert!(n < 100);
        }
        assert!(g.helped > 0);
    }

    #[test]
    fn a_tap_chooses_the_word_and_the_one_across_it() {
        let mut g = Cross::new(1, 4);
        // A square where two words cross.
        let (at, a, b) = (0..g.words.len())
            .flat_map(|a| (0..g.words.len()).map(move |b| (a, b)))
            .filter(|(a, b)| a < b)
            .find_map(|(a, b)| {
                let hit = g.words[a]
                    .cells()
                    .find(|c| g.words[b].cells().any(|d| d == *c));
                hit.map(|c| (c, a, b))
            })
            .unwrap();
        let (x, y) = g.grid().cell(at.0, at.1).centre();
        g.choose(a);
        if g.here() != at {
            g.input(Input::Tap(x, y));
        }
        assert_eq!((g.word, g.here()), (a, at));
        g.input(Input::Tap(x, y));
        assert_eq!((g.word, g.here()), (b, at));
        g.input(Input::Tap(x, y));
        assert_eq!((g.word, g.here()), (a, at));
    }
}

//! Word search: hidden words about one theme. Easy 8x8 has five words across
//! and down, Medium 10x10 seven, slanted too, Hard 12x12 nine, backwards too.
//! A word is found by dragging along it, or by tapping its first and last
//! letter.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, line, Grid};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::{Rect, INK, MARK};

pub const ENTRY: Entry = Entry {
    id: "word_search",
    name: "Word search",
    rule: "Find the hidden words.",
    how_to: "The words under the letters are hiding in them. \
             Drag your finger or pen along a word. \
             Or tap its first letter and then its last letter. \
             On harder levels words go slanted, and even backwards.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(WordSearch::new(level, seed)),
    load: |v| WordSearch::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const SIZE: [usize; 3] = [8, 10, 12];
const COUNT: [usize; 3] = [5, 7, 9];

/// Across and down; then the two slants; then all four backwards.
const DIRS: [(i32, i32); 8] = [
    (1, 0),
    (0, 1),
    (1, 1),
    (1, -1),
    (-1, 0),
    (0, -1),
    (-1, -1),
    (-1, 1),
];
const DIR_COUNT: [usize; 3] = [2, 4, 8];

const THEMES: [(&str, &str); 12] = [
    (
        "Animals",
        "TIGER LION ZEBRA MONKEY RABBIT DONKEY HORSE CAMEL PANDA GIRAFFE ELEPHANT \
         DOLPHIN SQUIRREL KANGAROO DEER WOLF BEAR GOAT SHEEP LEOPARD",
    ),
    (
        "Space",
        "PLANET COMET ROCKET MOON STAR ORBIT GALAXY SATURN JUPITER VENUS MARS \
         NEPTUNE MERCURY METEOR ASTEROID EARTH SUN NEBULA ECLIPSE CRATER",
    ),
    (
        "Food",
        "RICE BREAD MANGO BANANA APPLE CHEESE BUTTER HONEY CARROT POTATO TOMATO \
         ONION PANEER YOGHURT BISCUIT NOODLES SUGAR LEMON GUAVA PAPAYA",
    ),
    (
        "Sport",
        "CRICKET FOOTBALL HOCKEY TENNIS CHESS KABADDI RUNNING SWIMMING CYCLING \
         BOXING SKATING CARROM ROWING GOLF RUGBY JUDO ARCHERY NETBALL",
    ),
    (
        "School",
        "PENCIL ERASER RULER TEACHER LESSON LIBRARY DESK CHALK BOARD PAPER CRAYON \
         MATHS SCIENCE ENGLISH BOOK HOMEWORK STUDENT MARKER PAINT BELL",
    ),
    (
        "Nature",
        "RIVER FOREST MOUNTAIN VALLEY FLOWER LEAF TREE CLOUD RAIN DESERT ISLAND \
         LAKE MEADOW STONE SEED BRANCH ROOT JUNGLE HILL POND",
    ),
    (
        "India",
        "DELHI MUMBAI KERALA PUNJAB GANGA PEACE RUPEE MONSOON TEMPLE DIWALI HOLI \
         SAREE BANYAN LOTUS CHENNAI KOLKATA GUJARAT VILLAGE YAMUNA FLAG",
    ),
    (
        "The sea",
        "WHALE SHARK CORAL CRAB OCTOPUS TURTLE WAVE TIDE BEACH SAILOR SHIP BOAT \
         ANCHOR PEARL SQUID LOBSTER SEAL ISLAND HARBOUR SAND",
    ),
    (
        "Birds",
        "PARROT PIGEON SPARROW EAGLE OWL CROW SWAN DUCK PENGUIN OSTRICH FLAMINGO \
         MYNA KOEL HERON CRANE KITE ROBIN GOOSE HAWK PELICAN",
    ),
    (
        "Music",
        "SITAR TABLA DRUM FLUTE PIANO VIOLIN GUITAR SONG TUNE RHYTHM DANCE SINGER \
         TRUMPET HARP BANJO CONCERT CHOIR MELODY VEENA ORGAN",
    ),
    (
        "The body",
        "HEART BRAIN LUNGS ELBOW KNEE ANKLE WRIST SHOULDER FINGER THUMB NOSE MOUTH \
         TONGUE TEETH STOMACH MUSCLE BONE SKIN CHIN NECK",
    ),
    (
        "Weather",
        "SUNNY RAINY CLOUDY WINDY STORM THUNDER RAINBOW SNOW FROST BREEZE MIST \
         HAIL MONSOON SUMMER WINTER SPRING AUTUMN DRIZZLE SHOWER PUDDLE",
    ),
];

/// Never to be read in the letters, in any direction.
const RUDE: [&str; 30] = [
    "ASS", "SEX", "FUK", "FUC", "SHIT", "DICK", "COCK", "CUNT", "TIT", "PISS", "POO", "BUM",
    "FART", "CRAP", "DAMN", "HELL", "SLUT", "WANK", "TWAT", "ARSE", "NUDE", "KILL", "FAG", "NAZI",
    "RAPE", "PORN", "BOOB", "CHUT", "LUND", "GAND",
];

/// Filler letters: the common ones come more often.
const FILL: &[u8] = b"AAAAABBCCDDDEEEEEEFFGGGHHHIIIIJKKLLLLMMMNNNNOOOOPPQRRRRSSSSTTTTUUUVWWXYYZ";

fn words_of(theme: usize) -> Vec<&'static str> {
    THEMES[theme].1.split_whitespace().collect()
}

/// A hidden word: its first and last cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Word {
    word: String,
    from: usize,
    to: usize,
    found: bool,
}

/// The cells from `a` to `b`, if they stand in one straight line.
fn path(size: usize, a: usize, b: usize) -> Option<Vec<usize>> {
    let n = size as i32;
    let (ax, ay, bx, by) = (a as i32 % n, a as i32 / n, b as i32 % n, b as i32 / n);
    let (dx, dy) = (bx - ax, by - ay);
    if dx != 0 && dy != 0 && dx.abs() != dy.abs() {
        return None;
    }
    let len = dx.abs().max(dy.abs());
    let cells = (0..=len).map(|k| ((ay + k * dy.signum()) * n + ax + k * dx.signum()) as usize);
    Some(cells.collect())
}

/// Every place `word` can be read, in all eight directions.
fn places(letters: &[u8], size: usize, word: &[u8]) -> Vec<Vec<usize>> {
    let n = size as i32;
    let mut out = Vec::new();
    let len = word.len() as i32;
    for y in 0..n {
        for x in 0..n {
            if letters[(y * n + x) as usize] != word[0] {
                continue;
            }
            for (dx, dy) in DIRS {
                let (ex, ey) = (x + dx * (len - 1), y + dy * (len - 1));
                if !(0..n).contains(&ex) || !(0..n).contains(&ey) {
                    continue;
                }
                let at = |k: i32| ((y + k * dy) * n + x + k * dx) as usize;
                if (0..len).all(|k| letters[at(k)] == word[k as usize]) {
                    out.push((0..len).map(at).collect());
                }
            }
        }
    }
    out
}

/// Puts `word` somewhere it fits, in one of the directions given.
fn place(
    grid: &mut [u8],
    size: usize,
    word: &[u8],
    dirs: &[(i32, i32)],
    rng: &mut Rng,
) -> Option<(usize, usize)> {
    let n = size as i32;
    let len = word.len() as i32;
    for _ in 0..300 {
        let (dx, dy) = dirs[rng.below(dirs.len())];
        let (x, y) = (rng.below(size) as i32, rng.below(size) as i32);
        let (ex, ey) = (x + dx * (len - 1), y + dy * (len - 1));
        if !(0..n).contains(&ex) || !(0..n).contains(&ey) {
            continue;
        }
        let at = |k: i32| ((y + k * dy) * n + x + k * dx) as usize;
        if (0..len).all(|k| grid[at(k)] == 0 || grid[at(k)] == word[k as usize]) {
            for k in 0..len {
                grid[at(k)] = word[k as usize];
            }
            return Some((at(0), at(len - 1)));
        }
    }
    None
}

/// Fills the empty cells so that no word comes twice and nothing rude can
/// be read. False when that could not be done.
fn fill_up(grid: &mut [u8], size: usize, words: &[&str], rng: &mut Rng) -> bool {
    let free: Vec<usize> = (0..grid.len()).filter(|&i| grid[i] == 0).collect();
    for &i in &free {
        grid[i] = FILL[rng.below(FILL.len())];
    }
    for _ in 0..300 {
        let bad = RUDE
            .iter()
            .flat_map(|w| places(grid, size, w.as_bytes()))
            .next()
            .or_else(|| {
                words.iter().find_map(|w| {
                    let p = places(grid, size, w.as_bytes());
                    // Either of the two may hold a filler letter.
                    (p.len() > 1).then(|| p.concat())
                })
            });
        let Some(cells) = bad else {
            return true;
        };
        let can: Vec<usize> = cells.into_iter().filter(|i| free.contains(i)).collect();
        if can.is_empty() {
            return false;
        }
        grid[can[rng.below(can.len())]] = FILL[rng.below(FILL.len())];
    }
    false
}

/// The words of a game: of the theme, short enough, none inside another.
fn pick(theme: usize, level: usize, rng: &mut Rng) -> Vec<&'static str> {
    let mut all = words_of(theme);
    rng.shuffle(&mut all);
    let mut out: Vec<&str> = Vec::new();
    for w in all {
        let back: String = w.chars().rev().collect();
        let inside = out
            .iter()
            .any(|o| o.contains(w) || w.contains(o) || o.contains(&back));
        if w.len() <= SIZE[level] && !inside && out.len() < COUNT[level] {
            out.push(w);
        }
    }
    out
}

/// The letters and where the words are.
fn make(theme: usize, level: usize, rng: &mut Rng) -> (Vec<u8>, Vec<Word>) {
    let size = SIZE[level];
    let dirs = &DIRS[..DIR_COUNT[level]];
    for _ in 0..40 {
        let chosen = pick(theme, level, rng);
        let mut order = chosen.clone();
        order.sort_by_key(|w| std::cmp::Reverse(w.len()));
        let mut grid = vec![0u8; size * size];
        let mut words = Vec::new();
        for w in order {
            // The first words take the new directions of the level, so that
            // there are always some.
            let these = match (level, words.len()) {
                (1, 0 | 1) => &DIRS[2..4],
                (2, 0 | 1) => &DIRS[4..8],
                (2, 2) => &DIRS[2..4],
                _ => dirs,
            };
            let Some((from, to)) = place(&mut grid, size, w.as_bytes(), these, rng) else {
                break;
            };
            words.push(Word {
                word: w.into(),
                from,
                to,
                found: false,
            });
        }
        if words.len() == COUNT[level] && fill_up(&mut grid, size, &chosen, rng) {
            words.sort_by(|a, b| a.word.cmp(&b.word));
            return (grid, words);
        }
    }
    plain(theme, level)
}

/// Should that ever fail: one word to a row, between letters that spell
/// nothing.
fn plain(theme: usize, level: usize) -> (Vec<u8>, Vec<Word>) {
    let size = SIZE[level];
    let mut grid: Vec<u8> = (0..size * size)
        .map(|i| b"QZXJ"[(i % size + 2 * (i / size)) % 4])
        .collect();
    let mut words = Vec::new();
    for (row, w) in pick(theme, level, &mut Rng::new(0)).iter().enumerate() {
        let from = row * size;
        grid[from..from + w.len()].copy_from_slice(w.as_bytes());
        words.push(Word {
            word: (*w).into(),
            from,
            to: from + w.len() - 1,
            found: false,
        });
    }
    (grid, words)
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    theme: usize,
    letters: String,
    words: Vec<Word>,
    /// The rings of the words found, as they were drawn.
    rings: Vec<(usize, usize)>,
    first: Option<usize>,
    drag: Option<(usize, usize)>,
}

#[derive(Debug, Clone)]
pub struct WordSearch {
    level: usize,
    theme: usize,
    letters: Vec<u8>,
    words: Vec<Word>,
    rings: Vec<(usize, usize)>,
    /// The first letter tapped.
    first: Option<usize>,
    /// Where the finger came down and where its line ends now.
    drag: Option<(usize, usize)>,
    /// The last line was no word.
    missed: bool,
}

impl WordSearch {
    pub fn new(level: usize, seed: u64) -> WordSearch {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        let theme = rng.below(THEMES.len());
        let (letters, words) = make(theme, level, &mut rng);
        WordSearch {
            level,
            theme,
            letters,
            words,
            rings: Vec::new(),
            first: None,
            drag: None,
            missed: false,
        }
    }

    pub fn load(v: Value) -> Option<WordSearch> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let size = *SIZE.get(s.level)?;
        let n = size * size;
        let letters = s.letters.into_bytes();
        let ok = s.theme < THEMES.len()
            && letters.len() == n
            && letters.iter().all(u8::is_ascii_uppercase)
            && s.words.len() == COUNT[s.level]
            && s.words.iter().all(|w| {
                w.from < n
                    && w.to < n
                    && path(size, w.from, w.to)
                        .is_some_and(|p| p.iter().map(|&i| letters[i]).eq(w.word.bytes()))
            })
            && s.rings.len() == s.words.iter().filter(|w| w.found).count()
            && s.rings
                .iter()
                .all(|&(a, b)| a < n && b < n && path(size, a, b).is_some())
            && s.first.is_none_or(|i| i < n)
            && s.drag
                .is_none_or(|(a, b)| a < n && b < n && path(size, a, b).is_some());
        ok.then_some(WordSearch {
            level: s.level,
            theme: s.theme,
            letters,
            words: s.words,
            rings: s.rings,
            first: s.first,
            drag: s.drag,
            missed: false,
        })
    }

    fn size(&self) -> usize {
        SIZE[self.level]
    }

    fn grid(&self) -> Grid {
        let area = Rect::new(BOARD.x, BOARD.y + 80, BOARD.w, 1092);
        Grid::fit(area, self.size(), self.size())
    }

    fn centre(&self, i: usize) -> (i32, i32) {
        let n = self.size();
        self.grid().cell(i % n, i / n).centre()
    }

    fn cell_at(&self, x: i32, y: i32) -> Option<usize> {
        let (col, row) = self.grid().hit(x, y)?;
        Some(row * self.size() + col)
    }

    /// The end of the line from `from` towards a point: the nearest of the
    /// eight directions, as long as the finger is far, inside the grid.
    fn snap(&self, from: usize, x: i32, y: i32) -> usize {
        let n = self.size() as i32;
        let cell = self.grid().cell as f32;
        let (cx, cy) = self.centre(from);
        let (dx, dy) = ((x - cx) as f32, (y - cy) as f32);
        // tan of 22.5 degrees: half way between two directions.
        let (sx, sy) = if dy.abs() < dx.abs() * 0.414 {
            (dx.signum() as i32, 0)
        } else if dx.abs() < dy.abs() * 0.414 {
            (0, dy.signum() as i32)
        } else {
            (dx.signum() as i32, dy.signum() as i32)
        };
        let far = match (sx, sy) {
            (_, 0) => dx.abs(),
            (0, _) => dy.abs(),
            _ => (dx.abs() + dy.abs()) / 2.0,
        };
        let (col, row) = (from as i32 % n, from as i32 / n);
        let room = |at: i32, s: i32| match s {
            1 => n - 1 - at,
            -1 => at,
            _ => n,
        };
        let len = ((far / cell).round() as i32)
            .min(room(col, sx))
            .min(room(row, sy));
        ((row + sy * len) * n + col + sx * len) as usize
    }

    fn over(&self) -> bool {
        self.words.iter().all(|w| w.found)
    }

    /// A line from `a` to `b`: is it one of the words, either way round?
    fn try_line(&mut self, a: usize, b: usize) {
        let Some(p) = path(self.size(), a, b) else {
            return;
        };
        let read: Vec<u8> = p.iter().map(|&i| self.letters[i]).collect();
        let back: Vec<u8> = read.iter().rev().copied().collect();
        let hit = self.words.iter_mut().find(|w| {
            !w.found && (w.word.as_bytes() == read.as_slice() || w.word.as_bytes() == back)
        });
        self.missed = hit.is_none();
        if let Some(w) = hit {
            w.found = true;
            self.rings.push((a, b));
        }
    }

    fn tap(&mut self, i: usize) -> Reply {
        match self.first.take() {
            None => {
                self.first = Some(i);
                self.missed = false;
            }
            // Tapped again, perhaps after a hint: it stays the first.
            Some(f) if f == i => self.first = Some(i),
            Some(f) if path(self.size(), f, i).is_some() => self.try_line(f, i),
            // Not in a line: a new first letter.
            Some(_) => self.first = Some(i),
        }
        Reply::All
    }

    /// Around the line from `a` to `b`.
    fn span(&self, a: usize, b: usize) -> Rect {
        let n = self.size();
        let g = self.grid();
        g.cell(a % n, a / n).union(g.cell(b % n, b / n)).grow(8)
    }

    fn capsule(&self, a: usize, b: usize, r: f32) -> Path {
        let (a, b) = (self.centre(a), self.centre(b));
        let turn = ((b.1 - a.1) as f32).atan2((b.0 - a.0) as f32);
        let mut points = Vec::with_capacity(34);
        for (end, start) in [(b, -0.5f32), (a, 0.5)] {
            for k in 0..=16 {
                let t = turn + (start + k as f32 / 16.0) * std::f32::consts::PI;
                points.push((end.0 as f32 + r * t.cos(), end.1 as f32 + r * t.sin()));
            }
        }
        Path::poly(&points, true)
    }
}

impl Game for WordSearch {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let g = self.grid();
        let head = format!("Theme: {}", THEMES[self.theme].0);
        let r = Rect::new(BOARD.x, BOARD.y, BOARD.w, 70);
        centred(f, c, r, Face::SerifBold, 52.0, &head, INK);
        let cell = g.cell as f32;
        // The line being drawn lies under the letters.
        if let Some((a, b)) = self.drag.filter(|(a, b)| a != b) {
            let p = self.capsule(a, b, cell * 0.43);
            fill(c, &p, MARK);
            stroke(c, &p, Stroke::round(3.0), INK);
        }
        for (i, &l) in self.letters.iter().enumerate() {
            let r = g.cell(i % self.size(), i / self.size());
            let s = char::from(l).to_string();
            centred(f, c, r, Face::SansBold, cell * 0.56, &s, INK);
        }
        for &(a, b) in &self.rings {
            stroke(c, &self.capsule(a, b, cell * 0.41), Stroke::round(5.0), INK);
        }
        if let Some(i) = self.first {
            let (x, y) = self.centre(i);
            let r = g.cell * 45 / 100;
            // A ring that leaves the letter alone.
            stroke(
                c,
                &Path::circle(x as f32, y as f32, r as f32),
                Stroke::dashed(9.0, 16.0, 9.0),
                INK,
            );
        }
        outline(c, g.rect().grow(4), 5, INK);
        let rows = self.words.len().div_ceil(3);
        let top = BOARD.bottom() - 180 + (3 - rows as i32) * 30;
        for (k, w) in self.words.iter().enumerate() {
            let (col, row) = ((k % 3) as i32, (k / 3) as i32);
            let r = Rect::new(BOARD.x + col * 413, top + row * 60, 413, 60);
            centred(f, c, r, Face::SansBold, 40.0, &w.word, INK);
            if w.found {
                let half =
                    crate::kit::text::measure(f, Face::SansBold, 40.0, &w.word) as i32 / 2 + 10;
                let (x, y) = r.centre();
                line(c, (x - half, y), (x + half, y), 7, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match i {
            Input::Down(x, y) => {
                // Nothing to see until the finger moves to another letter.
                self.drag = self.cell_at(x, y).map(|i| (i, i));
                Reply::Same
            }
            Input::Move(x, y) => {
                let Some((from, to)) = self.drag else {
                    return Reply::Same;
                };
                let end = self.snap(from, x, y);
                if end == to {
                    return Reply::Same;
                }
                self.drag = Some((from, end));
                let mut r = self.span(from, to).union(self.span(from, end));
                if let Some(f) = self.first.take() {
                    r = r.union(self.span(f, f));
                }
                self.missed = false;
                Reply::Dirty(r)
            }
            Input::Tap(x, y) => {
                self.drag = None;
                match self.cell_at(x, y) {
                    Some(i) => self.tap(i),
                    None => Reply::Same,
                }
            }
            Input::Up(x, y) => {
                let Some((from, _)) = self.drag.take() else {
                    return Reply::Same;
                };
                let end = self.snap(from, x, y);
                if end == from {
                    return self.tap(from);
                }
                self.first = None;
                self.try_line(from, end);
                Reply::All
            }
            Input::Cancel => match self.drag.take() {
                Some((a, b)) if a != b => Reply::Dirty(self.span(a, b)),
                _ => Reply::Same,
            },
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.over() {
            return Reply::Same;
        }
        // The first letter of the first word still hidden gets the ring.
        let hint = self.words.iter().find(|w| !w.found).map(|w| w.from);
        if hint == self.first {
            return Reply::Same;
        }
        self.first = hint;
        self.drag = None;
        self.missed = false;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Hint").enabled(!self.over())]
    }

    fn status(&self) -> String {
        let found = self.rings.len();
        let all = self.words.len();
        if self.over() {
            "You found them all!".into()
        } else if self.first.is_some() {
            "Now tap the last letter of the word.".into()
        } else if self.missed {
            "Not one of the words. Try again.".into()
        } else {
            format!("Found {found} of {all} words.")
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        self.over()
            .then(|| Outcome::won("You found all the words. Well done!"))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            theme: self.theme,
            letters: self.letters.iter().map(|&b| char::from(b)).collect(),
            words: self.words.clone(),
            rings: self.rings.clone(),
            first: self.first,
            drag: self.drag.filter(|(a, b)| a != b),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Nine letters with one row ringed.
fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let g = Grid::fit(r, 3, 3);
    for (i, s) in ["Q", "A", "R", "C", "A", "T", "M", "E", "B"]
        .iter()
        .enumerate()
    {
        let cell = g.cell(i % 3, i / 3);
        centred(f, c, cell, Face::SansBold, g.cell as f32 * 0.75, s, INK);
    }
    let (a, b) = (g.cell(0, 1).centre(), g.cell(2, 1).centre());
    let h = g.cell / 2;
    let rad = h - 4;
    for y in [a.1 - rad, a.1 + rad] {
        line(c, (a.0, y), (b.0, y), 6, INK);
    }
    for (x, sign) in [(a.0, -1.0f32), (b.0, 1.0)] {
        let points: Vec<(f32, f32)> = (0..=12)
            .map(|k| {
                let t = (k as f32 / 12.0 - 0.5) * std::f32::consts::PI;
                let r = rad as f32;
                (x as f32 + sign * r * t.cos(), a.1 as f32 + r * t.sin())
            })
            .collect();
        stroke(c, &Path::poly(&points, false), Stroke::round(6.0), INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(g: &mut WordSearch, i: usize) -> Reply {
        let (x, y) = g.centre(i);
        g.input(Input::Down(x, y));
        g.input(Input::Tap(x, y))
    }

    fn drag(g: &mut WordSearch, a: usize, b: usize) -> Reply {
        let (from, to) = (g.centre(a), g.centre(b));
        g.input(Input::Down(from.0, from.1));
        g.input(Input::Move((from.0 + to.0) / 2, (from.1 + to.1) / 2));
        g.input(Input::Move(to.0 + 9, to.1 - 9));
        g.input(Input::Up(to.0 + 9, to.1 - 9))
    }

    #[test]
    fn the_themes_are_long_clean_and_fit_the_small_grid() {
        assert!(THEMES.len() >= 10);
        for (t, (name, _)) in THEMES.iter().enumerate() {
            let words = words_of(t);
            let mut sorted = words.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert!(sorted.len() == words.len() && words.len() >= 14, "{name}");
            assert!(words.iter().filter(|w| w.len() <= 8).count() >= 12);
            for w in words {
                assert!((3..=12).contains(&w.len()), "{w}");
                assert!(w.bytes().all(|b| b.is_ascii_uppercase()), "{w}");
                let back: String = w.chars().rev().collect();
                assert_ne!(w, back, "a palindrome would be there twice");
                for r in RUDE {
                    assert!(!w.contains(r) && !back.contains(r), "{w}: {r}");
                }
            }
        }
    }

    #[test]
    fn every_grid_holds_each_word_once_and_nothing_rude() {
        for level in 0..3 {
            for seed in 0..150 {
                let g = WordSearch::new(level, seed);
                assert_eq!(g.words.len(), COUNT[level]);
                assert_eq!(g.letters.len(), SIZE[level] * SIZE[level]);
                assert_ne!((g.letters, g.words), plain(g.theme, level), "fallback");
                let g = WordSearch::new(level, seed);
                for w in &g.words {
                    let found = places(&g.letters, g.size(), w.word.as_bytes());
                    assert_eq!(found.len(), 1, "{level} {seed} {}", w.word);
                    assert_eq!(found[0], path(g.size(), w.from, w.to).unwrap());
                }
                for r in RUDE {
                    assert!(
                        places(&g.letters, g.size(), r.as_bytes()).is_empty(),
                        "{level} {seed} {r}"
                    );
                }
                let n = g.size() as i32;
                let dir = |w: &Word| {
                    let (a, b) = (w.from as i32, w.to as i32);
                    ((b % n - a % n).signum(), (b / n - a / n).signum())
                };
                let dirs: Vec<_> = g.words.iter().map(dir).collect();
                assert!(dirs.iter().all(|d| DIRS[..DIR_COUNT[level]].contains(d)));
                if level == 1 {
                    assert!(dirs.iter().any(|d| d.0 != 0 && d.1 != 0));
                }
                if level == 2 {
                    assert!(dirs.iter().any(|d| DIRS[4..].contains(d)));
                }
            }
        }
    }

    #[test]
    fn the_fallback_is_a_good_game_too() {
        for theme in 0..THEMES.len() {
            for level in 0..3 {
                let (letters, words) = plain(theme, level);
                assert_eq!(words.len(), COUNT[level]);
                for w in &words {
                    assert_eq!(places(&letters, SIZE[level], w.word.as_bytes()).len(), 1);
                }
            }
        }
    }

    #[test]
    fn dragging_and_tapping_both_find_every_word_and_win() {
        for level in 0..3 {
            let mut dragged = WordSearch::new(level, 5);
            let mut tapped = dragged.clone();
            let words = dragged.words.clone();
            for (k, w) in words.iter().enumerate() {
                assert!(dragged.outcome().is_none());
                // Every other one backwards.
                let (a, b) = if k % 2 == 0 {
                    (w.from, w.to)
                } else {
                    (w.to, w.from)
                };
                drag(&mut dragged, a, b);
                tap(&mut tapped, a);
                tap(&mut tapped, b);
                assert_eq!(dragged.save(), tapped.save());
                assert_eq!(dragged.rings.len(), k + 1);
                assert!(WordSearch::load(dragged.save()).is_some());
            }
            assert_eq!(dragged.outcome().unwrap().end, super::super::End::Won);
            assert_eq!(tap(&mut dragged, 0), Reply::Same);
        }
    }

    #[test]
    fn a_wrong_line_finds_nothing_and_the_line_snaps() {
        let mut g = WordSearch::new(0, 3);
        drag(&mut g, 0, 1);
        assert!(g.rings.is_empty() && g.missed && g.drag.is_none());
        // Far off the grid to the lower right: the line stays inside.
        assert_eq!(g.snap(0, 5000, 5000), g.letters.len() - 1);
        assert_eq!(g.snap(0, -500, -500), 0);
        let (x, y) = g.centre(0);
        assert_eq!(g.snap(0, x + 3 * 136, y + 40), 3);
        // A tap not in line with the first is a new first.
        tap(&mut g, 0);
        tap(&mut g, 10);
        assert_eq!(g.first, Some(10));
        tap(&mut g, 10);
        assert_eq!(g.first, Some(10), "tapped again, it stays");
        assert_eq!(g.act(0), Reply::All);
        assert_eq!(g.first, Some(g.words[0].from));
        assert_eq!(g.act(0), Reply::Same);
        // After a hint the first letter may be tapped as How to play says.
        let (from, to) = (g.words[0].from, g.words[0].to);
        tap(&mut g, from);
        tap(&mut g, to);
        assert!(g.words[0].found);
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = WordSearch::new(1, 2).save();
        assert!(WordSearch::load(good.clone()).is_some());
        for (key, bad) in [
            ("level", serde_json::json!(7)),
            ("level", serde_json::json!(0)),
            ("theme", serde_json::json!(99)),
            ("letters", serde_json::json!("ABC")),
            ("words", serde_json::json!([])),
            ("rings", serde_json::json!([[0, 1]])),
            ("first", serde_json::json!(100)),
            ("drag", serde_json::json!([0, 12])),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(WordSearch::load(v).is_none(), "{key}");
        }
        assert!(WordSearch::load(Value::Null).is_none());
    }
}

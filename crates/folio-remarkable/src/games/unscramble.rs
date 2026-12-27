//! Unscramble: put mixed letters in order. Easy shows a picture of the
//! word, so a child who only knows the letters can play.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::centred;
use super::lexicon::is_word;
use super::party::star;
use super::pics::{self, Look, PICS};
use super::rng::Rng;
use super::word_guess::WORDS;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::{dashed, outline};
use crate::kit::text::{fit_size, text_centre};
use crate::kit::{Rect, INK};

pub const ENTRY: Entry = Entry {
    id: "unscramble",
    name: "Unscramble",
    rule: "Put the mixed-up letters in order.",
    how_to: "The letters of a word are mixed up. \
             Tap them in the right order, and tap a letter in the word to take it back. \
             The picture or the clue tells you what it is. \
             Five words make a game.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Mixed::new(level, seed)),
    load: |v| Mixed::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const ROUNDS: usize = 5;

/// The words of a level: pictures on Easy, words with clues above.
fn all(level: usize) -> Vec<&'static str> {
    if level == 0 {
        PICS.iter()
            .map(|p| p.name)
            .filter(|n| n.len() <= 5)
            .collect()
    } else {
        WORDS[level - 1]
            .iter()
            .map(|w| w.0)
            .filter(|w| (4..=9).contains(&w.len()))
            .collect()
    }
}

fn clue(level: usize, word: &str) -> &'static str {
    let list = level.checked_sub(1).and_then(|l| WORDS.get(l));
    list.and_then(|l| l.iter().find(|w| w.0 == word))
        .map_or("", |w| w.1)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Said {
    Nothing,
    Right,
    /// Every letter is used, and this is not it.
    Wrong,
    /// A good word, but another one.
    Other(String),
}

#[derive(Serialize, Deserialize)]
struct Saved {
    words: Vec<String>,
    /// Words done, and which of them without a hint.
    stars: Vec<bool>,
    mixed: String,
    placed: Vec<u8>,
    hinted: usize,
    said: Said,
    level: usize,
    rng: u64,
}

pub struct Mixed {
    words: Vec<&'static str>,
    stars: Vec<bool>,
    /// The letters of the word as they lie below.
    mixed: Vec<char>,
    /// The letters put into the word, as places in `mixed`.
    placed: Vec<u8>,
    /// How many letters at the front a hint put there.
    hinted: usize,
    said: Said,
    level: usize,
    rng: Rng,
}

/// The square of letter `i` of `n` in the word, or in the heap below.
fn square(n: usize, i: usize, heap: bool) -> Rect {
    let n = n as i32;
    let w = (BOARD.w / n).min(176);
    let y = BOARD.y + if heap { 1080 } else { 800 };
    let x = 702 - n * w / 2 + i as i32 * w;
    Rect::new(x + 7, y, w - 14, w.max(140) - 10)
}

impl Mixed {
    pub fn new(level: usize, seed: u64) -> Mixed {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        let mut words = all(level);
        rng.shuffle(&mut words);
        words.truncate(ROUNDS);
        // The short ones first.
        words.sort_by_key(|w| w.len());
        let mut g = Mixed {
            words,
            stars: Vec::new(),
            mixed: Vec::new(),
            placed: Vec::new(),
            hinted: 0,
            said: Said::Nothing,
            level,
            rng,
        };
        g.mix();
        g
    }

    pub fn load(v: Value) -> Option<Mixed> {
        let s: Saved = serde_json::from_value(v).ok()?;
        if s.level > 2 || s.words.len() != ROUNDS || s.stars.len() > ROUNDS {
            return None;
        }
        let list = all(s.level);
        let words: Option<Vec<&'static str>> = s
            .words
            .iter()
            .map(|w| list.iter().copied().find(|x| x == w))
            .collect();
        let words = words?;
        let word = words[s.stars.len().min(ROUNDS - 1)].to_ascii_uppercase();
        let sorted = |w: &str| {
            let mut l: Vec<char> = w.chars().collect();
            l.sort_unstable();
            l
        };
        let mut seen = vec![false; word.len()];
        let twice = s.placed.iter().any(|&i| {
            let new = seen.get_mut(usize::from(i));
            new.is_none_or(|n| std::mem::replace(n, true))
        });
        let said_fits = !matches!(&s.said, Said::Other(w) if w.len() > 12 || !w.is_ascii());
        if sorted(&s.mixed) != sorted(&word)
            || twice
            || s.hinted > s.placed.len()
            || s.placed.len() >= word.len() && s.said == Said::Nothing
            || !said_fits
        {
            return None;
        }
        Some(Mixed {
            words,
            stars: s.stars,
            mixed: s.mixed.chars().collect(),
            placed: s.placed,
            hinted: s.hinted,
            said: s.said,
            level: s.level,
            rng: Rng::new(s.rng),
        })
    }

    fn over(&self) -> bool {
        self.stars.len() == ROUNDS
    }
    /// The word to find, in capitals.
    fn word(&self) -> String {
        let i = self.stars.len().min(ROUNDS - 1);
        self.words[i].to_ascii_uppercase()
    }
    fn typed(&self) -> String {
        self.placed
            .iter()
            .map(|&i| self.mixed[usize::from(i)])
            .collect()
    }

    /// Lays out the letters of the next word, never in the right order.
    fn mix(&mut self) {
        let word = self.word();
        self.placed.clear();
        self.hinted = 0;
        self.mixed = word.chars().collect();
        for _ in 0..50 {
            self.rng.shuffle(&mut self.mixed);
            let s: String = self.mixed.iter().collect();
            if s != word && !is_word(&s.to_ascii_lowercase()) {
                break;
            }
        }
    }

    fn put(&mut self, i: u8) {
        self.placed.push(i);
        self.said = Said::Nothing;
        let word = self.word();
        if self.placed.len() < word.len() {
            return;
        }
        let typed = self.typed();
        if typed == word {
            self.stars.push(self.hinted == 0);
            self.said = Said::Right;
            if !self.over() {
                self.mix();
            }
        } else if is_word(&typed.to_ascii_lowercase()) {
            self.said = Said::Other(typed);
        } else {
            self.said = Said::Wrong;
        }
    }
}

impl Game for Mixed {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        for k in 0..ROUNDS {
            let x = 702 + (k as i32 * 2 + 1 - ROUNDS as i32) * 60;
            let p = star(x as f32, (BOARD.y + 60) as f32, 46.0);
            if k < self.stars.len() {
                fill(c, &p, INK);
            }
            stroke(c, &p, Stroke::round(5.0), INK);
        }
        let word = self.word();
        if self.level == 0 {
            if let Some(n) = pics::find(&word.to_ascii_lowercase()) {
                let r = Rect::new(702 - 280, BOARD.y + 170, 560, 560);
                pics::draw(c, n, r, Look::default());
            }
        } else {
            let sizes = [72.0, 62.0, 54.0];
            let s = clue(self.level, &word);
            let (px, lines) = fit_size(f, Face::Serif, &sizes, s, 1100.0, 3);
            let lh = px * 1.35;
            let y = BOARD.y as f32 + 440.0 - lines.len() as f32 * lh / 2.0;
            for (k, l) in lines.iter().enumerate() {
                let y = y + k as f32 * lh;
                text_centre(f, c, Face::Serif, px, 702.0, y, lh, l, INK);
            }
        }
        let n = word.len();
        let px = if n > 7 { 82.0 } else { 100.0 };
        for i in 0..n {
            let r = square(n, i, false);
            let l = if self.over() {
                word.chars().nth(i)
            } else {
                self.placed.get(i).map(|&k| self.mixed[usize::from(k)])
            };
            outline(c, r, if i < self.hinted { 12 } else { 6 }, INK);
            if let Some(l) = l {
                centred(f, c, r, Face::SansBold, px, &l.to_string(), INK);
            }
        }
        if self.over() {
            return;
        }
        for (i, l) in self.mixed.iter().enumerate() {
            let r = square(n, i, true);
            if self.placed.contains(&(i as u8)) {
                dashed(c, r, 4.0, 10.0, 10.0, INK);
                continue;
            }
            let p = Path::rounded(r.x as f32, r.y as f32, r.w as f32, r.h as f32, 26.0);
            stroke(c, &p, Stroke::round(8.0), INK);
            centred(f, c, r, Face::SansBold, px, &l.to_string(), INK);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        let n = self.mixed.len();
        let hit = |heap| (0..n).find(|&i| square(n, i, heap).grow(7).contains(x, y));
        if let Some(k) = hit(true) {
            if self.placed.contains(&(k as u8)) {
                return Reply::Same;
            }
            self.put(k as u8);
            return Reply::All;
        }
        match hit(false) {
            Some(k) if k < self.placed.len() && k >= self.hinted => {
                self.placed.remove(k);
                self.said = Said::Nothing;
                Reply::All
            }
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match n {
            0 => {
                if self.placed.len() == self.hinted {
                    return Reply::Same;
                }
                self.placed.truncate(self.hinted);
                self.said = Said::Nothing;
            }
            1 => {
                // What is right at the front stays, and one more comes.
                let word: Vec<char> = self.word().chars().collect();
                let good = self
                    .typed()
                    .chars()
                    .zip(&word)
                    .take_while(|(a, b)| a == *b)
                    .count();
                self.placed.truncate(good);
                let next = (0..word.len())
                    .find(|&i| self.mixed[i] == word[good] && !self.placed.contains(&(i as u8)));
                let Some(i) = next else {
                    return Reply::Same;
                };
                self.hinted = good + 1;
                self.put(i as u8);
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let on = !self.over();
        vec![
            GameButton::new("Clear").enabled(on && self.placed.len() > self.hinted),
            GameButton::new("Hint").enabled(on),
        ]
    }

    fn status(&self) -> String {
        let n = self.stars.len();
        match &self.said {
            _ if self.over() => format!("{}! All five words.", self.word()),
            Said::Right => format!(
                "Yes, {}! Now the next.",
                self.words[n - 1].to_ascii_uppercase()
            ),
            Said::Wrong => "Not yet. Tap a letter to take it back.".into(),
            Said::Other(w) => format!("{w} is a word too, but not this one."),
            Said::Nothing => format!("Word {} of {ROUNDS}", n + 1),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let alone = self.stars.iter().filter(|s| **s).count();
        Some(Outcome::won(match alone {
            ROUNDS => "Five words, and not one hint!".to_string(),
            0 => "Five words done. Try the next ones with fewer hints.".into(),
            n => format!("Five words, {n} of them without a hint."),
        }))
    }

    fn save(&self) -> Value {
        let s = Saved {
            words: self.words.iter().map(|w| (*w).into()).collect(),
            stars: self.stars.clone(),
            mixed: self.mixed.iter().collect(),
            placed: self.placed.clone(),
            hinted: self.hinted,
            said: self.said.clone(),
            level: self.level,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Letters tumbling, and in order below.
fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let d = (28.0 * s) as i32;
    for (l, x, y) in [("T", 4.0, 14.0), ("C", 36.0, 4.0), ("A", 68.0, 18.0)] {
        let (x, y) = (r.x + (x * s) as i32, r.y + (y * s) as i32);
        let p = Path::rounded(x as f32, y as f32, d as f32, d as f32, 6.0 * s);
        stroke(c, &p, Stroke::round(4.0 * s), INK);
        centred(
            f,
            c,
            Rect::new(x, y, d, d),
            Face::SansBold,
            22.0 * s,
            l,
            INK,
        );
    }
    for (k, l) in ["C", "A", "T"].into_iter().enumerate() {
        let (x, y) = (
            r.x + ((4.0 + 32.0 * k as f32) * s) as i32,
            r.y + (62.0 * s) as i32,
        );
        let q = Rect::new(x, y, d, d);
        fill(
            c,
            &Path::rounded(x as f32, y as f32, d as f32, d as f32, 3.0 * s),
            INK,
        );
        centred(f, c, q, Face::SansBold, 22.0 * s, l, crate::kit::PAPER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(g: &mut Mixed, i: usize, heap: bool) -> Reply {
        let (x, y) = square(g.mixed.len(), i, heap).centre();
        g.input(Input::Tap(x, y))
    }

    fn solve(g: &mut Mixed) {
        for l in g.word().chars() {
            let i = (0..g.mixed.len())
                .find(|&i| g.mixed[i] == l && !g.placed.contains(&(i as u8)))
                .unwrap();
            assert_eq!(tap(g, i, true), Reply::All);
        }
    }

    #[test]
    fn five_words_make_a_game() {
        for level in 0..3 {
            assert!(all(level).len() >= 20, "{level}");
            let mut g = Mixed::new(level, 3);
            for n in 0..ROUNDS {
                assert!(Mixed::load(g.save()).is_some());
                let s: String = g.mixed.iter().collect();
                assert_ne!(s, g.word());
                assert_eq!(g.stars.len(), n);
                solve(&mut g);
            }
            assert!(g.outcome().unwrap().text.contains("not one hint"));
        }
    }

    #[test]
    fn a_wrong_order_stays_and_letters_come_back() {
        let mut g = Mixed::new(1, 4);
        let n = g.mixed.len();
        for i in 0..n {
            assert_eq!(tap(&mut g, i, true), Reply::All);
        }
        assert_eq!(g.said, Said::Wrong);
        assert!(Mixed::load(g.save()).is_some());
        assert_eq!(tap(&mut g, 0, true), Reply::Same);
        assert_eq!(tap(&mut g, 1, false), Reply::All);
        assert_eq!(g.placed.len(), n - 1);
        g.act(0);
        assert!(g.placed.is_empty());
    }

    #[test]
    fn hints_put_letters_right_and_count() {
        let mut g = Mixed::new(2, 8);
        while g.outcome().is_none() {
            assert_eq!(g.act(1), Reply::All);
            if g.hinted > 0 {
                assert_eq!(tap(&mut g, 0, false), Reply::Same, "a hint stays");
            }
        }
        assert!(g.stars.iter().all(|s| !s));
        for level in 1..3 {
            for w in all(level) {
                assert!(!clue(level, w).is_empty());
            }
        }
    }
}

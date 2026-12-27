//! Word wheel: words from the letters of a wheel, always with the one in the
//! middle.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::centred;
use super::lexicon::{self, is_word};
use super::party::key;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::text::{measure, text_centre, text_mid};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "wordwheel",
    name: "Word wheel",
    rule: "Find words that hold the middle letter.",
    how_to: "Tap letters to make a word, then tap OK. \
             Every word needs the letter in the middle, and each letter works once in a word. \
             Easy and Medium take words of 3 letters or more, Hard of 4. \
             One word uses all the letters: can you find it?",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Wheel::new(level, seed)),
    load: |v| Wheel::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The words the wheels are made of. Each has a middle letter that gives
/// enough common words.
const WHEELS: [&str; 3] = [
    "planet garden castle pirate basket winter spring stream friend market candle silver \
     bridge flower parrot dragon pencil island forest mitten salmon spider tigers camels \
     thread orange carrot sister mother father artist singer dancer driver farmer sailor \
     hunter reader player helper master square golden gentle simple nature insect hearts \
     trains planes stones clouds tables chairs plates ladder shovel lemons grapes melons \
     donkey saddle stable marble riddle poster stamps parcel travel leader heroes cinema \
     create smiled streak wander danger answer listen silent rescue secret",
    "rainbow hamster kitchen blanket holiday picture teacher student thunder weather feather \
     leather captain sailors pirates emerald crystal lantern candles planets rockets gardens \
     flowers sunrise harvest peaches oranges carrots spinach custard trainer dancers painter \
     plaster scooter trailer station airport country village islands streams bridges castles \
     knights princes dragons wizards monster stories chapter lessons numbers letters pencils \
     crayons marbles guitars singers concert costume curtain theater actress farmers sprints \
     measure another friends partner helpers strange special careful painted started created \
     learned pointed elastic plastic creates parties article shelter winters summers fingers \
     husband",
    "elephant squirrel tortoise starfish dinosaur umbrella birthday sandwich treasure \
     computer triangle children grandson daughter princess skeleton airplane sailboat \
     lanterns passport suitcase postcard stranger traveler mistakes question alphabet \
     capitals keyboard hospital pancakes lemonade tomatoes potatoes chestnut porridge \
     sprinkle strainer teaspoon desserts gardener orchards seashell glaciers creation \
     relation reaction position composer trombone clarinet pianists athletes trainers \
     sprinter gymnasts learning teaching cleaning dreaming creative practice patience \
     kindness generous fearless powerful grateful graceful organize decorate estimate \
     subtract fraction increase decrease material plastics reptiles antelope leopards \
     parakeet flamingo pelicans cardinal cardigan trousers sneakers bracelet earrings \
     slippers",
];

/// Words to find, and the fewest letters in one.
const GOAL: [usize; 3] = [6, 10, 12];
const LEAST: [usize; 3] = [3, 3, 4];

/// `w` can be laid with the letters of `all`, each used once.
fn fits(w: &str, all: &str) -> bool {
    let mut n = [0i8; 26];
    for b in all.bytes() {
        n[usize::from(b - b'a')] += 1;
    }
    w.bytes().all(|b| {
        let k = &mut n[usize::from(b - b'a')];
        *k -= 1;
        *k >= 0
    })
}

/// The common words in a wheel.
fn answers(word: &str, middle: char, least: usize) -> Vec<&'static str> {
    (least..=word.len())
        .flat_map(lexicon::common)
        .filter(|w| w.contains(middle) && fits(w, word))
        .collect()
}

/// The letters that can stand in the middle.
fn middles(word: &str, level: usize) -> Vec<char> {
    let all: Vec<&str> = (LEAST[level]..=word.len())
        .flat_map(lexicon::common)
        .filter(|w| fits(w, word))
        .collect();
    let mut letters: Vec<char> = word.chars().collect();
    letters.sort_unstable();
    letters.dedup();
    letters.retain(|&l| all.iter().filter(|w| w.contains(l)).count() >= GOAL[level] * 2);
    letters
}

/// What the last OK or Hint said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Said {
    Nothing,
    Found(String),
    /// The word with every letter.
    Whole,
    Unknown(String),
    Again(String),
    Short,
    Middle,
    Hint(String),
}

#[derive(Serialize, Deserialize)]
struct Saved {
    word: String,
    /// The letters: the middle one first, then round.
    letters: String,
    /// The places tapped.
    typed: Vec<u8>,
    found: Vec<String>,
    said: Said,
    level: usize,
    rng: u64,
}

pub struct Wheel {
    word: &'static str,
    letters: Vec<char>,
    typed: Vec<u8>,
    found: Vec<String>,
    said: Said,
    level: usize,
    rng: Rng,
}

const CX: i32 = 702;
const CY: i32 = BOARD.y + 590;
const R: i32 = 410;
const HUB: i32 = 145;
const RUB: Rect = Rect::new(BOARD.x, BOARD.y + 10, 200, 130);
const OK: Rect = Rect::new(BOARD.x + BOARD.w - 200, BOARD.y + 10, 200, 130);

impl Wheel {
    pub fn new(level: usize, seed: u64) -> Wheel {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        let all: Vec<&'static str> = WHEELS[level].split_whitespace().collect();
        let word = all[rng.below(all.len())];
        let can = middles(word, level);
        let middle = can.get(rng.below(can.len().max(1))).copied();
        let mut letters: Vec<char> = word.chars().collect();
        rng.shuffle(&mut letters);
        if let Some(i) = letters.iter().position(|&l| Some(l) == middle) {
            letters.swap(0, i);
        }
        Wheel {
            word,
            letters,
            typed: Vec::new(),
            found: Vec::new(),
            said: Said::Nothing,
            level,
            rng,
        }
    }

    pub fn load(v: Value) -> Option<Wheel> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let word = WHEELS
            .get(s.level)?
            .split_whitespace()
            .find(|w| *w == s.word)?;
        let letters: Vec<char> = s.letters.chars().collect();
        let mut a = letters.clone();
        let mut b: Vec<char> = word.chars().collect();
        a.sort_unstable();
        b.sort_unstable();
        let mut seen = [false; 8];
        let twice = s.typed.iter().any(|&i| {
            let new = seen.get_mut(usize::from(i));
            usize::from(i) >= letters.len() || new.is_none_or(|n| std::mem::replace(n, true))
        });
        if a != b || twice || s.found.len() > GOAL[s.level] {
            return None;
        }
        let small =
            |w: &String| (2..=8).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase());
        let said_fits = match &s.said {
            Said::Found(w) | Said::Unknown(w) | Said::Again(w) | Said::Hint(w) => small(w),
            _ => true,
        };
        let g = Wheel {
            word,
            letters,
            typed: s.typed,
            found: s.found,
            said: s.said,
            level: s.level,
            rng: Rng::new(s.rng),
        };
        let good = |(i, w): (usize, &String)| small(w) && g.right(w) && !g.found[..i].contains(w);
        let ok = said_fits && g.found.iter().enumerate().all(good);
        ok.then_some(g)
    }

    /// `w` is a word of this wheel.
    fn right(&self, w: &str) -> bool {
        w.len() >= LEAST[self.level]
            && w.contains(self.letters[0])
            && fits(w, self.word)
            && is_word(w)
    }
    fn goal(&self) -> usize {
        GOAL[self.level]
    }
    fn over(&self) -> bool {
        self.found.len() >= self.goal()
    }
    fn typed(&self) -> String {
        self.typed
            .iter()
            .map(|&i| self.letters[usize::from(i)])
            .collect()
    }

    fn check(&mut self) -> Reply {
        let w = self.typed();
        if w.is_empty() {
            return Reply::Same;
        }
        self.said = if w.len() < LEAST[self.level] {
            Said::Short
        } else if !w.contains(self.letters[0]) {
            Said::Middle
        } else if self.found.contains(&w) {
            Said::Again(w)
        } else if !self.right(&w) {
            Said::Unknown(w)
        } else {
            self.found.push(w.clone());
            if w.len() == self.word.len() {
                Said::Whole
            } else {
                Said::Found(w)
            }
        };
        self.typed.clear();
        Reply::All
    }

    /// The letter at a place on the wheel.
    fn at(&self, x: i32, y: i32) -> Option<usize> {
        let (dx, dy) = ((x - CX) as f32, (y - CY) as f32);
        let r = dx.hypot(dy);
        if r <= HUB as f32 {
            return Some(0);
        }
        if r > (R + 15) as f32 {
            return None;
        }
        let n = self.letters.len() - 1;
        let t = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
        let step = std::f32::consts::TAU / n as f32;
        Some(((t / step + 0.5) as usize) % n + 1)
    }
}

/// The place at angle `t` (from the top, to the right) and `r` from the
/// middle of the wheel.
fn polar(t: f32, r: f32) -> (f32, f32) {
    (CX as f32 + r * t.sin(), CY as f32 - r * t.cos())
}

fn capital(l: char) -> String {
    l.to_ascii_uppercase().to_string()
}

impl Game for Wheel {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        // The word being made.
        key(f, c, RUB, "Undo", 48.0, false);
        key(f, c, OK, "OK", 60.0, !self.typed.is_empty());
        let w = self.typed().to_ascii_uppercase();
        let y = (BOARD.y + 10) as f32;
        text_centre(f, c, Face::SansBold, 92.0, CX as f32, y, 116.0, &w, INK);
        block(
            c,
            Rect::new(
                RUB.right() + 40,
                RUB.bottom() - 6,
                OK.x - RUB.right() - 80,
                6,
            ),
            INK,
        );
        // The wheel.
        let n = self.letters.len() - 1;
        let step = std::f32::consts::TAU / n as f32;
        let (x, y) = (CX as f32, CY as f32);
        for (i, l) in self.letters.iter().enumerate().skip(1) {
            let mid = (i - 1) as f32 * step;
            let used = self.typed.contains(&(i as u8));
            if used {
                let mut p = vec![polar(mid - step / 2.0, HUB as f32)];
                p.extend(
                    (0..=16).map(|k| polar(mid - step / 2.0 + step * k as f32 / 16.0, R as f32)),
                );
                p.push(polar(mid + step / 2.0, HUB as f32));
                fill(c, &Path::poly(&p, true), INK);
            }
            let (lx, ly) = polar(mid, 280.0);
            let r = Rect::new(lx as i32 - 70, ly as i32 - 70, 140, 140);
            let ink = if used { PAPER } else { INK };
            centred(f, c, r, Face::SansBold, 108.0, &capital(*l), ink);
        }
        for k in 0..n {
            let t = (k as f32 + 0.5) * step;
            let l = Path::line(polar(t, HUB as f32), polar(t, R as f32));
            stroke(c, &l, Stroke::round(6.0), INK);
        }
        stroke(c, &Path::circle(x, y, R as f32), Stroke::round(9.0), INK);
        let used = self.typed.contains(&0);
        fill(
            c,
            &Path::circle(x, y, HUB as f32),
            if used { INK } else { PAPER },
        );
        stroke(c, &Path::circle(x, y, HUB as f32), Stroke::round(16.0), INK);
        let r = Rect::new(CX - 90, CY - 90, 180, 180);
        let ink = if used { PAPER } else { INK };
        centred(
            f,
            c,
            r,
            Face::SansBold,
            130.0,
            &capital(self.letters[0]),
            ink,
        );
        // The words found, and lines for the ones to come.
        let (cols, wide) = (3, BOARD.w / 3);
        for k in 0..self.goal() {
            let (col, row) = (k as i32 % cols, k as i32 / cols);
            let (x, y) = (BOARD.x + col * wide + 20, BOARD.y + 1052 + row * 76);
            block(c, Rect::new(x, y + 60, wide - 40, 4), INK);
            if let Some(w) = self.found.get(k) {
                let w = w.to_ascii_uppercase();
                let mid = (y + 32) as f32;
                let at = x as f32 + (wide - 40) as f32 / 2.0
                    - measure(f, Face::SansBold, 46.0, &w) / 2.0;
                text_mid(f, c, Face::SansBold, 46.0, at, mid, &w, INK);
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        if OK.contains(x, y) {
            return self.check();
        }
        if RUB.contains(x, y) {
            return match self.typed.pop() {
                Some(_) => Reply::All,
                None => Reply::Same,
            };
        }
        let Some(k) = self.at(x, y).map(|k| k as u8) else {
            return Reply::Same;
        };
        // The last letter tapped again is taken back.
        if self.typed.last() == Some(&k) {
            self.typed.pop();
        } else if self.typed.contains(&k) {
            return Reply::Same;
        } else {
            self.typed.push(k);
            self.said = Said::Nothing;
        }
        Reply::All
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match n {
            0 => {
                self.typed.clear();
                let old = self.letters.clone();
                for _ in 0..20 {
                    self.rng.shuffle(&mut self.letters[1..]);
                    if self.letters != old {
                        break;
                    }
                }
            }
            1 => {
                let all = answers(self.word, self.letters[0], LEAST[self.level]);
                let left: Vec<&str> = all
                    .into_iter()
                    .filter(|w| !self.found.iter().any(|f| f == w))
                    .collect();
                // Short words first: they are the easier ones.
                let Some(&w) = left.first() else {
                    return Reply::Same;
                };
                let same = left.iter().filter(|x| x.len() == w.len()).count();
                let w = left[self.rng.below(same)];
                self.said = Said::Hint(w.into());
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        let on = !self.over();
        vec![
            GameButton::new("Shuffle").enabled(on),
            GameButton::new("Hint").enabled(on),
        ]
    }

    fn status(&self) -> String {
        let up = |w: &str| w.to_ascii_uppercase();
        let (n, goal) = (self.found.len(), self.goal());
        match &self.said {
            _ if self.over() => format!("{goal} words!"),
            Said::Nothing => format!("{n} of {goal} words"),
            Said::Found(w) => format!("Yes, {}! {n} of {goal} words", up(w)),
            Said::Whole => format!("Wow, every letter! {n} of {goal} words"),
            Said::Unknown(w) => format!("{} is not in my list.", up(w)),
            Said::Again(w) => format!("You have {} already.", up(w)),
            Said::Short => format!("Words need {} letters or more.", LEAST[self.level]),
            Said::Middle => format!("The middle letter {} is missing.", capital(self.letters[0])),
            Said::Hint(w) => format!(
                "Try a word of {} letters that starts with {}.",
                w.len(),
                up(&w[..2])
            ),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let w = self.word.to_ascii_uppercase();
        let whole = self.found.iter().any(|w| w.len() == self.word.len());
        Some(Outcome::won(if whole {
            "You even found a word with every letter!".to_string()
        } else {
            format!("All the letters together make {w}.")
        }))
    }

    fn save(&self) -> Value {
        let s = Saved {
            word: self.word.into(),
            letters: self.letters.iter().collect(),
            typed: self.typed.clone(),
            found: self.found.clone(),
            said: self.said.clone(),
            level: self.level,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let (x, y) = r.centre();
    let (fx, fy) = (x as f32, y as f32);
    stroke(
        c,
        &Path::circle(fx, fy, 44.0 * s),
        Stroke::round(6.0 * s),
        INK,
    );
    for k in 0..6 {
        let t = (k as f32 + 0.5) * std::f32::consts::TAU / 6.0;
        let p = |r: f32| (fx + r * s * t.sin(), fy - r * s * t.cos());
        stroke(
            c,
            &Path::line(p(18.0), p(44.0)),
            Stroke::round(4.0 * s),
            INK,
        );
    }
    fill(c, &Path::circle(fx, fy, 19.0 * s), INK);
    centred(f, c, r, Face::SansBold, 28.0 * s, "A", PAPER);
    for (k, l) in ["W", "O", "R", "D", "S", "E"].into_iter().enumerate() {
        let t = k as f32 * std::f32::consts::TAU / 6.0;
        let (lx, ly) = (fx + 31.0 * s * t.sin(), fy - 31.0 * s * t.cos());
        let d = (10.0 * s) as i32;
        let r = Rect::new(lx as i32 - d, ly as i32 - d, 2 * d, 2 * d);
        centred(f, c, r, Face::SansBold, 17.0 * s, l, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(g: &mut Wheel, i: usize) -> Reply {
        let n = g.letters.len() - 1;
        let (x, y) = match i {
            0 => (CX as f32, CY as f32),
            i => polar((i - 1) as f32 * std::f32::consts::TAU / n as f32, 280.0),
        };
        g.input(Input::Tap(x as i32, y as i32))
    }

    fn spell(g: &mut Wheel, w: &str) {
        for l in w.chars() {
            let i = (0..g.letters.len())
                .find(|&i| g.letters[i] == l && !g.typed.contains(&(i as u8)))
                .unwrap();
            assert_eq!(tap(g, i), Reply::All);
        }
        let (x, y) = OK.centre();
        assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
        assert!(g.typed.is_empty());
    }

    #[test]
    fn every_wheel_has_enough_words() {
        for level in [0, 1, 2] {
            let all: Vec<&str> = WHEELS[level].split_whitespace().collect();
            assert!(all.len() >= 80);
            for w in all {
                assert_eq!(w.len(), 6 + level);
                assert!(
                    lexicon::is_common(w) && !middles(w, level).is_empty(),
                    "{w}"
                );
            }
        }
    }

    #[test]
    fn finding_the_words_wins_and_mistakes_are_told_kindly() {
        for level in [0, 1, 2] {
            let mut g = Wheel::new(level, 5);
            let all = answers(g.word, g.letters[0], LEAST[level]);
            assert!(all.contains(&g.word));
            let middle = g.letters[0];
            let outer = g.letters[1..].iter().filter(|l| **l != middle);
            let outer: String = outer.take(4).collect();
            spell(&mut g, &outer);
            assert_eq!(g.said, Said::Middle);
            for w in all.iter().take(GOAL[level]) {
                assert!(g.outcome().is_none());
                spell(&mut g, w);
                if !g.over() {
                    assert!(Wheel::load(g.save()).is_some());
                    spell(&mut g, w);
                    assert!(matches!(g.said, Said::Again(_)));
                    g.act(1);
                    let Said::Hint(h) = &g.said else { panic!() };
                    assert!(g.right(h) && !g.found.contains(h));
                    g.act(0);
                }
            }
            assert!(g.outcome().is_some());
        }
    }

    #[test]
    fn a_letter_works_once_and_can_be_taken_back() {
        let mut g = Wheel::new(0, 9);
        tap(&mut g, 1);
        tap(&mut g, 2);
        assert_eq!(tap(&mut g, 1), Reply::Same);
        assert_eq!(tap(&mut g, 2), Reply::All);
        assert_eq!(g.typed, [1]);
        let (x, y) = RUB.centre();
        g.input(Input::Tap(x, y));
        assert_eq!(g.input(Input::Tap(x, y)), Reply::Same);
        let mut v = g.save();
        v["typed"] = serde_json::json!([1, 1]);
        assert!(Wheel::load(v).is_none());
    }
}

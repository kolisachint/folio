//! Word ladder: one letter at a time from one word to another. Lewis
//! Carroll's game; the search for the shortest way is the plain one, as in
//! OpenMove (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::centred;
use super::lexicon::{self, is_word};
use super::party::Letters;
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::{text_centre, text_mid};
use crate::kit::{block, Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "wordladder",
    name: "Word ladder",
    rule: "Change one letter at a time.",
    how_to: "Climb down from the top word to the bottom word. \
             Tap a letter of the last word, then tap a new letter for it. \
             Each step has to be a real word. \
             Tap a word higher up to go back to it.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Ladder::new(level, seed)),
    load: |v| Ladder::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// The words at the ends: ones that every child knows.
const ENDS: [&str; 2] = [
    "ant arm bag bat bed bee big boy bug bus car cat cow cup dad day dog ear egg fan fly fox fun \
     hat hen hot ice jam jar jug leg lip map mud mum net nut old owl pan pen pet pig pin red \
     run sad sea sky sun tea ten toe top toy van web wet zip zoo rat log pie mop sit win bun",
    "ball band bear bell bird boat book bowl cake card cart coat cold cook corn dark deer door \
     drum duck dust face farm fast fish five flag foot fork four game gate girl goat gold good \
     hand head hill home hook king kite lake lamb lamp leaf left lion long love milk moon nest \
     nose park pear pink play pond pool rain read ring road rock roof rope rose sail salt sand \
     seed ship shoe shop sing slow snow soap sock soft song star swim tail tall team tent tree \
     walk wall warm wave wind wing wolf wood wool year",
];

/// Steps on the shortest way, from and to.
const STEPS: [(usize, usize); 3] = [(2, 3), (3, 4), (5, 6)];

fn len(level: usize) -> usize {
    if level == 0 {
        3
    } else {
        4
    }
}

fn near(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).filter(|(x, y)| x != y).count() == 1
}

/// The words on a shortest way of common words from `a` to `b`, both of
/// them too.
fn way(a: &str, b: &str) -> Option<Vec<String>> {
    // From the end, so that following it leads there.
    let mut words: Vec<&str> = lexicon::common(b.len()).filter(|w| *w != b).collect();
    // The start may be a rare word.
    if !words.contains(&a) {
        words.push(a);
    }
    let mut seen: Vec<(&str, usize)> = vec![(b, 0)];
    let mut at = 0;
    while at < seen.len() {
        let w = seen[at].0;
        if w == a {
            let mut out = vec![a.to_string()];
            let mut k = at;
            while k != 0 {
                k = seen[k].1;
                out.push(seen[k].0.to_string());
            }
            return Some(out);
        }
        words.retain(|n| {
            let hit = near(w, n);
            if hit {
                seen.push((n, at));
            }
            !hit
        });
        at += 1;
    }
    None
}

/// The common words that can be reached from `a`, each with the fewest steps.
fn steps_from(a: &'static str) -> Vec<(&'static str, usize)> {
    let mut words: Vec<&str> = lexicon::common(a.len()).filter(|w| *w != a).collect();
    let mut seen = vec![(a, 0)];
    let mut at = 0;
    while at < seen.len() {
        let (w, n) = seen[at];
        words.retain(|o| {
            let hit = near(w, o);
            if hit {
                seen.push((o, n + 1));
            }
            !hit
        });
        at += 1;
    }
    seen
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Said {
    Nothing,
    /// First a place, then a letter.
    Place,
    Unknown(String),
    Hint,
    NoHint,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    words: Vec<String>,
    end: String,
    fewest: usize,
    place: Option<usize>,
    said: Said,
    level: usize,
}

pub struct Ladder {
    /// From the top down to where the player is.
    words: Vec<String>,
    end: String,
    fewest: usize,
    /// The letter to change.
    place: Option<usize>,
    said: Said,
    level: usize,
}

const ROW: i32 = 104;
/// Rungs shown above the last word.
const SHOWN: usize = 8;

const KEYS: Letters = Letters {
    area: Rect::new(BOARD.x, BOARD.y + 1010, BOARD.w, 350),
    erase: false,
};

impl Ladder {
    pub fn new(level: usize, seed: u64) -> Ladder {
        let level = level.min(2);
        let mut rng = Rng::new(seed);
        let mut ends: Vec<&str> = ENDS[level.min(1)].split_whitespace().collect();
        let (least, most) = STEPS[level];
        let mut found = None;
        // The first words tried nearly always have a partner.
        for _ in 0..6 {
            rng.shuffle(&mut ends);
            let a = ends[0];
            let steps = steps_from(a);
            let good = ends[1..].iter().find_map(|b| {
                let n = steps.iter().find(|s| s.0 == *b)?.1;
                (least..=most).contains(&n).then_some((a, *b, n))
            });
            if good.is_some() {
                found = good;
                break;
            }
        }
        let (a, b, fewest) = found.unwrap_or(match level {
            0 => ("cat", "dog", 3),
            1 => ("cold", "warm", 4),
            _ => ("fish", "bird", 5),
        });
        Ladder {
            words: vec![a.into()],
            end: b.into(),
            fewest,
            place: None,
            said: Said::Nothing,
            level,
        }
    }

    pub fn load(v: Value) -> Option<Ladder> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let n = if s.level > 2 {
            return None;
        } else {
            len(s.level)
        };
        let good = |w: &String| w.len() == n && is_word(w);
        let odd = s.words.is_empty()
            || s.words.len() > 500
            || !s.words.iter().all(good)
            || !good(&s.end)
            || s.words.windows(2).any(|w| !near(&w[0], &w[1]))
            || s.fewest == 0
            || s.fewest > 9
            || s.place.is_some_and(|p| p >= n)
            || matches!(&s.said, Said::Unknown(w) if w.len() != n || !w.is_ascii());
        (!odd).then_some(Ladder {
            words: s.words,
            end: s.end,
            fewest: s.fewest,
            place: s.place,
            said: s.said,
            level: s.level,
        })
    }

    fn now(&self) -> &str {
        self.words.last().map_or("", String::as_str)
    }
    fn over(&self) -> bool {
        self.now() == self.end
    }

    /// The first word shown, and the row of the last one.
    fn rows(&self) -> (usize, usize) {
        let first = self.words.len().saturating_sub(SHOWN);
        (first, self.words.len() - first - 1)
    }

    fn change(&mut self, l: char) -> Reply {
        let Some(p) = self.place else {
            self.said = Said::Place;
            return Reply::All;
        };
        let mut w: Vec<char> = self.now().chars().collect();
        if w[p] == l {
            return Reply::Same;
        }
        w[p] = l;
        let w: String = w.into_iter().collect();
        if !is_word(&w) {
            self.said = Said::Unknown(w);
            return Reply::All;
        }
        self.said = Said::Nothing;
        self.place = None;
        // A word that is there already: back to it.
        match self.words.iter().position(|o| *o == w) {
            Some(i) => self.words.truncate(i + 1),
            None => self.words.push(w),
        }
        Reply::All
    }
}

/// The square of letter `col` in row `row`.
fn letter(n: usize, row: usize, col: usize) -> Rect {
    let w = 116;
    Rect::new(
        702 - n as i32 * w / 2 + col as i32 * w,
        BOARD.y + 6 + row as i32 * ROW,
        w - 14,
        ROW - 12,
    )
}

/// The row of the word to reach.
const LAST: usize = SHOWN;

impl Game for Ladder {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let n = len(self.level);
        let (first, here) = self.rows();
        let word = |f: &mut Fonts, c: &mut Canvas, row: usize, w: &str, thick: i32, place| {
            for (col, l) in w.chars().enumerate() {
                let r = letter(n, row, col);
                let on = place == Some(col);
                if on {
                    block(c, r, INK);
                } else if thick > 0 {
                    outline(c, r, thick, INK);
                }
                let s = l.to_ascii_uppercase().to_string();
                let ink = if on { PAPER } else { INK };
                centred(f, c, r, Face::SansBold, 66.0, &s, ink);
            }
        };
        // The rails.
        let (a, b) = (letter(n, 0, 0), letter(n, LAST, n - 1));
        for x in [a.x - 40, b.right() + 28] {
            block(c, Rect::new(x, a.y, 12, b.bottom() - a.y), INK);
        }
        for (row, w) in self.words[first..].iter().enumerate() {
            let on = row == here;
            word(
                f,
                c,
                row,
                w,
                if on { 9 } else { 3 },
                self.place.filter(|_| on),
            );
        }
        if self.over() {
            return;
        }
        // The rungs that are still free.
        for row in here + 1..LAST {
            let y = letter(n, row, 0).centre().1;
            block(c, Rect::new(a.x - 28, y - 2, b.right() + 56 - a.x, 4), INK);
        }
        word(f, c, LAST, &self.end, 3, None);
        let r = letter(n, LAST, 0);
        let y = r.centre().1 as f32;
        text_mid(
            f,
            c,
            Face::Serif,
            40.0,
            (BOARD.x + 60) as f32,
            y,
            "Get to",
            INK,
        );
        let y = letter(n, here, 0).y as f32 + 20.0;
        let x = (b.right() + 210) as f32;
        let s = if self.words.len() == 1 {
            "Start".to_string()
        } else {
            format!("Step {}", self.words.len() - 1)
        };
        text_centre(f, c, Face::Serif, 40.0, x, y, 52.0, &s, INK);
        KEYS.draw(f, c, "");
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.over() {
            return Reply::Same;
        }
        if let Some(l) = KEYS.hit(x, y) {
            return self.change(l.to_ascii_lowercase());
        }
        let n = len(self.level);
        let (first, here) = self.rows();
        for row in 0..=here {
            let Some(col) = (0..n).find(|&col| letter(n, row, col).grow(7).contains(x, y)) else {
                continue;
            };
            if row < here {
                self.words.truncate(first + row + 1);
                self.place = None;
            } else {
                self.place = if self.place == Some(col) {
                    None
                } else {
                    Some(col)
                };
            }
            self.said = Said::Nothing;
            return Reply::All;
        }
        Reply::Same
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        match n {
            0 => {
                if self.words.len() < 2 {
                    return Reply::Same;
                }
                self.words.pop();
                self.place = None;
                self.said = Said::Nothing;
            }
            1 => {
                let next = way(self.now(), &self.end).and_then(|w| w.get(1).cloned());
                let Some(next) = next else {
                    self.said = Said::NoHint;
                    return Reply::All;
                };
                let differ = |(a, b): (u8, u8)| a != b;
                let p = self.now().bytes().zip(next.bytes()).position(differ);
                // First the place, and then, asked again, the letter.
                if self.said == Said::Hint && self.place == p {
                    if let Some(l) = p.and_then(|p| next.chars().nth(p)) {
                        return self.change(l);
                    }
                }
                self.place = p;
                self.said = Said::Hint;
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![
            GameButton::new("Step back").enabled(self.words.len() > 1 && !self.over()),
            GameButton::new("Hint").enabled(!self.over()),
        ]
    }

    fn status(&self) -> String {
        let up = |w: &str| w.to_ascii_uppercase();
        if self.over() {
            return "You are there!".into();
        }
        match &self.said {
            Said::Unknown(w) => format!("{} is not a word I know.", up(w)),
            Said::Place => format!("First tap a letter in {}.", up(self.now())),
            Said::Hint => "Change this letter.".into(),
            Said::NoHint => "No way on from here. Step back.".into(),
            Said::Nothing => match self.place {
                Some(_) => "Now tap a new letter for it.".into(),
                None => format!(
                    "From {} to {}. Tap a letter to change.",
                    up(self.now()),
                    up(&self.end)
                ),
            },
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let n = self.words.len() - 1;
        let steps = if n == 1 { "step" } else { "steps" };
        Some(Outcome::won(if n <= self.fewest {
            format!("Only {n} {steps}. That is the shortest way!")
        } else {
            format!("{n} {steps}. There is a way with {}.", self.fewest)
        }))
    }

    fn save(&self) -> Value {
        let s = Saved {
            words: self.words.clone(),
            end: self.end.clone(),
            fewest: self.fewest,
            place: self.place,
            said: self.said.clone(),
            level: self.level,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

fn icon(f: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x as f32 + x * s, r.y as f32 + y * s);
    for x in [18.0, 82.0] {
        stroke(
            c,
            &Path::line(at(x, 6.0), at(x, 94.0)),
            Stroke::round(8.0 * s),
            INK,
        );
    }
    for (y, w) in [(20.0, "CAT"), (50.0, "COT"), (80.0, "DOT")] {
        for d in [-13.0, 13.0] {
            let l = Path::line(at(18.0, y + d), at(82.0, y + d));
            stroke(c, &l, Stroke::round(3.5 * s), INK);
        }
        let (x, y) = at(18.0, y - 12.0);
        let r = Rect::new(x as i32, y as i32, (64.0 * s) as i32, (24.0 * s) as i32);
        centred(f, c, r, Face::SansBold, 23.0 * s, w, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(g: &mut Ladder, to: &str) {
        let p = g
            .now()
            .bytes()
            .zip(to.bytes())
            .position(|(a, b)| a != b)
            .unwrap();
        let (x, y) = letter(to.len(), g.rows().1, p).centre();
        assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
        let l = to.chars().nth(p).unwrap().to_ascii_uppercase();
        let (_, r) = KEYS.keys().find(|k| k.0 == l).unwrap();
        let (x, y) = r.centre();
        assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
    }

    #[test]
    fn every_game_has_a_way_and_walking_it_wins() {
        for level in [0, 1, 2] {
            for seed in 0..40 {
                let mut g = Ladder::new(level, seed);
                let w = way(g.now(), &g.end).unwrap();
                assert_eq!(w.len() - 1, g.fewest);
                let (least, most) = STEPS[level];
                assert!((least..=most).contains(&g.fewest), "{w:?}");
                assert!(w.windows(2).all(|p| near(&p[0], &p[1])));
                for s in &w[1..] {
                    assert!(g.outcome().is_none());
                    step(&mut g, s);
                    assert!(Ladder::load(g.save()).is_some());
                }
                assert!(g.outcome().unwrap().text.contains("shortest"));
            }
        }
    }

    #[test]
    fn the_ends_are_common_words() {
        for (list, n) in ENDS.iter().zip([3, 4]) {
            for w in list.split_whitespace() {
                assert!(w.len() == n && lexicon::is_common(w), "{w}");
            }
        }
        assert_eq!(way("cat", "dog").unwrap().len(), 4);
        assert_eq!(way("cold", "warm").unwrap().len(), 5);
        assert!(way("fish", "bird").is_some());
    }

    #[test]
    fn hints_lead_there_and_going_back_works() {
        let mut g = Ladder::new(1, 3);
        let mut n = 0;
        while g.outcome().is_none() {
            g.act(1);
            n += 1;
            assert!(n < 20);
        }
        let mut g = Ladder::new(0, 1);
        g.words = vec!["cat".into()];
        g.end = "dog".into();
        step(&mut g, "xat");
        assert!(g.status().contains("XAT is not"));
        g.place = None;
        step(&mut g, "cot");
        step(&mut g, "dot");
        step(&mut g, "cot");
        assert_eq!(g.words, ["cat", "cot"]);
        let (x, y) = letter(3, 0, 1).centre();
        g.input(Input::Tap(x, y));
        assert_eq!(g.words, ["cat"]);
        assert!(!g.buttons()[0].enabled);
    }

    #[test]
    fn a_long_ladder_still_shows_the_last_words() {
        let mut g = Ladder::new(0, 1);
        g.end = "zoo".into();
        g.words = "cat bat hat mat pat rat sat sit sip tip lip hip dip"
            .split(' ')
            .map(String::from)
            .collect();
        assert!(Ladder::load(g.save()).is_some());
        assert_eq!(g.rows(), (5, 7));
        let r = letter(3, LAST, 0);
        assert!(r.bottom() < KEYS.area.y);
    }
}

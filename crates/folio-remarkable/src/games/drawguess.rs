//! Draw and guess, for two or more at one tablet: one sees a secret word and
//! draws it, the others say what it is. Nobody plays against anybody. Some
//! of the words are OpenMove's (MIT, see `THIRD_PARTY.md`).

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::party::{key, star};
use super::pics::{self, Look, PICS};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::text_centre;
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "drawguess",
    name: "Draw and guess",
    rule: "One draws, the others guess the word.",
    how_to: "One player takes the tablet and looks at the secret word. \
             Then draw it with a finger or the pen: no letters, no talking! \
             The others say what they see. \
             Tap They got it for the right word, and hand the tablet on.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Drawing::new(level, seed)),
    load: |v| Drawing::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

const ROUNDS: usize = 6;

const MEDIUM: [&str; 48] = [
    "banana",
    "carrot",
    "rainbow",
    "pizza",
    "candle",
    "heart",
    "ladder",
    "sock",
    "shoe",
    "crab",
    "owl",
    "frog",
    "cloud",
    "door",
    "lamp",
    "spider",
    "snake",
    "elephant",
    "rabbit",
    "duck",
    "castle",
    "bridge",
    "train",
    "tractor",
    "balloon",
    "ice cream",
    "guitar",
    "drum",
    "clock",
    "glasses",
    "scissors",
    "toothbrush",
    "swing",
    "slide",
    "tent",
    "island",
    "mountain",
    "robot",
    "crown",
    "pirate",
    "ghost",
    "snowman",
    "football",
    "camera",
    "monkey",
    "lion",
    "giraffe",
    "butterfly",
];

const HARD: [&str; 48] = [
    "lighthouse",
    "hammock",
    "telescope",
    "compass",
    "volcano",
    "kangaroo",
    "windmill",
    "submarine",
    "snowflake",
    "dinosaur",
    "parachute",
    "waterfall",
    "hedgehog",
    "skyscraper",
    "treasure",
    "tornado",
    "lantern",
    "mermaid",
    "pyramid",
    "octopus",
    "hourglass",
    "jellyfish",
    "juggler",
    "scarecrow",
    "wheelbarrow",
    "xylophone",
    "birthday",
    "camping",
    "breakfast",
    "library",
    "hospital",
    "playground",
    "thunder",
    "shadow",
    "dream",
    "astronaut",
    "detective",
    "magician",
    "dentist",
    "gardener",
    "traffic light",
    "helicopter",
    "fire engine",
    "spider web",
    "bird nest",
    "sandcastle",
    "seesaw",
    "bookworm",
];

fn words(level: usize) -> usize {
    [PICS.len(), MEDIUM.len(), HARD.len()][level.min(2)]
}

fn word(level: usize, n: usize) -> &'static str {
    match level {
        0 => PICS[n].name,
        1 => MEDIUM[n],
        _ => HARD[n],
    }
}

/// "kite" as "Kite".
fn big(s: &str) -> String {
    let mut l = s.chars();
    let first = l.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(l).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    /// The one who draws next takes the tablet.
    Hand,
    /// The word is shown.
    Secret,
    Draw,
}

type Line = Vec<(i16, i16)>;

/// The most points in a drawing.
const POINTS: usize = 9000;

#[derive(Serialize, Deserialize)]
struct Saved {
    words: Vec<u8>,
    round: usize,
    got: Vec<bool>,
    phase: Phase,
    /// The lines, four letters to a point and a comma between two lines.
    ink: String,
    level: usize,
}

pub struct Drawing {
    /// The words of the game.
    words: Vec<u8>,
    round: usize,
    /// Of each word that is done: was it guessed?
    got: Vec<bool>,
    phase: Phase,
    lines: Vec<Line>,
    /// The last line is still being drawn.
    down: bool,
    level: usize,
}

const KEY: Rect = Rect::new(BOARD.x + 320, BOARD.y + 1090, 600, 170);
const EDGE: i32 = 14;

fn on_paper(x: i32, y: i32) -> (i16, i16) {
    let r = BOARD.grow(-EDGE);
    let x = x.clamp(r.x, r.right() - 1);
    let y = y.clamp(r.y, r.bottom() - 1);
    (x as i16, y as i16)
}

fn pack(lines: &[Line]) -> String {
    let n: usize = lines.iter().map(|l| l.len() * 4 + 1).sum();
    let mut out = String::with_capacity(n);
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        for &(x, y) in l {
            for v in [x, y] {
                let v = v.max(0) as u16;
                out.push(char::from(b'0' + (v / 48) as u8));
                out.push(char::from(b'0' + (v % 48) as u8));
            }
        }
    }
    out
}

fn unpack(s: &str) -> Option<Vec<Line>> {
    if s.is_empty() {
        return Some(Vec::new());
    }
    s.split(',')
        .map(|l| {
            let l = l.as_bytes();
            if l.is_empty() || l.len() % 4 != 0 {
                return None;
            }
            l.chunks(4)
                .map(|p| {
                    let digit = |b: u8| Some(i32::from(b.checked_sub(b'0').filter(|v| *v < 48)?));
                    let x = digit(p[0])? * 48 + digit(p[1])?;
                    let y = digit(p[2])? * 48 + digit(p[3])?;
                    let good = on_paper(x, y) == (x as i16, y as i16);
                    good.then_some((x as i16, y as i16))
                })
                .collect()
        })
        .collect()
}

/// The rows of the round pen point: how far each goes to the side.
const POINT: [i32; 11] = [2, 3, 4, 5, 5, 5, 5, 5, 4, 3, 2];

/// Draws from one point to the next. A drawing has thousands of these, so
/// the pen point is stamped, without paths.
fn mark(c: &mut Canvas, a: (i16, i16), b: (i16, i16)) {
    let (ax, ay) = (i32::from(a.0), i32::from(a.1));
    let (dx, dy) = (i32::from(b.0) - ax, i32::from(b.1) - ay);
    let n = dx.abs().max(dy.abs()).max(1);
    for k in (0..=n).step_by(2).chain([n]) {
        let (x, y) = (ax + dx * k / n, ay + dy * k / n);
        for (row, w) in POINT.into_iter().enumerate() {
            let at = (y + row as i32 - 5) * crate::kit::W + x;
            let (from, to) = ((at - w) as usize, (at + w) as usize);
            if let Some(p) = c.pixels.get_mut(from..=to) {
                p.fill(INK);
            }
        }
    }
}

fn dirty(a: (i16, i16), b: (i16, i16)) -> Reply {
    let (ax, ay) = (i32::from(a.0), i32::from(a.1));
    let (bx, by) = (i32::from(b.0), i32::from(b.1));
    let r = Rect::new(
        ax.min(bx),
        ay.min(by),
        (ax - bx).abs() + 1,
        (ay - by).abs() + 1,
    );
    Reply::Dirty(r.grow(6))
}

impl Drawing {
    pub fn new(level: usize, seed: u64) -> Drawing {
        let level = level.min(2);
        let mut all: Vec<u8> = (0..words(level) as u8).collect();
        Rng::new(seed).shuffle(&mut all);
        all.truncate(ROUNDS);
        Drawing {
            words: all,
            round: 0,
            got: Vec::new(),
            phase: Phase::Hand,
            lines: Vec::new(),
            down: false,
            level,
        }
    }

    pub fn load(v: Value) -> Option<Drawing> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let lines = unpack(&s.ink)?;
        let odd = s.level > 2
            || s.words.len() != ROUNDS
            || s.words.iter().any(|&w| usize::from(w) >= words(s.level))
            || s.round >= ROUNDS
            || s.got.len() != s.round
            || (s.phase != Phase::Draw && !lines.is_empty())
            || lines.iter().map(Vec::len).sum::<usize>() > POINTS;
        (!odd).then_some(Drawing {
            words: s.words,
            round: s.round,
            got: s.got,
            phase: s.phase,
            lines,
            down: false,
            level: s.level,
        })
    }

    fn over(&self) -> bool {
        self.got.len() == ROUNDS
    }
    fn right(&self) -> usize {
        self.got.iter().filter(|g| **g).count()
    }
    fn word(&self, round: usize) -> &'static str {
        word(self.level, usize::from(self.words[round]))
    }

    fn done(&mut self, got: bool) {
        self.got.push(got);
        self.phase = Phase::Hand;
        self.lines.clear();
        self.down = false;
        if !self.over() {
            self.round += 1;
        }
    }

    /// The stars of the words so far.
    fn stars(&self, c: &mut Canvas, y: i32) {
        for k in 0..ROUNDS {
            let x = 702 + (k as i32 * 2 + 1 - ROUNDS as i32) * 60;
            let p = star(x as f32, y as f32, 46.0);
            if self.got.get(k) == Some(&true) {
                fill(c, &p, INK);
            }
            stroke(c, &p, Stroke::round(5.0), INK);
        }
    }
}

impl Game for Drawing {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let mut say = |c: &mut Canvas, face, px: f32, y: i32, s: &str| {
            let y = (BOARD.y + y) as f32;
            text_centre(f, c, face, px, 702.0, y, px * 1.3, s, INK);
        };
        if self.phase == Phase::Draw && !self.over() {
            outline(c, BOARD, 6, INK);
            for l in &self.lines {
                let first = l.first().copied().unwrap_or_default();
                let mut last = first;
                mark(c, first, first);
                for &p in l {
                    mark(c, last, p);
                    last = p;
                }
            }
            return;
        }
        outline(c, BOARD, 10, INK);
        if self.phase == Phase::Secret {
            say(c, Face::Serif, 48.0, 90, "Draw this:");
            let w = big(self.word(self.round));
            if self.level == 0 {
                let r = Rect::new(702 - 260, BOARD.y + 200, 520, 520);
                pics::draw(c, usize::from(self.words[self.round]), r, Look::default());
                say(c, Face::SerifBold, 100.0, 770, &w);
            } else {
                say(c, Face::SerifBold, 120.0, 440, &w);
            }
            key(f, c, KEY, "Draw", 66.0, true);
            return;
        }
        if let Some(&got) = self.got.last() {
            let w = big(self.word(self.got.len() - 1));
            let s = if got { "Yes! It was" } else { "It was" };
            say(c, Face::Serif, 48.0, 90, s);
            say(c, Face::SerifBold, 96.0, 160, &w);
        }
        self.stars(c, BOARD.y + 420);
        if self.over() {
            return;
        }
        say(c, Face::SerifBold, 64.0, 600, "Who draws now?");
        say(
            c,
            Face::Serif,
            46.0,
            720,
            "Take the tablet, and let nobody look.",
        );
        key(f, c, KEY, "Show my word", 60.0, true);
    }

    fn input(&mut self, i: Input) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        if self.phase != Phase::Draw {
            let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
                return Reply::Same;
            };
            if !KEY.contains(x, y) {
                return Reply::Same;
            }
            self.phase = match self.phase {
                Phase::Hand => Phase::Secret,
                _ => Phase::Draw,
            };
            return Reply::All;
        }
        let full = self.lines.iter().map(Vec::len).sum::<usize>() >= POINTS;
        match i {
            Input::Down(x, y) => {
                if full {
                    return Reply::Same;
                }
                let p = on_paper(x, y);
                self.lines.push(vec![p]);
                self.down = true;
                dirty(p, p)
            }
            Input::Move(x, y) | Input::Up(x, y) => {
                let open = self.down && !full;
                if matches!(i, Input::Up(..)) {
                    self.down = false;
                }
                let Some(l) = self.lines.last_mut().filter(|_| open) else {
                    return Reply::Same;
                };
                let p = on_paper(x, y);
                let last = l.last().copied().unwrap_or(p);
                let near = (p.0 - last.0).abs().max((p.1 - last.1).abs()) < 4;
                if near {
                    return Reply::Same;
                }
                l.push(p);
                dirty(last, p)
            }
            Input::Tap(..) => {
                self.down = false;
                Reply::Same
            }
            Input::Cancel => {
                if !std::mem::take(&mut self.down) {
                    return Reply::Same;
                }
                self.lines.pop();
                Reply::All
            }
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if self.phase != Phase::Draw || self.over() {
            return Reply::Same;
        }
        self.down = false;
        match n {
            0 => {
                if self.lines.pop().is_none() {
                    return Reply::Same;
                }
            }
            1 => self.lines.clear(),
            2 => self.done(true),
            3 => self.done(false),
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        if self.phase != Phase::Draw || self.over() {
            return Vec::new();
        }
        let some = !self.lines.is_empty();
        vec![
            GameButton::new("Undo").enabled(some),
            GameButton::new("Clear").enabled(some),
            GameButton::new("They got it").on(true),
            GameButton::new("Give up"),
        ]
    }

    fn status(&self) -> String {
        if self.over() {
            return "All the words are done.".into();
        }
        let n = self.round + 1;
        match self.phase {
            Phase::Hand => format!("Word {n} of {ROUNDS}"),
            Phase::Secret => "Keep it secret!".into(),
            Phase::Draw => "Draw, and let the others guess.".into(),
        }
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        let n = self.right();
        Some(
            Outcome::won(format!("You guessed {n} of {ROUNDS} words together."))
                .title(if n * 2 >= ROUNDS {
                    "What a team!"
                } else {
                    "Well drawn!"
                })
                .uncounted(),
        )
    }

    fn save(&self) -> Value {
        let s = Saved {
            words: self.words.clone(),
            round: self.round,
            got: self.got.clone(),
            phase: self.phase,
            ink: pack(&self.lines),
            level: self.level,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A pencil that has drawn a wave.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x as f32 + x * s, r.y as f32 + y * s);
    let body = [
        at(40.0, 52.0),
        at(80.0, 10.0),
        at(93.0, 23.0),
        at(53.0, 65.0),
    ];
    fill(c, &Path::poly(&body, true), INK);
    let band = Path::line(at(70.0, 20.5), at(83.0, 33.5));
    stroke(c, &band, Stroke::sharp(4.0 * s), PAPER);
    let tip = [at(40.0, 52.0), at(53.0, 65.0), at(33.0, 72.0)];
    stroke(c, &Path::poly(&tip, true), Stroke::round(4.0 * s), INK);
    let wave: Vec<(f32, f32)> = (0..=24)
        .map(|k| {
            let t = k as f32 / 24.0;
            at(8.0 + 80.0 * t, 85.0 + 7.0 * (t * 12.0).sin())
        })
        .collect();
    stroke(c, &Path::poly(&wave, false), Stroke::round(6.0 * s), INK);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap_key(g: &mut Drawing) {
        let (x, y) = KEY.centre();
        assert_eq!(g.input(Input::Down(x, y)), Reply::Same);
        assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
    }

    #[test]
    fn a_whole_game_with_drawings_that_come_back() {
        for level in 0..3 {
            let mut g = Drawing::new(level, 7);
            for round in 0..ROUNDS {
                assert!(g.buttons().is_empty(), "the word is not given away");
                tap_key(&mut g);
                assert_eq!(g.phase, Phase::Secret);
                tap_key(&mut g);
                g.input(Input::Down(300, 400));
                assert!(matches!(g.input(Input::Move(500, 700)), Reply::Dirty(_)));
                g.input(Input::Up(5000, 700));
                g.input(Input::Down(400, 900));
                g.input(Input::Tap(400, 900));
                assert_eq!(g.lines.len(), 2);
                let back = Drawing::load(g.save()).unwrap();
                assert_eq!(back.lines, g.lines);
                g.act(if round % 2 == 0 { 2 } else { 3 });
            }
            let o = g.outcome().unwrap();
            assert!(o.text.contains("3 of 6") && !o.counted);
        }
    }

    #[test]
    fn a_line_is_taken_back_and_a_cancelled_one_is_gone() {
        let mut g = Drawing::new(1, 1);
        tap_key(&mut g);
        tap_key(&mut g);
        assert!(!g.buttons()[0].enabled);
        for y in [400, 500] {
            g.input(Input::Down(300, y));
            g.input(Input::Up(700, y));
        }
        g.input(Input::Down(300, 600));
        g.input(Input::Move(400, 600));
        assert_eq!(g.input(Input::Cancel), Reply::All);
        assert_eq!(g.lines.len(), 2);
        g.act(0);
        assert_eq!(g.lines.len(), 1);
        g.act(1);
        assert!(g.lines.is_empty());
    }

    #[test]
    fn a_drawing_has_an_end_and_the_words_are_different() {
        let mut g = Drawing::new(0, 3);
        g.phase = Phase::Draw;
        g.input(Input::Down(200, 500));
        for k in 0..POINTS as i32 + 50 {
            g.input(Input::Move(300 + (k % 2) * 200, 600));
        }
        assert_eq!(g.lines[0].len(), POINTS);
        assert!(Drawing::load(g.save()).is_some());
        for level in 0..3 {
            let mut all: Vec<&str> = (0..words(level)).map(|n| word(level, n)).collect();
            let n = all.len();
            all.sort_unstable();
            all.dedup();
            assert_eq!(all.len(), n);
        }
    }
}

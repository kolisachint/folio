//! Pairs, the memory game, alone or for two. There are no timers: two unlike
//! cards stay open until the next tap, which turns them back.

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{disc, ring};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, At, Path, Stroke};
use crate::kit::shapes::{dashed, outline};
use crate::kit::text::{text_centre, text_mid};
use crate::kit::{Rect, INK, PAPER};

pub const ENTRY: Entry = Entry {
    id: "pairs",
    name: "Pairs",
    rule: "Find the two cards that are alike.",
    how_to: "Tap two cards to turn them over. If they are alike, they stay open. \
             If not, look well, then tap again to turn them back. \
             To play with a friend, tap Two players first.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Pairs::new(level, seed)),
    load: |v| Pairs::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

/// Cards across and down, by level.
const SHAPE: [(usize, usize); 3] = [(3, 4), (4, 5), (5, 6)];
const PICTURES: usize = 15;
/// Between two cards.
const GAP: i32 = 20;
const BLACK: u8 = 1;
const WHITE: u8 = 2;

/// Draws picture `n` of the 15 in the square `r`.
fn picture(c: &mut Canvas, r: Rect, n: u8) {
    let s = r.w.min(r.h) as f32 / 100.0;
    let at = At::new(s, r.x as f32, r.y as f32);
    let solid = |c: &mut Canvas, d: &str| fill(c, &Path::parse(d, at), INK);
    let white = |c: &mut Canvas, d: &str| fill(c, &Path::parse(d, at), PAPER);
    let pen = |c: &mut Canvas, d: &str, w: f32| {
        stroke(c, &Path::parse(d, at), Stroke::round(w * s), INK);
    };
    let dot = |c: &mut Canvas, x: f32, y: f32, rad: f32, ink: u8| {
        let p = Path::circle(r.x as f32 + x * s, r.y as f32 + y * s, rad * s);
        fill(c, &p, ink);
    };
    match n {
        // Star.
        0 => solid(
            c,
            "M50 4L61 37L96 38L68 59L78 93L50 73L22 93L32 59L4 38L39 37Z",
        ),
        // Moon.
        1 => solid(c, "M62 6A46 46 0 1 0 94 70A38 38 0 0 1 62 6Z"),
        // Fish.
        2 => {
            solid(c, "M6 50C24 14 58 14 72 50C58 86 24 86 6 50Z");
            solid(c, "M66 50L96 22V78Z");
            dot(c, 26.0, 42.0, 6.0, PAPER);
        }
        // Tree: a fir.
        3 => {
            solid(c, "M50 4L76 36H62L84 62H68L92 82H8L32 62H16L38 36H24Z");
            solid(c, "M42 80H58V97H42Z");
        }
        // House.
        4 => {
            solid(c, "M50 6L96 48H84V94H16V48H4Z");
            white(c, "M40 62H60V94H40Z");
        }
        // Heart.
        5 => solid(
            c,
            "M50 92C20 70 4 52 4 32C4 18 15 8 28 8C38 8 46 14 50 23\
             C54 14 62 8 72 8C85 8 96 18 96 32C96 52 80 70 50 92Z",
        ),
        // Key.
        6 => {
            dot(c, 27.0, 50.0, 23.0, INK);
            dot(c, 27.0, 50.0, 9.0, PAPER);
            solid(c, "M44 43H96V57H91V74H79V57H73V68H63V57H44Z");
        }
        // Umbrella.
        7 => {
            solid(
                c,
                "M4 50C8 22 28 8 50 8C72 8 92 22 96 50C88 42 74 42 66 50\
                 C58 42 42 42 34 50C26 42 12 42 4 50Z",
            );
            pen(c, "M50 4V82A10 10 0 0 1 30 82", 7.0);
        }
        // Cup, steaming.
        8 => {
            solid(c, "M14 40H72V68C72 84 62 92 50 92H36C24 92 14 84 14 68Z");
            pen(c, "M72 48C96 46 96 74 70 72", 8.0);
            pen(c, "M31 30C23 22 39 16 31 6M55 30C47 22 63 16 55 6", 6.0);
        }
        // Leaf.
        9 => {
            solid(c, "M14 82C8 36 44 6 92 8C94 56 62 90 14 82Z");
            pen(c, "M6 94L30 68", 8.0);
            stroke(
                c,
                &Path::parse("M28 70L74 26", at),
                Stroke::round(5.0 * s),
                PAPER,
            );
        }
        // Boat.
        10 => {
            solid(c, "M4 66H96L80 90H20Z");
            pen(c, "M50 66V6", 6.0);
            solid(c, "M57 10L90 58H57Z");
            solid(c, "M43 24L16 58H43Z");
        }
        // Bell.
        11 => {
            solid(
                c,
                "M50 10C30 10 24 28 24 46C24 62 18 68 10 74V80H90V74\
                 C82 68 76 62 76 46C76 28 70 10 50 10Z",
            );
            dot(c, 50.0, 10.0, 7.0, INK);
            dot(c, 50.0, 88.0, 10.0, INK);
        }
        // Cat's head.
        12 => {
            solid(
                c,
                "M10 8L36 26C45 23 55 23 64 26L90 8L88 50C92 76 72 94 50 94\
                 C28 94 8 76 12 50Z",
            );
            dot(c, 34.0, 52.0, 8.0, PAPER);
            dot(c, 66.0, 52.0, 8.0, PAPER);
            white(c, "M42 68H58L50 77Z");
            let whiskers = "M22 70L38 73M22 82L38 78M78 70L62 73M78 82L62 78";
            stroke(c, &Path::parse(whiskers, at), Stroke::round(3.0 * s), PAPER);
        }
        // Sun.
        13 => {
            dot(c, 50.0, 50.0, 21.0, INK);
            pen(
                c,
                "M50 4V18M50 82V96M4 50H18M82 50H96M18 18L27 27M73 73L82 82\
                 M82 18L73 27M27 73L18 82",
                8.0,
            );
        }
        // Flower: open petals on a stem.
        _ => {
            pen(c, "M50 58V96", 7.0);
            solid(c, "M52 88C58 74 72 70 82 74C76 86 64 90 52 88Z");
            for (x, y) in [
                (50.0, 15.0),
                (70.0, 30.0),
                (62.0, 54.0),
                (38.0, 54.0),
                (30.0, 30.0),
            ] {
                dot(c, x, y, 15.0, INK);
                dot(c, x, y, 8.0, PAPER);
            }
            dot(c, 50.0, 37.0, 12.0, INK);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    level: usize,
    two: bool,
    deck: Vec<u8>,
    found: Vec<u8>,
    open: Vec<usize>,
    turn: u8,
    tries: u32,
}

#[derive(Debug, Clone)]
pub struct Pairs {
    level: usize,
    two: bool,
    /// The picture of each card.
    deck: Vec<u8>,
    /// Who found each card, 0 while it is not found.
    found: Vec<u8>,
    /// Cards turned over and not found: two of them are unlike.
    open: Vec<usize>,
    turn: u8,
    tries: u32,
}

impl Pairs {
    pub fn new(level: usize, seed: u64) -> Pairs {
        let level = level.min(2);
        let (cols, rows) = SHAPE[level];
        let mut rng = Rng::new(seed);
        let mut all: Vec<u8> = (0..PICTURES as u8).collect();
        rng.shuffle(&mut all);
        let mut deck: Vec<u8> = all[..cols * rows / 2]
            .iter()
            .flat_map(|&p| [p, p])
            .collect();
        rng.shuffle(&mut deck);
        Pairs {
            level,
            two: false,
            found: vec![0; deck.len()],
            deck,
            open: Vec::new(),
            turn: BLACK,
            tries: 0,
        }
    }

    pub fn load(v: Value) -> Option<Pairs> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let (cols, rows) = *SHAPE.get(s.level)?;
        let n = cols * rows;
        if s.deck.len() != n || s.found.len() != n {
            return None;
        }
        // Each picture there is twice, found by one side or by none.
        let paired = (0..n).all(|i| {
            let twins: Vec<usize> = (0..n).filter(|&j| s.deck[j] == s.deck[i]).collect();
            usize::from(s.deck[i]) < PICTURES
                && twins.len() == 2
                && twins.iter().all(|&j| s.found[j] == s.found[i])
        });
        let found = s.found.iter().filter(|&&w| w != 0).count() / 2;
        let odd = !paired
            || s.found.iter().any(|&w| w > WHITE)
            || s.open.len() > 2
            || s.open.iter().any(|&i| i >= n || s.found[i] != 0)
            || (s.open.len() == 2 && s.deck[s.open[0]] == s.deck[s.open[1]])
            || !(s.turn == BLACK || s.turn == WHITE)
            || (s.tries as usize) < found
            || s.tries > 1_000_000;
        (!odd).then_some(Pairs {
            level: s.level,
            two: s.two,
            deck: s.deck,
            found: s.found,
            open: s.open,
            turn: s.turn,
            tries: s.tries,
        })
    }

    /// The place of card `i`.
    fn card(&self, i: usize) -> Rect {
        let (cols, rows) = SHAPE[self.level];
        let top = BOARD.y + 140;
        let (w, h) = (BOARD.w, BOARD.h - 144);
        let cell = (w / cols as i32).min(h / rows as i32);
        let x = BOARD.x + (w - cell * cols as i32) / 2;
        let y = top + (h - cell * rows as i32) / 2;
        let (col, row) = ((i % cols) as i32, (i / cols) as i32);
        Rect::new(
            x + col * cell + GAP / 2,
            y + row * cell + GAP / 2,
            cell - GAP,
            cell - GAP,
        )
    }

    fn started(&self) -> bool {
        self.tries > 0 || !self.open.is_empty()
    }

    fn over(&self) -> bool {
        self.found.iter().all(|&w| w != 0)
    }

    /// Pairs found by `who`.
    fn score(&self, who: u8) -> usize {
        self.found.iter().filter(|&&w| w == who).count() / 2
    }

    fn closed(&self, i: usize) -> bool {
        self.found[i] == 0 && !self.open.contains(&i)
    }

    fn tap(&mut self, x: i32, y: i32) -> Reply {
        if self.over() {
            return Reply::Same;
        }
        // Half the gap round a card belongs to it.
        let at = (0..self.deck.len()).find(|&i| self.card(i).grow(GAP / 2).contains(x, y));
        let pick = at.filter(|&i| self.closed(i));
        let turned_back = self.open.len() == 2;
        if turned_back {
            self.open.clear();
            if self.two {
                self.turn = 3 - self.turn;
            }
        }
        let Some(i) = pick else {
            return if turned_back { Reply::All } else { Reply::Same };
        };
        self.open.push(i);
        if let [a, b] = self.open[..] {
            self.tries = self.tries.saturating_add(1);
            if self.deck[a] == self.deck[b] {
                self.found[a] = self.turn;
                self.found[b] = self.turn;
                self.open.clear();
            }
        }
        Reply::All
    }
}

fn mark(c: &mut Canvas, x: i32, y: i32, r: i32, who: u8) {
    if who == BLACK {
        disc(c, x, y, r, INK);
    } else {
        ring(c, x, y, r, r / 3, INK);
    }
}

/// The back of a card.
fn back(c: &mut Canvas, r: Rect) {
    outline(c, r, 8, INK);
    outline(c, r.grow(-18), 5, INK);
    let (x, y) = r.centre();
    let d = r.w as f32 / 7.0;
    let (x, y) = (x as f32, y as f32);
    let p = [(x, y - d), (x + d, y), (x, y + d), (x - d, y)];
    fill(c, &Path::poly(&p, true), INK);
}

impl Game for Pairs {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let y = BOARD.y + 66;
        if self.two {
            for (i, name) in ["Black", "White"].into_iter().enumerate() {
                let who = i as u8 + 1;
                let x = BOARD.x + 200 + i as i32 * 620;
                mark(c, x, y, 36, who);
                let text = format!("{name}  {}", self.score(who));
                let at = (x + 62) as f32;
                text_mid(f, c, Face::SerifBold, 60.0, at, y as f32, &text, INK);
            }
        } else {
            let text = format!("Tries: {}", self.tries);
            let top = (BOARD.y + 26) as f32;
            text_centre(f, c, Face::SerifBold, 60.0, 702.0, top, 80.0, &text, INK);
        }
        for i in 0..self.deck.len() {
            let r = self.card(i);
            if self.closed(i) {
                back(c, r);
                continue;
            }
            picture(c, r.grow(-r.w / 8), self.deck[i]);
            if self.found[i] == 0 {
                outline(c, r, 14, INK);
            } else {
                dashed(c, r, 4.0, 14.0, 10.0, INK);
                if self.two {
                    let d = r.w / 11;
                    mark(c, r.right() - d - 8, r.y + d + 8, d, self.found[i]);
                }
            }
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        match i {
            Input::Tap(x, y) | Input::Up(x, y) => self.tap(x, y),
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if n != 0 || self.started() {
            return Reply::Same;
        }
        self.two = !self.two;
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        vec![GameButton::new("Two players")
            .on(self.two)
            .enabled(!self.started())]
    }

    fn status(&self) -> String {
        if self.over() {
            return "Every pair is found.".into();
        }
        if self.open.len() == 2 {
            return "Not a pair. Look well, then tap.".into();
        }
        if self.two {
            let name = if self.turn == BLACK { "Black" } else { "White" };
            return format!("{name}’s turn.");
        }
        match self.open.len() {
            1 => "Now find its twin.",
            _ if !self.started() => "Tap a card to turn it over.",
            _ => "Tap a card.",
        }
        .into()
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.over() {
            return None;
        }
        if self.two {
            let (a, b) = (self.score(BLACK), self.score(WHITE));
            let text = format!("Black {a}, White {b}. Well played, both of you.");
            let o = match a.cmp(&b) {
                std::cmp::Ordering::Greater => Outcome::won(text).title("Black wins!"),
                std::cmp::Ordering::Less => Outcome::won(text).title("White wins!"),
                std::cmp::Ordering::Equal => Outcome::draw(text),
            };
            return Some(o.uncounted());
        }
        let pairs = self.deck.len() as u32 / 2;
        let praise = if self.tries * 2 <= pairs * 3 {
            "What a memory!"
        } else if self.tries <= pairs * 2 {
            "Great remembering!"
        } else {
            "You found them all. Well done!"
        };
        let tries = self.tries;
        Some(Outcome::won(format!("{tries} tries. {praise}")))
    }

    fn save(&self) -> Value {
        let s = Saved {
            level: self.level,
            two: self.two,
            deck: self.deck.clone(),
            found: self.found.clone(),
            open: self.open.clone(),
            turn: self.turn,
            tries: self.tries,
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// Two cards: a star, and a back.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let w = r.w * 47 / 100;
    let h = r.h * 3 / 4;
    let y = r.y + (r.h - h) / 2;
    let left = Rect::new(r.x, y, w, h);
    outline(c, left, 6, INK);
    let d = w * 3 / 4;
    picture(c, Rect::new(left.x + (w - d) / 2, y + (h - d) / 2, d, d), 0);
    let right = Rect::new(r.right() - w, y, w, h);
    outline(c, right, 6, INK);
    outline(c, right.grow(-12), 4, INK);
    let (x, y) = right.centre();
    disc(c, x, y, w / 6, INK);
}

#[cfg(test)]
mod tests {
    use super::super::End;
    use super::*;

    fn tap(g: &mut Pairs, i: usize) -> Reply {
        let (x, y) = g.card(i).centre();
        g.input(Input::Tap(x, y))
    }

    fn twin(g: &Pairs, i: usize) -> usize {
        (0..g.deck.len())
            .find(|&j| j != i && g.deck[j] == g.deck[i])
            .unwrap()
    }

    fn unlike(g: &Pairs, i: usize) -> usize {
        (0..g.deck.len())
            .find(|&j| g.found[j] == 0 && g.deck[j] != g.deck[i])
            .unwrap()
    }

    #[test]
    fn every_deal_is_pairs_on_big_cards() {
        for level in 0..3 {
            for seed in 0..100 {
                let g = Pairs::new(level, seed);
                assert_eq!(g.deck.len(), [12, 20, 30][level]);
                assert!(Pairs::load(g.save()).is_some(), "{level} {seed}");
                for i in 0..g.deck.len() {
                    let r = g.card(i);
                    assert!(r.w >= 150);
                    assert!(r.y >= BOARD.y + 130 && r.bottom() <= BOARD.bottom());
                }
            }
        }
    }

    #[test]
    fn every_picture_is_its_own() {
        let drawn: Vec<Vec<u8>> = (0..PICTURES as u8)
            .map(|n| {
                let mut c = Canvas::new(100, 100);
                picture(&mut c, Rect::new(0, 0, 100, 100), n);
                c.pixels
            })
            .collect();
        for (i, a) in drawn.iter().enumerate() {
            assert!(a.iter().filter(|&&p| p < 128).count() > 500, "{i}");
            for b in &drawn[i + 1..] {
                let differ = a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 128);
                assert!(differ.count() > 700, "{i}");
            }
        }
    }

    #[test]
    fn unlike_cards_stay_open_until_the_next_tap() {
        let mut g = Pairs::new(0, 3);
        let other = unlike(&g, 0);
        tap(&mut g, 0);
        assert_eq!(tap(&mut g, 0), Reply::Same, "open already");
        tap(&mut g, other);
        assert_eq!((g.open.len(), g.tries), (2, 1));
        assert!(g.status().contains("Not a pair"));
        // On one of the two: they turn back and that is all.
        let mut a = g.clone();
        assert_eq!(tap(&mut a, 0), Reply::All);
        assert!(a.open.is_empty());
        // Between the board's edge and the cards too.
        let mut b = g.clone();
        assert_eq!(b.input(Input::Tap(BOARD.x, BOARD.y)), Reply::All);
        assert!(b.open.is_empty());
        // On a third card: they turn back and it opens.
        let third = (1..g.deck.len()).find(|&i| i != other).unwrap();
        assert_eq!(tap(&mut g, third), Reply::All);
        assert_eq!(g.open, [third]);
    }

    #[test]
    fn a_slid_finger_is_a_tap() {
        let (mut a, mut b) = (Pairs::new(1, 4), Pairs::new(1, 4));
        tap(&mut a, 7);
        let (x, y) = b.card(7).centre();
        b.input(Input::Down(x - 200, y));
        assert_eq!(b.input(Input::Up(x, y)), Reply::All);
        assert_eq!(a.save(), b.save());
    }

    #[test]
    fn alone_every_game_is_won_and_rated() {
        for level in 0..3 {
            let mut g = Pairs::new(level, 8);
            // Forget everything once, then know it all.
            let other = unlike(&g, 0);
            tap(&mut g, 0);
            tap(&mut g, other);
            g.input(Input::Tap(BOARD.x, BOARD.y));
            for i in 0..g.deck.len() {
                if g.found[i] == 0 {
                    let j = twin(&g, i);
                    tap(&mut g, i);
                    tap(&mut g, j);
                }
                assert!(Pairs::load(g.save()).is_some());
            }
            let o = g.outcome().unwrap();
            assert_eq!((o.end, o.counted), (End::Won, true));
            assert!(o.text.contains("memory"), "{}", o.text);
            g.tries = 500;
            assert!(g.outcome().unwrap().text.contains("Well done"));
            assert_eq!(tap(&mut g, 0), Reply::Same);
        }
    }

    #[test]
    fn two_players_take_turns_and_a_pair_gives_another_go() {
        let mut g = Pairs::new(0, 9);
        g.act(0);
        let j = twin(&g, 0);
        tap(&mut g, 0);
        assert!(!g.buttons()[0].enabled);
        tap(&mut g, j);
        assert_eq!((g.turn, g.score(BLACK)), (BLACK, 1));
        let i = (1..12).find(|&i| g.found[i] == 0).unwrap();
        let other = unlike(&g, i);
        tap(&mut g, i);
        tap(&mut g, other);
        g.input(Input::Tap(BOARD.x, BOARD.y));
        assert_eq!(g.turn, WHITE);
        for i in 0..12 {
            if g.found[i] == 0 {
                let j = twin(&g, i);
                tap(&mut g, i);
                tap(&mut g, j);
            }
        }
        let o = g.outcome().unwrap();
        assert_eq!((o.heading(), o.counted), ("White wins!", false));
    }

    #[test]
    fn a_save_that_cannot_be_is_refused() {
        let good = Pairs::new(0, 1).save();
        for (key, bad) in [
            ("level", serde_json::json!(3)),
            ("deck", serde_json::json!([1, 1])),
            ("deck", serde_json::json!(vec![1; 12])),
            ("found", serde_json::json!(vec![3; 12])),
            ("open", serde_json::json!([99])),
            ("open", serde_json::json!([1, 2, 3])),
            ("turn", serde_json::json!(0)),
        ] {
            let mut v = good.clone();
            v[key] = bad;
            assert!(Pairs::load(v).is_none(), "{key}");
        }
        assert!(Pairs::load(Value::Null).is_none());
    }
}

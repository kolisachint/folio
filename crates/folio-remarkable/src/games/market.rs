//! Rich market: roll round a ring of shops, buy them, take rent, and be the
//! richest after fifteen rounds. A board of its own in the family of
//! property games; the rules are in `market/town.rs`.

mod town;

use folio_layout::{Canvas, Face, Fonts};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::board::{centred, disc, line, ring};
use super::party::{die, key, name, seats, token, SEATS};
use super::pics::{self, Look};
use super::rng::Rng;
use super::{Entry, Game, GameButton, Input, Outcome, Reply, BOARD};
use crate::kit::path::{fill, stroke, Path, Stroke};
use crate::kit::shapes::outline;
use crate::kit::text::{text_centre, text_mid, text_right};
use crate::kit::{block, Rect, INK, PAPER};
use town::{price, rent_of, shop, stall_price, Deal, Space, Town, PAYDAY, RING, ROUNDS, SPACES};

pub const ENTRY: Entry = Entry {
    id: "market",
    name: "Rich market",
    rule: "Buy shops, take rent, be the richest.",
    how_to: "Tap Roll and walk round the market: buy a free shop, or pay rent to its owner. \
             With every shop of one pattern the rent doubles, and you can add stalls for more. \
             Swap shops with the others to get a whole group. \
             After 15 rounds the richest wins, coins and shops together.",
    levels: &["Easy", "Medium", "Hard"],
    ready: true,
    icon,
    new: |level, seed| Box::new(Market::new(level, 0, seed)),
    load: |v| Market::load(v).map(|g| Box::new(g) as Box<dyn Game>),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Roll,
    /// The shop landed on can be bought.
    Offer(u8),
    /// A tap puts a stall on a shop.
    Stalls,
    /// A swap is put together.
    Swap(Deal),
    /// The other one says yes or no.
    Ask(Deal),
}

/// Lines of what happened that are shown.
const TOLD: usize = 6;

#[derive(Serialize, Deserialize)]
struct Saved {
    town: Town,
    seats: usize,
    begun: bool,
    phase: Phase,
    told: Vec<String>,
    dice: (u8, u8),
    look: Option<u8>,
    refused: Option<Deal>,
    level: usize,
    rng: u64,
}

pub struct Market {
    t: Town,
    seats: usize,
    begun: bool,
    phase: Phase,
    told: Vec<String>,
    dice: (u8, u8),
    /// The shop whose card is shown.
    look: Option<u8>,
    /// The tablet does not offer the same swap twice.
    refused: Option<Deal>,
    level: usize,
    rng: Rng,
}

const CW: i32 = 177;
const CH: i32 = 195;

/// Space `i`: from the top left corner round to the right.
fn cell(i: usize) -> Rect {
    let i = i as i32;
    let (col, row) = match i / 6 {
        0 => (i, 0),
        1 => (6, i - 6),
        2 => (18 - i, 6),
        _ => (0, 24 - i),
    };
    Rect::new(BOARD.x + col * CW, BOARD.y + row * CH, CW, CH)
}

const MID: Rect = Rect::new(BOARD.x + CW, BOARD.y + CH, 5 * CW, 5 * CH);
const KEY_Y: i32 = MID.y + 825;

/// The big keys in the middle: one, or two side by side.
fn keys(n: usize) -> impl Iterator<Item = Rect> {
    let gap = 24;
    let w = (MID.w - 48 - gap * (n as i32 - 1)) / n as i32;
    (0..n as i32).map(move |k| Rect::new(MID.x + 24 + k * (w + gap), KEY_Y, w, 130))
}

/// Less and more coins in a swap.
const LESS: Rect = Rect::new(MID.x + 460, MID.y + 640, 130, 110);
const MORE: Rect = Rect::new(MID.x + 720, MID.y + 640, 130, 110);
const DICE: Rect = Rect::new(MID.x + 292, MID.y + 660, 300, 140);

impl Market {
    pub fn new(level: usize, seats_: usize, seed: u64) -> Market {
        Market {
            t: Town::new(seats(seats_).0),
            seats: seats_,
            begun: false,
            phase: Phase::Roll,
            told: Vec::new(),
            dice: (0, 0),
            look: None,
            refused: None,
            level: level.min(2),
            rng: Rng::new(seed),
        }
    }

    pub fn load(v: Value) -> Option<Market> {
        let s: Saved = serde_json::from_value(v).ok()?;
        let t = s.town;
        let is_shop = |i: u8| usize::from(i) < RING && shop(usize::from(i)).is_some();
        let known = |d: Deal| {
            d.coins.abs() < 100_000 && [d.give, d.take].into_iter().flatten().all(is_shop)
        };
        if s.seats >= SEATS.len() || !t.good() || t.players() != seats(s.seats).0 {
            return None;
        }
        let phase_fits = match s.phase {
            Phase::Roll | Phase::Stalls => true,
            Phase::Offer(i) => is_shop(i) && t.owner[usize::from(i)] == 0,
            Phase::Swap(d) => known(d),
            Phase::Ask(d) => known(d) && t.fair(d),
        };
        let mine = !seats(s.seats).1 || t.turn == 0 || t.over();
        let odd = s.level > 2
            || !phase_fits
            || (!mine && !matches!(s.phase, Phase::Ask(_)))
            || s.dice.0 > 6
            || s.dice.1 > 6
            || !s.look.is_none_or(is_shop)
            || !s.refused.is_none_or(known)
            || s.told.len() > TOLD
            || s.told.iter().any(|l| l.len() > 90);
        (!odd).then_some(Market {
            t,
            seats: s.seats,
            begun: s.begun,
            phase: s.phase,
            told: s.told,
            dice: s.dice,
            look: s.look,
            refused: s.refused,
            level: s.level,
            rng: Rng::new(s.rng),
        })
    }

    fn tablet(&self) -> bool {
        seats(self.seats).1
    }
    fn who(&self, p: usize) -> &'static str {
        name(p, self.tablet())
    }
    fn say(&mut self, lines: Vec<String>) {
        self.told.extend(lines);
        let n = self.told.len().saturating_sub(TOLD);
        self.told.drain(..n);
    }

    fn roll(&mut self) -> Option<usize> {
        self.dice = (self.rng.below(6) as u8 + 1, self.rng.below(6) as u8 + 1);
        let n = usize::from(self.dice.0 + self.dice.1);
        let tablet = self.tablet();
        let mut told = vec![format!("{} rolled {n}.", self.who(self.t.turn))];
        let who = |p: usize| match (tablet, p) {
            (true, 0) => "you".to_string(),
            (true, _) => "the tablet".into(),
            (false, p) => name(p, false).into(),
        };
        let offer = self.t.go(n, &mut self.rng, &who, &mut told);
        self.say(told);
        offer
    }

    /// The turn goes on, and the tablet plays its own.
    fn next(&mut self) {
        self.phase = Phase::Roll;
        self.look = None;
        let tablet = self.tablet();
        let who = |p: usize| match (tablet, p) {
            (true, 0) => "You sleep on.".to_string(),
            (true, _) => "The tablet sleeps on.".into(),
            (false, p) => format!("{} sleeps on.", name(p, false)),
        };
        let mut told = Vec::new();
        self.t.next(&who, &mut told);
        self.say(told);
        self.tablet_plays();
    }

    fn tablet_plays(&mut self) {
        while self.tablet() && self.t.turn == 1 && !self.t.over() {
            if self.level > 0 {
                if let Some(d) = self.t.idea().filter(|&d| self.refused != Some(d)) {
                    self.phase = Phase::Ask(d);
                    return;
                }
            }
            self.tablet_rolls();
        }
    }

    fn tablet_rolls(&mut self) {
        self.phase = Phase::Roll;
        while let Some(i) = self.t.stall(self.level) {
            self.t.build(i);
            let s = shop(i).map_or("", |s| s.0);
            self.say(vec![format!("Tablet puts a stall on {s}.")]);
        }
        if let Some(i) = self.roll() {
            let s = shop(i).map_or("", |s| s.0);
            if self.t.wants(i, self.level, &mut self.rng) {
                self.t.buy(i);
                self.say(vec![format!("Tablet buys {s} for {}.", price(i))]);
            } else {
                self.say(vec![format!("Tablet does not buy {s}.")]);
            }
        }
        let mut told = Vec::new();
        self.t.next(&|_| "You sleep on.".to_string(), &mut told);
        self.say(told);
    }

    /// Whether shop `i` stands out now.
    fn marked(&self, i: usize) -> bool {
        match self.phase {
            Phase::Stalls => self.t.can_build(i),
            Phase::Swap(d) | Phase::Ask(d) => [d.give, d.take].contains(&Some(i as u8)),
            Phase::Offer(k) => usize::from(k) == i,
            Phase::Roll => self.look == Some(i as u8),
        }
    }

    fn key_labels(&self) -> Vec<(String, bool)> {
        if self.t.over() {
            return Vec::new();
        }
        match self.phase {
            Phase::Roll => vec![("Roll".into(), true)],
            Phase::Offer(i) => vec![
                (format!("Buy for {}", price(usize::from(i))), true),
                ("No, thanks".into(), false),
            ],
            Phase::Stalls => vec![("Done".into(), true)],
            Phase::Swap(d) => vec![("Ask".into(), self.t.fair(d)), ("No swap".into(), false)],
            Phase::Ask(_) => vec![("Yes".into(), true), ("No".into(), false)],
        }
    }

    fn press(&mut self, k: usize) -> Reply {
        match (self.phase, k) {
            (Phase::Roll, _) => {
                self.begun = true;
                self.look = None;
                self.told.clear();
                match self.roll() {
                    Some(i) => self.phase = Phase::Offer(i as u8),
                    None => self.next(),
                }
            }
            (Phase::Offer(i), 0) => {
                let i = usize::from(i);
                self.t.buy(i);
                let s = shop(i).map_or("", |s| s.0);
                self.say(vec![format!("{s} is sold: {}.", price(i))]);
                self.next();
            }
            (Phase::Offer(_), _) => self.next(),
            (Phase::Stalls, _) => self.phase = Phase::Roll,
            (Phase::Swap(d), 0) => {
                if !self.t.fair(d) {
                    return Reply::Same;
                }
                if self.tablet() {
                    let yes = self.t.likes(d, self.level);
                    if yes {
                        self.t.swap(d);
                    }
                    self.told.clear();
                    self.say(vec![if yes {
                        "Tablet says yes. The shops are swapped.".into()
                    } else {
                        "Tablet says no. Offer it more.".into()
                    }]);
                    self.phase = Phase::Roll;
                } else {
                    self.phase = Phase::Ask(d);
                }
            }
            (Phase::Swap(_), _) => self.phase = Phase::Roll,
            (Phase::Ask(d), k) => {
                if k == 0 {
                    self.t.swap(d);
                } else {
                    self.refused = Some(d);
                }
                self.told.clear();
                self.say(vec![if k == 0 {
                    "The shops are swapped.".into()
                } else {
                    "No swap this time.".into()
                }]);
                self.phase = Phase::Roll;
                if self.tablet() {
                    self.tablet_rolls();
                    self.tablet_plays();
                }
            }
        }
        Reply::All
    }

    fn tap_shop(&mut self, i: usize) -> Reply {
        let id = i as u8;
        match self.phase {
            Phase::Roll => {
                self.look = if self.look == Some(id) {
                    None
                } else {
                    Some(id)
                }
            }
            Phase::Stalls if self.t.can_build(i) => {
                self.t.build(i);
                if !(0..RING).any(|i| self.t.can_build(i)) {
                    self.phase = Phase::Roll;
                }
            }
            Phase::Swap(mut d) if self.t.free(i) => {
                let side = if self.t.owns(self.t.turn, i) {
                    &mut d.give
                } else {
                    &mut d.take
                };
                *side = if *side == Some(id) { None } else { Some(id) };
                self.phase = Phase::Swap(d);
            }
            _ => return Reply::Same,
        }
        Reply::All
    }

    fn can_swap(&self) -> bool {
        (0..RING).any(|i| self.t.free(i) && !self.t.owns(self.t.turn, i))
    }

    /// The card of a shop, from `y`.
    fn card(&self, f: &mut Fonts, c: &mut Canvas, i: usize, y: i32) {
        let Some((s, pic, _, price)) = shop(i) else {
            return;
        };
        let r = Rect::new(MID.x + 40, y + 10, 190, 190);
        if let Some(n) = pics::find(pic) {
            pics::draw(c, n, r, Look::default());
        }
        let x = (MID.x + 270) as f32;
        let mut y = (y + 34) as f32;
        text_mid(f, c, Face::SerifBold, 50.0, x, y, s, INK);
        let rents: Vec<String> = (1..=3).map(|n| rent_of(i, true, n).to_string()).collect();
        let owner = match self.t.owner[i] {
            0 => format!("Price {price}"),
            o => format!("Price {price}, shop of {}", self.who(usize::from(o) - 1)),
        };
        let (one, all) = (rent_of(i, false, 0), rent_of(i, true, 0));
        for s in [
            owner,
            format!("Rent {one}, whole group {all}"),
            format!("With stalls {}", rents.join(", ")),
            format!("A stall costs {}", stall_price(i)),
        ] {
            y += 52.0;
            text_mid(f, c, Face::Sans, 36.0, x, y, &s, INK);
        }
    }
}

/// The pattern of a group of shops.
fn pattern(c: &mut Canvas, r: Rect, group: u8) {
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            let (dx, dy) = (x - r.x, y - r.y);
            let on = match group {
                0 => (dx % 16 - 8).pow(2) + (dy % 16 - 8).pow(2) < 14,
                1 => dx % 16 < 6,
                2 => (dx + dy) % 18 < 7,
                3 => (dx / 11 + dy / 11) % 2 == 0,
                4 => dy % 12 < 6,
                _ => true,
            };
            if on {
                block(c, Rect::new(x, y, 1, 1), INK);
            }
        }
    }
}

fn coin(c: &mut Canvas, x: i32, y: i32, r: i32) {
    ring(c, x, y, r, (r / 6).max(3), INK);
    ring(c, x, y, r * 3 / 5, (r / 9).max(2), INK);
}

fn space(f: &mut Fonts, c: &mut Canvas, i: usize, t: &Town) {
    let r = cell(i);
    let cx = r.centre().0 as f32;
    let pic = |c: &mut Canvas, name: &str, r: Rect| {
        if let Some(n) = pics::find(name) {
            pics::draw(c, n, r, Look::default());
        }
    };
    let words = |f: &mut Fonts, c: &mut Canvas, s: &str| {
        text_centre(
            f,
            c,
            Face::SansBold,
            28.0,
            cx,
            r.y as f32 + 148.0,
            36.0,
            s,
            INK,
        );
    };
    let left = Rect::new(r.x + 12, r.y + 44, 84, 84);
    match SPACES[i] {
        Space::Start => {
            let (x, y) = (r.x + 18, r.y + 86);
            line(c, (x, y), (x + 62, y), 14, INK);
            line(c, (x + 62, y), (x + 36, y - 28), 14, INK);
            line(c, (x + 62, y), (x + 36, y + 28), 14, INK);
            let y = r.y as f32 + 6.0;
            text_centre(f, c, Face::SansBold, 30.0, cx, y, 36.0, "Start", INK);
            words(f, c, &format!("Get {PAYDAY}"));
        }
        Space::Surprise => {
            let r = Rect::new(r.x + 6, r.y + 16, 96, 130);
            centred(f, c, r, Face::SerifBold, 120.0, "?", INK);
            words(f, c, "Surprise");
        }
        Space::Pay(n) => {
            coin(c, r.x + 54, r.y + 84, 38);
            words(f, c, &format!("Pay {n}"));
        }
        Space::Nap => {
            pic(c, "bed", left);
            words(f, c, "Long nap");
        }
        Space::Picnic => {
            pic(c, "sun", left);
            words(f, c, "Picnic");
        }
        Space::Bus => {
            pic(c, "bus", left);
            words(f, c, "To Start");
        }
        Space::Shop(name, picture, group, price) => {
            let band = Rect::new(r.x + 3, r.y + 3, r.w - 6, 34);
            pattern(c, band, group);
            block(c, Rect::new(r.x, r.y + 37, r.w, 3), INK);
            for k in 0..i32::from(t.stalls[i]) {
                let s = Rect::new(r.x + 22 + k * 48, r.y + 6, 38, 28);
                block(c, s.grow(4), PAPER);
                let (x, y) = (s.x as f32, s.y as f32);
                let house = [
                    (x, y + 28.0),
                    (x, y + 13.0),
                    (x + 19.0, y),
                    (x + 38.0, y + 13.0),
                    (x + 38.0, y + 28.0),
                ];
                fill(c, &Path::poly(&house, true), INK);
            }
            pic(c, picture, left);
            let y = r.y as f32 + 123.0;
            text_centre(f, c, Face::Sans, 26.0, cx, y, 32.0, name, INK);
            let y = r.y + 168;
            match t.owner[i] {
                0 => {
                    let r = Rect::new(r.x, y - 17, r.w, 34);
                    centred(f, c, r, Face::SansBold, 30.0, &price.to_string(), INK);
                }
                o => {
                    token(c, r.x + 34, y - 1, 18, usize::from(o) - 1);
                    let s = format!("rent {}", t.rent(i));
                    text_mid(
                        f,
                        c,
                        Face::SansBold,
                        27.0,
                        r.x as f32 + 62.0,
                        y as f32,
                        &s,
                        INK,
                    );
                }
            }
        }
    }
}

impl Game for Market {
    fn draw(&self, f: &mut Fonts, c: &mut Canvas) {
        let t = &self.t;
        for i in 0..RING {
            let r = cell(i);
            outline(c, Rect::new(r.x, r.y, r.w + 1, r.h + 1), 3, INK);
            space(f, c, i, t);
            if self.marked(i) {
                outline(c, r, 9, INK);
            }
        }
        for p in (0..t.players()).filter(|&p| !t.out[p]) {
            let r = cell(usize::from(t.at[p]));
            let (x, y) = (
                r.x + 116 + 38 * (p as i32 % 2),
                r.y + 66 + 42 * (p as i32 / 2),
            );
            token(c, x, y, 21, p);
        }
        // The purses.
        let over = t.over();
        for p in 0..t.players() {
            let y = MID.y + 16 + p as i32 * 66;
            let row = Rect::new(MID.x + 16, y, MID.w - 32, 62);
            if p == t.turn && !over {
                outline(c, row, 5, INK);
            }
            let cy = (y + 31) as f32;
            token(c, MID.x + 58, y + 31, 24, p);
            let x = (MID.x + 104) as f32;
            text_mid(f, c, Face::SerifBold, 42.0, x, cy, self.who(p), INK);
            let (coins, all) = if t.out[p] {
                ("out".into(), String::new())
            } else {
                (t.money[p].to_string(), format!("worth {}", t.worth(p)))
            };
            let right = (MID.x + 540) as f32;
            text_right(
                f,
                c,
                Face::SansBold,
                42.0,
                right,
                y as f32 + 5.0,
                52.0,
                &coins,
                INK,
            );
            if !t.out[p] {
                coin(c, MID.x + 574, y + 31, 20);
            }
            let right = (MID.right() - 32) as f32;
            text_right(
                f,
                c,
                Face::Sans,
                34.0,
                right,
                y as f32 + 8.0,
                46.0,
                &all,
                INK,
            );
        }
        let y = MID.y + 310;
        block(c, Rect::new(MID.x + 16, y - 14, MID.w - 32, 3), INK);
        let x = (MID.x + 40) as f32;
        match (self.phase, self.look) {
            (Phase::Swap(d) | Phase::Ask(d), _) if !over => {
                let label = |i: Option<u8>| match i.and_then(|i| shop(usize::from(i))) {
                    Some(s) => format!("{}, {}", s.0, s.3),
                    None => "tap a shop".into(),
                };
                let asked = matches!(self.phase, Phase::Ask(_));
                // The words are for the one who answers when it is a question.
                let (a, b) = if asked {
                    (d.take, d.give)
                } else {
                    (d.give, d.take)
                };
                let b = if asked && b.is_none() {
                    "no shop".into()
                } else {
                    label(b)
                };
                let coins = if asked { d.coins } else { -d.coins };
                for (k, (s, v)) in [("You give", label(a)), ("You get", b)]
                    .into_iter()
                    .enumerate()
                {
                    let y = (y + 50 + k as i32 * 110) as f32;
                    text_mid(f, c, Face::Serif, 40.0, x, y, s, INK);
                    text_mid(f, c, Face::SerifBold, 48.0, x + 230.0, y, &v, INK);
                }
                if asked {
                    let s = match coins {
                        0 => "And no coins.".to_string(),
                        n if n > 0 => format!("And you get {n} coins."),
                        n => format!("And you pay {} coins.", -n),
                    };
                    text_mid(f, c, Face::SerifBold, 48.0, x, (y + 270) as f32, &s, INK);
                } else {
                    let cy = LESS.centre().1;
                    let s = if coins > 0 {
                        "Coins you get"
                    } else {
                        "Coins you add"
                    };
                    text_mid(f, c, Face::Serif, 40.0, x, cy as f32, s, INK);
                    key(f, c, LESS, "-10", 44.0, false);
                    key(f, c, MORE, "+10", 44.0, false);
                    let r = Rect::new(LESS.right(), LESS.y, MORE.x - LESS.right(), LESS.h);
                    let s = coins.abs().to_string();
                    centred(f, c, r, Face::SansBold, 50.0, &s, INK);
                }
            }
            (Phase::Offer(i), _) => {
                self.card(f, c, usize::from(i), y);
                let last = self.told.first().cloned().unwrap_or_default();
                let y = (DICE.centre().1) as f32;
                text_centre(
                    f,
                    c,
                    Face::Sans,
                    38.0,
                    MID.centre().0 as f32,
                    y,
                    50.0,
                    &last,
                    INK,
                );
            }
            (_, Some(i)) => self.card(f, c, usize::from(i), y),
            _ => {
                for (k, l) in self.told.iter().enumerate() {
                    let y = (y + 26 + k as i32 * 52) as f32;
                    text_mid(f, c, Face::Sans, 37.0, x, y, l, INK);
                }
                if self.dice.0 > 0 {
                    for (k, n) in [self.dice.0, self.dice.1].into_iter().enumerate() {
                        let r = Rect::new(DICE.x + k as i32 * 160, DICE.y, 140, 140);
                        die(c, r, n);
                    }
                } else {
                    let (x, y) = DICE.centre();
                    for k in [2, 1, 0] {
                        disc(c, x + k * 60 - 60, y, 52, PAPER);
                        coin(c, x + k * 60 - 60, y, 50);
                    }
                }
            }
        }
        let labels = self.key_labels();
        for (r, (s, on)) in keys(labels.len().max(1)).zip(&labels) {
            key(f, c, r, s, 54.0, *on);
        }
    }

    fn input(&mut self, i: Input) -> Reply {
        let (Input::Tap(x, y) | Input::Up(x, y)) = i else {
            return Reply::Same;
        };
        if self.t.over() {
            return Reply::Same;
        }
        let n = self.key_labels().len();
        if let Some(k) = keys(n).position(|r| r.contains(x, y)) {
            return self.press(k);
        }
        if let Phase::Swap(mut d) = self.phase {
            let by = match (LESS.contains(x, y), MORE.contains(x, y)) {
                (true, _) => -10,
                (_, true) => 10,
                _ => 0,
            };
            if by != 0 {
                // The number shown grows away from "you get" to "you add".
                let next = d.coins + by;
                let theirs = d.take.map_or(0, |i| {
                    self.t.money[usize::from(self.t.owner[usize::from(i)]) - 1]
                });
                if next > self.t.money[self.t.turn] || -next > theirs {
                    return Reply::Same;
                }
                d.coins = next;
                self.phase = Phase::Swap(d);
                return Reply::All;
            }
        }
        match (0..RING).find(|&i| cell(i).contains(x, y)) {
            Some(i) if shop(i).is_some() => self.tap_shop(i),
            _ => Reply::Same,
        }
    }

    fn act(&mut self, n: u8) -> Reply {
        if !self.begun {
            if n != 0 {
                return Reply::Same;
            }
            let seed = self.rng.state();
            *self = Market::new(self.level, (self.seats + 1) % SEATS.len(), seed);
            return Reply::All;
        }
        if self.t.over() || self.phase != Phase::Roll {
            return Reply::Same;
        }
        self.look = None;
        self.phase = match n {
            0 => Phase::Stalls,
            1 => Phase::Swap(Deal::default()),
            _ => return Reply::Same,
        };
        Reply::All
    }

    fn buttons(&self) -> Vec<GameButton> {
        if !self.begun {
            return vec![GameButton::new(SEATS[self.seats])];
        }
        let free = self.phase == Phase::Roll && !self.t.over();
        let build = (0..RING).any(|i| self.t.can_build(i));
        vec![
            GameButton::new("Add stalls")
                .on(self.phase == Phase::Stalls)
                .enabled(free && build),
            GameButton::new("Swap shops")
                .on(matches!(self.phase, Phase::Swap(_)))
                .enabled(free && self.can_swap()),
        ]
    }

    fn status(&self) -> String {
        if self.t.over() {
            return "The market closes!".into();
        }
        let what = match self.phase {
            Phase::Roll if self.tablet() => "Your turn: roll.".into(),
            Phase::Roll => format!("{}, roll.", self.who(self.t.turn)),
            Phase::Offer(_) => "A shop for sale!".into(),
            Phase::Stalls => "Tap a shop with a thick frame.".into(),
            Phase::Swap(_) => "Tap one shop of yours and one of theirs.".into(),
            Phase::Ask(d) => {
                let owner = d.take.map_or(0, |i| self.t.owner[usize::from(i)]);
                let asked = usize::from(owner).saturating_sub(1);
                if self.tablet() {
                    "The tablet wants to swap. Do you?".into()
                } else {
                    format!("{}, do you want this swap?", self.who(asked))
                }
            }
        };
        format!("Round {} of {ROUNDS}. {what}", self.t.round)
    }

    fn outcome(&self) -> Option<Outcome> {
        if !self.t.over() {
            return None;
        }
        let w = self.t.winners();
        let worth = |p: usize| self.t.worth(p);
        if self.tablet() {
            let (a, b) = (worth(0), worth(1));
            return Some(match w.as_slice() {
                [0] => Outcome::won(format!("You are worth {a}, the tablet {b}.")),
                [1] => Outcome::lost(format!("The tablet is worth {b}, you {a}.")),
                _ => Outcome::draw(format!("You are both worth {a}.")),
            });
        }
        let first = w.first().copied().unwrap_or(0);
        Some(if w.len() > 1 {
            Outcome::draw(format!("Worth {} each. Share the crown!", worth(first))).uncounted()
        } else {
            let title = [
                "Circle wins!",
                "Square wins!",
                "Triangle wins!",
                "Star wins!",
            ];
            Outcome::won(format!(
                "Worth {}: the richest in the market.",
                worth(first)
            ))
            .title(title[first.min(3)])
            .uncounted()
        })
    }

    fn save(&self) -> Value {
        let s = Saved {
            town: self.t.clone(),
            seats: self.seats,
            begun: self.begun,
            phase: self.phase,
            told: self.told.clone(),
            dice: self.dice,
            look: self.look,
            refused: self.refused,
            level: self.level,
            rng: self.rng.state(),
        };
        serde_json::to_value(s).unwrap_or_default()
    }
}

/// A market stall with a striped roof.
fn icon(_: &mut Fonts, c: &mut Canvas, r: Rect) {
    let s = r.w as f32 / 100.0;
    let at = |x: f32, y: f32| (r.x as f32 + x * s, r.y as f32 + y * s);
    let pen = Stroke::round(6.0 * s);
    for k in 0..5 {
        let x = 8.0 + k as f32 * 16.8;
        let mut p = Path::poly(
            &[
                at(x, 14.0),
                at(x + 16.8, 14.0),
                at(x + 16.8, 40.0),
                at(x, 40.0),
            ],
            true,
        );
        let (cx, cy) = at(x + 8.4, 40.0);
        p.join(Path::circle(cx, cy, 8.4 * s));
        if k % 2 == 0 {
            fill(c, &p, INK);
        } else {
            let a = Path::line(at(x, 14.0), at(x + 16.8, 14.0));
            stroke(c, &a, Stroke::round(4.0 * s), INK);
        }
    }
    for x in [14.0, 86.0] {
        stroke(c, &Path::line(at(x, 44.0), at(x, 92.0)), pen, INK);
    }
    let table = [
        at(14.0, 70.0),
        at(86.0, 70.0),
        at(86.0, 92.0),
        at(14.0, 92.0),
    ];
    fill(c, &Path::poly(&table, true), INK);
    for x in [32.0, 50.0, 68.0] {
        let (x, y) = at(x, 61.0);
        disc(c, x as i32, y as i32, (7.0 * s) as i32, INK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(g: &mut Market, k: usize) -> Reply {
        let n = g.key_labels().len();
        let (x, y) = keys(n).nth(k).unwrap().centre();
        g.input(Input::Tap(x, y))
    }

    /// Plays like a sensible child: buys what leaves some coins, puts up
    /// stalls, and says yes to a swap.
    fn play(g: &mut Market, buys: bool) {
        for _ in 0..2000 {
            if g.outcome().is_some() {
                return;
            }
            assert!(Market::load(g.save()).is_some(), "{:?}", g.save());
            match g.phase {
                Phase::Roll => {
                    let shop = (0..RING).find(|&i| g.t.can_build(i));
                    if let Some(i) = shop.filter(|&i| buys && g.t.money[g.t.turn] > price(i) + 80) {
                        g.act(0);
                        let (x, y) = cell(i).centre();
                        assert_eq!(g.input(Input::Tap(x, y)), Reply::All);
                        if g.phase == Phase::Stalls {
                            press(g, 0);
                        }
                    }
                    press(g, 0);
                }
                Phase::Offer(_) => {
                    press(g, usize::from(!buys));
                }
                _ => {
                    press(g, 0);
                }
            }
        }
        panic!("no end");
    }

    #[test]
    fn a_game_ends_with_friends_and_against_the_tablet() {
        for seats in 0..4 {
            for seed in 0..12 {
                let mut g = Market::new(1, seats, seed);
                play(&mut g, true);
                assert!(g.t.good());
            }
        }
    }

    #[test]
    fn the_tablet_can_be_beaten_and_hard_is_harder() {
        let mut won = [0; 3];
        for (level, won) in won.iter_mut().enumerate() {
            for seed in 0..80 {
                let mut g = Market::new(level, 0, seed);
                play(&mut g, true);
                *won += i32::from(g.t.winners() == [0]);
            }
        }
        assert!(won[0] > won[2], "{won:?}");
        assert!(won[0] >= 40 && won[2] >= 12, "{won:?}");
    }

    #[test]
    fn a_swap_is_put_together_and_answered() {
        let mut g = Market::new(1, 1, 5);
        g.begun = true;
        (g.t.owner[1], g.t.owner[3], g.t.owner[4], g.t.owner[5]) = (1, 2, 2, 1);
        assert!(g.buttons()[1].enabled);
        g.act(1);
        assert_eq!(press(&mut g, 0), Reply::Same, "nothing chosen");
        for i in [5, 3] {
            let (x, y) = cell(i).centre();
            g.input(Input::Tap(x, y));
        }
        let (x, y) = MORE.centre();
        g.input(Input::Tap(x, y));
        press(&mut g, 0);
        assert!(matches!(g.phase, Phase::Ask(_)));
        assert!(g.status().contains("Square"));
        press(&mut g, 0);
        assert!(g.t.whole(1) && g.t.whole(4));
        assert_eq!(g.t.money, [340, 360]);
        assert_eq!((g.phase, g.t.turn), (Phase::Roll, 0));
    }
}

//! The rules of Rich market, without its pictures. Some of the way the
//! tablet weighs a shop follows Classic Estate (MIT, see `THIRD_PARTY.md`).

use serde::{Deserialize, Serialize};

use super::super::rng::Rng;

pub const RING: usize = 24;
pub const ROUNDS: u8 = 15;
/// What passing the start pays.
pub const PAYDAY: i32 = 100;
const FIRST: i32 = 350;
pub const STALLS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Start,
    /// Name, picture, group and price.
    Shop(&'static str, &'static str, u8, i32),
    Surprise,
    /// Pay this much.
    Pay(i32),
    /// Miss a turn.
    Nap,
    Picnic,
    /// Ride to the start.
    Bus,
}

use Space::*;

pub const SPACES: [Space; RING] = [
    Start,
    Shop("Tea stall", "cup", 0, 60),
    Surprise,
    Shop("Cake cart", "cake", 0, 60),
    Shop("Flower stall", "flower", 1, 80),
    Shop("Tree garden", "tree", 1, 90),
    Nap,
    Shop("Fruit stall", "apple", 2, 100),
    Shop("Hat shop", "hat", 2, 110),
    Surprise,
    Shop("Rain shop", "umbrella", 2, 120),
    Pay(40),
    Picnic,
    Shop("Ball shop", "ball", 3, 130),
    Shop("Kite shop", "kite", 3, 140),
    Surprise,
    Shop("Book shop", "book", 4, 160),
    Shop("Bike shop", "bike", 4, 170),
    Bus,
    Shop("Boat rides", "boat", 5, 190),
    Surprise,
    Shop("Plane rides", "plane", 5, 210),
    Pay(60),
    Shop("Rocket park", "rocket", 5, 240),
];

/// What a surprise does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Card {
    Get(i32),
    Lose(i32),
    /// From every other player, or to each when below 0.
    Each(i32),
    Go(usize),
    Back(usize),
    PerStall(i32),
}

const CARDS: [(&str, Card); 14] = [
    ("Coins in an old coat! Get 50.", Card::Get(50)),
    ("First prize for the best cake! Get 80.", Card::Get(80)),
    ("You help at the library. Get 30.", Card::Get(30)),
    ("Grandma sends pocket money. Get 40.", Card::Get(40)),
    ("The roof leaks. Pay 30.", Card::Lose(30)),
    ("A new lamp for the street. Pay 20.", Card::Lose(20)),
    ("The cat broke a big jar. Pay 40.", Card::Lose(40)),
    ("Your birthday! Everyone gives you 20.", Card::Each(20)),
    ("Ice cream for all! Give everyone 10.", Card::Each(-10)),
    ("A taxi takes you to the start.", Card::Go(0)),
    ("A trip to the Rocket park!", Card::Go(23)),
    ("A trip to the Fruit stall!", Card::Go(7)),
    ("You forgot your bag. Go 3 back.", Card::Back(3)),
    ("Paint your stalls. Pay 15 for each.", Card::PerStall(15)),
];

/// A swap offered by the one whose turn it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deal {
    pub give: Option<u8>,
    pub take: Option<u8>,
    /// Coins put on top; below 0 they are asked for.
    pub coins: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Town {
    pub money: Vec<i32>,
    pub at: Vec<u8>,
    pub nap: Vec<bool>,
    pub out: Vec<bool>,
    /// Of each space the player + 1.
    pub owner: Vec<u8>,
    pub stalls: Vec<u8>,
    pub turn: usize,
    /// From 1; the game is over after [`ROUNDS`].
    pub round: u8,
}

pub fn shop(i: usize) -> Option<(&'static str, &'static str, u8, i32)> {
    match SPACES[i] {
        Shop(name, pic, group, price) => Some((name, pic, group, price)),
        _ => None,
    }
}

pub fn price(i: usize) -> i32 {
    shop(i).map_or(0, |s| s.3)
}

/// The shops of the group of shop `i`.
pub fn group(i: usize) -> impl Iterator<Item = usize> {
    let g = shop(i).map(|s| s.2);
    (0..RING).filter(move |&k| g.is_some() && shop(k).map(|s| s.2) == g)
}

pub fn stall_price(i: usize) -> i32 {
    price(i) / 2
}

/// The rent of a shop with `n` stalls, or with its whole group.
pub fn rent_of(i: usize, whole: bool, n: u8) -> i32 {
    let base = price(i) / 5;
    match (whole, n) {
        (false, _) => base,
        (true, 0) => base * 2,
        (true, n) => base * (1 + 3 * i32::from(n)),
    }
}

impl Town {
    pub fn new(n: usize) -> Town {
        Town {
            money: vec![FIRST; n],
            at: vec![0; n],
            nap: vec![false; n],
            out: vec![false; n],
            owner: vec![0; RING],
            stalls: vec![0; RING],
            turn: 0,
            round: 1,
        }
    }

    pub fn good(&self) -> bool {
        let n = self.money.len();
        (2..=4).contains(&n)
            && [self.at.len(), self.nap.len(), self.out.len()] == [n; 3]
            && self.owner.len() == RING
            && self.stalls.len() == RING
            && self.turn < n
            && (1..=ROUNDS + 1).contains(&self.round)
            && self.money.iter().all(|m| (0..100_000).contains(m))
            && self.at.iter().all(|&a| usize::from(a) < RING)
            && (0..RING).all(|i| {
                let o = usize::from(self.owner[i]);
                let whole = self.stalls[i] == 0 || self.whole(i);
                o <= n
                    && (o == 0 || (shop(i).is_some() && !self.out[o - 1]))
                    && self.stalls[i] <= STALLS
                    && whole
            })
            && (!self.out[self.turn] || self.over())
    }

    pub fn players(&self) -> usize {
        self.money.len()
    }
    pub fn owns(&self, p: usize, i: usize) -> bool {
        usize::from(self.owner[i]) == p + 1
    }
    /// The whole group of shop `i` belongs to its owner.
    pub fn whole(&self, i: usize) -> bool {
        self.owner[i] != 0 && group(i).all(|k| self.owner[k] == self.owner[i])
    }
    pub fn rent(&self, i: usize) -> i32 {
        rent_of(i, self.whole(i), self.stalls[i])
    }
    pub fn worth(&self, p: usize) -> i32 {
        let shops = (0..RING).filter(|&i| self.owns(p, i));
        self.money[p]
            + shops
                .map(|i| price(i) + i32::from(self.stalls[i]) * stall_price(i))
                .sum::<i32>()
    }
    pub fn over(&self) -> bool {
        self.round > ROUNDS || self.out.iter().filter(|o| !**o).count() < 2
    }
    /// The richest.
    pub fn winners(&self) -> Vec<usize> {
        let most = (0..self.players()).map(|p| self.worth(p)).max();
        (0..self.players())
            .filter(|&p| !self.out[p] && Some(self.worth(p)) == most)
            .collect()
    }

    /// Takes coins from `p`. When there are not enough, the bank buys back
    /// stalls and shops, cheapest first, for half; then the player is out.
    /// Gives what was paid and what was sold.
    fn pay(&mut self, p: usize, want: i32) -> (i32, Option<String>) {
        let mut sold = 0;
        while self.money[p] < want {
            let mine = || (0..RING).filter(|&i| self.owns(p, i));
            let stall = mine().filter(|&i| self.stalls[i] > 0);
            if let Some(i) = stall.min_by_key(|&i| price(i)) {
                self.stalls[i] -= 1;
                self.money[p] += stall_price(i) / 2;
            } else if let Some(i) = mine().min_by_key(|&i| price(i)) {
                self.owner[i] = 0;
                self.money[p] += price(i) / 2;
            } else {
                break;
            }
            sold += 1;
        }
        let paid = want.min(self.money[p]);
        self.money[p] -= paid;
        if paid < want {
            self.out[p] = true;
            return (paid, Some("No coins left: out of the game.".into()));
        }
        let told = match sold {
            0 => None,
            1 => Some("The bank bought 1 thing back.".into()),
            n => Some(format!("The bank bought {n} things back.")),
        };
        (paid, told)
    }

    /// Goes `n` steps on, with the pay for passing the start.
    fn step(&mut self, p: usize, n: usize, told: &mut Vec<String>) {
        let to = usize::from(self.at[p]) + n;
        if to >= RING {
            self.money[p] += PAYDAY;
            told.push(format!("Pay day! Get {PAYDAY}."));
        }
        self.at[p] = (to % RING) as u8;
    }

    /// Rolls on and does what the space says. `told` gets what happened;
    /// the answer is the shop that can be bought.
    pub fn go(
        &mut self,
        n: usize,
        rng: &mut Rng,
        who: &dyn Fn(usize) -> String,
        told: &mut Vec<String>,
    ) -> Option<usize> {
        let p = self.turn;
        self.step(p, n, told);
        // A surprise can send one on, at most to another surprise.
        for _ in 0..3 {
            let i = usize::from(self.at[p]);
            match SPACES[i] {
                Start | Picnic => {
                    if SPACES[i] == Picnic {
                        told.push("A picnic. Time to rest.".into());
                    }
                }
                Nap => {
                    self.nap[p] = true;
                    told.push("A long nap: miss the next turn.".into());
                }
                Bus => {
                    told.push("The bus goes to the start.".into());
                    self.step(p, RING - i, told);
                }
                Pay(n) => {
                    told.push(format!("The street is swept. Pay {n}."));
                    told.extend(self.pay(p, n).1);
                }
                Shop(name, _, _, price) => match self.owner[i] {
                    0 if self.money[p] >= price => return Some(i),
                    0 => told.push(format!("{name}: {price}. Not enough coins.")),
                    o if usize::from(o) == p + 1 => told.push(format!("{name}: home!")),
                    o => {
                        let o = usize::from(o) - 1;
                        let (paid, sold) = self.pay(p, self.rent(i));
                        self.money[o] += paid;
                        told.push(format!("{name}: {paid} rent for {}.", who(o)));
                        told.extend(sold);
                    }
                },
                Surprise => {
                    let (text, card) = CARDS[rng.below(CARDS.len())];
                    told.push(text.into());
                    match card {
                        Card::Get(n) => self.money[p] += n,
                        Card::Lose(n) => told.extend(self.pay(p, n).1),
                        Card::PerStall(n) => {
                            let mine = (0..RING).filter(|&i| self.owns(p, i));
                            let all: i32 = mine.map(|i| i32::from(self.stalls[i])).sum();
                            told.extend(self.pay(p, n * all).1);
                        }
                        Card::Each(n) => {
                            for o in (0..self.players()).filter(|&o| o != p) {
                                if self.out[o] || self.out[p] {
                                    continue;
                                }
                                let (from, to) = if n > 0 { (o, p) } else { (p, o) };
                                // Nobody has to sell a shop for a birthday.
                                let n = n.abs().min(self.money[from]);
                                self.money[from] -= n;
                                self.money[to] += n;
                            }
                        }
                        Card::Go(to) => {
                            self.step(p, (to + RING - i) % RING, told);
                            continue;
                        }
                        Card::Back(n) => {
                            self.at[p] = ((i + RING - n) % RING) as u8;
                            continue;
                        }
                    }
                }
            }
            break;
        }
        None
    }

    pub fn buy(&mut self, i: usize) {
        self.money[self.turn] -= price(i);
        self.owner[i] = self.turn as u8 + 1;
    }

    /// The one whose turn it is can put a stall on shop `i`.
    pub fn can_build(&self, i: usize) -> bool {
        let fewest = group(i).map(|k| self.stalls[k]).min().unwrap_or(0);
        self.owns(self.turn, i)
            && self.whole(i)
            && self.stalls[i] < STALLS
            && self.stalls[i] == fewest
            && self.money[self.turn] >= stall_price(i)
    }
    pub fn build(&mut self, i: usize) {
        self.money[self.turn] -= stall_price(i);
        self.stalls[i] += 1;
    }

    /// The turn goes to the next player who is in; naps are slept, and
    /// `sleeps` says so.
    pub fn next(&mut self, sleeps: &dyn Fn(usize) -> String, told: &mut Vec<String>) {
        for p in (0..self.players()).filter(|&p| self.out[p]) {
            for i in 0..RING {
                if self.owns(p, i) {
                    (self.owner[i], self.stalls[i]) = (0, 0);
                }
            }
        }
        while !self.over() {
            self.turn += 1;
            if self.turn == self.players() {
                self.turn = 0;
                self.round += 1;
            }
            if self.over() || self.out[self.turn] {
                continue;
            }
            if !std::mem::take(&mut self.nap[self.turn]) {
                break;
            }
            told.push(sleeps(self.turn));
        }
        if self.round > ROUNDS || self.out[self.turn] {
            self.turn = (0..self.players()).find(|&p| !self.out[p]).unwrap_or(0);
        }
    }

    /// A shop that may change hands: no stall in its group.
    pub fn free(&self, i: usize) -> bool {
        self.owner[i] != 0 && group(i).all(|k| self.stalls[k] == 0)
    }

    /// A deal that can be asked for.
    pub fn fair(&self, d: Deal) -> bool {
        let p = self.turn;
        let Some(t) = d.take.map(usize::from) else {
            return false;
        };
        if t >= RING || !self.free(t) || self.owns(p, t) {
            return false;
        }
        let o = usize::from(self.owner[t]) - 1;
        let give = d.give.map(usize::from);
        give.is_none_or(|g| g < RING && self.owns(p, g) && self.free(g))
            && d.coins <= self.money[p]
            && -d.coins <= self.money[o]
            && (give.is_some() || d.coins > 0)
    }

    pub fn swap(&mut self, d: Deal) {
        let p = self.turn;
        let Some(t) = d.take.map(usize::from) else {
            return;
        };
        let o = usize::from(self.owner[t]) - 1;
        self.owner[t] = p as u8 + 1;
        if let Some(g) = d.give {
            self.owner[usize::from(g)] = o as u8 + 1;
        }
        self.money[p] -= d.coins;
        self.money[o] += d.coins;
    }

    /// What the shops are worth to `p`: a whole group is worth much more.
    fn value(&self, p: usize) -> i32 {
        (0..RING)
            .filter(|&i| self.owns(p, i))
            .map(|i| {
                let all = group(i).count() as i32;
                let have = group(i).filter(|&k| self.owns(p, k)).count() as i32;
                let more = if have == all { 12 } else { 3 * (have - 1) };
                price(i) * (10 + more) / 10
            })
            .sum()
    }

    /// Does the tablet, the owner of the shop asked for, like the deal?
    pub fn likes(&self, d: Deal, level: usize) -> bool {
        let Some(t) = d.take.map(usize::from) else {
            return false;
        };
        let (p, o) = (self.turn, usize::from(self.owner[t]) - 1);
        let mut then = self.clone();
        then.swap(d);
        let mine = then.value(o) - self.value(o) + d.coins;
        let theirs = then.value(p) - self.value(p) - d.coins;
        let (least, envy) = [(-20, 0), (10, 4), (20, 2)][level.min(2)];
        let envy = if envy == 0 { 0 } else { theirs.max(0) / envy };
        mine >= least + envy
    }

    /// Does the tablet buy shop `i`?
    pub fn wants(&self, i: usize, level: usize, rng: &mut Rng) -> bool {
        let p = self.turn;
        let left = self.money[p] - price(i);
        let others = || group(i).filter(|&k| k != i);
        let mine = others().any(|k| self.owns(p, k));
        let stops = others().all(|k| self.owner[k] != 0 && !self.owns(p, k))
            && others()
                .all(|k| self.owner[k] == others().map(|k| self.owner[k]).max().unwrap_or(0));
        match level {
            0 => rng.chance(2, 3),
            1 => left >= 40 || mine,
            _ => left >= 60 || (left >= 0 && (mine || stops)) || self.round < 5,
        }
    }

    /// The shop on which the tablet puts a stall next.
    pub fn stall(&self, level: usize) -> Option<usize> {
        let keep = [150, 100, 60][level.min(2)];
        // A stall late in the game does not pay.
        if self.round + 1 >= ROUNDS {
            return None;
        }
        (0..RING)
            .filter(|&i| self.can_build(i) && self.money[self.turn] - stall_price(i) >= keep)
            .max_by_key(|&i| price(i))
    }

    /// The shop swap that gives both a whole group, for the tablet to offer.
    pub fn idea(&self) -> Option<Deal> {
        let p = self.turn;
        for take in (0..RING).filter(|&i| self.free(i) && !self.owns(p, i)) {
            let o = self.owner[take];
            if self.out[usize::from(o) - 1] || !group(take).all(|k| k == take || self.owns(p, k)) {
                continue;
            }
            for give in (0..RING).filter(|&i| self.owns(p, i) && self.free(i)) {
                let same = shop(give).map(|s| s.2) == shop(take).map(|s| s.2);
                if !same && group(give).all(|k| k == give || self.owner[k] == o) {
                    let d = Deal {
                        give: Some(give as u8),
                        take: Some(take as u8),
                        coins: 0,
                    };
                    return Some(d);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(p: usize) -> String {
        format!("P{p}")
    }

    #[test]
    fn the_ring_has_its_shops_in_six_groups() {
        let shops: Vec<usize> = (0..RING).filter(|&i| shop(i).is_some()).collect();
        assert_eq!(shops.len(), 14);
        for g in 0..6 {
            let n = shops.iter().filter(|&&i| shop(i).unwrap().2 == g).count();
            assert!((2..=3).contains(&n));
        }
        for &i in &shops {
            assert!(super::super::super::pics::find(shop(i).unwrap().1).is_some());
        }
        for w in shops.windows(2) {
            assert!(price(w[0]) <= price(w[1]));
        }
    }

    #[test]
    fn rent_grows_with_the_group_and_the_stalls() {
        let mut t = Town::new(2);
        t.owner[1] = 1;
        assert_eq!(t.rent(1), 12);
        assert!(!t.can_build(1));
        t.owner[3] = 1;
        assert_eq!(t.rent(1), 24);
        assert!(t.can_build(1));
        t.build(1);
        assert_eq!((t.rent(1), t.rent(3), t.money[0]), (48, 24, 320));
        assert!(!t.can_build(1) && t.can_build(3), "both shops grow alike");
        assert!(!t.free(1), "no swap with stalls");
        assert!(t.good());
    }

    #[test]
    fn one_who_cannot_pay_sells_and_then_is_out() {
        let mut t = Town::new(3);
        t.money[0] = 10;
        (t.owner[1], t.owner[8]) = (1, 1);
        assert_eq!(t.pay(0, 35).0, 35);
        assert_eq!((t.money[0], t.owner[1], t.owner[8]), (5, 0, 1));
        assert_eq!(t.pay(0, 200).0, 60);
        assert!(t.out[0] && !t.over());
        t.next(&who, &mut Vec::new());
        assert_eq!(t.turn, 1);
        t.out[2] = true;
        assert!(t.over());
        assert_eq!(t.winners(), [1]);
    }

    #[test]
    fn a_nap_misses_one_turn_and_the_rounds_end() {
        let mut t = Town::new(2);
        t.nap[1] = true;
        let mut told = Vec::new();
        t.next(&who, &mut told);
        assert_eq!((t.turn, t.round, told.len()), (0, 2, 1));
        t.round = ROUNDS;
        t.turn = 1;
        t.next(&who, &mut told);
        assert!(t.over() && t.good());
    }

    #[test]
    fn a_deal_is_weighed() {
        let mut t = Town::new(2);
        (t.owner[1], t.owner[3], t.owner[4], t.owner[5]) = (1, 2, 2, 1);
        let d = |give, take, coins| Deal { give, take, coins };
        assert!(!t.fair(d(None, Some(3), 0)), "nothing for something");
        assert!(!t.fair(d(Some(1), Some(5), 0)), "one's own shop");
        assert!(t.fair(d(Some(5), Some(3), 0)));
        // Both get a whole group.
        assert!(t.likes(d(Some(5), Some(3), 0), 1));
        assert!(!t.likes(d(None, Some(3), 10), 0));
        assert!(t.likes(d(None, Some(3), 300), 2));
        t.swap(d(Some(5), Some(3), 20));
        assert!(t.whole(1) && t.whole(4));
        assert_eq!(t.money, [330, 370]);
        t.owner = vec![0; RING];
        (t.owner[1], t.owner[3], t.owner[4], t.owner[5]) = (1, 2, 2, 1);
        assert_eq!(t.idea(), Some(d(Some(5), Some(3), 0)));
    }
}

//! The tablet's thinking in games for two: a search with alpha and beta that
//! goes deeper until it has looked at so many boards. It counts boards and
//! never looks at a clock, so a game can be repeated.

use super::rng::Rng;

/// The worth of a won game.
pub const WIN: i32 = 1_000_000;

/// The board of a game for two, with whose turn it is.
pub trait Duel: Clone {
    type Move: Copy + PartialEq;
    /// Who moves: 0 or 1. It may be the same side again after a move.
    fn side(&self) -> usize;
    /// Every legal move, likely good ones first.
    fn moves(&self) -> Vec<Self::Move>;
    fn play(&mut self, m: Self::Move);
    fn over(&self) -> bool;
    /// How good the board is for `me`; ±[`WIN`] or 0 when it is over.
    fn worth(&self, me: usize) -> i32;
    /// Moves to look at beyond the depth: captures.
    fn loud(&self) -> Vec<Self::Move> {
        Vec::new()
    }
}

struct Search {
    seen: usize,
    most: usize,
}

/// The worth for the side to move; `None` when enough was seen.
fn value<G: Duel>(s: &mut Search, g: &G, depth: i32, mut a: i32, b: i32) -> Option<i32> {
    s.seen += 1;
    if s.seen > s.most {
        return None;
    }
    let me = g.side();
    if g.over() {
        // Sooner is better for the winner, later for the loser.
        let v = g.worth(me);
        return Some(v + v.signum() * (depth + 20));
    }
    let mut best = -WIN * 2;
    let moves = if depth > 0 {
        g.moves()
    } else {
        best = g.worth(me);
        if best >= b || depth <= -4 {
            return Some(best);
        }
        a = a.max(best);
        g.loud()
    };
    for m in moves {
        let mut n = g.clone();
        n.play(m);
        let v = if n.side() == me {
            value(s, &n, depth - 1, a, b)?
        } else {
            -value(s, &n, depth - 1, -b, -a)?
        };
        best = best.max(v);
        a = a.max(v);
        if a >= b {
            break;
        }
    }
    Some(best)
}

/// How well the tablet plays.
#[derive(Debug, Clone, Copy)]
pub struct Skill {
    /// Moves ahead, at most.
    pub depth: i32,
    /// Boards looked at, at most.
    pub boards: usize,
    /// It moves without thinking this many times in ten.
    pub slips: usize,
}

/// The tablet's move, any of the best ones. The game must not be over.
pub fn best<G: Duel>(g: &G, skill: Skill, rng: &mut Rng) -> Option<G::Move> {
    let mut order = g.moves();
    if order.len() < 2 {
        return order.first().copied();
    }
    if rng.chance(skill.slips, 10) {
        return Some(order[rng.below(order.len())]);
    }
    rng.shuffle(&mut order);
    let me = g.side();
    let mut s = Search {
        seen: 0,
        most: skill.boards,
    };
    let mut chosen = order[0];
    for depth in 1..=skill.depth {
        let mut top = -WIN * 2;
        let mut found = None;
        for &m in &order {
            let mut n = g.clone();
            n.play(m);
            let v = if n.side() == me {
                value(&mut s, &n, depth - 1, top, WIN * 2)
            } else {
                value(&mut s, &n, depth - 1, -WIN * 2, -top).map(|v| -v)
            };
            let Some(v) = v else {
                // The best of this round so far is at least as good.
                return Some(found.unwrap_or(chosen));
            };
            if v > top {
                (top, found) = (v, Some(m));
            }
        }
        if let Some(m) = found {
            chosen = m;
            // The best first: more is cut off in the next round.
            if let Some(i) = order.iter().position(|&o| o == m) {
                order[..=i].rotate_right(1);
            }
        }
        if top.abs() >= WIN / 2 {
            break;
        }
    }
    Some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Take one, two or three matches; who takes the last one wins.
    #[derive(Clone)]
    struct Nim(i32, usize);

    impl Duel for Nim {
        type Move = i32;
        fn side(&self) -> usize {
            self.1
        }
        fn moves(&self) -> Vec<i32> {
            (1..=self.0.min(3)).collect()
        }
        fn play(&mut self, m: i32) {
            self.0 -= m;
            self.1 = 1 - self.1;
        }
        fn over(&self) -> bool {
            self.0 == 0
        }
        fn worth(&self, me: usize) -> i32 {
            match self.0 {
                0 if me == self.1 => -WIN,
                0 => WIN,
                _ => 0,
            }
        }
    }

    #[test]
    fn it_leaves_a_number_that_four_goes_into() {
        let skill = Skill {
            depth: 12,
            boards: 100_000,
            slips: 0,
        };
        for n in 1..14 {
            let m = best(&Nim(n, 0), skill, &mut Rng::new(n as u64)).unwrap();
            assert!(n % 4 == 0 || (n - m) % 4 == 0, "{n}: {m}");
        }
        // Out of boards: still a legal move.
        let short = Skill { boards: 3, ..skill };
        assert!((1..=3).contains(&best(&Nim(13, 1), short, &mut Rng::new(1)).unwrap()));
        assert_eq!(best(&Nim(0, 0), skill, &mut Rng::new(1)), None);
    }
}

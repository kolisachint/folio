//! A small seeded random number generator (SplitMix64), so that games and
//! their tests can be repeated. To keep it in a save, store [`Rng::state`].

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rng(u64);

impl Rng {
    /// A seed, or the [`Rng::state`] of an earlier one.
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }
    pub fn state(&self) -> u64 {
        self.0
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// 0 to `n - 1`; 0 when `n` is 0.
    pub fn below(&mut self, n: usize) -> usize {
        (((self.next_u64() >> 32) * n as u64) >> 32) as usize
    }
    /// True `num` times in `den`.
    pub fn chance(&mut self, num: usize, den: usize) -> bool {
        self.below(den) < num
    }
    pub fn shuffle<T>(&mut self, l: &mut [T]) {
        for i in (1..l.len()).rev() {
            l.swap(i, self.below(i + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_the_same_numbers_and_all_of_them_come() {
        let (mut a, mut b) = (Rng::new(7), Rng::new(7));
        let mut seen = [false; 7];
        for _ in 0..200 {
            let n = a.below(7);
            assert_eq!(n, b.below(7));
            seen[n] = true;
        }
        assert_eq!(seen, [true; 7]);
        assert_eq!(Rng::new(a.state()).next_u64(), a.next_u64());
        assert_eq!(a.below(0), 0);
        let mut l = [1, 2, 3, 4, 5];
        a.shuffle(&mut l);
        l.sort_unstable();
        assert_eq!(l, [1, 2, 3, 4, 5]);
    }
}

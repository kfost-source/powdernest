//! Small self-contained PRNG: splitmix64 seeding xoshiro256**.

pub fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Combine two words into a well-mixed seed.
pub fn mix(a: u64, b: u64) -> u64 {
    let mut s = a ^ b.wrapping_mul(0xD6E8_FEB8_6659_FD93).rotate_left(29);
    let x = splitmix(&mut s);
    let mut s2 = x ^ b;
    splitmix(&mut s2)
}

pub struct Rng {
    s: [u64; 4],
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut st = seed;
        let mut s = [0u64; 4];
        for v in s.iter_mut() {
            *v = splitmix(&mut st);
        }
        if s == [0; 4] {
            s[0] = 1;
        }
        Rng { s }
    }

    pub fn next_u64(&mut self) -> u64 {
        let r = self.s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        r
    }

    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    /// Uniform in [a, b] (returns `a` when the interval is empty or inverted).
    pub fn range(&mut self, a: f64, b: f64) -> f64 {
        let u = self.f64();
        if a.is_nan() || b.is_nan() || b <= a {
            return a;
        }
        a + (b - a) * u
    }

    /// Uniform integer in [lo, hi] inclusive.
    pub fn int(&mut self, lo: usize, hi: usize) -> usize {
        let x = self.next_u64();
        if hi <= lo {
            return lo;
        }
        let n = (hi - lo) as u128 + 1;
        lo + ((x as u128 * n) >> 64) as usize
    }

    pub fn chance(&mut self, p: f64) -> bool {
        self.f64() < p
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        let n = v.len();
        for i in (1..n).rev() {
            let j = self.int(0, i);
            v.swap(i, j);
        }
    }

    /// Uniformly distributed unit vector.
    pub fn unit3(&mut self) -> [f64; 3] {
        for _ in 0..64 {
            let v = [
                self.range(-1.0, 1.0),
                self.range(-1.0, 1.0),
                self.range(-1.0, 1.0),
            ];
            let l2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
            if l2 > 0.04 && l2 <= 1.0 {
                let l = l2.sqrt();
                return [v[0] / l, v[1] / l, v[2] / l];
            }
        }
        [1.0, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_values() {
        // xoshiro256** seeded by splitmix64(0): fixed forever.
        let mut g = Rng::new(0);
        let a = g.next_u64();
        let b = g.next_u64();
        let mut h = Rng::new(0);
        assert_eq!((a, b), (h.next_u64(), h.next_u64()));
        assert_ne!(a, b);
        let mut st = 0u64;
        assert_eq!(splitmix(&mut st), 0xE220_A839_7B1D_CDAF);
        for _ in 0..1000 {
            let u = g.f64();
            assert!((0.0..1.0).contains(&u));
            let k = g.int(3, 7);
            assert!((3..=7).contains(&k));
        }
    }
}

//! The engine's own dense bit grid (bits packed along X).

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bits3 {
    pub dims: [usize; 3],
    pub wpr: usize,
    pub d: Vec<u64>,
}

impl Bits3 {
    pub fn new(dims: [usize; 3]) -> Bits3 {
        let wpr = dims[0].div_ceil(64).max(1);
        Bits3 { dims, wpr, d: vec![0; wpr * dims[1] * dims[2]] }
    }

    #[inline]
    pub fn row(&self, y: usize, z: usize) -> usize {
        (z * self.dims[1] + y) * self.wpr
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> bool {
        (self.d[self.row(y, z) + x / 64] >> (x % 64)) & 1 == 1
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, z: usize) {
        let r = self.row(y, z);
        self.d[r + x / 64] |= 1 << (x % 64);
    }

    /// Set cells `lo..hi` (exclusive) of row (y, z).
    #[inline]
    pub fn set_range(&mut self, y: usize, z: usize, lo: usize, hi: usize) {
        if lo >= hi {
            return;
        }
        let r = self.row(y, z);
        let (ws, we) = (lo / 64, (hi - 1) / 64);
        for w in ws..=we {
            let a = if w == ws { lo % 64 } else { 0 };
            let b = if w == we { (hi - 1) % 64 + 1 } else { 64 };
            let mask = if b - a == 64 { u64::MAX } else { ((1u64 << (b - a)) - 1) << a };
            self.d[r + w] |= mask;
        }
    }

    pub fn count(&self) -> u64 {
        self.d.iter().map(|w| w.count_ones() as u64).sum()
    }

    pub fn any(&self) -> bool {
        self.d.iter().any(|w| *w != 0)
    }

    /// Every set cell as (x, y, z), in row order.
    pub fn cells(&self) -> Vec<[u16; 3]> {
        let mut out = Vec::with_capacity(self.count() as usize);
        for z in 0..self.dims[2] {
            for y in 0..self.dims[1] {
                let r = self.row(y, z);
                for i in 0..self.wpr {
                    let mut w = self.d[r + i];
                    while w != 0 {
                        let b = w.trailing_zeros() as usize;
                        out.push([(i * 64 + b) as u16, y as u16, z as u16]);
                        w &= w - 1;
                    }
                }
            }
        }
        out
    }

    /// A stable 64-bit digest of the dimensions and contents.
    pub fn digest(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
            h ^= h >> 29;
        };
        for d in self.dims {
            mix(d as u64);
        }
        for w in &self.d {
            mix(*w);
        }
        h
    }
}

impl Bits3 {
    /// Call `f(x, y, z)` for every set cell.
    #[inline]
    pub fn for_each(&self, mut f: impl FnMut(usize, usize, usize)) {
        for z in 0..self.dims[2] {
            for y in 0..self.dims[1] {
                let r = self.row(y, z);
                for i in 0..self.wpr {
                    let mut w = self.d[r + i];
                    while w != 0 {
                        let b = w.trailing_zeros() as usize;
                        f(i * 64 + b, y, z);
                        w &= w - 1;
                    }
                }
            }
        }
    }

    /// `self[p] |= src[p - off]` for every cell of `src` that lands inside
    /// `self`. The two grids may have different dimensions.
    pub fn or_from(&mut self, src: &Bits3, off: [isize; 3]) {
        let nx = self.dims[0] as isize;
        for sz in 0..src.dims[2] {
            let z = sz as isize + off[2];
            if z < 0 || z >= self.dims[2] as isize {
                continue;
            }
            for sy in 0..src.dims[1] {
                let y = sy as isize + off[1];
                if y < 0 || y >= self.dims[1] as isize {
                    continue;
                }
                let sr = src.row(sy, sz);
                let dr = self.row(y as usize, z as usize);
                for i in 0..src.wpr {
                    let mut w = src.d[sr + i];
                    if w == 0 {
                        continue;
                    }
                    // bit b of this word goes to x = i*64 + b + off[0]
                    let mut base = i as isize * 64 + off[0];
                    if base >= nx || base <= -64 {
                        continue;
                    }
                    if base < 0 {
                        w >>= (-base) as u32;
                        base = 0;
                    }
                    let wi = base as usize / 64;
                    let sh = (base as usize % 64) as u32;
                    let room = nx as usize - base as usize;
                    if room < 64 {
                        w &= (1u64 << room) - 1;
                    }
                    self.d[dr + wi] |= w << sh;
                    if sh != 0 && wi + 1 < self.wpr {
                        self.d[dr + wi + 1] |= w >> (64 - sh);
                    }
                }
            }
        }
    }
}

impl Bits3 {
    /// Is there a cell `p` with `self[p]` and `other[p + off]` both set?
    pub fn and_any_offset(&self, other: &Bits3, off: [isize; 3]) -> bool {
        let onx = other.dims[0] as isize;
        for z in 0..self.dims[2] {
            let oz = z as isize + off[2];
            if oz < 0 || oz >= other.dims[2] as isize {
                continue;
            }
            for y in 0..self.dims[1] {
                let oy = y as isize + off[1];
                if oy < 0 || oy >= other.dims[1] as isize {
                    continue;
                }
                let sr = self.row(y, z);
                let or = other.row(oy as usize, oz as usize);
                for i in 0..self.wpr {
                    let w = self.d[sr + i];
                    if w == 0 {
                        continue;
                    }
                    // bits of `other` at x = i*64 + off[0] .. +64
                    let base = i as isize * 64 + off[0];
                    if base >= onx || base <= -64 {
                        continue;
                    }
                    let fetch = |wi: isize| -> u64 {
                        if wi < 0 || wi as usize >= other.wpr {
                            0
                        } else {
                            other.d[or + wi as usize]
                        }
                    };
                    let wi = base.div_euclid(64);
                    let sh = base.rem_euclid(64) as u32;
                    let mut o = fetch(wi) >> sh;
                    if sh != 0 {
                        o |= fetch(wi + 1) << (64 - sh);
                    }
                    if w & o != 0 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// OR of this grid moved by `0..=k` cells along `axis` in direction
    /// `sign` (cells moved outside are dropped).
    fn sweep(&self, axis: usize, k: usize, sign: isize) -> Bits3 {
        let mut acc = self.clone();
        let mut have = 0usize;
        while have < k {
            let step = (have + 1).min(k - have);
            let tmp = acc.clone();
            let mut off = [0isize; 3];
            off[axis] = sign * step as isize;
            acc.or_from(&tmp, off);
            have += step;
        }
        acc
    }

    /// Dilate in place by a cube of radius `cube` joined with an axis cross
    /// of radius `cross` (no padding is added: cells pushed outside are lost).
    pub fn dilate_cube_cross(&self, cube: usize, cross: usize) -> Bits3 {
        let mut out = self.clone();
        for axis in 0..3 {
            let mut d = out.sweep(axis, cube, 1);
            let b = out.sweep(axis, cube, -1);
            for (x, y) in d.d.iter_mut().zip(&b.d) {
                *x |= *y;
            }
            out = d;
        }
        if cross > cube {
            for axis in 0..3 {
                for sign in [1isize, -1] {
                    let s = self.sweep(axis, cross, sign);
                    for (x, y) in out.d.iter_mut().zip(&s.d) {
                        *x |= *y;
                    }
                }
            }
        }
        out
    }
}

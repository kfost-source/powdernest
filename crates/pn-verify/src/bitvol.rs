//! Dense bit volumes for small windows of the voxel grid, with the shift,
//! dilation and shadow operations the verifier's checks are built from.
//!
//! Bits are packed along X: row (y, z) is `wpr` consecutive words.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitVol {
    pub nx: usize,
    pub ny: usize,
    pub nz: usize,
    pub wpr: usize,
    pub d: Vec<u64>,
}

impl BitVol {
    pub fn new(nx: usize, ny: usize, nz: usize) -> BitVol {
        let wpr = nx.div_ceil(64).max(1);
        BitVol { nx, ny, nz, wpr, d: vec![0u64; wpr * ny * nz] }
    }

    #[inline]
    pub fn row_index(&self, y: usize, z: usize) -> usize {
        (z * self.ny + y) * self.wpr
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> bool {
        let r = self.row_index(y, z);
        (self.d[r + x / 64] >> (x % 64)) & 1 == 1
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, z: usize) {
        let r = self.row_index(y, z);
        self.d[r + x / 64] |= 1u64 << (x % 64);
    }

    pub fn any(&self) -> bool {
        self.d.iter().any(|w| *w != 0)
    }

    pub fn count(&self) -> u64 {
        self.d.iter().map(|w| w.count_ones() as u64).sum()
    }

    pub fn intersects(&self, o: &BitVol) -> bool {
        debug_assert_eq!((self.nx, self.ny, self.nz), (o.nx, o.ny, o.nz));
        self.d.iter().zip(&o.d).any(|(a, b)| a & b != 0)
    }

    pub fn or_assign(&mut self, o: &BitVol) {
        for (a, b) in self.d.iter_mut().zip(&o.d) {
            *a |= *b;
        }
    }

    pub fn and_assign(&mut self, o: &BitVol) {
        for (a, b) in self.d.iter_mut().zip(&o.d) {
            *a &= *b;
        }
    }

    fn mask_tail(&mut self) {
        let rem = self.nx % 64;
        if rem == 0 || self.nx == 0 {
            return;
        }
        let mask = (1u64 << rem) - 1;
        let wpr = self.wpr;
        for r in 0..self.ny * self.nz {
            self.d[r * wpr + wpr - 1] &= mask;
        }
    }

    /// OR a 64-bit word into row (y, z) so that its bit 0 lands at X = `off`.
    /// Bits falling outside `0..nx` are dropped.
    #[inline]
    pub fn or_word(&mut self, y: usize, z: usize, off: i64, w: u64) {
        if w == 0 || off <= -64 || off >= self.nx as i64 {
            return;
        }
        let r = self.row_index(y, z);
        let (w, off) = if off < 0 { (w >> (-off) as u32, 0usize) } else { (w, off as usize) };
        let wi = off / 64;
        let sh = (off % 64) as u32;
        let last = self.wpr - 1;
        let tail = self.nx % 64;
        let tail_mask = if tail == 0 { u64::MAX } else { (1u64 << tail) - 1 };
        let mut lo = w << sh;
        if wi == last {
            lo &= tail_mask;
        }
        self.d[r + wi] |= lo;
        if sh != 0 && wi + 1 <= last {
            let mut hi = w >> (64 - sh);
            if wi + 1 == last {
                hi &= tail_mask;
            }
            self.d[r + wi + 1] |= hi;
        }
    }

    /// `self[p] |= src[p - delta * e_axis]`: OR in a copy of `src` moved by
    /// `delta` cells along `axis`.
    pub fn shift_or(&mut self, src: &BitVol, axis: usize, delta: isize) {
        debug_assert_eq!((self.nx, self.ny, self.nz), (src.nx, src.ny, src.nz));
        let wpr = self.wpr;
        match axis {
            0 => {
                if delta.unsigned_abs() >= self.nx {
                    return;
                }
                let words = (delta.unsigned_abs()) / 64;
                let bits = (delta.unsigned_abs() % 64) as u32;
                for r in 0..self.ny * self.nz {
                    let base = r * wpr;
                    if delta >= 0 {
                        for i in (words..wpr).rev() {
                            let mut v = src.d[base + i - words] << bits;
                            if bits != 0 && i > words {
                                v |= src.d[base + i - words - 1] >> (64 - bits);
                            }
                            self.d[base + i] |= v;
                        }
                    } else {
                        for i in 0..wpr - words {
                            let mut v = src.d[base + i + words] >> bits;
                            if bits != 0 && i + words + 1 < wpr {
                                v |= src.d[base + i + words + 1] << (64 - bits);
                            }
                            self.d[base + i] |= v;
                        }
                    }
                }
                self.mask_tail();
            }
            1 => {
                let n = self.ny as isize;
                if delta.abs() >= n {
                    return;
                }
                for z in 0..self.nz {
                    for y in 0..self.ny {
                        let sy = y as isize - delta;
                        if sy < 0 || sy >= n {
                            continue;
                        }
                        let a = self.row_index(y, z);
                        let b = src.row_index(sy as usize, z);
                        for i in 0..wpr {
                            self.d[a + i] |= src.d[b + i];
                        }
                    }
                }
            }
            _ => {
                let n = self.nz as isize;
                if delta.abs() >= n {
                    return;
                }
                let plane = self.ny * wpr;
                for z in 0..self.nz {
                    let sz = z as isize - delta;
                    if sz < 0 || sz >= n {
                        continue;
                    }
                    let a = z * plane;
                    let b = sz as usize * plane;
                    for i in 0..plane {
                        self.d[a + i] |= src.d[b + i];
                    }
                }
            }
        }
    }

    /// OR of `self` moved by 0..=k cells along `axis` in direction `sign`.
    fn sweep(&self, axis: usize, k: usize, sign: isize) -> BitVol {
        let mut acc = self.clone();
        let mut have = 0usize;
        while have < k {
            let step = (have + 1).min(k - have);
            let tmp = acc.clone();
            acc.shift_or(&tmp, axis, sign * step as isize);
            have += step;
        }
        acc
    }

    /// Dilate along one axis by a segment of radius `r`. With `punctured`
    /// the zero offset is excluded: the result holds cells at distance
    /// `1..=r` from a set cell along the axis, but not the set cells
    /// themselves (unless reached from another set cell).
    pub fn dilate(&self, axis: usize, r: usize, punctured: bool) -> BitVol {
        if punctured {
            let mut out = BitVol::new(self.nx, self.ny, self.nz);
            if r == 0 {
                return out;
            }
            let mut f = BitVol::new(self.nx, self.ny, self.nz);
            f.shift_or(self, axis, 1);
            let mut b = BitVol::new(self.nx, self.ny, self.nz);
            b.shift_or(self, axis, -1);
            out.or_assign(&f.sweep(axis, r - 1, 1));
            out.or_assign(&b.sweep(axis, r - 1, -1));
            out
        } else {
            let mut out = self.sweep(axis, r, 1);
            out.or_assign(&self.sweep(axis, r, -1));
            out
        }
    }

    /// The shadow of the set cells along `axis`.
    ///
    /// With `toward_negative`, a cell is in the result if a set cell lies
    /// further along +axis on the same line (strictly further when `strict`,
    /// or at the same position too when not). Otherwise the mirror image.
    pub fn shadow(&self, axis: usize, toward_negative: bool, strict: bool) -> BitVol {
        let mut out = BitVol::new(self.nx, self.ny, self.nz);
        let wpr = self.wpr;
        match axis {
            0 => {
                for r in 0..self.ny * self.nz {
                    let base = r * wpr;
                    if toward_negative {
                        // everything below the highest set bit
                        let mut top: Option<usize> = None;
                        for i in (0..wpr).rev() {
                            let w = self.d[base + i];
                            if w != 0 {
                                top = Some(i * 64 + 63 - w.leading_zeros() as usize);
                                break;
                            }
                        }
                        if let Some(h) = top {
                            let end = if strict { h } else { h + 1 }; // bits [0, end)
                            fill_bits(&mut out.d[base..base + wpr], 0, end);
                        }
                    } else {
                        let mut bot: Option<usize> = None;
                        for i in 0..wpr {
                            let w = self.d[base + i];
                            if w != 0 {
                                bot = Some(i * 64 + w.trailing_zeros() as usize);
                                break;
                            }
                        }
                        if let Some(l) = bot {
                            let start = if strict { l + 1 } else { l };
                            fill_bits(&mut out.d[base..base + wpr], start, self.nx);
                        }
                    }
                }
                out.mask_tail();
            }
            1 => {
                let mut acc = vec![0u64; wpr];
                for z in 0..self.nz {
                    acc.iter_mut().for_each(|w| *w = 0);
                    for step in 0..self.ny {
                        let y = if toward_negative { self.ny - 1 - step } else { step };
                        let a = self.row_index(y, z);
                        for i in 0..wpr {
                            if strict {
                                out.d[a + i] = acc[i];
                                acc[i] |= self.d[a + i];
                            } else {
                                acc[i] |= self.d[a + i];
                                out.d[a + i] = acc[i];
                            }
                        }
                    }
                }
            }
            _ => {
                let plane = self.ny * wpr;
                let mut acc = vec![0u64; plane];
                for step in 0..self.nz {
                    let z = if toward_negative { self.nz - 1 - step } else { step };
                    let a = z * plane;
                    for i in 0..plane {
                        if strict {
                            out.d[a + i] = acc[i];
                            acc[i] |= self.d[a + i];
                        } else {
                            acc[i] |= self.d[a + i];
                            out.d[a + i] = acc[i];
                        }
                    }
                }
            }
        }
        out
    }

    /// The sub-box at the origin with the given dimensions.
    pub fn crop(&self, nx: usize, ny: usize, nz: usize) -> BitVol {
        let mut out = BitVol::new(nx, ny, nz);
        let w = out.wpr.min(self.wpr);
        for z in 0..nz.min(self.nz) {
            for y in 0..ny.min(self.ny) {
                let a = out.row_index(y, z);
                let b = self.row_index(y, z);
                out.d[a..a + w].copy_from_slice(&self.d[b..b + w]);
            }
        }
        out.mask_tail();
        out
    }

    /// Call `f(x, y, z)` for every set cell.
    pub fn for_each_set(&self, mut f: impl FnMut(usize, usize, usize)) {
        for z in 0..self.nz {
            for y in 0..self.ny {
                let base = self.row_index(y, z);
                for i in 0..self.wpr {
                    let mut w = self.d[base + i];
                    while w != 0 {
                        let b = w.trailing_zeros() as usize;
                        f(i * 64 + b, y, z);
                        w &= w - 1;
                    }
                }
            }
        }
    }

    /// Inclusive bounding box of the set cells.
    pub fn bbox(&self) -> Option<([usize; 3], [usize; 3])> {
        let mut lo = [usize::MAX; 3];
        let mut hi = [0usize; 3];
        let mut found = false;
        for z in 0..self.nz {
            for y in 0..self.ny {
                let base = self.row_index(y, z);
                for i in 0..self.wpr {
                    let w = self.d[base + i];
                    if w != 0 {
                        found = true;
                        let a = i * 64 + w.trailing_zeros() as usize;
                        let b = i * 64 + 63 - w.leading_zeros() as usize;
                        lo[0] = lo[0].min(a);
                        hi[0] = hi[0].max(b);
                        lo[1] = lo[1].min(y);
                        hi[1] = hi[1].max(y);
                        lo[2] = lo[2].min(z);
                        hi[2] = hi[2].max(z);
                    }
                }
            }
        }
        found.then_some((lo, hi))
    }
}

/// Set bits `[start, end)` in a multi-word row.
fn fill_bits(row: &mut [u64], start: usize, end: usize) {
    let end = end.min(row.len() * 64);
    if start >= end {
        return;
    }
    let (ws, we) = (start / 64, (end - 1) / 64);
    for (i, w) in row.iter_mut().enumerate().take(we + 1).skip(ws) {
        let lo = if i == ws { start % 64 } else { 0 };
        let hi = if i == we { (end - 1) % 64 + 1 } else { 64 };
        let mask = if hi - lo == 64 { u64::MAX } else { ((1u64 << (hi - lo)) - 1) << lo };
        *w |= mask;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    fn random_vol(nx: usize, ny: usize, nz: usize, seed: &mut u64, density: u64) -> BitVol {
        let mut v = BitVol::new(nx, ny, nz);
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    if rng(seed) % 1000 < density {
                        v.set(x, y, z);
                    }
                }
            }
        }
        v
    }

    #[test]
    fn dilate_matches_brute_force() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        for &(nx, ny, nz) in &[(70usize, 9usize, 7usize), (130, 5, 6), (17, 20, 11)] {
            for axis in 0..3 {
                for &r in &[0usize, 1, 2, 5, 9] {
                    for &punct in &[false, true] {
                        let v = random_vol(nx, ny, nz, &mut seed, 15);
                        let d = v.dilate(axis, r, punct);
                        let n = [nx, ny, nz];
                        for z in 0..nz {
                            for y in 0..ny {
                                for x in 0..nx {
                                    let p = [x as isize, y as isize, z as isize];
                                    let mut want = false;
                                    for k in -(r as isize)..=(r as isize) {
                                        if punct && k == 0 {
                                            continue;
                                        }
                                        let mut q = p;
                                        q[axis] += k;
                                        if q[axis] < 0 || q[axis] >= n[axis] as isize {
                                            continue;
                                        }
                                        if v.get(q[0] as usize, q[1] as usize, q[2] as usize) {
                                            want = true;
                                        }
                                    }
                                    assert_eq!(d.get(x, y, z), want, "axis {axis} r {r} punct {punct} at {x},{y},{z}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shadow_matches_brute_force() {
        let mut seed = 0xfeed_beef_0000_0001u64;
        for &(nx, ny, nz) in &[(70usize, 6usize, 5usize), (129, 4, 4), (9, 12, 10)] {
            for axis in 0..3 {
                for &neg in &[false, true] {
                    for &strict in &[false, true] {
                        let v = random_vol(nx, ny, nz, &mut seed, 20);
                        let s = v.shadow(axis, neg, strict);
                        let n = [nx, ny, nz];
                        for z in 0..nz {
                            for y in 0..ny {
                                for x in 0..nx {
                                    let p = [x, y, z];
                                    let mut want = false;
                                    for k in 0..n[axis] {
                                        let ok = if neg {
                                            if strict { k > p[axis] } else { k >= p[axis] }
                                        } else if strict {
                                            k < p[axis]
                                        } else {
                                            k <= p[axis]
                                        };
                                        if !ok {
                                            continue;
                                        }
                                        let mut q = p;
                                        q[axis] = k;
                                        if v.get(q[0], q[1], q[2]) {
                                            want = true;
                                        }
                                    }
                                    assert_eq!(s.get(x, y, z), want, "axis {axis} neg {neg} strict {strict} at {x},{y},{z}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn or_word_places_and_clips() {
        let mut v = BitVol::new(100, 1, 1);
        v.or_word(0, 0, -3, 0b1111);
        assert!(v.get(0, 0, 0) && !v.get(1, 0, 0));
        v.or_word(0, 0, 62, 0b111);
        assert!(v.get(62, 0, 0) && v.get(63, 0, 0) && v.get(64, 0, 0) && !v.get(65, 0, 0));
        v.or_word(0, 0, 98, u64::MAX);
        assert!(v.get(98, 0, 0) && v.get(99, 0, 0));
        assert_eq!(v.count(), 1 + 3 + 2);
        assert_eq!(v.d[1] >> 36, 0, "bits beyond nx must stay clear");
    }
}

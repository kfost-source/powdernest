//! Direct placement search for jobs made of many small parts.
//!
//! The FFT search in `pack.rs` transforms the whole build for every part,
//! whatever the size of the part. When every part is small that is mostly
//! wasted: placing a part changes the grid only next to it, and a small mask
//! can be tested against the grid directly.
//!
//! This module keeps the search fields up to date next to each placed part:
//!
//! * **keep-out runs**: one bit per cell and level `j`, set when any of the
//!   `2^j` cells starting there along X is keep-out. A row of a part's mask
//!   is a few runs of cells, and two overlapping power-of-two runs cover any
//!   run, so 64 positions are tested against one mask row with one or two
//!   word operations. A word stops as soon as all its positions are blocked.
//! * **distance prefix sums** along X of the capped L1 distance to the
//!   nearest part, wall or floor, so the proximity of a mask row costs two
//!   look-ups.
//!
//! The search then returns the best position over the whole grid under the
//! same score as the FFT search (mean distance plus height term plus noise),
//! computed from integers. It is exact, not a heuristic: a position is only
//! skipped when a lower bound of its score, evaluated with the same rounding,
//! is above the score of a position already found. The height term grows with
//! Z, so the scan of an orientation ends a little above the first free
//! layers. The result does not depend on the number of threads.

use crate::bits::Bits3;
use rayon::prelude::*;
use std::sync::atomic::{AtomicU32, Ordering};

/// Longest run level kept: `2^5 = 32` cells. Longer runs use more probes.
const LEVELS: usize = 6;
/// Runs summed between two checks of the bound.
const CHUNK: usize = 8;
/// Starting sum of a blocked position: above any real sum.
const BLOCKED: u32 = 1 << 30;

/// One orientation of a part, prepared for direct tests.
pub struct Shape {
    pub dims: [usize; 3],
    pub ncells: u32,
    /// (level, dx, dy, dz): keep-out runs whose union covers the mask.
    probes: Vec<(u8, u16, u16, u16)>,
    /// (x0, x1, dy, dz): the mask as runs of cells `x0..x1`.
    runs: Vec<[u16; 4]>,
    /// For each run, a lower bound of the distance sum over this run and
    /// all later ones at any free position; first for positions out of reach
    /// of every wall and the floor, then for all positions.
    rest: [Vec<u32>; 2],
}

impl Shape {
    /// `clear`: every cell at an L1 distance of at most this from another
    /// part is keep-out, so a free mask cell is farther away than that.
    pub fn new(mask: &Bits3, clear: usize, dmax: u8) -> Shape {
        let d = mask.dims;
        // `CHUNK` runs must sum to less than 2^16.
        let longest = (u16::MAX as usize / (CHUNK * dmax.max(1) as usize)).max(1);
        let mut runs: Vec<[u16; 4]> = Vec::new();
        for z in 0..d[2] {
            for y in 0..d[1] {
                let mut x = 0;
                while x < d[0] {
                    if !mask.get(x, y, z) {
                        x += 1;
                        continue;
                    }
                    let x0 = x;
                    while x < d[0] && x - x0 < longest && mask.get(x, y, z) {
                        x += 1;
                    }
                    runs.push([x0 as u16, x as u16, y as u16, z as u16]);
                }
            }
        }
        // Depth of each cell: L1 distance to the nearest cell outside the
        // mask. On the way from a cell to another part, the last cell of the
        // mask is at least `depth - 1` steps in, and it is farther than
        // `clear` from the part.
        let mut depth = vec![0u8; d[0] * d[1] * d[2]];
        mask.for_each(|x, y, z| depth[(z * d[1] + y) * d[0] + x] = [x + 1, d[0] - x, y + 1, d[1] - y, z + 1, d[2] - z].into_iter().min().unwrap().min(255) as u8);
        l1_rows(&mut depth, d[0]);
        l1_across(&mut depth, d[0], d[0] * d[1]);
        l1_across(&mut depth, d[0] * d[1], usize::MAX);
        let bound = |r: &[u16; 4], walls: bool| -> u32 {
            let (y, z) = (r[2] as usize, r[3] as usize);
            let side = (y + 1).min(d[1] - y).min(z + 1);
            (r[0] as usize..r[1] as usize)
                .map(|x| {
                    let near = (depth[(z * d[1] + y) * d[0] + x] as usize + clear).min(dmax as usize);
                    (if walls { near.min(side).min(x + 1).min(d[0] - x) } else { near }) as u32
                })
                .sum()
        };
        // A stride spreads the runs looked at first over the whole part.
        let n = runs.len();
        let mut stride = (n as f64 * 0.618) as usize | 1;
        while gcd(stride, n.max(1)) != 1 {
            stride += 2;
        }
        let runs: Vec<[u16; 4]> = (0..n).map(|i| runs[(i * stride + n / 2) % n]).collect();
        let rest = [false, true].map(|walls| {
            let mut rest: Vec<u32> = runs.iter().map(|r| bound(r, walls)).collect();
            for i in (0..n.saturating_sub(1)).rev() {
                rest[i] += rest[i + 1];
            }
            rest
        });
        let mut cover: Vec<(u8, u16, u16, u16)> = Vec::new();
        for r in &runs {
            let len = (r[1] - r[0]) as usize;
            let j = (usize::BITS - 1 - len.leading_zeros()).min(LEVELS as u32 - 1) as usize;
            let w = 1usize << j;
            let mut x = 0;
            while x + w < len {
                cover.push((j as u8, r[0] + x as u16, r[2], r[3]));
                x += w;
            }
            cover.push((j as u8, r[1] - w as u16, r[2], r[3]));
        }
        // Long runs block the most positions, so they go first (the sort is
        // stable and keeps the spread-out order within a level).
        cover.sort_by_key(|p| std::cmp::Reverse(p.0));
        Shape { dims: d, ncells: mask.count() as u32, probes: cover, runs, rest }
    }
}

/// Settle L1 distances along each row of `n` cells.
fn l1_rows(d: &mut [u8], n: usize) {
    for row in d.chunks_mut(n) {
        let mut v = u8::MAX;
        for c in row.iter_mut() {
            v = v.saturating_add(1).min(*c);
            *c = v;
        }
        for c in row.iter_mut().rev() {
            v = v.saturating_add(1).min(*c);
            *c = v;
        }
    }
}

/// Settle L1 distances between consecutive slices of `n` cells, separately
/// for each block of `block` cells.
fn l1_across(d: &mut [u8], n: usize, block: usize) {
    for d in d.chunks_mut(block) {
        let m = d.len() / n;
        for i in 1..m {
            let (a, b) = d.split_at_mut(i * n);
            step(&a[(i - 1) * n..], &mut b[..n]);
        }
        for i in (1..m).rev() {
            let (a, b) = d.split_at_mut(i * n);
            step(&b[..n], &mut a[(i - 1) * n..]);
        }
    }
    fn step(from: &[u8], to: &mut [u8]) {
        for (t, f) in to.iter_mut().zip(from) {
            *t = (*t).min(f.saturating_add(1));
        }
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// What the search needs to know about a position's score besides distance.
pub struct Score<'a> {
    /// Height term by the layer just above the part; must not decrease.
    pub zterm: &'a (dyn Fn(usize) -> f32 + Sync),
    /// Extra term, at least zero, by position index.
    pub noise: Option<&'a (dyn Fn(usize) -> f32 + Sync)>,
    /// No part may rise above this many layers.
    pub top: usize,
}

/// The search fields of one packing state.
#[derive(Clone, PartialEq)]
pub struct Fields {
    g: [usize; 3],
    dmax: u8,
    /// Words per row, including padding that reads as blocked.
    stride: usize,
    /// Level `j` occupies `j * level .. (j + 1) * level`.
    level: usize,
    blocked: Vec<u64>,
    /// One bit per word of `blocked`: all 64 cells are blocked. Level `j`
    /// starts at word `j * solid_level`.
    solid: Vec<u64>,
    solid_level: usize,
    dist: Vec<u8>,
    /// `pre[row * (g0 + 1) + x]`: sum of `dist` over the cells before `x`,
    /// modulo 2^16 (`CHUNK` runs never reach that). Padded at the end so that
    /// 64 entries can be read from any position a part can take.
    pre: Vec<u16>,
    /// The boxes (low corner, high corner) that any change since `build` was
    /// confined to, one per added part.
    pub changes: Vec<[[usize; 3]; 2]>,
}

impl Fields {
    /// Bytes needed per grid cell.
    pub const BYTES_PER_CELL: f64 = 1.0 + 2.0 + LEVELS as f64 / 8.0 * 1.55;

    /// Fields of the given state. `max_dim`: longest X extent of any mask.
    pub fn build(g: [usize; 3], keep: &[u16], occ: &[u8], dmax: u8, max_dim: usize) -> Fields {
        let stride = (g[0] + max_dim).div_ceil(64) + 1;
        let level = stride * g[1] * g[2];
        let solid_level = level.div_ceil(64) + 3;
        let mut f = Fields { g, dmax, stride, level, blocked: vec![u64::MAX; level * LEVELS], solid: vec![u64::MAX; solid_level * LEVELS], solid_level, dist: vec![dmax; g[0] * g[1] * g[2]], pre: vec![0; (g[0] + 1) * g[1] * g[2] + max_dim + 64], changes: Vec::new() };
        for z in 0..g[2] {
            for y in 0..g[1] {
                let row = z * g[1] + y;
                let src = &keep[row * g[0]..(row + 1) * g[0]];
                let dst = &mut f.blocked[row * stride..(row + 1) * stride];
                for (x, k) in src.iter().enumerate() {
                    if *k == 0 {
                        dst[x / 64] &= !(1 << (x % 64));
                    }
                }
                f.widen(row);
            }
        }
        let plane = g[0] * g[1];
        f.dist.par_chunks_mut(plane).enumerate().for_each(|(z, d)| {
            for (i, v) in d.iter_mut().enumerate() {
                let (x, y) = (i % g[0], i / g[0]);
                *v = if occ[z * plane + i] != 0 { 0 } else { (x + 1).min(g[0] - x).min(y + 1).min(g[1] - y).min(z + 1).min(dmax as usize) as u8 };
            }
            l1_rows(d, g[0]);
            l1_across(d, g[0], usize::MAX);
        });
        l1_across(&mut f.dist, plane, usize::MAX);
        f.pre[..(g[0] + 1) * g[1] * g[2]].par_chunks_mut(g[0] + 1).zip(f.dist.par_chunks(g[0])).with_min_len(256).for_each(|(p, d)| {
            for x in 0..g[0] {
                p[x + 1] = p[x].wrapping_add(d[x] as u16);
            }
        });
        f
    }

    /// Recompute the run levels and the all-blocked bits of one row from its
    /// lowest level.
    fn widen(&mut self, row: usize) {
        for j in 1..LEVELS {
            let s = 1u32 << (j - 1);
            let (lo, hi) = self.blocked.split_at_mut(j * self.level);
            let src = &lo[(j - 1) * self.level + row * self.stride..][..self.stride];
            let dst = &mut hi[row * self.stride..][..self.stride];
            for w in 0..self.stride {
                let next = if w + 1 < self.stride { src[w + 1] } else { u64::MAX };
                dst[w] = src[w] | src[w] >> s | next << (64 - s);
            }
        }
        for j in 0..LEVELS {
            let first = row * self.stride;
            for w in first..first + self.stride {
                let full = self.blocked[j * self.level + w] == u64::MAX;
                let s = &mut self.solid[j * self.solid_level + w / 64];
                *s = *s & !(1 << (w % 64)) | (full as u64) << (w % 64);
            }
        }
    }

    /// Account for a part placed at `q`. `dil` is its mask grown by the
    /// keep-out element, padded by `r` cells on every side.
    pub fn add(&mut self, mask: &Bits3, dil: &Bits3, r: usize, q: [u16; 3]) {
        let g = self.g;
        for dz in 0..dil.dims[2] {
            let z = (q[2] as usize + dz).wrapping_sub(r);
            if z >= g[2] {
                continue;
            }
            for dy in 0..dil.dims[1] {
                let y = (q[1] as usize + dy).wrapping_sub(r);
                if y >= g[1] {
                    continue;
                }
                let row = z * g[1] + y;
                let dst = &mut self.blocked[row * self.stride..][..self.stride];
                for (i, w) in dil.d[dil.row(dy, dz)..][..dil.wpr].iter().enumerate() {
                    // bit b goes to x = q + 64 i + b - r; bits left of the
                    // grid drop out, bits right of it land in the padding
                    let at = (q[0] as usize + 64 * i) as isize - r as isize;
                    let (wi, s) = (at.div_euclid(64), at.rem_euclid(64) as u32);
                    for (k, v) in [(wi, w << s), (wi + 1, if s == 0 { 0 } else { w >> (64 - s) })] {
                        if k >= 0 && (k as usize) < dst.len() {
                            dst[k as usize] |= v;
                        }
                    }
                }
                self.widen(row);
            }
        }
        let p = [q[0] as usize, q[1] as usize, q[2] as usize];
        let c = self.dmax as usize;
        let lo = [0, 1, 2].map(|a| p[a].saturating_sub(c));
        let hi = [0, 1, 2].map(|a| (p[a] + mask.dims[a] + c).min(g[a]));
        // Distance to the new part alone, inside the box it can reach.
        let n = [0, 1, 2].map(|a| hi[a] - lo[a]);
        let at = [0, 1, 2].map(|a| p[a] - lo[a]);
        let plane = n[0] * n[1];
        let mut own = vec![self.dmax; plane * n[2]];
        mask.for_each(|x, y, z| own[((at[2] + z) * n[1] + at[1] + y) * n[0] + at[0] + x] = 0);
        for z in at[2]..at[2] + mask.dims[2] {
            l1_rows(&mut own[z * plane + at[1] * n[0]..][..mask.dims[1] * n[0]], n[0]);
            l1_across(&mut own[z * plane..][..plane], n[0], usize::MAX);
        }
        l1_across(&mut own, plane, usize::MAX);
        for (i, own) in own.chunks(n[0]).enumerate() {
            let row = (lo[2] + i / n[1]) * g[1] + lo[1] + i % n[1];
            let d = &mut self.dist[row * g[0] + lo[0]..][..n[0]];
            let mut closer = false;
            for (d, o) in d.iter().zip(own) {
                closer |= o < d;
            }
            if !closer {
                continue;
            }
            let pre = &mut self.pre[row * (g[0] + 1) + lo[0]..(row + 1) * (g[0] + 1)];
            let old_end = pre[n[0]];
            for x in 0..n[0] {
                d[x] = d[x].min(own[x]);
                pre[x + 1] = pre[x].wrapping_add(d[x] as u16);
            }
            let less = old_end.wrapping_sub(pre[n[0]]);
            for v in &mut pre[n[0] + 1..] {
                *v = v.wrapping_sub(less);
            }
        }
        self.changes.push([[0, 1, 2].map(|a| lo[a].min(p[a].saturating_sub(r))), [0, 1, 2].map(|a| hi[a].max((p[a] + mask.dims[a] + r).min(g[a])))]);
    }

    /// The best free position of one orientation that `accept` agrees to:
    /// lowest score, then lowest index. `shared` holds the lowest score any
    /// orientation has reached; positions above it are skipped.
    ///
    /// `scan` carries what is known about this orientation from the previous
    /// copy. It stays valid while parts are only added: positions then only
    /// become blocked, a position `accept` turned down stays so, and
    /// distances change only inside `changes`.
    pub fn best<A>(&self, sh: &Shape, score: &Score, shared: &AtomicU32, scan: &mut Scan, accept: &dyn Fn([u16; 3]) -> Option<A>) -> Option<(f32, usize, A)> {
        let (g, p) = (self.g, sh.dims);
        let top = g[2].min(score.top);
        if p[0] > g[0] || p[1] > g[1] || p[2] > top || sh.runs.is_empty() {
            return None;
        }
        let inv = 1.0 / sh.ncells.max(1) as f32;
        let probes: Vec<(usize, u32)> = sh
            .probes
            .iter()
            .map(|&(j, dx, dy, dz)| (j as usize * self.level + (dz as usize * g[1] + dy as usize) * self.stride + dx as usize / 64, dx as u32 % 64))
            .collect();
        let runs: Vec<(usize, usize)> = sh
            .runs
            .iter()
            .map(|r| {
                let row = (r[3] as usize * g[1] + r[2] as usize) * (g[0] + 1);
                (row + r[0] as usize, row + r[1] as usize)
            })
            .collect();
        let limit = || f32::from_bits(shared.load(Ordering::Relaxed));
        // Is any position of a layer still worth a look?
        let layer = |z: usize| -> Option<f32> {
            let zt = (score.zterm)(z + p[2]);
            (sh.rest[1][0] as f32 * inv + zt <= limit()).then_some(zt)
        };
        // Of the positions `cand` of the word at `at`, those that are free.
        let free = |at: usize, cand: u64| -> u64 {
            let mut full = !cand;
            for &(o, s) in &probes {
                let c = &self.blocked[at + o..at + o + 2];
                full |= c[0] >> s | (c[1] << 1) << (63 - s);
                if full == u64::MAX {
                    break;
                }
            }
            !full
        };
        let mut found: Option<(f32, usize, A)> = None;
        // Look at the free positions of a word; returns those to keep.
        let mut visit = |at: usize, zt: f32, open: u64, trapped: &mut bool| -> Open {
            let (row, w) = (at / self.stride, at % self.stride);
            let base = row * (g[0] + 1) + w * 64;
            let (x, y, z, c) = (w * 64, row % g[1], row / g[1], self.dmax as usize);
            let inside = x + 1 >= c && x + 63 + p[0] + c <= g[0] + 1 && y + 1 >= c && y + p[1] + c <= g[1] + 1 && z + 1 >= c;
            let rest = &sh.rest[!inside as usize];
            // Distance sums of all 64 positions at once, a few runs at a
            // time, until even the lowest free one is out of reach. Blocked
            // positions start so high that they never count.
            if rest[0] as f32 * inv + zt > limit() {
                return Open { at: at as u32, least: rest[0], bits: open };
            }
            let mut sums = [0u32; 64];
            for (i, s) in sums.iter_mut().enumerate() {
                *s = if open >> i & 1 == 0 { BLOCKED } else { 0 };
            }
            let mut least = 0;
            for (rs, rest) in runs.chunks(CHUNK).zip(rest.chunks(CHUNK)) {
                if (least + rest[0]) as f32 * inv + zt > limit() {
                    return Open { at: at as u32, least: least + rest[0], bits: open };
                }
                let mut acc = [0u16; 64];
                for &(a, b) in rs {
                    let (a, b) = (&self.pre[base + a..][..64], &self.pre[base + b..][..64]);
                    for i in 0..64 {
                        acc[i] = acc[i].wrapping_add(b[i].wrapping_sub(a[i]));
                    }
                }
                for i in 0..64 {
                    sums[i] += acc[i] as u32;
                }
                least = sums.iter().fold(BLOCKED, |m, s| m.min(*s));
            }
            let mut keep = open;
            let mut left = open;
            while left != 0 {
                let i = left.trailing_zeros() as usize;
                left &= left - 1;
                let x = w * 64 + i;
                let gi = row * g[0] + x;
                let mut s = sums[i] as f32 * inv + zt;
                if s > limit() {
                    continue;
                }
                if let Some(n) = score.noise {
                    s += n(gi);
                }
                if s > limit() || found.as_ref().is_some_and(|f| s >= f.0) {
                    continue;
                }
                match accept([x as u16, y as u16, z as u16]) {
                    Some(a) => {
                        found = Some((s, gi, a));
                        // scores are not negative, so their bits sort like
                        // the numbers
                        shared.fetch_min(s.to_bits(), Ordering::Relaxed);
                    }
                    None => {
                        *trapped = true;
                        keep ^= 1 << i;
                    }
                }
            }
            Open { at: at as u32, least, bits: keep }
        };

        // Layers scanned for an earlier copy: only their open words.
        let per_layer = self.stride * g[1];
        let news = &self.changes[scan.seen.min(self.changes.len())..];
        let refresh = |mut o: Open| -> Open {
            let at = o.at as usize;
            let (x, y, z) = (at % self.stride * 64, at / self.stride % g[1], at / per_layer);
            if news.iter().any(|[lo, hi]| x < hi[0] && x + 63 + p[0] > lo[0] && y < hi[1] && y + p[1] > lo[1] && z < hi[2] && z + p[2] > lo[2]) {
                o.bits = free(at, o.bits);
                o.least = 0;
            }
            o
        };
        let (mut out, mut i) = (0, 0);
        let mut z_now = usize::MAX;
        let mut zt = Some(0.0);
        while i < scan.open.len() {
            let z = scan.open[i].at as usize / per_layer;
            if z != z_now {
                z_now = z;
                zt = layer(z);
            }
            let Some(zt) = zt else { break };
            let mut o = refresh(scan.open[i]);
            i += 1;
            if o.bits != 0 && o.least as f32 * inv + zt <= limit() {
                o = visit(o.at as usize, zt, o.bits, &mut scan.trapped);
            }
            if o.bits != 0 {
                scan.open[out] = o;
                out += 1;
            }
        }
        // Entries past the last layer looked at have not met the changes yet.
        for o in &mut scan.open[i..] {
            *o = refresh(*o);
        }
        scan.open.drain(out..i);
        scan.seen = self.changes.len();
        // New layers.
        let nx = g[0] - p[0] + 1;
        // Per probe: its first bit in `solid`, and whether it reads a single
        // word.
        let coarse: Vec<(usize, bool)> = sh
            .probes
            .iter()
            .map(|&(j, dx, dy, dz)| (j as usize * self.solid_level * 64 + (dz as usize * g[1] + dy as usize) * self.stride + dx as usize / 64, dx % 64 == 0))
            .collect();
        while scan.done <= top - p[2] {
            let z = scan.done;
            let Some(zt) = layer(z) else { break };
            let end = z * per_layer + (g[1] - p[1] + 1) * self.stride;
            for first in (z * per_layer..end).step_by(64) {
                // 64 words at a time: drop those one probe blocks entirely.
                let mut full = if end - first >= 64 { 0 } else { u64::MAX << (end - first) };
                for &(o, one) in &coarse {
                    let read = |i: usize| self.solid[i / 64] >> (i % 64) | (self.solid[i / 64 + 1] << 1) << (63 - i % 64);
                    let v = read(o + first);
                    full |= if one { v } else { v & read(o + first + 1) };
                    if full == u64::MAX {
                        break;
                    }
                }
                let mut left = !full;
                while left != 0 {
                    let at = first + left.trailing_zeros() as usize;
                    left &= left - 1;
                    let w = at % self.stride;
                    if w >= nx.div_ceil(64) {
                        continue;
                    }
                    let open = free(at, if nx - w * 64 >= 64 { u64::MAX } else { !(u64::MAX << (nx - w * 64)) });
                    if open != 0 {
                        let o = visit(at, zt, open, &mut scan.trapped);
                        if o.bits != 0 {
                            scan.open.push(o);
                        }
                    }
                }
            }
            scan.done += 1;
        }
        found
    }
}

/// 64 positions of one orientation, some of them free.
#[derive(Clone, Copy)]
struct Open {
    at: u32,
    /// None of the free positions has a lower distance sum than this.
    least: u32,
    bits: u64,
}

/// What the search of one orientation learned that later copies can reuse.
#[derive(Default)]
pub struct Scan {
    /// Layers below this one are fully listed in `open`.
    done: usize,
    /// Words with free positions, in order.
    open: Vec<Open>,
    /// How many of the field's changes this accounts for.
    seen: usize,
    /// Some free position was turned down. When the search finds nothing,
    /// it has looked at every free position, so this is the final word.
    pub trapped: bool,
}

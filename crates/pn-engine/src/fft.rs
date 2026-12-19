//! 3D real FFT and correlation on the packing grid.
//!
//! Real arrays are indexed `(z·ny + y)·nx + x`; spectra hold `nx/2 + 1`
//! complex values per row. Each transform runs on the calling thread.
//! Results are floating point and are only ever used to *propose*
//! placements; every proposal is confirmed with exact integer arithmetic.

use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use std::sync::Arc;

pub struct Fft3 {
    pub n: [usize; 3],
    pub nxh: usize,
    r2c: Arc<dyn RealToComplex<f32>>,
    c2r: Arc<dyn ComplexToReal<f32>>,
    fy: Arc<dyn Fft<f32>>,
    iy: Arc<dyn Fft<f32>>,
    fz: Arc<dyn Fft<f32>>,
    iz: Arc<dyn Fft<f32>>,
}

/// Smallest size >= n whose only prime factors are 2, 3 and 5.
pub fn good_size(n: usize) -> usize {
    let mut m = n.max(1);
    loop {
        let mut r = m;
        for p in [2, 3, 5] {
            while r % p == 0 {
                r /= p;
            }
        }
        if r == 1 {
            return m;
        }
        m += 1;
    }
}

impl Fft3 {
    pub fn new(n: [usize; 3]) -> Fft3 {
        let mut rp = RealFftPlanner::<f32>::new();
        let mut cp = FftPlanner::<f32>::new();
        Fft3 {
            n,
            nxh: n[0] / 2 + 1,
            r2c: rp.plan_fft_forward(n[0]),
            c2r: rp.plan_fft_inverse(n[0]),
            fy: cp.plan_fft_forward(n[1]),
            iy: cp.plan_fft_inverse(n[1]),
            fz: cp.plan_fft_forward(n[2]),
            iz: cp.plan_fft_inverse(n[2]),
        }
    }

    pub fn real_len(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }

    pub fn spec_len(&self) -> usize {
        self.nxh * self.n[1] * self.n[2]
    }

    fn pass_y(&self, spec: &mut [Complex32], plan: &Arc<dyn Fft<f32>>, buf: &mut Vec<Complex32>, scratch: &mut Vec<Complex32>) {
        let (nxh, ny) = (self.nxh, self.n[1]);
        if ny == 1 {
            return;
        }
        buf.resize(nxh * ny, Complex32::default());
        scratch.resize(plan.get_inplace_scratch_len(), Complex32::default());
        for plane in spec.chunks_mut(nxh * ny) {
            for y in 0..ny {
                let row = &plane[y * nxh..(y + 1) * nxh];
                for x in 0..nxh {
                    buf[x * ny + y] = row[x];
                }
            }
            plan.process_with_scratch(buf, scratch);
            for y in 0..ny {
                let row = &mut plane[y * nxh..(y + 1) * nxh];
                for x in 0..nxh {
                    row[x] = buf[x * ny + y];
                }
            }
        }
    }

    fn pass_z(&self, spec: &mut [Complex32], plan: &Arc<dyn Fft<f32>>, buf: &mut Vec<Complex32>, scratch: &mut Vec<Complex32>) {
        let (nxh, ny, nz) = (self.nxh, self.n[1], self.n[2]);
        if nz == 1 {
            return;
        }
        // One (x, z) slab at a time: it fits in cache, and rows are read and
        // written contiguously.
        buf.resize(nxh * nz, Complex32::default());
        scratch.resize(plan.get_inplace_scratch_len(), Complex32::default());
        for y in 0..ny {
            for z in 0..nz {
                let row = &spec[(z * ny + y) * nxh..(z * ny + y) * nxh + nxh];
                for x in 0..nxh {
                    buf[x * nz + z] = row[x];
                }
            }
            plan.process_with_scratch(buf, scratch);
            for z in 0..nz {
                let row = &mut spec[(z * ny + y) * nxh..(z * ny + y) * nxh + nxh];
                for x in 0..nxh {
                    row[x] = buf[x * nz + z];
                }
            }
        }
    }

    /// Forward transform. `spec` must have `spec_len()` elements. Runs on
    /// the calling thread; callers parallelise across transforms.
    pub fn forward(&self, real: &[f32], spec: &mut [Complex32], tmp: &mut Vec<Complex32>) {
        let (nx, nxh) = (self.n[0], self.nxh);
        debug_assert_eq!(real.len(), self.real_len());
        debug_assert_eq!(spec.len(), self.spec_len());
        let mut inp = vec![0f32; nx];
        let mut scratch = self.r2c.make_scratch_vec();
        for (out, row) in spec.chunks_mut(nxh).zip(real.chunks(nx)) {
            inp.copy_from_slice(row);
            let _ = self.r2c.process_with_scratch(&mut inp, out, &mut scratch);
        }
        let mut sc = Vec::new();
        self.pass_y(spec, &self.fy, tmp, &mut sc);
        self.pass_z(spec, &self.fz, tmp, &mut sc);
    }

    /// Inverse transform, normalised. `spec` is destroyed.
    pub fn inverse(&self, spec: &mut [Complex32], real: &mut [f32], tmp: &mut Vec<Complex32>) {
        let (nx, nxh) = (self.n[0], self.nxh);
        let mut sc = Vec::new();
        self.pass_z(spec, &self.iz, tmp, &mut sc);
        self.pass_y(spec, &self.iy, tmp, &mut sc);
        let scale = 1.0 / self.real_len() as f32;
        let mut scratch = self.c2r.make_scratch_vec();
        for (out, row) in real.chunks_mut(nx).zip(spec.chunks_mut(nxh)) {
            // An "input values" error only says the imaginary parts that
            // should be zero were not exactly zero; the result is valid.
            let _ = self.c2r.process_with_scratch(row, out, &mut scratch);
            for v in out.iter_mut() {
                *v *= scale;
            }
        }
    }

    /// `out(q) = Σ_c m(c) · k(q + c)` (cyclic), given the spectra of `m` and
    /// `k`. `work` and `tmp` are scratch buffers.
    pub fn correlate(&self, fm: &[Complex32], fk: &[Complex32], work: &mut Vec<Complex32>, tmp: &mut Vec<Complex32>, out: &mut [f32]) {
        work.resize(self.spec_len(), Complex32::default());
        for (w, (a, b)) in work.iter_mut().zip(fm.iter().zip(fk.iter())) {
            *w = a.conj() * *b;
        }
        self.inverse(work, out, tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_sizes() {
        assert_eq!(good_size(1), 1);
        assert_eq!(good_size(7), 8);
        assert_eq!(good_size(150), 150);
        assert_eq!(good_size(151), 160);
        assert_eq!(good_size(301), 320);
    }

    #[test]
    fn correlation_matches_the_direct_sum() {
        let mut s = 0x243f_6a88_85a3_08d3u64;
        let mut r = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 40) as f32 / (1u64 << 24) as f32
        };
        for n in [[6usize, 5, 4], [9, 8, 1], [10, 1, 1], [12, 10, 15], [5, 5, 5]] {
            let f = Fft3::new(n);
            let len = f.real_len();
            let m: Vec<f32> = (0..len).map(|_| if r() < 0.3 { 1.0 } else { 0.0 }).collect();
            let k: Vec<f32> = (0..len).map(|_| (r() * 4.0).floor()).collect();
            let mut fm = vec![Complex32::default(); f.spec_len()];
            let mut fk = vec![Complex32::default(); f.spec_len()];
            let mut tmp = Vec::new();
            f.forward(&m, &mut fm, &mut tmp);
            f.forward(&k, &mut fk, &mut tmp);
            let mut out = vec![0f32; len];
            let mut work = Vec::new();
            f.correlate(&fm, &fk, &mut work, &mut tmp, &mut out);
            let idx = |x: usize, y: usize, z: usize| (z * n[1] + y) * n[0] + x;
            for qz in 0..n[2] {
                for qy in 0..n[1] {
                    for qx in 0..n[0] {
                        let mut want = 0f32;
                        for cz in 0..n[2] {
                            for cy in 0..n[1] {
                                for cx in 0..n[0] {
                                    want += m[idx(cx, cy, cz)] * k[idx((qx + cx) % n[0], (qy + cy) % n[1], (qz + cz) % n[2])];
                                }
                            }
                        }
                        let got = out[idx(qx, qy, qz)];
                        assert!((got - want).abs() < 1e-2, "n {n:?} q {qx},{qy},{qz}: {got} vs {want}");
                    }
                }
            }
            // round trip
            let mut back = vec![0f32; len];
            let mut spec = fm.clone();
            f.inverse(&mut spec, &mut back, &mut tmp);
            for i in 0..len {
                assert!((back[i] - m[i]).abs() < 1e-4);
            }
        }
    }
}

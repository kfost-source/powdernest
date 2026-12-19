//! Times the 3D FFT at packing-grid sizes: `cargo run --release -p pn-engine --example fftbench`.
use pn_engine::fft::Fft3;
use rustfft::num_complex::Complex32;
use std::time::Instant;

fn main() {
    for threads in [1usize, 6] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            for n in [100usize, 150, 160, 200] {
                let f = Fft3::new([n, n, n]);
                let real: Vec<f32> = (0..f.real_len()).map(|i| ((i * 7919) % 13 < 4) as u8 as f32).collect();
                let mut spec = vec![Complex32::default(); f.spec_len()];
                let mut out = vec![0f32; f.real_len()];
                let mut tmp = Vec::new();
                f.forward(&real, &mut spec, &mut tmp);
                let reps = 6;
                let t = Instant::now();
                for _ in 0..reps {
                    f.forward(&real, &mut spec, &mut tmp);
                }
                let fw = t.elapsed().as_secs_f64() / reps as f64;
                let t = Instant::now();
                for _ in 0..reps {
                    let mut s2 = spec.clone();
                    f.inverse(&mut s2, &mut out, &mut tmp);
                }
                let inv = t.elapsed().as_secs_f64() / reps as f64;
                println!("threads {threads}  n={n}^3 ({:.1} M cells): forward {:.1} ms, inverse (incl. copy) {:.1} ms", (n * n * n) as f64 / 1e6, fw * 1e3, inv * 1e3);
            }
        });
    }
}

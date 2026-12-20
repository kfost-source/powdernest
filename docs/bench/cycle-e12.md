# Benchmark `e12`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 26.1 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--cells 12000000`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 91.0 [90.9–91.5] | 395.1 [394.1–396.0] | 1.09 [1.06–1.09] | 5220 [5216–5261] | 2841 [2833–2888] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 69.1 [69.0–70.3] | 308.8 [307.3–309.6] | 1.16 [1.15–1.16] | 3941 [3915–3989] | 2141 [2111–2156] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 18.3 [18.1–18.3] | 75.4 [74.9–75.7] | 0.73 [0.73–0.73] | 974 [959–1011] | 497 [487–534] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 7.0 [7.0–7.1] | 28.8 [28.3–28.8] | 0.91 [0.90–0.91] | 396 [384–399] | 213 [199–215] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 12.4 [12.4–12.6] | 51.5 [50.7–52.1] | 0.99 [0.99–0.99] | 730 [701–757] | 405 [377–427] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 91.0 s | 600 s | 1.09 GB | 6 GB | yes |

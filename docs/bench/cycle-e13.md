# Benchmark `e13`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 28.2 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--tune batch_copies=16`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 64.6 [64.0–65.0] | 273.5 [269.7–274.0] | 0.88 [0.88–0.88] | 3628 [3494–3654] | 1806 [1688–1821] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 69.9 [68.7–70.0] | 307.9 [307.9–308.8] | 1.15 [1.15–1.15] | 3899 [3869–3902] | 1929 [1929–1932] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 18.4 [18.3–18.5] | 75.1 [74.9–76.4] | 0.73 [0.73–0.73] | 1017 [1011–1026] | 497 [492–509] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 6.6 [6.6–6.6] | 26.0 [25.9–26.4] | 0.96 [0.88–0.97] | 369 [363–396] | 183 [178–209] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 12.5 [12.4–12.7] | 51.1 [50.4–51.6] | 0.99 [0.99–1.00] | 750 [688–771] | 396 [340–411] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 64.6 s | 600 s | 0.88 GB | 6 GB | yes |

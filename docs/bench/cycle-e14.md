# Benchmark `e14`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 22.2 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--tune height_weight=40`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 83.00 [83.00–83.00] | 49.61 [49.61–49.61] | 64.7 [64.5–64.9] | 272.8 [272.0–273.2] | 0.88 [0.88–0.89] | 3605 [3583–3664] | 2170 [2145–2233] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 69.5 [69.0–69.8] | 307.3 [307.0–307.9] | 1.15 [1.15–1.15] | 3920 [3908–3929] | 2378 [2360–2398] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 8.80 [8.80–8.80] | 6.27 [6.27–6.27] | 27.6 [27.3–27.7] | 113.1 [110.1–113.3] | 0.73 [0.73–0.73] | 1558 [1468–1573] | 944 [864–960] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 7.0 [6.9–7.0] | 28.9 [28.2–29.0] | 0.89 [0.86–0.89] | 388 [377–393] | 232 [224–238] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 12.5 [12.3–12.6] | 50.7 [50.6–51.2] | 0.99 [0.99–1.00] | 744 [714–756] | 467 [441–478] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 64.7 s | 600 s | 0.88 GB | 6 GB | yes |

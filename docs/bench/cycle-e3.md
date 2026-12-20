# Benchmark `e3`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 31.7 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--tune batch_copies=8 --tune stall_rounds=2 --tune lift_limit=0.15 --tune lift_band_max=0.25`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 89.80 [89.80–89.80] | 45.86 [45.86–45.86] | 29.0 [28.7–29.2] | 112.3 [111.4–114.8] | 1.32 [1.32–1.35] | 1752 [1682–1847] | 831 [773–920] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 55.80 [55.80–55.80] | 21.55 [21.55–21.55] | 49.6 [49.1–50.1] | 202.5 [202.0–203.6] | 0.75 [0.75–0.75] | 3018 [2964–3026] | 1429 [1409–1454] | converged | 3/3 |
| held-many_small | true-shape | 300/300 | 10.90 [10.90–10.90] | 5.06 [5.06–5.06] | 3.9 [3.9–3.9] | 12.4 [12.0–12.5] | 0.51 [0.51–0.51] | 217 [200–222] | 92 [77–98] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 2.2 [2.1–2.2] | 6.9 [6.6–7.2] | 0.56 [0.56–0.57] | 114 [106–128] | 46 [38–58] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 3.9 [3.8–3.9] | 11.1 [11.0–11.1] | 0.55 [0.55–0.55] | 208 [192–208] | 83 [71–86] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 29.0 s | 600 s | 1.32 GB | 6 GB | yes |

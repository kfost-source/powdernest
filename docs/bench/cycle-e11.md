# Benchmark `e11`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 31.8 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 64.4 [64.1–66.4] | 271.9 [271.7–277.7] | 0.88 [0.88–0.88] | 3727 [3721–3964] | 1687 [1672–1851] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 69.3 [68.9–70.2] | 308.8 [308.3–310.7] | 1.15 [1.15–1.15] | 4035 [3936–4048] | 1799 [1742–1845] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 18.4 [18.2–18.6] | 75.3 [75.1–76.4] | 0.73 [0.73–0.73] | 1024 [988–1048] | 440 [409–456] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 7.0 [6.9–7.0] | 28.5 [28.5–28.8] | 0.91 [0.89–0.92] | 390 [375–401] | 169 [152–178] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 12.6 [12.5–12.6] | 52.0 [51.1–52.1] | 0.99 [0.99–0.99] | 751 [738–779] | 351 [336–381] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 64.4 s | 600 s | 0.88 GB | 6 GB | yes |

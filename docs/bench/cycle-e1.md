# Benchmark `e1`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 26.5 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 88.20 [88.20–88.20] | 46.69 [46.69–46.69] | 91.8 [91.1–92.4] | 392.0 [391.6–393.8] | 1.38 [1.37–1.39] | 5458 [5443–5471] | 3007 [3006–3054] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 55.90 [55.90–55.90] | 21.51 [21.51–21.51] | 65.0 [64.9–65.2] | 263.3 [262.1–269.2] | 0.71 [0.71–0.72] | 3921 [3874–3956] | 2198 [2146–2235] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 10.10 [10.10–10.10] | 5.47 [5.47–5.47] | 54.9 [54.8–55.1] | 174.8 [174.5–177.7] | 0.52 [0.52–0.52] | 3090 [3078–3113] | 1635 [1616–1657] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 5.8 [5.8–5.8] | 20.6 [20.3–21.3] | 0.56 [0.56–0.56] | 334 [309–336] | 179 [155–181] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 5.1 [5.1–5.2] | 16.9 [16.2–16.9] | 0.54 [0.54–0.54] | 285 [265–287] | 149 [131–150] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 91.8 s | 600 s | 1.38 GB | 6 GB | yes |

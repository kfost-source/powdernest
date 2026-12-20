# Benchmark `e4`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 30.1 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--tune batch_copies=8 --tune stall_rounds=2 --tune lift_limit=0.15 --tune lift_band_max=0.25 --tune gap_aware_cells=true`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 89.80 [89.80–89.80] | 45.86 [45.86–45.86] | 28.3 [28.2–28.4] | 111.0 [110.4–112.3] | 1.33 [1.30–1.34] | 1730 [1729–1733] | 881 [875–882] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 55.80 [55.80–55.80] | 21.55 [21.55–21.55] | 49.5 [49.4–49.9] | 204.1 [202.0–204.3] | 0.75 [0.75–0.75] | 2976 [2935–3091] | 1493 [1447–1591] | converged | 3/3 |
| held-many_small | true-shape | 300/300 | 10.50 [10.50–10.50] | 5.26 [5.26–5.26] | 2.0 [2.0–2.0] | 4.8 [4.8–4.8] | 0.45 [0.45–0.45] | 91 [89–95] | 30 [28–34] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 1.2 [1.2–1.2] | 3.0 [3.0–3.0] | 0.47 [0.47–0.47] | 50 [48–50] | 12 [10–13] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 3.3 [3.2–3.3] | 8.1 [8.0–8.2] | 0.49 [0.49–0.49] | 167 [154–171] | 68 [56–72] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 28.3 s | 600 s | 1.33 GB | 6 GB | yes |

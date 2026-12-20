# Benchmark `e5`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 27.7 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--cells 8000000 --tune batch_copies=8 --tune stall_rounds=2 --tune lift_limit=0.15 --tune lift_band_max=0.25 --tune gap_aware_cells=true`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 83.85 [83.85–83.85] | 49.11 [49.11–49.11] | 43.4 [43.1–43.8] | 184.9 [182.1–185.5] | 1.34 [1.33–1.35] | 2696 [2611–2731] | 1493 [1416–1518] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 69.7 [68.8–70.7] | 309.9 [309.1–311.1] | 1.16 [1.16–1.21] | 4330 [4203–4340] | 2372 [2297–2410] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 18.7 [18.4–18.7] | 76.9 [75.5–78.0] | 0.73 [0.73–0.74] | 1189 [1124–1197] | 671 [614–678] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 7.0 [7.0–7.0] | 28.3 [28.3–28.6] | 0.88 [0.87–0.88] | 415 [405–434] | 221 [213–239] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 10.2 [10.2–10.2] | 40.3 [39.9–40.4] | 0.99 [0.98–0.99] | 658 [643–663] | 375 [361–381] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 43.4 s | 600 s | 1.34 GB | 6 GB | yes |

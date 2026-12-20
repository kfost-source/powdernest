# Benchmark `e9`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 28.3 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--cells 8000000 --tune batch_copies=8 --tune batch_max_size=0.1 --tune gap_aware_cells=true --tune stall_rounds=2 --tune lift_limit=0.15 --tune lift_band_max=0.25`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 64.8 [64.7–65.4] | 271.7 [270.1–271.9] | 1.33 [1.30–1.35] | 4264 [4113–4289] | 2433 [2280–2438] | converged | 3/3 |
| held-mixed | true-shape | 313/382 | 49.20 [49.20–49.20] | 24.35 [24.26–24.35] | 107.2 [107.1–107.3] | 476.7 [457.4–482.1] | 1.16 [1.16–1.16] | 6800 [6696–7616] | 3765 [3665–4579] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 21.7 [20.5–22.1] | 78.3 [74.9–80.1] | 0.73 [0.73–0.73] | 1621 [1432–1709] | 1006 [851–1084] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 8.2 [8.1–8.2] | 31.2 [30.2–31.8] | 0.89 [0.88–0.90] | 591 [585–618] | 360 [356–386] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 13.7 [13.5–14.1] | 54.0 [52.0–55.5] | 0.99 [0.99–0.99] | 1027 [966–1061] | 641 [584–663] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 64.8 s | 600 s | 1.33 GB | 6 GB | yes |

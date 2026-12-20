# Benchmark `e6`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 25.4 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--cells 8000000 --tune stall_rounds=2 --tune lift_limit=0.15 --tune lift_band_max=0.25 --tune gap_aware_cells=true`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 74.2 [74.0–74.7] | 324.9 [323.6–325.4] | 1.34 [1.32–1.35] | 4346 [4342–4375] | 2460 [2451–2498] | converged | 3/3 |
| held-mixed | true-shape | 209/382 | 48.40 [48.40–48.40] | 24.23 [24.23–24.24] | 106.3 [106.2–106.4] | 494.7 [494.3–494.9] | 1.18 [1.16–1.18] | 6615 [6466–6648] | 3921 [3768–3952] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.20 [9.20–9.20] | 6.00 [6.00–6.00] | 51.2 [51.2–51.2] | 196.5 [195.3–197.1] | 0.73 [0.73–0.73] | 2946 [2904–2948] | 1646 [1604–1650] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 22.1 [21.9–22.2] | 91.5 [91.2–91.6] | 0.91 [0.91–0.91] | 1436 [1390–1442] | 873 [834–882] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 14.3 [14.2–14.3] | 58.4 [57.6–58.5] | 1.00 [1.00–1.00] | 928 [922–964] | 566 [563–602] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 74.2 s | 600 s | 1.34 GB | 6 GB | yes |

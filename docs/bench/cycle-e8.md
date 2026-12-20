# Benchmark `e8`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 27.5 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--cells 8000000 --tune gap_aware_cells=true`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 183.0 [181.8–183.0] | 841.9 [841.3–843.9] | 1.35 [1.33–1.35] | 11209 [11184–11361] | 6212 [6155–6331] | converged | 3/3 |
| held-mixed | true-shape | 209/382 | 48.40 [48.40–48.40] | 24.23 [24.23–24.24] | 106.4 [106.0–106.5] | 493.2 [492.9–494.2] | 1.16 [1.15–1.19] | 6657 [6570–6672] | 3742 [3642–3748] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.70 [9.70–9.70] | 5.69 [5.69–5.69] | 60.3 [60.3–60.4] | 229.1 [228.3–230.3] | 0.73 [0.73–0.73] | 3557 [3499–3563] | 1898 [1842–1904] | time_budget | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 24.3 [24.1–24.3] | 100.9 [100.0–101.2] | 0.97 [0.97–0.97] | 1525 [1521–1563] | 863 [854–895] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 18.9 [18.2–19.0] | 79.7 [77.5–80.2] | 1.04 [1.04–1.04] | 1187 [1147–1275] | 667 [647–752] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 183.0 s | 600 s | 1.35 GB | 6 GB | yes |

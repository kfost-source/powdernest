# Benchmark `e7`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 29.6 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--cells 8000000 --tune batch_copies=8 --tune gap_aware_cells=true`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 83.85 [83.85–83.85] | 49.11 [49.11–49.11] | 133.1 [132.8–133.1] | 620.5 [619.0–622.3] | 1.34 [1.31–1.35] | 8353 [8336–8360] | 4420 [4411–4427] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 69.9 [69.2–70.1] | 309.4 [307.0–310.7] | 1.16 [1.15–1.16] | 4310 [4262–4334] | 2239 [2216–2268] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 60.3 [60.3–60.3] | 229.3 [228.6–230.5] | 0.74 [0.74–0.74] | 3420 [3413–3456] | 1639 [1630–1674] | time_budget | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 9.4 [9.3–9.4] | 39.4 [39.2–39.5] | 0.97 [0.96–0.97] | 595 [552–602] | 317 [277–325] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 14.5 [14.2–14.5] | 59.8 [59.4–60.9] | 1.04 [1.04–1.04] | 892 [874–929] | 472 [444–501] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 133.1 s | 600 s | 1.34 GB | 6 GB | yes |

# Benchmark `e10`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 59.4 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 67.3 [66.9–68.7] | 277.7 [277.5–278.2] | 1.33 [1.32–1.34] | 5064 [5017–5956] | 1085 [933–1953] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 49.50 [49.50–49.50] | 24.30 [24.30–24.30] | 70.8 [70.3–71.3] | 310.3 [309.5–313.4] | 1.16 [1.16–1.16] | 4436 [4388–4482] | 241 [181–257] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 9.00 [9.00–9.00] | 6.13 [6.13–6.13] | 19.2 [19.1–19.3] | 77.3 [75.5–77.7] | 0.73 [0.73–0.74] | 1235 [1212–1294] | 92 [76–144] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 7.3 [7.1–7.3] | 29.0 [28.8–29.0] | 0.89 [0.88–0.89] | 434 [420–488] | 2 [-4–57] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 12.9 [12.8–12.9] | 52.4 [51.7–52.6] | 0.99 [0.99–0.99] | 820 [803–855] | 60 [35–89] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 67.3 s | 600 s | 1.33 GB | 6 GB | yes |

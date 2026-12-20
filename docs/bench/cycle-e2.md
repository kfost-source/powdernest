# Benchmark `e2`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 26.4 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

Extra options for every run: `--tune batch_copies=8`

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 88.05 [88.05–88.05] | 46.77 [46.77–46.77] | 77.5 [77.0–78.0] | 332.2 [328.6–333.6] | 1.34 [1.34–1.36] | 4837 [4820–4985] | 2805 [2762–2941] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 56.20 [56.20–56.20] | 21.40 [21.40–21.40] | 65.0 [64.9–65.2] | 271.8 [271.3–277.8] | 0.72 [0.71–0.72] | 3890 [3793–3901] | 2170 [2076–2188] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 10.60 [10.60–10.60] | 5.21 [5.21–5.21] | 50.6 [50.5–53.2] | 168.7 [167.8–173.1] | 0.52 [0.52–0.52] | 2821 [2742–3124] | 1488 [1408–1720] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 2.6 [2.6–2.7] | 8.4 [8.0–8.6] | 0.57 [0.56–0.57] | 142 [128–146] | 73 [59–74] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 4.5 [4.5–4.7] | 13.7 [13.4–13.7] | 0.56 [0.55–0.56] | 252 [238–285] | 133 [120–161] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 77.5 s | 600 s | 1.34 GB | 6 GB | yes |

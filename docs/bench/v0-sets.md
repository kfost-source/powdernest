# Benchmark `v0-sets`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 25.3 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| tune-mixed | true-shape | 220/220 | 44.00 [44.00–44.00] | 27.87 [27.87–27.87] | 62.5 [62.5–62.6] | 254.9 [253.7–259.5] | 0.65 [0.65–0.65] | 3758 [3606–3869] | 2175 [2024–2282] | time_budget | 3/3 |
| tune-many_small | true-shape | 300/300 | 10.60 [10.60–10.60] | 4.27 [4.27–4.27] | 29.7 [29.6–29.8] | 101.8 [101.0–102.0] | 0.52 [0.52–0.52] | 1597 [1596–1645] | 848 [844–890] | converged | 3/3 |
| tune-large_with_filler | true-shape | 150/150 | 37.70 [37.70–37.70] | 21.72 [21.72–21.72] | 8.5 [8.4–8.6] | 29.9 [29.4–30.0] | 0.56 [0.56–0.56] | 492 [451–515] | 276 [237–296] | converged | 3/3 |
| held-mixed | true-shape | 382/382 | 55.90 [55.90–55.90] | 21.51 [21.51–21.51] | 64.9 [64.8–65.0] | 269.0 [268.0–271.0] | 0.72 [0.71–0.72] | 3907 [3903–3942] | 2261 [2260–2300] | time_budget | 3/3 |
| held-many_small | true-shape | 300/300 | 10.10 [10.10–10.10] | 5.47 [5.47–5.47] | 54.5 [54.5–55.1] | 177.8 [177.4–180.4] | 0.52 [0.52–0.52] | 2877 [2870–2967] | 1489 [1481–1586] | converged | 3/3 |
| held-large_with_filler | true-shape | 150/150 | 20.60 [20.60–20.60] | 19.16 [19.16–19.16] | 5.8 [5.8–5.9] | 21.6 [21.2–21.7] | 0.56 [0.56–0.56] | 326 [325–336] | 179 [178–188] | converged | 3/3 |
| held-adversarial | true-shape | 32/32 | 32.20 [32.20–32.20] | 12.42 [12.42–12.42] | 5.2 [5.2–5.3] | 17.2 [16.4–17.2] | 0.54 [0.54–0.54] | 274 [255–295] | 143 [124–160] | converged | 3/3 |

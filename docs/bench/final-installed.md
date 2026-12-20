# Benchmark `final`

PowderNest 1.0.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 25.9 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| small | true-shape | 30/30 | 16.50 [16.50–16.50] | 8.67 [8.67–8.67] | 10.1 [10.1–10.5] | 43.2 [42.3–43.3] | 0.78 [0.78–0.78] | 640 [636–678] | 377 [375–407] | converged | 3/3 |
| small | bounding box | 30/30 | 16.50 [16.50–16.50] | 8.67 [8.67–8.67] | 0.7 [0.7–0.8] | 0.9 [0.8–1.1] | 0.08 [0.08–0.08] | 17 [17–28] | -0 [-1–7] | single_pass | 3/3 |
| reference | true-shape | 200/200 | 80.15 [80.15–80.15] | 51.38 [51.38–51.38] | 64.3 [64.3–65.1] | 271.9 [270.0–272.0] | 0.89 [0.88–0.89] | 3707 [3679–3711] | 2021 [2009–2039] | converged | 3/3 |
| reference | bounding box | 200/200 | 123.30 [123.30–123.30] | 33.40 [33.40–33.40] | 1.7 [1.6–1.8] | 5.2 [5.0–5.4] | 0.28 [0.27–0.28] | 78 [74–81] | 33 [30–36] | single_pass | 3/3 |
| stress | true-shape | 500/500 | 208.13 [208.13–208.13] | 39.32 [39.32–39.32] | 490.8 [486.3–493.3] | 1958.7 [1947.6–1972.2] | 1.30 [1.30–1.30] | 25674 [25369–26122] | 12938 [12751–13320] | converged | 3/3 |
| stress | bounding box | 500/500 | 281.44 [281.44–281.44] | 29.08 [29.08–29.08] | 40.8 [37.2–41.5] | 119.7 [110.3–125.2] | 0.73 [0.72–0.74] | 2013 [1815–2022] | 946 [850–954] | single_pass | 3/3 |
| preset-many_small | true-shape | 500/500 | 14.90 [14.90–14.90] | 8.09 [8.09–8.09] | 18.2 [18.2–18.3] | 59.7 [59.2–60.3] | 0.56 [0.56–0.56] | 942 [909–944] | 468 [436–471] | converged | 3/3 |
| preset-many_small | bounding box | 500/500 | 15.50 [15.50–15.50] | 7.78 [7.78–7.78] | 0.5 [0.5–0.5] | 0.4 [0.3–0.5] | 0.06 [0.05–0.06] | 5 [5–5] | -8 [-8–-8] | single_pass | 3/3 |
| preset-mixed | true-shape | 233/233 | 46.00 [46.00–46.00] | 33.67 [33.67–33.67] | 26.0 [25.5–26.7] | 100.1 [99.7–101.5] | 0.62 [0.62–0.62] | 1515 [1407–1601] | 842 [744–908] | converged | 3/3 |
| preset-mixed | bounding box | 233/233 | 75.60 [75.60–75.60] | 20.49 [20.49–20.49] | 1.3 [1.3–1.3] | 3.1 [3.0–3.3] | 0.20 [0.20–0.20] | 49 [48–50] | 15 [14–17] | single_pass | 3/3 |
| preset-large_with_filler | true-shape | 250/250 | 61.30 [61.30–61.30] | 20.40 [20.40–20.40] | 6.2 [6.2–6.3] | 23.6 [23.5–23.9] | 0.70 [0.70–0.70] | 321 [318–328] | 158 [158–168] | converged | 3/3 |
| preset-large_with_filler | bounding box | 250/250 | 66.50 [66.50–66.50] | 18.81 [18.81–18.81] | 0.7 [0.7–0.8] | 0.8 [0.8–0.8] | 0.06 [0.06–0.07] | 14 [12–14] | -6 [-7–-5] | single_pass | 3/3 |
| preset-adversarial | true-shape | 17/17 | 42.00 [42.00–42.00] | 10.95 [10.95–10.95] | 4.4 [4.4–4.5] | 9.7 [9.5–9.9] | 0.63 [0.63–0.63] | 198 [192–200] | 81 [79–85] | converged | 3/3 |
| preset-adversarial | bounding box | 17/17 | 49.10 [49.10–49.10] | 9.37 [9.37–9.37] | 0.9 [0.9–0.9] | 1.6 [1.5–1.7] | 0.08 [0.08–0.08] | 26 [25–32] | 2 [2–7] | single_pass | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| small | 10.1 s | 60 s | 0.78 GB | 2 GB | yes |
| reference | 64.3 s | 600 s | 0.89 GB | 6 GB | yes |
| stress | 490.8 s | 1800 s | 1.30 GB | 8 GB | yes |

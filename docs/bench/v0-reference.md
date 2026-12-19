# Benchmark `v0-ref`

PowderNest 0.1.0 on Intel(R) Core(TM) Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM. 3 run(s) per cell; values are median [min–max].

Energy is **measured**: CPU package energy counter plus GPU power sampled from the NVIDIA driver, over the whole machine for the duration of the run. Idle power before the benchmark was 21.4 W; "net" energy subtracts idle power × run time. Memory, disk, fans and power-supply losses are not included.

| Scenario | Packer | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Net J | Stop | Verified |
|---|---|---|---|---|---|---|---|---|---|---|---|
| reference | true-shape | 200/200 | 88.20 [88.20–88.20] | 46.69 [46.69–46.69] | 91.3 [91.1–91.7] | 395.3 [395.1–396.4] | 1.43 [1.41–1.43] | 5452 [5371–5454] | 3498 [3407–3501] | converged | 3/3 |

## Against the targets in the brief (true-shape packer)

| Scenario | Time to a verified layout | Target | Peak memory | Target | Met |
|---|---|---|---|---|---|
| reference | 91.3 s | 600 s | 1.43 GB | 6 GB | yes |

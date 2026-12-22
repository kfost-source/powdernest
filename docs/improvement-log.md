# Improvement log

Every measured change to PowderNest after the first complete version, including the ones that were reverted.

## Method

- **Machine.** Intel Core Ultra 5 225F (6 performance + 4 efficiency cores), 15.5 GB RAM, RTX 5060, Windows 11 Home. Runs use 6 threads pinned to the performance cores unless a run says otherwise.
- **Harness.** `pnest bench`. Every run is a fresh process. Each scenario runs three times; tables give the median and [min–max]. A difference smaller than the spread is not an improvement.
- **Energy.** Measured, not estimated: the CPU package energy counter (Windows Energy Meter Interface, RAPL) plus GPU power sampled once a second from the NVIDIA driver, over the whole machine for the duration of the run. It does not include memory, disk, fans or power-supply losses. The driver's cumulative GPU energy counter is not used: on this card it over-counts several-fold.
- **Headline metrics.** Quality: build height and parts placed on the held-out set. Efficiency: energy per verified layout on the Reference scenario (300 mm cube, 50 µm, 200 mixed parts), at equal or better layout quality.
- **Two benchmark sets.** The tuning set (`tune-*`: mixed, many_small, large_with_filler; seeds 21–23) is what changes are developed against. The held-out set (`held-*`: seeds 121–124) uses different seeds and includes the adversarial preset, which tuning never sees. A change that helps the tuning set but not the held-out set is overfitting and is reverted.
- **Keep or revert.** A change is kept only if it improves at least one tracked metric beyond the run-to-run spread without making another meaningfully worse, every layout still passes the verifier, and the determinism test still passes. Only verifier-passed layouts count. The verifier, tests, gaps and targets are never loosened.
- **Stop.** Three consecutive iterations each gaining less than 2% on the headline quality and efficiency metrics on the held-out set, or 15 iterations.

## Before the baseline

These were fixed while the first complete version was being built. They are recorded here because they are the kind of thing the cycle exists to find, but they are not counted as iterations.

| What | Evidence | Result |
|---|---|---|
| 3D FFT passes were cache-hostile (strided scatter over the whole spectrum) | 30.1 ms per forward transform at 150³, single thread, against 13 ms for SciPy on the same machine | Rewritten to work one cache-sized slab at a time: 11.9 ms |
| Parts were left unplaced with most of the volume empty | 150-part job: 139 placed at 29.5 mm of a 60 mm volume. The 24 best-scoring positions per orientation were all in pockets the part could not be removed from | Removability is tested before a position becomes a candidate: 150 of 150 placed at 28.6 mm |
| **The packer produced an overlapping layout** | First Reference-scale run: the verifier rejected the layout (a box overlapping a lattice) and the safety net withdrew 20 parts. Cause: refinement chose the regions to test from cells that downward-facing triangles pass through, using open cells; a face lying exactly on a cell boundary touches no open cell, so the underside of an aligned box was never tested | Surface marking uses closed cells. Regression test `large_aligned_boxes_are_not_slid_into_each_other` fails on the old code and passes on the fix. Reference: 200 of 200 placed, nothing withdrawn |

## Baseline: first complete version (`baseline-v0`)

Commit `baseline-v0`. Three runs each, 6 threads on the performance cores, idle power 25.3 W. Full tables: `docs/bench/v0-sets.md`, `docs/bench/v0-reference.md`. Every run passed the verifier with nothing withdrawn, and the three runs of each scenario produced the identical layout.

| Scenario | Set | Placed | Height mm | Density % | Wall s | CPU s | Peak GB | Energy J | Stopped by |
|---|---|---|---|---|---|---|---|---|---|
| tune-mixed | tuning | 220/220 | 44.00 | 27.87 | 62.5 [62.5–62.6] | 254.9 | 0.65 | 3758 [3606–3869] | time budget |
| tune-many_small | tuning | 300/300 | 10.60 | 4.27 | 29.7 [29.6–29.8] | 101.8 | 0.52 | 1597 [1596–1645] | converged |
| tune-large_with_filler | tuning | 150/150 | 37.70 | 21.72 | 8.5 [8.4–8.6] | 29.9 | 0.56 | 492 [451–515] | converged |
| held-mixed | held-out | 382/382 | 55.90 | 21.51 | 64.9 [64.8–65.0] | 269.0 | 0.72 | 3907 [3903–3942] | time budget |
| held-many_small | held-out | 300/300 | 10.10 | 5.47 | 54.5 [54.5–55.1] | 177.8 | 0.52 | 2877 [2870–2967] | converged |
| held-large_with_filler | held-out | 150/150 | 20.60 | 19.16 | 5.8 [5.8–5.9] | 21.6 | 0.56 | 326 [325–336] | converged |
| held-adversarial | held-out | 32/32 | 32.20 | 12.42 | 5.2 [5.2–5.3] | 17.2 | 0.54 | 274 [255–295] | converged |
| **reference** | headline | 200/200 | 88.20 | 46.69 | 91.3 [91.1–91.7] | 395.3 | 1.43 | **5452 [5371–5454]** | converged |

Run-to-run spread: under 1% for wall time, about 2% for energy (up to 8% on the shortest runs), none for layout quality. Two scenarios (`tune-mixed`, `held-mixed`) hit the search's share of their 120 s budget, so for them time is fixed and any speed-up shows as better layouts instead.

The first scenario definitions were replaced before this baseline was taken: with a fixed part count in a 100 mm cube the jobs were so sparse that build height was set by the single tallest part and both packers scored the same. The scenarios above are dense enough to need several layers.

## Iterations

### How candidates were screened

Layout quality is chaotic in the small: changing a score weight moves one job's build height by ±2–4% in either direction. A single scenario therefore cannot tell a real quality change from scatter. Candidates were first screened on **tuning seeds only** (seeds 31–34, never the held-out seeds), averaging build height over four seeds for each of three job types: a dense mixed job in a 50 mm cube, 300 small parts in a 40 mm cube, and a Reference-sized job (200 mixed parts, 300 mm cube, 50 µm). Time budgets were generous so that no run was cut off. Changes that survived screening were then evaluated one at a time on the held-out set and the Reference scenario, three runs each.

Screen A, first complete version plus the fixes of iterations 2 and 3 (mean build height in mm; time and energy summed over the twelve runs):

| Variant | Mixed | Small | Reference-sized | Time | Energy |
|---|---|---|---|---|---|
| Construction only (no improvement search) | 38.18 | 11.05 | 82.06 | 287 s | 16.9 kJ |
| Lift-and-reinsert search, stop after 2 stalled rounds | 38.00 | 10.93 | 82.06 | 636 s | 38.2 kJ |
| Restart search, stop after 2 stalled rounds | 38.05 | 10.83 | 81.33 | 895 s | 54.3 kJ |
| Batch placement, 8 copies | 38.43 | 11.12 | 82.31 | 161 s | 9.4 kJ |
| Batch placement + restart search | 38.38 | 11.15 | 81.96 | 371 s | 22.7 kJ |
| Gap-aware cell size | 38.18 | 10.43 | 82.06 | 261 s | 15.6 kJ |

Screen B, batch placement and gap-aware cells at different packing-grid budgets:

| Cell budget | Mixed | Small | Reference-sized | Time | Energy |
|---|---|---|---|---|---|
| 4 million | 38.43 | 10.60 | 82.31 | 158 s | 9.0 kJ |
| 8 million | 38.43 | 9.95 | 80.23 | 231 s | 13.8 kJ |
| 12 million | 38.43 | 9.95 | 80.38 | 270 s | 16.9 kJ |
| 16 million | 37.33 | 9.95 | 78.53 | 722 s | 46.4 kJ |

What the screens say:

- **The improvement search is the biggest weakness.** In the first complete version it took 2–3× the energy of construction for 0–1% of build height. On the Reference scenario the baseline spent about 57 of its 80 packing seconds on 11 search rounds that did not lower the build height at all. The four Reference-sized seeds give 67.2, 102.8, 89.0 and 69.4 mm with or without search: the height of such jobs is set by how the few large parts stack, which re-inserting the top layer cannot change.
- **Packing-grid resolution is what moves build height**, and a cell size that the gap divides evenly helps small-part jobs for free.
- **Batch placement** roughly halves time and energy for a height change of about half a percent.

### Held-out evaluations

Each row is the held-out set and the Reference scenario, three runs each, medians (spread in the files under `docs/bench/`). Changes are cumulative from top to bottom unless the row says otherwise. Height in mm, time in s, energy in J. Every run in every row passed the verifier with nothing withdrawn, and the three runs of a scenario always produced the identical layout.

| Row | Configuration | Reference | held-mixed | held-many_small | held-large_with_filler | held-adversarial |
|---|---|---|---|---|---|---|
| E0 | first complete version | 88.20 · 91.3 · 5452 | 55.90 · 64.9 · 3907 | 10.10 · 54.5 · 2877 | 20.60 · 5.8 · 326 | 32.20 · 5.2 · 274 |
| E1 | + iterations 2 and 3 | 88.20 · 91.8 · 5458 | 55.90 · 65.0 · 3921 | 10.10 · 54.9 · 3090 | 20.60 · 5.8 · 334 | 32.20 · 5.1 · 285 |
| E2 | + batch placement, all parts | 88.05 · 77.5 · 4837 | 56.20 · 65.0 · 3890 | 10.60 · 50.6 · 2821 | 20.60 · 2.6 · 142 | 32.20 · 4.5 · 252 |
| E3 | + short search | 89.80 · 29.0 · 1752 | 55.80 · 49.6 · 3018 | 10.90 · 3.9 · 217 | 20.60 · 2.2 · 114 | 32.20 · 3.9 · 208 |
| E4 | + gap-aware cell size | 89.80 · 28.3 · 1730 | 55.80 · 49.5 · 2976 | 10.50 · 2.0 · 91 | 20.60 · 1.2 · 50 | 32.20 · 3.3 · 167 |
| E5 | + 8 million cells | 83.85 · 43.4 · 2696 | 49.50 · 69.7 · 4330 | 9.00 · 18.7 · 1189 | 20.60 · 7.0 · 415 | 32.20 · 10.2 · 658 |
| E6 | E5 without batch placement | 80.15 · 74.2 · 4346 | 48.40 · 106.3 · 6615, **209 of 382 placed** | 9.20 · 51.2 · 2946 | 20.60 · 22.1 · 1436 | 32.20 · 14.3 · 928 |
| E7 | E5 with the long search | 83.85 · 133.1 · 8353 | 49.50 · 69.9 · 4310 | 9.00 · 60.3 · 3420 | 20.60 · 9.4 · 595 | 32.20 · 14.5 · 892 |
| E9 | E5 with batching limited to small parts | 80.15 · 64.8 · 4264 | 49.20 · 107.2 · 6800, **313 of 382 placed** | 9.00 · 21.7 · 1621 | 20.60 · 8.2 · 591 | 32.20 · 13.7 · 1027 |
| E10 | E9 + work plan fitted to the budget (**new defaults**) | 80.15 · 67.3 · 5064 | 49.50 · 70.8 · 4436 | 9.00 · 19.2 · 1235 | 20.60 · 7.3 · 434 | 32.20 · 12.9 · 820 |

The Reference energy in row E10 has an unusually wide spread (5017–5956 J) for the same work as row E9 (4113–4289 J, same layout, 2.5 s shorter): something else on the machine was drawing power during that evaluation. The final benchmark re-measures it.

### Iteration 1: thread count (efficiency). No change.

- **Hypothesis.** Using all ten cores is faster than the six performance cores.
- **Change tried.** `--threads 10` and `--threads 4` against the default of 6.
- **Result** (tuning set, one run each; wall s / CPU s / J):

| Threads | tune-mixed | tune-many_small | tune-large_with_filler |
|---|---|---|---|
| 4 | 62.6 / 195 / 3309 (budget-limited) | 32.8 / 90.5 / 1735 | 9.6 / 26.4 / 456 |
| 6 (performance cores) | 62.5 / 255 / 3757 (budget-limited) | 29.5 / 100.9 / 1591 | 8.5 / 29.2 / 450 |
| 10 (all cores) | 62.5 / 354 / 3928 (budget-limited) | 29.4 / 129.9 / 1741 | 8.3 / 37.8 / 494 |

- **Decision.** Keep six threads pinned to the performance cores. Ten threads are no faster (within the 1% spread) and use 29–39% more CPU time and 5–10% more energy; four threads are 11–13% slower. The default is derived at start-up as the number of performance cores, so other CPUs get their own answer. This was measured once per setting, not three times; the CPU-time differences are far outside the spread.

### Iteration 2: single-sweep gap measurement in the verifier (efficiency). Kept, no measurable effect at these sizes.

- **Hypothesis.** Measuring the smallest achieved gap took up to seven sweeps over all near pairs (doubling the radius, then bisecting). One sweep that tests each pair just below the best distance found so far, and bisects only on a hit, should cut the verifier's gap stage.
- **Result.** Reference, gap stage: 0.50 s before, 0.55 s after, out of a 4.5 s verification. No measurable difference on any benchmark scenario: at these sizes the first sweep already dominated.
- **Decision.** Kept, on the strength of the Stress scenario where the gap stage is a large share (see below), not of these numbers. The known-answer and brute-force verifier tests pass unchanged.

### Iteration 3: construction may use 85% of the time budget (capability). Kept.

- **Weakness found.** The first version stopped *placing parts* at half the time budget, the same limit as the improvement search. On large jobs this left parts unattempted while refinement and verification needed seconds: in a first screen, 105 parts were left unplaced across eight jobs, and a finer grid left 638.
- **Change.** The improvement search keeps its share of the budget; construction, which serves the first objective, may run to 85%.
- **Result.** The same screen with the fix: no unplaced parts. No effect on runs that finish inside the budget (row E1 equals row E0).

### Iteration 4: proximity score for the six most promising orientations only (efficiency). Reverted.

- **Hypothesis.** Computing the collision map for all 24 orientations but the proximity map only for the six that reach lowest saves about a quarter of the FFTs at no cost in quality.
- **Result** (screen, four seeds): alone, time −12%, energy −16%, height −0.3% and −1.4% (within scatter). Combined with batch placement: time −3%, mixed-job height +2.5%, and three parts left unplaced.
- **Decision.** Reverted to scoring every orientation. The saving disappears once batching is on, and the combination is worse. The switch remains in the code, off.

### Iteration 5: restart search (capability). Reverted.

- **Hypothesis.** Since build height varies by a few percent with small perturbations, rebuilding the whole layout with a perturbed part order and keeping the best should find lower builds than lifting and re-inserting the top layer.
- **Result** (screen A): −0.3%, −2.0% and −0.9% height for 3.1× the energy of construction alone. No better than the existing search, at higher cost.
- **Decision.** Reverted. The code remains, off.

### Iteration 6: short improvement search (efficiency). Kept; trade-off recorded.

- **Weakness.** The improvement search is where the first version spent most of its energy for almost no height (see the screens).
- **Change.** Stop after 2 stalled rounds instead of 6, and lift at most 15% of the parts from the top quarter of the build instead of 40% from the top 45%.
- **Result** (row E3 against row E2). Reference: time −63%, energy −64%, height +2.0%. held-many_small: time −92%, energy −92%, height +2.8%. held-mixed: height −0.7%, energy −22%.
- **Trade-off and decision.** On its own this trades about 2% of build height on two scenarios for 60–90% of the energy. Under the default objective that alone would not be acceptable, so it was judged in the configuration it ships in: with the finer grid of iteration 8, the long search gives *exactly the same* build height on all five scenarios (row E7 against row E5) for 2–3× the energy. Kept. The search still runs, still explores order and position, and still stops by convergence and says so.

### Iteration 7: batch placement of copies (efficiency). Kept in a restricted form.

- **Hypothesis.** Copies of a part can be placed from one evaluation of the placement maps: take the best candidate sites in turn and re-check each exactly against what has been placed since.
- **First attempt, reverted.** Keeping the 4,096 best positions per orientation with a removability test on each made the many-small-parts job *slower* (29.5 s → 58.8 s) and no better. The best positions are also neighbouring shifts of one site, so later copies went to poor places: on the Reference scenario it gave 112.5 mm against 88.2 mm.
- **Second attempt.** Candidates are the best position in each block the size of the part (distinct sites), and removability is tested only when a candidate is taken. Screen A: time −44%, energy −45%, height +0.3 to +0.7%.
- **Held-out** (row E2 against E1): Reference energy −11%; held-many_small height **+5.0%**. And in the final configuration (row E5 against E6): without batching the Reference job is 4.4% lower, but the dense mixed job places only 209 of 382 parts inside its budget.
- **Decision.** Batching is needed for jobs with many parts and harmful for jobs shaped by a few large ones, so it is applied by size: only parts whose largest dimension is at most a tenth of the smallest build extent are placed in batches. On the tuning seeds this matched the no-batching height on Reference-sized jobs (78.38 mm) for 24% less energy.

### Iteration 8: gap-aware cell size (capability). Kept.

- **Hypothesis.** On the packing grid the keep-out radius is the gap rounded up to whole cells. A cell size the gap divides evenly wastes nothing.
- **Change.** Among cell sizes up to 30% coarser than the budget allows, take the one with the smallest overshoot.
- **Result.** Screen A: small-part jobs −5.6% height, 9% less time. Row E4 against E3: held-many_small −3.7% height and half the time; nothing worse.

### Iteration 9: 8 million packing cells instead of 4 million (capability). Kept.

- **Hypothesis.** The energy freed by iterations 6 and 7 buys more build height as grid resolution than it did as search.
- **Result** (row E5 against E4). Reference −6.6% height, held-mixed −11.3%, held-many_small −14.3%. Time and energy rise, but stay below the first version on the Reference scenario. On the two scenarios whose height is set by one tall part (large_with_filler, adversarial) the finer grid costs energy and gains nothing.
- **Decision.** Kept: it is the largest quality gain of the cycle. 12 million cells gave nothing more on the screen and 16 million cost 3× for 3–5%.

### Iteration 10: work plan fitted to the time budget (capability). Kept.

- **Weakness.** With size-limited batching, the dense held-out mixed job no longer finished inside its 120 s budget (row E9: 313 of 382 placed).
- **Change.** Before starting, estimate the number of placement evaluations from the part list and the cell count, at a fixed nominal speed. If construction would not fit in 60% of the budget, batch every part; if it still would not, halve the cell budget until it does. The plan uses a constant, not a timing, so it is reproducible.
- **Result** (row E10). held-mixed: 382 of 382 placed at 49.50 mm. Reference keeps the unbatched large parts and its 80.15 mm.

### The Stress scenario (300 mm cube, 10 µm voxels, 500 mixed parts)

First run with the defaults of iteration 10, single run:

| | Result | Target |
|---|---|---|
| Parts placed | 500 of 500, verifier pass | |
| Time to a verified layout | 1733 s: pack 326, refine 1152, verify 254 | 1800 s |
| Peak memory | 6.28 GB | 8 GB |
| Smallest gap | 20 voxels (0.200 mm), as requested | |
| Energy | 95.0 kJ | |

Both targets were met, but the profile showed two problems, addressed in iterations 11 and 12.

### Iteration 11: refinement voxelizes a part's surface tiles one at a time and stops at the first blocked tile (efficiency). Kept.

- **Weakness.** In the first Stress run the 10 µm refinement level took 1120 s to lower the build by 0.22 mm (0.1%); the three coarser levels together took 30 s for 4.7 mm. For every part the code voxelized *all* of its downward-facing surface at print resolution before testing any of it, although at the finest level most parts are already in contact and cannot move.
- **Change.** Tiles are voxelized inside the test loop, and the loop stops as soon as one tile shows the part cannot move.
- **Result** (Stress, single runs): refinement 1152 s → 17.8 s, with the same final height (208.13 mm) and the same smallest gap (exactly 20 voxels). Reference: unchanged height and gap, refinement 4.6 s → 4.4 s.
- **Also added: a negligible-gain rule.** Refinement stops before a level whose predicted gain (the previous level's gain scaled by the cell-size ratio) is under 0.2% of the build height, unless the level is cheap. Forced on at Stress it gives 633 s, a build 0.1% taller and a smallest gap of 25 voxels; forced on at Reference it costs 0.25% of height to save 3 s, which is why cheap levels are exempt. With the tile change it no longer triggers on any benchmark scenario; it remains as a guard for very large, flat parts.

### Iteration 12: bounded verifier caches (efficiency: memory). Kept.

- **Weakness.** Peak memory at Stress was 6.3–6.9 GB against a pre-run estimate of 2.4 GB. A five-second memory sampler showed the packer steady at about 1 GB and the **verifier** growing to 7 GB of working set and 8 GB of private memory, at which point Windows was trimming the process: it was leaning on the page file, which the brief forbids. Two verifier structures grew with the surface area of every part at print resolution: a triangle index for every 64-voxel brick, and per-column ray-crossing tables cached per part.
- **Change.** Triangles are indexed on coarse cells of 4 × 4 × 4 bricks and the triangles of a single brick are filtered from its coarse cell on demand; the crossing tables share one global cap. The verifier's known-answer tests and brute-force cross-checks pass unchanged.
- **Result** (single runs, same layouts):

| | Before | After |
|---|---|---|
| Stress peak memory | 6.88 GB | 1.30 GB |
| Stress verification time | 308 s | 156 s |
| Stress total time | 633 s (with the gain rule forced on) | 502 s |
| Stress energy | 32.6 kJ | 29.2 kJ |
| Reference peak memory | 1.32 GB | 0.88 GB |
| Reference verification time | 4.9 s | 9.6 s |

- **Decision.** Kept. It costs about 5 s of verification on the Reference scenario and removes the page-file dependence at Stress. The Stress scenario now takes 502 s and 1.30 GB against targets of 1800 s and 8 GB.

### Iterations 13 to 15: three further candidates, none kept

Each was evaluated on the held-out set and the Reference scenario, three runs each, against row E11 (the defaults after iteration 12). Height in mm, time in s, energy in J.

| Row | Configuration | Reference | held-mixed | held-many_small | held-large_with_filler | held-adversarial |
|---|---|---|---|---|---|---|
| E11 | defaults after iteration 12 | 80.15 · 64.4 · 3727 | 49.50 · 69.3 · 4035 | 9.00 · 18.4 · 1024 | 20.60 · 7.0 · 390 | 32.20 · 12.6 · 751 |
| E12 | iteration 13: 12 million cells | 80.15 · 91.0 · 5220 | 49.50 · 69.1 · 3941 | 9.00 · 18.3 · 974 | 20.60 · 7.0 · 396 | 32.20 · 12.4 · 730 |
| E13 | iteration 14: batches of 16 copies | 80.15 · 64.6 · 3628 | 49.50 · 69.9 · 3899 | 9.00 · 18.4 · 1017 | 20.60 · 6.6 · 369 | 32.20 · 12.5 · 750 |
| E14 | iteration 15: height weight 40 (from 12) | 83.00 · 64.7 · 3605 | 49.50 · 69.5 · 3920 | 8.80 · 27.6 · 1558 | 20.60 · 7.0 · 388 | 32.20 · 12.5 · 744 |

- **Iteration 13, 12 million cells.** Hypothesis: more resolution still pays. Result: identical build heights everywhere; Reference takes 41% longer and 40% more energy. Reverted.
- **Iteration 14, batches of 16.** Hypothesis: larger batches save more evaluations. Result: identical build heights; time and energy within the run-to-run spread. Reverted (no gain).
- **Iteration 15, stronger height weight.** Hypothesis: a stronger pull toward the floor lowers builds. Result: held-many_small 2.2% lower but 50% slower; Reference 3.6% *higher*. Reverted.

### Stopping

Iterations 13, 14 and 15 each gained less than 2% on the headline quality and efficiency metrics on the held-out set, and iteration 15 is also the limit of fifteen. The cycle stops here.

## Before and after

First complete version (`baseline-v0`) against the final defaults, held-out set and Reference scenario, three runs each, medians. Every run passed the verifier with nothing withdrawn. Energy is measured (CPU package counter plus sampled GPU power, whole machine).

| Scenario | Parts placed | Build height mm | Time s | Peak memory GB | Energy J |
|---|---|---|---|---|---|
| **Reference** | 200/200 → 200/200 | 88.20 → **80.15** (−9.1%) | 91.3 → **64.4** (−29%) | 1.43 → **0.88** | 5452 → **3727** (−32%) |
| held-mixed | 382/382 → 382/382 | 55.90 → **49.50** (−11.4%) | 64.9 → 69.3 (+7%) | 0.72 → 1.15 | 3907 → 4035 (+3%) |
| held-many_small | 300/300 → 300/300 | 10.10 → **9.00** (−10.9%) | 54.5 → **18.4** (−66%) | 0.52 → 0.73 | 2877 → **1024** (−64%) |
| held-large_with_filler | 150/150 → 150/150 | 20.60 → 20.60 | 5.8 → 7.0 (+21%) | 0.56 → 0.91 | 326 → 390 (+20%) |
| held-adversarial | 32/32 → 32/32 | 32.20 → 32.20 | 5.2 → 12.6 (+142%) | 0.54 → 0.99 | 274 → 751 (+174%) |

Headline: energy per verified layout on the Reference scenario fell by 32% while the layout got 9.1% lower.

What got worse, plainly: on the two held-out scenarios whose build height is fixed by one tall part (large_with_filler and adversarial), the finer packing grid costs 20% and 174% more energy for no gain in height. In absolute terms these are 64 J and 477 J, and both runs still finish in 7 and 13 seconds. The engine cannot tell in advance that a job's height is already decided, so it pays for resolution it does not need there. Peak memory is higher on the small scenarios for the same reason (a finer grid), and lower on the large ones because the verifier's caches are now bounded.

The Stress scenario has no first-version measurement under the same conditions (the first version was never run on it). Its first run in this cycle took 1733 s and 6.28 GB; it now takes 502 s and 1.30 GB (single runs), against targets of 1800 s and 8 GB.

## After the cycle: multi-step exits (`multi_step_removal`, off by default)

Hypothesis: letting parts into pockets they can only leave by several straight moves lowers builds. Tuning jobs only, seed given, 0.1 mm voxels, 3 threads, one run each. Height in mm, CPU time in s. "Multi-step" is the number of parts the packer placed that way with at most 3 moves. "Control" has the switch off and `height_weight` changed from 12 to 12.05, which means nothing in itself and shows how far heights move by chance.

| Job | Off | On | Control | Multi-step |
|---|---|---|---|---|
| adversarial, fill 0.04, seed 31 | 23.90 · 55 | 23.90 · 60 | | 0 of 53 |
| adversarial, fill 0.04, seed 32 | 32.60 · 79 | 32.60 · 92 | | 3 of 70 |
| adversarial, fill 0.04, seed 33 | 25.80 · 42 | 25.80 · 41 | | 0 of 33 |
| adversarial, fill 0.04, seed 34 | 21.10 · 94 | 21.10 · 105 | | 4 of 80 |
| adversarial, fill 0.08, seed 31 | 37.80 · 192 | 37.80 · 207 | | 23 of 124 |
| adversarial, fill 0.08, seed 32 | 34.30 · 194 | 33.90 · 165 | 34.30 · 178 | 20 of 89 |
| adversarial, fill 0.08, seed 33 | 25.80 · 54 | 25.80 · 57 | | 0 of 35 |
| adversarial, fill 0.08, seed 34 | 36.20 · 142 | 35.90 · 127 | 35.20 · 123 | 17 of 97 |
| mixed, fill 0.15, seed 31 | 33.10 · 171 | 33.10 · 161 | 33.10 · 145 | 17 of 120 |
| mixed, fill 0.15, seed 32 | 42.70 · 321 | 42.80 · 335 | 42.30 · 366 | 40 of 246 |
| mixed, fill 0.15, seed 33 | 49.70 · 544 | 49.30 · 590 | 49.20 · 495 | not counted |
| mixed, fill 0.15, seed 34 | 54.40 · 750 | 53.40 · 727 | 54.40 · 680 | 109 of 418 |
| tune-mixed | 41.20 · 470 | 40.90 · 354 | | 69 of 220 |
| tune-large_with_filler | 37.70 · 51 | 37.70 · 49 | | 0 of 150 |
| tune-many_small | 9.50 · 47 | 9.50 · 54 | | 2 of 300 |

- **Generated jobs: no gain that can be told from chance.** Over the six jobs with a control the heights add up to 250.4 (off), 248.4 (on) and 248.5 (control). In every one of these layouts the verifier found an order with straight exits only, so the multi-step placements were not even needed to take the parts out.
- **Allowing 5 moves instead of 3** changes little: 248.3 over the same six jobs.
- **CPU time.** The spread between runs with the same layout is about 20% here, larger than any effect of the switch. Counted directly, the path searches took 0.3 s or less per job, of 47 to 750 s.
- **A job made to need it.** A closed housing of 50 × 50 × 26 mm with a 20 mm window in its top, and blocks of 9 × 9 × 7 mm, on a 60 × 60 mm plate. Height off → on: 20 blocks 26 → 26, 24 blocks 31 → 26, 28 blocks 31 → 31, 32 blocks 32 → 31, 36 blocks 35 → 31, 40 blocks 35 → 35, 48 blocks 40 → 35. Six blocks go to the cavity's corners and need 2 or 3 moves. The gain comes in steps because it is a layer of blocks saved or not.
- **Decision.** Kept, off by default.

## After the cycle: four changes scored together (version 1.1.0)

Four of the next steps listed in the final summary were built in parallel, each behind its own switch, and scored one at a time on a quiet machine: the `scenarios`, `presets` and held-out jobs, plus two new held-out jobs with 3,000 and 10,000 small parts. The rule was the one used in the cycle: a change is switched on only if it improves a tracked number by more than the spread between runs without making another meaningfully worse, on the held-out jobs too, with every layout verified.

- **Per-job packing grid (`adaptive_grid`).** No layout can be lower than the tallest part lying flat. If the parts leave enough room, the job is first tried on a coarse grid; if everything fits at that lowest height, no finer grid can help and the search is over.
- **Direct search (`local_update`).** Positions are tested on bit masks around the parts already placed, instead of with Fourier transforms of the whole volume. The time saved buys a finer grid: 16 times as many cells for jobs of many small parts, 4 times for all others (`local_all_jobs`).
- **Lateral refinement (`lateral_refine`).** After packing, parts also move sideways, turn, and the highest ones are placed again, so that parts can drop further.
- **Multi-step removability (`multi_step_removal`).** See the previous section.

Each change on its own, three runs each, median height in mm · time in s · energy in J:

| Job | 1.0.0 search | Per-job grid | Direct, small parts only | Direct, all jobs | Lateral | Multi-step |
|---|---|---|---|---|---|---|
| small | 16.50 · 9.8 · 610 | 16.50 · 1.8 · 62 | 16.50 · 9.8 · 588 | 16.50 · 2.3 · 89 | 16.50 · 12.5 · 698 | 16.50 · 9.9 · 610 |
| reference | 80.15 · 65.7 · 3740 | 80.15 · 65.1 · 3649 | 80.15 · 65.5 · 3717 | 80.15 · 19.9 · 942 | 80.15 · 77.4 · 4337 | 80.15 · 67.4 · 3805 |
| preset-many_small | 14.90 · 18.2 · 946 | 14.90 · 18.8 · 999 | 13.40 · 2.0 · 77 | 13.40 · 2.0 · 77 | 14.70 · 20.8 · 1083 | 14.90 · 18.6 · 973 |
| preset-mixed | 46.00 · 25.8 · 1417 | 46.00 · 28.3 · 1529 | 46.00 · 25.7 · 1536 | 44.30 · 9.3 · 497 | 44.90 · 31.2 · 1685 | 46.00 · 25.4 · 1429 |
| preset-large_with_filler | 61.30 · 6.3 · 356 | 61.30 · 1.3 · 44 | 61.30 · 6.3 · 371 | 61.30 · 3.0 · 135 | 61.30 · 6.6 · 364 | 61.30 · 6.2 · 352 |
| preset-adversarial | 42.00 · 4.4 · 181 | 42.00 · 2.7 · 91 | 42.00 · 4.4 · 184 | 42.00 · 4.0 · 169 | 42.00 · 5.0 · 248 | 42.00 · 4.3 · 181 |
| held-many_small | 9.00 · 18.2 · 1007 | 9.00 · 18.3 · 1056 | 8.40 · 0.8 · 25 | 8.40 · 0.8 · 23 | 8.70 · 23.3 · 1281 | 9.00 · 18.3 · 983 |
| held-mixed | 49.50 · 70.4 · 4084 | 49.50 · 71.1 · 4189 | 49.50 · 69.3 · 3914 | 49.20 · 8.6 · 464 | 48.70 · 81.9 · 4687 | 48.30 · 70.1 · 3925 |
| held-large_with_filler | 20.60 · 7.0 · 395 | 20.60 · 0.9 · 27 | 20.60 · 7.0 · 388 | 20.60 · 1.2 · 37 | 20.60 · 10.5 · 557 | 20.60 · 7.0 · 377 |
| held-adversarial | 32.20 · 12.8 · 785 | 32.20 · 2.8 · 115 | 32.20 · 12.5 · 730 | 32.20 · 3.2 · 151 | 32.20 · 13.3 · 752 | 32.20 · 12.9 · 787 |
| held-thousands | 71.70 · 193.7 · 10241 | – | 67.20 · 19.2 · 899 | – | – | – |
| held-ten-thousand | 149.80 · 524.6 · 27487 | – | 150.00 · 65.6 · 3672 | – | – | – |

"Direct, all jobs" was scored with 4 times the cells for every job. The two jobs with thousands of parts were only run where the change could apply. Stress was only run with the final combination.

All changes that were switched on, together:

| Job | Parts placed | Build height | Change | Time | Energy | Peak memory |
|---|---|---|---|---|---|---|
| small | 30 → 30 of 30 | 16.50 → 16.50 mm | same | 9.8 → 2.1 s | 610 → 77 J | 0.78 → 0.11 GB |
| reference | 200 → 200 of 200 | 80.15 → 75.35 mm | -6.0% | 65.7 → 39.0 s | 3740 → 1840 J | 0.89 → 0.66 GB |
| stress | 500 → 500 of 500 | 208.13 → 182.10 mm | -12.5% | 489.8 → 495.8 s | 24644 → 22589 J | 1.31 → 1.23 GB |
| preset-many_small | 500 → 500 of 500 | 14.90 → 13.20 mm | -11.4% | 18.2 → 10.5 s | 946 → 441 J | 0.56 → 0.25 GB |
| preset-mixed | 233 → 233 of 233 | 46.00 → 43.10 mm | -6.3% | 25.8 → 14.1 s | 1417 → 696 J | 0.62 → 0.44 GB |
| preset-large_with_filler | 250 → 250 of 250 | 61.30 → 61.30 mm | same | 6.3 → 1.3 s | 356 → 40 J | 0.70 → 0.10 GB |
| preset-adversarial | 17 → 17 of 17 | 42.00 → 42.00 mm | same | 4.4 → 3.0 s | 181 → 108 J | 0.63 → 0.14 GB |
| held-many_small | 300 → 300 of 300 | 9.00 → 8.20 mm | -8.9% | 18.2 → 5.6 s | 1007 → 204 J | 0.73 → 0.10 GB |
| held-mixed | 382 → 382 of 382 | 49.50 → 48.40 mm | -2.2% | 70.4 → 20.8 s | 4084 → 1040 J | 1.16 → 0.51 GB |
| held-large_with_filler | 150 → 150 of 150 | 20.60 → 20.60 mm | same | 7.0 → 0.7 s | 395 → 16 J | 0.91 → 0.07 GB |
| held-adversarial | 32 → 32 of 32 | 32.20 → 32.20 mm | same | 12.8 → 3.1 s | 785 → 138 J | 0.99 → 0.12 GB |
| held-thousands | 3000 → 3000 of 3000 | 71.70 → 67.00 mm | -6.6% | 193.7 → 33.3 s | 10241 → 1609 J | 1.16 → 1.16 GB |
| held-ten-thousand | 2419 → 3727 of 10000 | 149.80 → 150.00 mm | +0.1% | 524.6 → 88.4 s | 27487 → 4625 J | 0.84 → 1.20 GB |

Twenty-four fresh jobs (seeds 201 to 206, one run each), the three winners together against the 1.0.0 search. The small-part jobs here still used 4 times the cells:

| Kind | Lower / same / higher | Mean height | Total time | Total energy |
|---|---|---|---|---|
| many small parts | 6 / 0 / 0 | −13.0% | 113 → 36 s | 6080 → 1480 J |
| adversarial | 3 / 3 / 0 | −3.2% | 161 → 96 s | 8705 → 4701 J |
| mixed | 6 / 0 / 0 | −2.8% | 443 → 117 s | 24475 → 5818 J |
| reference size | 6 / 0 / 0 | −5.0% | 415 → 246 s | 22447 → 12631 J |

**Decisions**

- **Per-job grid, direct search for all jobs, lateral refinement: on by default.** Lateral refinement costs time on its own (up to half as much again on jobs it cannot lower). It is kept because it lowers builds and the other two save far more than it costs.
- **Multi-step removability: stays off.** Held-mixed went from 49.50 to 48.30 mm, and on the fresh mixed jobs it lowered 5 of 6 (−1.9% on average, none higher). The other fresh kinds showed nothing: small +0.5%, adversarial 0%, reference −0.5%. The control in the previous section moves heights by a similar amount, so this may be a small real effect on dense mixed jobs or chance; it is not settled. It also cannot be combined with the direct search, which gains more.

**Settings tried and not used**

- 8 or 16 times the cells for general jobs: 0 to 3.4% lower at 2 to 6 times the cost. Kept at 4.
- 4 times the cells for thousands of small parts: 69.4 mm on held-thousands against 67.2 mm with 16 times. This is why there are two settings.
- The coarse attempt is skipped when the parts would fill more than 40% of the lowest possible build. This limit was lowered from 50% **after** seeing the scores: no attempt had succeeded above 33%. When an attempt would have failed anyway, skipping it saves time and leaves the layout as it was.

**Checks**

- Every one of the 384 scoring runs passed the verifier with nothing withdrawn, and repeated runs gave identical layouts, except that the 1.0.0 search on the 10,000-part job ran into its time budget and placed 2408 or 2419 parts.
- The final check takes longer on the tighter layouts: about 155 → 353 s on Stress, 9 → 20 s on Reference. More surfaces lie right at the required gap, where only the exact test decides.
- With the switches off, the engine gives exactly the layouts of 1.0.0 on the two jobs compared.
- The known-answer and brute-force tests of the verifier were not edited.

## What the three tracks covered

- **Capability.** Build height (iterations 7 to 10), parts placed inside the time budget (3 and 10), and failure hunting: the importer is fuzzed in its test suite (300 mutated files per format on every run; a 250,000-file soak found no crash), the pipeline tests sweep 10 µm and 100 µm voxels, tiny and oblong volumes, zero and 60-voxel gaps, all four presets including adversarial, and both rotation sets. Every failure found during the work became a regression test or a logged fix: the overlap on cell-aligned faces, parts left unplaced in removable-only pockets, and construction cut off at half the budget.
- **Efficiency.** Thread count (1), the search's stopping rule (6), batching (7), refinement (11), memory (12). The search stops by convergence and says so; nothing in the engine or the application polls or spins.
- **Usability.** See `docs/usability-review.md`.

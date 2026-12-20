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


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


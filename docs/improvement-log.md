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


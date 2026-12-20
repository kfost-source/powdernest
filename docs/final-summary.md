# Final summary

PowderNest 1.0.0, delivered 20 December 2026.

## What works

- **Import.** STL (binary and ASCII), OBJ and 3MF, with a unit setting for the formats that carry none. Meshes are checked for watertightness and winding; safe repairs (merging vertices, fixing winding, closing small holes, removing enclosed voids) are made and reported; anything that cannot be made into a solid is rejected with a reason the operator can act on.
- **Nesting.** True-shape nesting on a packing grid with FFT placement, a short improvement search that stops when it converges, and refinement in whole print voxels. The engine holds a valid layout at all times, returns it on cancel or when the time budget ends, and never allocates a print-resolution grid for the volume.
- **Verification.** An independent verifier checks containment, the spacing rule at print-voxel resolution and removability from scratch. A layout is only reported once it passes. The packer's and the verifier's voxelizers are separate implementations that agree bit for bit.
- **Random part generator.** Eighteen shape kinds and four presets, seeded, through the same import path as user files.
- **Desktop application.** Dark, one window, a four-step workflow, a 3D preview with selection and a Z cut, results panel, approval-gated export, self-test button. Idle, it uses 0.2–0.5% of one core and no measurable GPU power.
- **Export.** A versioned JSON manifest and one 3MF file. `pnest verify` re-verifies a job from its manifest and `pnest replay` reproduces the layout.
- **Packaging.** One 7.6 MB installer, built by one command from a clean checkout, per-user with no administrator rights.

## What was measured

All from the installed package, three runs each, medians; energy measured from the CPU package counter and sampled GPU power. Details: `docs/benchmark-report.md`.

| Scenario | Target | Measured | Parts placed | Build height | Baseline height |
|---|---|---|---|---|---|
| Small: 100 mm, 100 µm, 30 parts | 60 s, 2 GB | 10.1 s, 0.78 GB | 30 of 30 | 16.50 mm | 16.50 mm |
| Reference: 300 mm, 50 µm, 200 parts | 600 s, 6 GB | 64.3 s, 0.89 GB | 200 of 200 | 80.15 mm | 123.30 mm |
| Stress: 300 mm, 10 µm, 500 parts | 1800 s, 8 GB | 490.8 s, 1.30 GB | 500 of 500 | 208.13 mm | 281.44 mm |

- All three targets are met.
- All 42 benchmark runs passed the verifier with nothing withdrawn; repeated runs gave identical layouts.
- The smallest achieved gap equals the requested 20 voxels in every true-shape run.
- The test suite has 161 tests and passes.
- The improvement cycle ran 15 logged iterations and stopped by its own rule. On the Reference scenario it cut energy per verified layout by 32% (5452 J to 3727 J) while lowering the build by 9.1% (88.20 mm to 80.15 mm). The before-and-after table for the held-out set is at the end of `docs/improvement-log.md`.

## Installed-package test

Done in the owner's current Windows account (decision 27), not on a clean machine.

| Step | Result |
|---|---|
| Build | `build.ps1` ran the test suite and produced `dist\PowderNest-Setup-1.0.0.exe`, 7,994,612 bytes, SHA-256 `038bd98ac3b23241c00a5053d666dec9dd2c2344b285db89d43aa8db4cd23dc3` |
| Install | Silent, per-user, no administrator prompt; files in `%LOCALAPPDATA%\Programs\PowderNest`; Start menu entry created |
| Self-test, installed copy, PATH reduced to Windows | Passed in 3.7 s, seven of seven checks |
| Desktop application, installed copy, PATH reduced to Windows | Ran the whole workflow by script: random parts, nest, review, approve, export, self-test. The exported job verified and replayed exactly (70 of 70 placements) |
| Benchmark, installed copy | The report above |
| Dependencies | Both executables import only Windows system DLLs, all present in System32 |
| Uninstall | Install folder, Start menu entry and uninstall registry entry removed; with `/REMOVEDATA` the settings and log folder too |

What this does **not** prove:

- Behaviour on a Windows installation that has never had the development tools, or on another user account. The dependency audit makes a missing-DLL failure unlikely, but it is not a substitute.
- Behaviour on a machine without a Direct3D 12 or Vulkan capable GPU, or with a different GPU.
- The installer's optional "add `pnest` to my PATH" task. It was left off so the test would not edit the owner's PATH; its add and remove code has not been exercised.
- The interactive installer pages and the uninstaller's "remove settings?" prompt; only silent mode was run.

## What falls short of the brief

1. **Clean-install test.** As above: not run in a clean environment.
2. **Removability is conservative by design, and narrower than the design note proposed.** Only straight-line removal along an axis is certified. Arrangements that need a multi-step path or a rotation are never produced. The flood-fill fallback in the design note was not built.
3. **Refinement tightens gaps along Z only.** Lateral gaps keep the width the packing grid left. The *smallest* gap equals the request, but the typical lateral gap is wider than requested by up to about two packing cells.
4. **Orientation sets.** "None", 24 axis-aligned orientations and a 45° set are implemented. The 45° set is covered by tests but was not benchmarked.
5. **The search is short.** The brief asked for a real search over order, orientation and position. Orientation and position are searched exhaustively for every part; part order is explored by a lift-and-reinsert search that now stops after two stalled rounds, because measurement showed the longer search cost 2–3× the energy for at most 1% of height. A restart search was tried and rejected.
6. **True-shape nesting does not always beat the baseline.** On the Small scenario both give the same build height, and the true-shape packer takes 10 s to the baseline's 0.7 s.
7. **Two held-out scenarios use more energy than the first version for no gain** (those whose height is set by one tall part): the engine cannot tell in advance that resolution will not help.
8. **Jobs with many thousands of parts** are placed at roughly 0.1–0.6 s per evaluation. The work plan coarsens the grid to fit the time budget, but very large jobs will lose quality or leave parts unattempted when the budget ends.
9. **Memory estimate.** The pre-run estimate is now an upper bound on what was measured (about 2.4 GB estimated against 0.9–1.3 GB used), but it is a formula, not a guarantee, and it was wrong by 2.6× before the verifier's caches were bounded.
10. **GPU compute.** Not used. The CPU path meets every target.
11. **The interface was reviewed from scripted screenshots at 1920 × 1080.** Nobody has used it by hand, and it was not viewed at 2560 × 1440 or at a display scaling other than 100%. While nesting, the 3D view shows the empty volume, not the layout so far.
12. **Energy** covers the CPU package and the GPU only.
13. **Linux** was not built or tested.
14. **Code signing** is out of scope; Windows shows an unknown-publisher warning.

## Raised during the work

- The brief's "equivalent" dilation form of the spacing rule contradicts numbered rule 2 when the diagonal gap exceeds the linear gap. The numbered rules are implemented (decision 2). Flat faces are then held apart by the diagonal gap in any case, so the linear gap only acts on its own when it is the larger.
- "Maximize packing density within that height" cannot discriminate between layouts; lower mean part height is used as the third criterion (decision 3).
- A run cut off by the clock cannot be bit-reproducible from inputs alone; it is reproducible from its manifest (decision 4).
- The NVIDIA driver's cumulative GPU energy counter over-counts several-fold on this card (decision 24).

## What I would do next

1. Run the installer on a clean Windows 11 machine, and on one without a discrete GPU.
2. Lateral refinement, or a second placement pass at print resolution for the top layer: the remaining slack is sideways.
3. Decide per job whether a finer grid can pay, so sparse jobs stop spending energy on resolution they do not need.
4. A multi-step (flood-fill) removability test, to allow nesting in pockets that are reachable but not along one straight line.
5. Show the layout so far in the 3D view while nesting.
6. A faster path for jobs with thousands of small parts (a local search window instead of a whole-grid FFT per evaluation).
7. Use the process data, when it exists, to replace the placeholder gaps and refine the spacing rule; that is a change to one component (`rule.rs`) and the verifier's statement of the rule.

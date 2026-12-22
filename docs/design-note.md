# Design note: 3D nesting engine

Status: for review, 19 December 2026. No engine code has been written.

Three terms are used throughout. A **print voxel** is the machine's voxel (10 to 100 µm). A **packing cell** is a cube of k × k × k print voxels, aligned to the print grid, used for searching. A **brick** is a 64³ block of print voxels in a part's own frame, stored as a 32 KiB bitmap.

## 0. What I confirmed on this workstation

| Item | Finding |
|---|---|
| CPU | Core Ultra 5 225F: 6 performance cores (logical CPUs 0, 5–9) and 4 efficiency cores (1–4), no hyper-threading |
| Memory | 15.52 GB usable, one 16 GB module. Only 5.45 GB was free when I checked (see section 10) |
| GPU | RTX 5060, 8,151 MiB per the NVIDIA driver. WMI reports a capped 4 GB |
| Display, disk, OS | 2560 × 1440; 954 GB SSD with 439 GB free; Windows 11 Home build 26300 |
| Energy counters | CPU package and core counters are readable without admin rights. The memory (DRAM) counter reads zero |
| Tooling | Python 3.14 and 3.15, git, winget. No compiler, no Rust, no installer builder |

I read Cui et al. (SIGGRAPH 2023) in full, including the appendices. Section references below are to that paper.

## 1. Spatial representation and the scale problem

Nothing is ever stored for the whole volume at print resolution. There are three representations:

1. **Exact geometry.** At import, vertices are snapped to a 1 nm integer lattice. Voxel sizes are whole micrometres and the 24 rotations are signed permutations, so everything downstream is integer arithmetic. A part's print-voxel occupancy is then a pure function of (mesh, rotation, voxel size), with no floating-point tolerance, and a placed copy is that occupancy shifted by an integer vector.
2. **Packing grid.** A dense grid of packing cells over the build volume, with k chosen so the grid stays near 3–4 million cells. The search runs here.
3. **Bricks.** Print-resolution occupancy is generated one brick at a time, only where two parts come within the gap of each other, and held in a size-capped cache keyed by (mesh hash, rotation, voxel size, brick index). Copies of a part share bricks.

| Scenario | Print voxels per axis | k | Packing cell | Cells | One 3D FFT, measured here |
|---|---|---|---|---|---|
| Small | 1,000 | 10 | 1 mm | 1.0 M | 3 ms |
| Reference | 6,000 | 40 | 2 mm | 3.4 M | 13 ms |
| Stress | 30,000 | 200 | 2 mm | 3.4 M | 13 ms |

The FFT times are single-threaded SciPy on this CPU; a 27 M-cell grid (1 mm cells at 300 mm) took 135 ms, which is why I don't search at that size.

Before a run, the engine adds up the packing grids, the per-thread FFT buffers, the brick cache cap, the meshes and the display meshes, compares the total with `memory_budget_gb` and with the physical memory actually free, and refuses with the numbers if it doesn't fit. I expect the Reference scenario to need well under 2 GB. This design moves the binding constraint from memory to time spent at print resolution in refinement and verification.

## 2. Why the coarsening is conservative

Write F for the set of forbidden voxel offsets defined by the spacing rule. F is the replaceable component.

- **Occupancy.** A packing cell is marked occupied if any solid lies in its interior. Every occupied print voxel therefore sits inside an occupied cell.
- **Spacing.** A cell offset Δ is forbidden if any offset d in F satisfies kΔᵢ − (k−1) ≤ dᵢ ≤ kΔᵢ + (k−1) on every axis. Two voxels in cells Δ apart differ by exactly such a d, so if a voxel pair violates F, its cell pair is forbidden. Read the other way: a layout that is valid on the packing grid is valid at print resolution. For the rule in the brief this gives a cube of radius ⌈gap_diagonal / k⌉ cells joined with a cross of radius ⌈max(gap_linear, gap_diagonal) / k⌉. The derivation works for any F, so changing the rule does not touch the packer.
- **Containment.** A cell is usable only if all of its print voxels respect the wall margin.
- **FFT is advisory.** FFT output is floating point. It only proposes positions. Each chosen position is confirmed by an exact integer overlap count, and no layout is a result until the independent verifier passes it.

The cost is wasted space. On the Reference scenario the search leaves neighbours 2 to 6 mm apart against a requested 1.0 mm. Section 3 describes how refinement recovers that.

## 3. Nesting algorithm

**Placement kernel (paper §3.1).** For one part in one orientation, a single FFT correlation against the keep-out grid gives every collision-free position at once. A second correlation against a distance field scores how snugly the part fits its neighbours. A height term makes lower positions win. This is true-shape nesting: small parts fall into concavities because the correlation sees the real cell shape. With `nest_in_concavities` off, a part's keep-out becomes its convex hull.

**Construction.** Parts are placed largest first by bounding-box volume, each in its best orientation. The paper measured random order at 29.9% density against 34.7% for largest-first (§B.3). Finer rotation sets gained at most one point of density on two of its benchmarks, lost five on the third and took 2 to 20 times longer (§B.2), which supports 90° steps as your default.

**Search.** A large-neighbourhood search then runs: remove the parts that set the build height plus a seeded random selection, and reinsert them in a different order and orientation. A move is kept if it improves the objective. The paper's beam search over order gained only 0.35 points for 4× the time, so I put most of the budget into reinsertion at the top of the build and into refinement, not into reordering the whole job.

**Refinement.** Each part is then slid toward the floor and its neighbours in whole print voxels. Validity is checked on a local grid whose cell size halves each round (k, k/2, … 1), ending with exact brick tests against F. The report gives the achieved gap against the requested gap for every close pair. The paper found that refinement at 2 mm cells recovers about the density of a 1 mm search at much lower cost (§5.3).

**Anytime, convergence, determinism.** The best verified layout is always held. The search stops after a fixed number of rounds without improvement and says so. Orientations and candidate moves are evaluated in parallel in fixed-size rounds and reduced in a fixed order, so thread timing cannot change the result.

**Baseline.** A bounding-box shelf packer shares the data model and the verifier.

## 4. Removability

The check is the sequential straight-line test you suggested, with a fallback.

1. **Straight-line pass.** Part A is blocked along +Z by part B if some print-voxel column holds an A voxel below a B voxel. Only the lowest and highest voxel per column are needed. The test runs coarse-first and drops to bricks only where two parts share a cell. Any part unblocked in one of the six axis directions is removed, and the pass repeats.
2. **Flood-fill fallback (paper §4.1).** For parts still stuck, the engine floods the grid of collision-free translations from outside the volume. A part is removable if its position is reached.
3. **Repair.** Parts that remain stuck are taken out and reinserted using only flood-reachable positions (paper §4.3). The paper found this cheaper in density than restricting every placement.

The test is sound because a part moved along a collision-free translation path through voxel sets that contain the true solids cannot be linked with what stays behind.

Limits: it rejects arrangements that come apart only by rotating a part or by moving several parts together. It treats the powder as absent. Dense sets of rings pack loosely under any such test; the paper's ring benchmark reached 7–9% density.

## 5. Verifier

The verifier is a separate module with its own voxelizer and its own statement of the spacing rule, written from sections 1–3 of the brief and not from the packer's structuring element. It takes the layout and the original mesh files.

- **Containment:** exact integer bounds of each placed part against the volume and wall margin.
- **Spacing:** bounding-box cull, then brick-set cull, then exact bit tests on brick pairs at print resolution. This also yields the smallest achieved linear and diagonal gaps.
- **Removability:** its own straight-line and flood-fill search. "Not certified" is a failure.
- **Bookkeeping:** rotations are in the allowed set, every instance belongs to the job, and the metrics are recomputed.

The test suite also cross-checks the two voxelizers bit for bit.

## 6. Stack and packaging

**Recommendation: Rust for the engine, the command line and the desktop shell.**

| | Rust + egui + wgpu | Python + Numba + Qt + VTK |
|---|---|---|
| Embedding in printer software | Native library with a C interface | Needs a Python runtime and a JIT compiler |
| Installer (my estimates) | One static executable, roughly 15–30 MB | Roughly 200–400 MB, with a first-run compile delay |
| Exact integer geometry | Native 128-bit integers | Needs a slow fallback path |
| Idle behaviour | Repaints only on events | Achievable |
| 3D view and widgets | I write the viewport: camera, clipping, picking | VTK and Qt provide them |
| GPU compute later | Compute shaders through wgpu, no added size | CUDA libraries add gigabytes |
| Toolchain on this machine | Must install Rust and Inno Setup | Wheels exist for Python 3.14 |

The Python route gets a polished interface sooner. The Rust route gives a smaller, more predictable product and a core you can embed, at the cost of my writing the viewport and the geometry code (file parsers, repair, voxelizers). The generator builds boolean, lattice and organic shapes from signed distance fields, which yields watertight meshes without a boolean library.

Packaging: Inno Setup, per-user install with no admin rights, Start menu entry, clean uninstall, data under `%LOCALAPPDATA%`. One script builds the installer from a clean checkout with pinned dependencies.

## 7. Interface sketch

```
┌───────────────────────┬──────────────────────────────────────────┬──┐
│ 1 PARTS               │                                          │Z │
│  [Add files] [Random] │                                          │c │
│  name   qty  priority │          3D view (dominant)              │l │
│ 2 SETTINGS            │     build outline, axes, parts           │i │
│  Voxel      50 µm     │                                          │p │
│  Volume  300 300 300  │                                          │  │
│  Gap linear   20      │                                          │  │
│            = 1.00 mm  ├──────────────────────────────────────────┴──┤
│  Gap diagonal 20      │ RESULTS  200/200 placed · height 142.3 mm   │
│  ▸ Advanced           │ density 31% · ✓ PASS verifier · 4 m 12 s    │
│ 3 [   Nest   ]        │ Selected: bracket_07 copy 2 · pos · size    │
│ 4 [Approve] [Export]  │ Unplaced: none                              │
└───────────────────────┴─────────────────────────────────────────────┘
```

One accent colour marks the single primary action of the current step. Pass and fail carry an icon and a word as well as a colour.

## 8. Energy measurement

- **CPU:** the Windows energy meter exposes the package counter on this machine. I read it at 20.8 W with the machine near idle, and a two-second energy delta agreed with that figure. It is a real measurement, readable without admin rights.
- **GPU:** power from the NVIDIA driver, sampled once a second (11.6 W idle).
- **Not covered:** memory, SSD, fans and power-supply losses.

The harness reports gross energy and energy net of an idle baseline measured before each run. Where the counters are missing it falls back to CPU time and labels the numbers as a proxy. Thread count and core choice (6 performance cores against all 10) are settled by measuring joules per verified layout.

## 9. Main risks

1. **Print-resolution time at 10 µm.** The Stress scenario may need on the order of ten million bricks. My estimate is minutes, not hours, but it is an estimate. This is where I expect the first profile to point.
2. **Search depth.** One construction pass on Reference should take about a minute, leaving a few minutes of search. If that is too shallow, GPU FFT is the next step.
3. **Viewport effort and polish** on the Rust route.
4. **Toolchain.** I would use Rust's GNU target to avoid Visual Studio and admin rights. If a dependency needs the Microsoft toolchain, I will come back to you.
5. **Clean-install test.** Windows 11 Home has no Windows Sandbox or Hyper-V (section 10).

## 10. Points in the brief I need you to rule on

1. **Stack.** Rust as recommended, or Python. This also covers installing Rust and Inno Setup for your user account.
2. **The spacing rule contradicts its "equivalent" form.** When `gap_diagonal` is larger than `gap_linear`, the cube in the dilation form forbids on-axis offsets that numbered rule 2 allows. I propose the numbered rules as authoritative. A related consequence: two flat faces always contain voxel pairs one step off-axis, so rule 3 holds them at least `gap_diagonal` apart. `gap_linear` only has an effect of its own when it is the larger of the two.
3. **Objective 3 never decides anything.** With the placed set and the height fixed, packing density is fixed. I propose lower mean part height as the third criterion.
4. **Determinism against the time budget.** A run cut off by the clock or by Cancel depends on machine load. I propose: runs that end by convergence are reproducible from inputs and seed; the manifest records the round reached, and holds every placement, so any run can be reproduced from its manifest.
5. **Clean-install test.** Options are a fresh local user account that you create (it needs admin rights), or a virtual machine you provide. I will state exactly what was verified either way.
6. **Voxel boundary convention.** A solid that only touches a voxel's face does not occupy it, so a 10 mm cube at 50 µm is exactly 200 voxels. Geometry is snapped to 1 nm.
7. **Memory default.** Half of installed RAM is 7.8 GB here, but only 5.45 GB was free when I checked. The engine will refuse a run that exceeds free physical memory even if it is inside the budget.

---

## Addendum: what was built differently (added at delivery)

The note above is the design as approved. These are the places where the delivered system differs, each with its entry in `docs/decisions.md` or `docs/improvement-log.md`.

| Design note said | Delivered | Why |
|---|---|---|
| §4: straight-line removability with a flood-fill fallback and flood-fill reinsertion | Straight-line test only. The packer only places a part where it has a straight exit past everything already placed, so the reverse placement order is always a valid disassembly order | The fallback was never needed to obtain certified layouts; the brief accepts a conservative straight-line test (decision 16). Added later: the fallback in the verifier, and multi-step exits in the packer behind a switch that is off by default (decision 28) |
| §3: refinement slides parts "toward the floor and its neighbours" | In 1.0.0 refinement slides along −Z only. From 1.1.0 it also moves and turns parts sideways, as the note proposed | First left out because Z slides alone keep the removability certificate (decision 18); added once measured to lower builds (decision 29) |
| §1: packing grid of 3–4 million cells | 8 million cells by default, with a cell size the gap divides evenly, reduced automatically when the job would not fit the time budget | Measured in the improvement cycle: resolution is what lowers build height (iterations 8 to 10) |
| §3: search puts "most of the budget into reinsertion at the top of the build" | The search still lifts and re-inserts the top of the build, but stops after two stalled rounds | Measured: the long search cost 2–3× the energy for at most 1% of height (iteration 6) |
| §3: every part evaluated on its own | Copies of small parts are placed several at a time from one evaluation | Measured: halves time on jobs with many parts (iteration 7) |
| §6: installer "roughly 15–30 MB" | 7.6 MB | |
| §8: GPU energy from the driver | GPU power sampled once a second and integrated; the driver's cumulative energy counter over-counts on this card | Decision 24 |
| §9 risk 1: print-resolution time at 10 µm, "minutes, not hours" | 8.4 minutes for the Stress scenario after two fixes found by profiling it | Improvement log, iterations 11 and 12 |
| §9 risk 2: GPU FFT as the next step if the search is too shallow | Not built. The CPU path meets every target. From 1.1.0 the search no longer uses Fourier transforms by default: it tests positions directly on bit masks | Faster and lower builds (improvement log, version 1.1.0) |
| §10.5: clean-install test | Run in the owner's current account | Decision 27 |

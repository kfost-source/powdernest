# Decisions log

Each entry records a decision, who made it and why. Newest last.

| # | Date | Decision | Reason | By |
|---|---|---|---|---|
| 1 | 2026-12-19 | Stack is Rust: engine library, command line and desktop shell (egui + wgpu). | Embeddable native core, small single-file installer, exact 128-bit integer geometry, idle-quiet UI. Approved after the design note. | Owner |
| 2 | 2026-12-19 | The numbered spacing rules 1–3 are authoritative; the "equivalent" dilation form in the brief is not used where they differ (`gap_diagonal > gap_linear`). | The two forms disagree for on-axis offsets between the two gaps. Proposed in design note §10.2, approved. | Owner |
| 3 | 2026-12-19 | Third objective criterion is lower mean part height (volume-weighted). | Packing density is fully determined by the placed set and the build height, so it cannot discriminate. Design note §10.3, approved. | Owner |
| 4 | 2026-12-19 | Determinism: a run that ends by convergence or by a round limit is reproducible from inputs and seed. A run cut off by the clock or Cancel records the round it reached; every run is reproducible from its manifest. | A wall-clock cutoff depends on machine load. Design note §10.4, approved. | Owner |
| 5 | 2026-12-19 | Voxel convention: voxel (i,j,k) is the open cube `(i·v,(i+1)·v) × …`; it is occupied if the closed solid intersects it. A solid that only touches a voxel face does not occupy it. Geometry is snapped to a 1 nm lattice at import. | Makes a 10 mm cube at 50 µm exactly 200 voxels and makes voxelization exact integer arithmetic. Design note §10.6, approved. | Owner |
| 6 | 2026-12-19 | The engine refuses a run whose memory estimate exceeds the budget or the physical memory free at start. | Only 5.45 GB of 15.5 GB was free when measured; the page file must never be relied on. Design note §10.7, approved. | Owner |
| 7 | 2026-12-19 | Working product name "PowderNest"; crates are prefixed `pn-`. | A name was needed for the installer, data folders and manifests. Cheap to change. | Claude |
| 8 | 2026-12-19 | Rust GNU target (`x86_64-pc-windows-gnu`) with WinLibs MinGW binutils on the path. | Needs no admin rights and no Visual Studio. The toolchain's bundled `dlltool` cannot run without a GNU assembler, which WinLibs supplies. Verified: egui + wgpu window builds in 64 s and the executable depends only on Windows system DLLs. | Claude |
| 9 | 2026-12-19 | Placement frame: the placed geometry is the rotated mesh translated so its bounding-box minimum corner is at the origin, then moved by a whole number of voxels. | The file's own coordinates would otherwise fix an arbitrary sub-voxel phase. Every placed part's bounding box starts on a voxel boundary. | Claude |
| 10 | 2026-12-19 | Import moves each mesh so its bounding-box minimum is at the lattice origin. | Keeps coordinates inside the 32-bit nanometre range regardless of where the file put the part. Placement is unaffected because of decision 9. | Claude |
| 11 | 2026-12-19 | With `nest_in_concavities` off, a part's keep-out shape is its convex hull. | Simplest definition that forbids every placement inside an open concavity. | Claude |
| 12 | 2026-12-19 | Any shell lying entirely inside another shell of the same part is removed at import and reported. | The brief treats enclosed voids as solid; removing the inner shell gives exactly that solid. | Claude |
| 13 | 2026-12-19 | "Part solid volume" in all metrics is the volume of the repaired mesh, with enclosed voids counted as solid. | It is the volume the nesting engine reserves. The manifest says so. | Claude |
| 14 | 2026-12-19 | The fine rotation set is 45° Euler steps (a superset of the 24 axis-aligned orientations). Rotated vertices are rounded to the 1 nm lattice. | The reference paper found finer sets gain little and cost 2–20× the time; 45° is offered for parts that need it. | Claude |
| 15 | 2026-12-19 | Build artefacts go to a short `CARGO_TARGET_DIR` outside the repository when the checkout path is long. | Windows path-length limit; `build.ps1` sets it. | Claude |

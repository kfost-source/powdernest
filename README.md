# PowderNest

A 3D nesting engine for powder-bed additive manufacturing. It takes a set of 3D models, decides where each one sits in the build volume, checks the result independently at print-voxel resolution, shows it in an interactive 3D preview, and exports the approved job as a JSON manifest and a 3MF file.

Parts float in the powder: there are no supports, no plate anchoring and no overhang rules. Slicing, toolpaths, thermal simulation and machine communication are out of scope.

## For users

### Download and verify

Version 1.1.0 is on the [v1.1.0 release page](https://github.com/kfost-source/powdernest/releases/tag/v1.1.0). You only need the one file for your system.

| System | File |
|---|---|
| Windows 11, 64-bit | `PowderNest-1.1.0-windows-x64.zip` (the installer plus a short `README.md`), or `PowderNest-Setup-1.1.0.exe` (the installer on its own) |
| Linux, x86-64 | `PowderNest-1.1.0-linux-x86_64.tar.gz` |
| macOS 11 or later, Apple Silicon | `PowderNest-1.1.0-macos-arm64.dmg` |
| macOS 11 or later, Intel | `PowderNest-1.1.0-macos-x86_64.dmg` |

To download from the command line:

```powershell
# Windows
curl.exe -L -O https://github.com/kfost-source/powdernest/releases/download/v1.1.0/PowderNest-1.1.0-windows-x64.zip
```

```sh
# Linux
curl -LO https://github.com/kfost-source/powdernest/releases/download/v1.1.0/PowderNest-1.1.0-linux-x86_64.tar.gz
# macOS, Apple Silicon (Intel: replace arm64 with x86_64)
curl -LO https://github.com/kfost-source/powdernest/releases/download/v1.1.0/PowderNest-1.1.0-macos-arm64.dmg
```

| File | Size in bytes | SHA-256 |
|---|---|---|
| `PowderNest-1.1.0-windows-x64.zip` | 7,713,517 | `e67fd41f6b8aa522042c58e569444a81eb2307ffe36d918c2ce32c3ef894dbb5` |
| `PowderNest-Setup-1.1.0.exe` | 8,270,847 | `6a9d30f87e83362b1c23d3a9f6c80f2ba8c36041a95cee9484aa9a1d1d4b0d2c` |
| `PowderNest-1.1.0-linux-x86_64.tar.gz` | 10,565,730 | `863f41557326a4cf0f420d0a5e0d65aed05b4a34ba68d6d75aec9c4ef8e1c01f` |
| `PowderNest-1.1.0-macos-arm64.dmg` | 7,955,981 | `e52fa99bca567042a8c56468e613fb31895f127db2549665919966cbcb12300b` |
| `PowderNest-1.1.0-macos-x86_64.dmg` | 9,176,224 | `9a09c0c728674f1cc4a5a2f6eb17790223408adc1c154de03543e34c25e8711e` |

The same checksums are in `SHA256SUMS`, on the release page and at the top of this repository. Compare them with the checksum of your download:

```powershell
# Windows
Get-FileHash .\PowderNest-1.1.0-windows-x64.zip -Algorithm SHA256
```

```sh
# Linux: put SHA256SUMS next to the download
sha256sum -c --ignore-missing SHA256SUMS
# macOS
shasum -a 256 PowderNest-1.1.0-macos-arm64.dmg
```

A package you build yourself from this source works the same but has a different checksum. What changed since 1.0.0 is in the [release notes](docs/releases/1.1.0.md).

### Install on Windows

Run `PowderNest-Setup-<version>.exe`. It installs for the current user only, needs no administrator rights and no network, and adds a Start menu entry. Windows will warn that the publisher is unknown because the installer is not code-signed; choose **More info**, then **Run anyway**.

The installer puts two programs in `%LOCALAPPDATA%\Programs\PowderNest`:

- `PowderNest.exe`, the desktop application
- `pnest.exe`, the command-line tool (optionally added to your PATH)

Settings and logs are kept in `%LOCALAPPDATA%\PowderNest`, never in the install folder. Uninstall from **Settings ▸ Apps**; the uninstaller asks whether to remove them.

### Install on Linux

Download `PowderNest-<version>-linux-x86_64.tar.gz` (for another processor, [build it from source](#from-clone-to-a-package)). Then:

```sh
tar -xzf PowderNest-<version>-linux-x86_64.tar.gz
./PowderNest-<version>-linux-x86_64/install.sh
```

It installs for the current user, without root rights, into `~/.local/lib/powdernest`, puts `PowderNest` and `pnest` in `~/.local/bin` and adds a menu entry. To remove it, run `~/.local/lib/powdernest/uninstall.sh` (`--remove-data` also deletes settings and logs, which are kept in `~/.local/share/PowderNest`).

The desktop application needs a Vulkan driver (on Debian and Ubuntu: `mesa-vulkan-drivers`, or the NVIDIA driver), Wayland or X11, and a running desktop portal (`xdg-desktop-portal`) for the file dialogs. `pnest` needs none of these.

### Install on macOS

Download the `.dmg` for your processor (Apple Silicon: `arm64`, Intel: `x86_64`). Open it and drag **PowderNest** to **Applications**. The command-line tool is inside the application: `/Applications/PowderNest.app/Contents/MacOS/pnest`.

macOS 11 or later. The application is not signed with an Apple developer certificate, so a copy that was downloaded is blocked the first time: open **System Settings ▸ Privacy & Security** and choose **Open Anyway**. Settings and logs are kept in `~/Library/Application Support/PowderNest`.

### What differs between the systems

| | Windows | Linux | macOS |
|---|---|---|---|
| Worker threads kept on the performance cores | yes | yes | no: macOS has no thread affinity |
| Energy measurement | CPU package and NVIDIA GPU | the same, but the CPU counter is readable by root only | not available; CPU time is reported instead |
| Package | installer | archive with a per-user install script | disk image |

The Linux package is tested on Ubuntu 22.04 (x86-64) with a software Vulkan driver, the macOS package on macOS 15 on Apple Silicon and Intel. Other versions, and Linux with a real graphics card, have not been tried.

Nesting proposes positions with floating-point arithmetic, so a processor of another family (Apple Silicon against x86-64) can arrive at a different layout for the same job. Every layout is still checked with exact integer arithmetic, and a layout exported on one system can be verified on any other.

### From launch to an exported job

1. **Parts.** Click **Random parts…**, keep the defaults and click **Generate**. (Or click **Add files…** and pick STL, 3MF or OBJ files. STL and OBJ carry no units; the unit is set under Settings ▸ Advanced and defaults to millimetres.)
2. **Settings.** Voxel size, build volume and the two gaps are shown; each gap also shows its size in millimetres. Everything else is under **Advanced** with sensible defaults. A setting that cannot be used shows a message under the field saying how to fix it.
3. **Nest.** Click **Nest**. Progress and the best layout so far are shown; **Cancel** stops and keeps the best layout found. The search stops by itself once it has converged.
4. **Review.** Orbit with the left mouse button, pan with the right, zoom with the wheel, click a part for its details. Turn on **Z cut** and drag the slider to look inside the build. The results panel shows the metrics, the verifier result and any unplaced parts.
5. **Approve and export.** Tick the approval box, click **Export…** and choose a folder. Export is only possible for a layout that passed the verifier and that you approved. You get `powdernest-job.manifest.json` and `powdernest-job.3mf`.

### Self-test

Click **Run self-test** at the bottom of the side panel, or run `pnest selftest`. It generates a small seeded job, nests it, verifies it, exports it and compares the result with the expected one, in a few seconds.

### Command line

```
pnest nest part1.stl part2.3mf --qty 4 --voxel 50 --build 300,300,300 --out job
pnest nest --random mixed --count 200 --out job      nest a random job
pnest verify job\job.manifest.json                   re-import the parts and verify the layout
pnest replay job\job.manifest.json                   nest again from the manifest and compare
pnest generate --preset adversarial --count 40 --out parts
pnest bench --set scenarios --repeat 3 --out bench    benchmark suite
pnest selftest
pnest info                                           detected hardware and defaults
pnest help
```

### What the result guarantees

A layout is only reported once the independent verifier has passed it:

- **Containment:** every part is inside the build volume and the wall margin.
- **Spacing:** every pair of parts satisfies the spacing rule at print-voxel resolution.
- **Removability:** the parts can be taken out one at a time, each in a straight line along an axis. With `--tune multi_step_removal=true`, a part may also need a few straight moves, for example sideways from under a lip and then up; the manifest lists them. This is conservative: an arrangement that only comes apart by rotating a part is rejected.
- **Determinism:** the same parts, settings and seed give the same layout on the same machine when the run ends by convergence. A run cut off by the time budget or by Cancel is reproducible from its manifest.

### Jobs saved with version 1.0.0

Manifests written by 1.0.0 can still be verified and replayed: they are replayed with the search 1.0.0 used, not the newer one. Nesting the same parts again as a new job uses the new search and gives a different layout.

## For developers

### Layout of the repository

| Path | What it is |
|---|---|
| `crates/pn-model` | Data model: integer (1 nm) meshes, rotations, parameters, printer profile, layouts |
| `crates/pn-io` | STL, OBJ and 3MF import with repair and rejection reasons; 3MF and STL export |
| `crates/pn-gen` | Seeded random part generator (18 shape kinds, four presets) |
| `crates/pn-verify` | The independent verifier. Shares only the data model with the rest |
| `crates/pn-engine` | The headless engine: voxelizer, packer, refinement, baseline, metrics, export, self-test |
| `crates/pn-sys` | Hardware detection, process statistics, energy measurement |
| `crates/pn-view` | The 3D preview widget (egui + wgpu) |
| `crates/pn-cli` | `pnest` |
| `crates/pn-app` | The desktop application, `PowderNest` |
| `profiles/default.json` | The default printer profile (voxel range, build volume) |
| `installer/` | Inno Setup script (Windows), install scripts (Linux), bundle description (macOS) |
| `docs/` | Final summary, design note, decisions log, improvement log, benchmark report, usability review |

The engine is a library (`pn_engine::nest`) with no dependency on the interface and no knowledge of any machine. A different printer is a different profile file.

### From clone to a package

#### Windows

Prerequisites, all per-user with no administrator rights:

```powershell
# Rust with the GNU toolchain (https://rustup.rs)
rustup-init.exe -y --default-host x86_64-pc-windows-gnu
# MinGW binutils, needed by the Rust GNU target
winget install BrechtSanders.WinLibs.POSIX.MSVCRT --scope user
# Inno Setup 6
winget install JRSoftware.InnoSetup --scope user
```

Then one command:

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
```

It runs the test suite, builds both programs in release mode and writes `dist\PowderNest-Setup-<version>.exe`, printing its size and SHA-256. The version comes from `Cargo.toml` and is stamped into the installer, both programs and every exported manifest. Dependencies are pinned by `Cargo.lock`. The first build downloads the crates; after that it works offline.

#### Linux and macOS

Install [Rust](https://rustup.rs) and a C linker (Linux: the `gcc` package; macOS: `xcode-select --install`), then:

```sh
./build.sh
```

It runs the test suite and writes `dist/PowderNest-<version>-linux-<arch>.tar.gz` or `dist/PowderNest-<version>-macos-<arch>.dmg` for the machine it runs on. `./build.sh --skip-tests` only builds and packages.

The workflow `.github/workflows/platforms.yml` does this on Linux x86-64, Apple Silicon and Intel Macs for every push to `main`, then installs the package and uses the installed copy: self-test, nest, verify, replay and the scripted walkthrough of the desktop application. For a version tag it also puts the three packages into a draft release; the Windows files are added by hand. `.github/workflows/check-downloads.yml` then downloads every file of the release onto fresh Windows, Linux and macOS machines, compares the checksums, installs and uses it.

### Download zip

After `build.ps1`, this packs the installer and a download README (what the application does, system requirements, install steps, the installer's SHA-256) into `dist\PowderNest-<version>-windows-x64.zip`:

```powershell
powershell -ExecutionPolicy Bypass -File tools\make-zip.ps1
```

The README text is in `installer/README-download.md`.

The script also writes `dist\SHA256SUMS` with the checksums of the zip and the installer. Packing the same installer again gives the same zip, byte for byte. When a new version is published, copy that file over `SHA256SUMS` at the top of the repository and update the table under **Download and verify**.

### Search switches

Four parts of the search can be switched on and off with `--tune name=value` on `pnest nest` and `pnest bench`. They are recorded in the manifest.

| Switch | Default | What it does |
|---|---|---|
| `adaptive_grid` | on | Tries a coarse packing grid first when the parts leave the build mostly empty, and stops there if no finer grid could lower it |
| `local_update` | on | Searches positions directly on bit masks instead of with Fourier transforms; `local_all_jobs=false` limits it to jobs of many small parts |
| `lateral_refine` | on | Closes sideways gaps to the requested width after packing, then lets parts drop further |
| `multi_step_removal` | off | Lets a part leave by up to three straight moves instead of one. Turns the direct search off |

### Tests

```powershell
cargo test --release --workspace
```

The suite covers known-answer spacing and removability cases, brute-force cross-checks of the verifier, bit-for-bit agreement between the packer's and the verifier's voxelizers, randomized end-to-end runs across voxel sizes, volumes and gaps, determinism, import of deliberately broken meshes, and the built-in self-test.

### Reading order

| Document | What it holds |
|---|---|
| `docs/final-summary.md` | What works, what was measured, what falls short, what to do next |
| `docs/design-note.md` | The approved design, with an addendum on what was built differently |
| `docs/decisions.md` | Every decision, who made it and why |
| `docs/improvement-log.md` | Every measured change after the first complete version, including the reverted ones, and the before-and-after table |
| `docs/benchmark-report.md` | The final benchmark, run from the installed package |
| `docs/usability-review.md` | The interface walkthrough, with screenshots in `docs/screenshots/` |

Start with the final summary, then the design note.

## Licence

PowderNest is released under the MIT licence; see [`LICENSE`](LICENSE). The open-source components it includes, and their licences, are listed in [`THIRD-PARTY.md`](THIRD-PARTY.md).

The published 1.0.0 installer was built before the licence file was added and does not contain it; later packages include it as `LICENSE.txt`.

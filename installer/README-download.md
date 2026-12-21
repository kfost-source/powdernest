# PowderNest {VERSION}

PowderNest arranges 3D parts inside the build volume of a powder-bed 3D printer so that the build is as low as possible, and proves that the arrangement is safe to print before it lets you export it.

## What it does

- **Imports parts** from STL (binary or ASCII), 3MF and OBJ files. It checks that each mesh is a closed solid, makes safe repairs and reports them, and rejects a part it cannot use with a reason you can act on.
- **Nests them by their true shape**, not their bounding boxes. Parts can sit in any allowed orientation, stack, and nest inside each other's hollows, because unfused powder supports them. There are no supports, no plate anchoring and no overhang rules.
- **Verifies the result independently** at print-voxel resolution: every part is inside the build volume, every pair of parts keeps the gap you asked for, and the parts can be taken out one at a time in a straight line.
- **Shows the layout in 3D**: orbit, pan, zoom, click a part for its details, and cut through the build with a Z slider.
- **Exports the approved job** as a JSON manifest and a single 3MF file. Export is only possible for a layout that passed the verifier and that you approved.
- **Generates random test parts** from a seed, so you can try it without files of your own.
- **Tests itself**: a button and a command (`pnest selftest`) that run in a few seconds.

It does not slice, plan toolpaths, simulate heat or talk to a machine.

## System requirements

| | Required | Tested on |
|---|---|---|
| Operating system | Windows 11, 64-bit (x64) | Windows 11 Home |
| Processor | Any 64-bit Intel or AMD processor. More cores nest faster | Intel Core Ultra 5 225F (10 cores) |
| Memory | 8 GB recommended | 16 GB |
| Graphics | A graphics adapter with a Direct3D 12 or Vulkan driver, for the desktop application | NVIDIA RTX 5060 |
| Disk space | About 25 MB installed | |
| Display | 1920 × 1080 recommended. The window needs at least 1180 × 700 | 1920 × 1080 |
| Network | None. Install and use are fully offline | |
| Administrator rights | None. It installs for the current user only | |

Notes on these requirements:

- **Only the "Tested on" column was tested.** The installer also accepts Windows 10 version 2004 or later and x64 emulation on ARM, but neither was tried.
- **Memory depends on the job.** The benchmark jobs (up to 500 parts in a 300 mm cube at 10 µm voxels) peaked at 0.8 to 1.3 GB. Before a run, PowderNest estimates the memory it needs and refuses the job if that exceeds its budget (half of your RAM unless you change it) instead of slowing the machine down.
- **The command-line tool `pnest` needs no graphics adapter.**
- No other software is needed: no runtimes, no redistributables.

## What is in this zip

| File | What it is |
|---|---|
| `PowderNest-Setup-{VERSION}.exe` | The installer, {SIZE_MB} MB ({SIZE_BYTES} bytes) |
| `README.md` | This file |

To check that the installer arrived intact, run this in PowerShell from the folder you extracted the zip into and compare the result with the value below:

```powershell
Get-FileHash .\PowderNest-Setup-{VERSION}.exe -Algorithm SHA256
```

```
{SHA256}
```

## Install

1. Extract the zip.
2. Run `PowderNest-Setup-{VERSION}.exe`.
3. Windows will warn that the publisher is unknown, because the installer is not code-signed. Choose **More info**, then **Run anyway**.
4. Follow the installer. It asks whether to add the command-line tool to your PATH and whether to create a desktop shortcut.

It installs to `%LOCALAPPDATA%\Programs\PowderNest` and adds a Start menu entry. Settings and logs are kept in `%LOCALAPPDATA%\PowderNest`.

## First use

1. Start **PowderNest** from the Start menu.
2. Click **Random parts…**, then **Generate**. Or click **Add files…** and pick your own STL, 3MF or OBJ files.
3. Click **Nest** and wait for the result. **Cancel** keeps the best layout found so far.
4. Look at the layout and the results panel. The verifier result is shown with the metrics.
5. Tick the approval box and click **Export…**.

To confirm the installation works, click **Run self-test** at the bottom of the side panel.

A fuller guide, including the command line, is in the `README.md` that the installer puts in the install folder.

## Uninstall

**Settings ▸ Apps ▸ Installed apps ▸ PowderNest ▸ Uninstall.** The uninstaller asks whether to remove your settings and logs as well.

## Known limits

- Parts are only arranged so that each can be removed in a straight line along an axis. Tighter arrangements that would need a part to be turned or steered out are never produced.
- Gaps are tightened to the requested value vertically; sideways gaps can be somewhat wider than requested. They are never narrower.
- It has been tested on one machine, in one Windows account. It has not been tested on a freshly installed Windows.
- Jobs with many thousands of parts are slow.

## Licences

PowderNest includes open-source components. Their licences are listed in `THIRD-PARTY.md` in the install folder.

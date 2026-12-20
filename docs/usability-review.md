# Usability review

The application was walked through as a first-time user would use it, by a scripted run (`PowderNest.exe --walkthrough <folder>`) that drives the same actions the buttons call and saves a screenshot of each state. The screenshots in `docs/screenshots/` are from the final build at 1920 × 1080, the smaller of the two display sizes in the brief. Each round below was reviewed against the user-interface section of the brief.

| State | Screenshot |
|---|---|
| Launch, nothing loaded | `screenshots/01-launch.png` |
| Random parts dialog | `screenshots/02-random-dialog.png` |
| Parts loaded | `screenshots/03-parts-loaded.png` |
| Advanced settings open | `screenshots/04-advanced.png` |
| A setting that cannot be used | `screenshots/05-validation.png` |
| Nesting in progress | `screenshots/06-nesting.png` |
| Result | `screenshots/07-result.png` |
| A part selected | `screenshots/08-selected.png` |
| Z cut | `screenshots/09-z-cut.png` |
| Top view with Z cut | `screenshots/10-top-view-cut.png` |
| Approved | `screenshots/11-approved.png` |
| Exported | `screenshots/12-exported.png` |
| Self-test result | `screenshots/13-selftest.png` |

## Round 1: first screenshots

| Finding | Fix |
|---|---|
| Check marks, crosses and warning signs rendered as empty boxes: the bundled fonts lack those characters | Status icons are drawn as vector shapes (decision 26). Pass and fail always carry an icon and a word, never colour alone |
| Part names were cut to "mix…" because the name column took the least width | The name takes the remaining width; copies and priority sit in fixed columns |
| The results panel was too short: its headings and last row were clipped | Panel made taller and laid out from the top |
| View buttons wrapped ("Fro nt", "Rig ht", "Res et") | No wrapping; wider strip |
| Hints in Advanced ran off the panel | Hints moved into hover text; the millimetre equivalent stays next to the wall margin |
| Validation messages for voxel size appeared below the build-volume row | Each message appears directly under its own field |
| The Z-cut checkbox had no label | Labelled "On" |
| Wide buttons had left-aligned text, narrow ones centred | All centred |

## Round 2

| Finding | Fix |
|---|---|
| Copies and priority columns were ragged because the name column shrank to its text | Fixed-width name column |
| Long values in the results panel ran into the next column (search summary, gap lines) | Shorter wording ("3 rounds, stopped early: converged"; "Linear gap") and values are truncated to their column, with the full text on hover |
| The self-test window wrapped its details into a narrow column | Minimum width set |

## Round 3

| Finding | Fix |
|---|---|
| Only six part rows were visible before scrolling | Rows tightened: seven and a half visible |
| **The idle window was not idle.** With nothing loaded it used 13.3% of a core and raised GPU power from 9.8 W to 18.7 W. The build-volume outline was being re-sent to the 3D view on every frame, and each call asked for another frame | The outline is sent only when the build volume changes |

## Idle measurement, final build

Thirty seconds with the window open and untouched, GPU figures from the NVIDIA driver:

| State | Process CPU time | GPU utilisation | GPU power |
|---|---|---|---|
| Before launch | | 0% | 9.8 W |
| Just launched, nothing loaded | 156 ms (0.5% of one core) | 0% | 9.7 W |
| A nested 70-part job on screen | 63 ms (0.2% of one core) | 0% | 9.7 W |

## Checked against the brief

- **Dark theme, one accent colour, status colours only for status.** Yes. Text is #E6E8EB and #A8ADB5 on #1E2024 (contrast 13.6:1 and 7.2:1; WCAG AA needs 4.5:1).
- **One window, 3D view dominant, one side panel, compact results panel.** Yes.
- **A visible workflow with one primary action per step.** The four numbered steps are always visible; the accent colour marks the one action that moves the job forward (Add files, Nest, Export).
- **Few settings up front.** Voxel size, build volume and the two gaps, each gap with its millimetre equivalent; everything else is under Advanced.
- **Validation next to the field, saying how to fix it.** Yes (screenshot 05).
- **Responsive during nesting.** Nesting, import, generation, export and the self-test all run off the interface thread; progress and the best layout so far are shown; Cancel works at any moment and keeps the best layout.
- **Quiet when idle.** Yes, after the round 3 fix.
- **Preview.** Original meshes at their placed transforms, orbit, pan, zoom, build outline and axes, a colour per part, selection details (name, copy, position, orientation, dimensions), Z cut, simplified display meshes for large jobs (never for nesting or verification).
- **Export gating.** Export is enabled only when the verifier passed, the layout is current, and the approval box is ticked.

## Not done or not verified

- The interface was driven by script and reviewed from screenshots. Nobody has used it by hand with a mouse; orbit, pan, zoom and click-to-select were exercised through injected events in the viewport's own tests.
- It was reviewed at 1920 × 1080 only. It has not been viewed on the 2560 × 1440 display at its native scale, or at a display scaling other than 100%.
- While nesting runs, the 3D view shows the empty build volume, not the layout so far; progress is text and a bar.
- File dialogs (Add files, Export) use the Windows dialogs and were not part of the scripted walkthrough; the walkthrough exports to a fixed folder through the same code path.

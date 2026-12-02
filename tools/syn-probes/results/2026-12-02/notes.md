# Synesthesia probe run on the T480, 2026-12-02

Synesthesia 1.25.4.189, **signed in by the owner** (licensed), driven
through computer use. An earlier attempt the same day in trial mode was
blocked: the trial padlocks user scenes and has no OSC section (see the
README's step 1).

## Setup, and how to read these files

- With the owner's yes, for this run only: Settings > Scene Folders >
  add folder (a copy of the six probes in `Documents\SynesthesiaProbes`;
  the folder picker refuses typed paths, so AppData was not usable), OSC
  Input on (port 6000), and Legacy Features > Enable Transition Meta
  Control on. All three were undone afterwards and checked in
  `preferences.json`: `PRIMARY_SCENE_FOLDER` is `""`,
  `ENABLE_TRANSITION_BUTTON` is false, `OSC_INPUT` is false. **Auto
  Transitions was already on (`AUTO_TRANSITIONS: true`) and was left
  alone.** The mic (Realtek array) was live throughout, and music was
  playing in the room.
- The output window ("Synesthesia Visualizer") was hidden. It was opened
  with Settings > Graphics > "show resizable window" and closed at the end.
  Captures are 1280x720.
- **Capture needs a DPI-aware process.** The T480 runs at 117% scaling.
  `capture.ps1` run from plain PowerShell got 853x480 and a cropped
  picture. Calling `SetProcessDPIAware()` in the same process before
  `capture.ps1` gives the full 1280x720.
- **The strip charts fill only the left 960 px (3/4) of the 1280.**
  Columns 960-1279 are stale: they are never redrawn and keep the first
  probe's picture. Non-strip probes (dropdown, vec3, unknown keys) fill the
  whole width; the dropdown's bar is measured across 1280. A likely cause
  is Graphics > Multipass Scaling = "Rescale All Passes Relatively" (left
  alone) acting on the 256x`ROWS` `FIXED_SIZE` buffer. **Every CSV here
  was read from the left 960 px**: a 960-wide crop, then `read-strip.ps1`.
  So CSV column `c` is strip column `c`, and the newest frame is column
  255. Re-read a PNG the same way.
- Freeze was driven over OSC (`/controls/scene/freeze 1`, then 0) for
  most captures, so the capture never waited on a click. No trial
  watermark (licensed).
- Rows are as in the README. A grey of 0.5020 is 0.5 (8-bit).

## Step 2, envelopes (S11, Q4): done

- `envelopes-bang_a` (`bang smooth`, `PARAMS` 0.05): jumps to 1.00, then
  decays: 0.93 at 20 ms, 0.75 at 118 ms, 0.50 at 267 ms, 0.35 at 400 ms
  (times from row 4, `fract(TIME)`).
- `envelopes-bang_b` (`PARAMS` 0.3): 1.00, then 0.70 at 16 ms, 0.48 at
  35 ms, 0.24 at 67 ms, 0.12 at 102 ms, 0.02 at 184 ms, 0.00 by 251 ms.
- `envelopes-slide-up` (`slider smooth`, `PARAMS` 0.1, dragged 0 to 1 in
  one move): 0.09 at 16 ms, 0.31 at 51 ms, 0.53 at 149 ms, 0.73 at 239 ms,
  0.88 at 380 ms. The drag itself took a few frames, so the start is the
  drag's ramp, not a clean step. `envelopes-slide-down` is the return.
- Frame times vary: about 42-60 fps, with some repeated columns (dt 0). Use
  rows 4-5 for time, not the column count.

## Step 3, OSC names (S12, Q23): done

- `/controls/scene/step_level 1` moved `step_level` (row 3 is 1.00 after
  the send: `osc-step_level-1`).
- After `step_level 0`, `/controls/scene/steplevel 0.5` moved it too (row
  3 is 0.5020: `osc-steplevel-0.5`; the UI box read 0.50). **Both the name
  with `_` and without it reach the control.**
- `/controls/scene/freeze` and `/controls/meta/transition` work over OSC
  too.

## Step 4, transitions (S1, Q33): done

- **Three fresh loads** (`transitions-load-1..3`; the black left part is
  history from before the load). Row 8 starts at 0, so `fract(TIME/16)`
  is 0 and `TIME` restarts at load. At the first frame, every time:
  `hard` 0.098 (0.1), `s0` lit (1.0), `t0` lit (1.0), the rest 0. Load 3's
  first column reads 0.0745 / 0.749, a sample on the boundary of the first
  column.
- **Auto Transitions fired on its own** during loads 1 and 3. In load 1
  (about column 84): `s0` went to `s2` and `t0` to `t1` as hard steps while
  `hard` stayed 0.1. By load 3's last column: `hard` 0.898, `s2` lit, `t`
  fading (0.035 / 0.965).
- **Ten Transition presses over OSC**, 5 s apart, each captured 2.5 s
  after (`transitions-press-01..10`). Every press re-picks: `hard` took
  0.698, 0.098, 0.898, 0.502, 0.698, 0.098, 0.098, 0.098, 0.698, 0.698.
  The lit `s` member went s3, s2, s1, s2, s0, s1, s0, s3, s0, s2, and `t`
  alternated (t0, t1, ...). 2.5 s after a press, `s` (no `DURATION`) is at
  about 0.996 and `t` (`DURATION` 1) at about 0.95. The fade shapes are in
  the CSVs.
- **One press of the Transition button** in the UI
  (`transitions-press-button`) changed the values the same way (a jump
  at column 128).

## Step 5, inputs (S2 Q2, S4 Q25): done

- **Mouse:** `_muv`, `_click.x` and `_mouse.x` stayed 0, and
  `_mouse.z / width` stayed -1, through every phase. That covers the
  pointer inside the main window's preview, pressed and held there,
  released, off the preview, off the window (`inputs-1..5`), and pressed
  and held over the Visualizer window itself (`inputs-6`). In 1.25.4,
  neither the preview nor the output window feeds the mouse uniforms, at
  least through this kind of synthetic input. Pressing in the preview also
  set no `_click`.
- **Audio globals (script):** none is magenta, so all three are
  defined. Twelve captures about 5 s apart (`inputs-audio-01..12`), with
  music in the room through the mic:
  - `syn_PrimeBang`: 0 throughout.
  - `syn_InputLevel`: 0.02-0.43 most of the time, peaking at 1.25 and 0.78
    (captures 07 and 08).
  - `syn_BassExpoCurve`: 0, except at those same peaks (0.75, 0.09).
  - The encoding clamps at |v| = 2.

## Step 6, shapes (S10 Q32, S6 Q6): done

- **`probe_dropdown_mismatch`** (three `LABELS`, two `VALUES`): the
  dropdown lists **one, two, three**, with one selected at load.
  - **one:** grey #404040 (0.25, so the value is 1), and the bar fills
    1/4 of 1280 (`dropdown-one`).
  - **two:** #808080 (value 2), bar to 2/4 (`dropdown-two`).
  - **three:** **the same as two**: #808080, bar to 2/4 (`dropdown-three`).
  - So a label past the end of `VALUES` sends the last value. It is not
    magenta and not 0.
- **`probe_untyped_vec3`** (no `TYPE`, `DEFAULT` [0.2, 0.4, 0.6]): the
  panel shows **one slider, "tint", at 0.20**, and the screen is #333333
  (0.2, 0.2, 0.2) (`untyped_vec3`). So Synesthesia makes it a plain
  slider from the first number, not a colour.
- **`probe_unknown_keys`**: it loads. The screen is green #008000 (0.5)
  and the "level" slider reads 0.50 (`unknown_keys`), so the invented root
  key and control key are ignored. Whether a save keeps them was not
  tested (nothing saved).
- Synesthesia changed none of the probe files: the hashes of all 13 files
  matched the originals after the run.

## Meta controls (S5's remainder, R20)

- **Reactivity and Audio Speed** are on the signed-in meta panel, in an
  "audio control" group (the trial hid them). Both read **0.00 at the
  bottom, 0.50 at default and 1.00 at the top**. Afterwards the meta
  panel's "default" button put them back at 0.50.
- Other meta controls were not touched. Everything was at default at the
  end.

## Left as found

- Scene folder removed. OSC Input off. Transition button off.
- The Visualizer window, opened for the run, was closed.
- A stock scene (3D Orbit Camera) was loaded before the folder was
  removed.
- Nothing saved, no preset written. The probe copies in `Documents` were
  deleted.

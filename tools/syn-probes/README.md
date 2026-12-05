# Synesthesia probes

Small original scenes that make Synesthesia show, as pixels, the behaviour
[OPEN_QUESTIONS](../../docs/OPEN_QUESTIONS.md) still lists as unverified,
and three scripts to drive and read them on Windows. They follow the
measurement of the meta stage (R20, R21) and answer S1, S2, S4, S6, S10, S11
and S12 without reading numbers off Synesthesia's UI by eye.

The rule from OPEN_QUESTIONS holds: Synesthesia runs only with the owner's
yes, scenes are copied into its user scene folder (never `Program Files`),
nothing is saved, and every meta control ends at its default.

## How a probe reads back

Most probes draw a **strip chart**. A 256-column buffer pass scrolls left one
column a frame and writes this frame's values into the last column; the
output draws row `r` as horizontal band `r` from the top, each column as a
vertical stripe, nearest. So one capture of the output window holds the last
256 frames, one value per row per frame, as grey levels. Magenta means "not
defined". Every probe with a strip has a **freeze** toggle: switch it on to
stop the scroll, capture as often as needed (the trial watermark comes and
goes), then switch it off.

```powershell
.\capture.ps1 -Title 'Synesthesia Visualizer' -Out envelopes-a.png
.\read-strip.ps1 -Png envelopes-a.png -Rows 8 -Out envelopes-a.csv
.\send-osc.ps1 -Address /controls/scene/step_level -Value 1
```

`read-strip.ps1` samples the centre of each cell and writes one CSV line a
frame. On the T480 the strips filled only the left three quarters of the
output (Q34), so its CSVs were read from a crop of that part: check where
the strip ends before reading a capture. The time rows (`fract(TIME)`, `fract(TIME / 16)`) give each frame's
time, so the curves do not depend on the frame rate. The grey 0.5 and white
rows check that the capture is not altered (meta stage neutral, no scaling
of levels).

Strobe renders the same scenes: `cargo xtask corpus -- --library tools/syn-probes`
loads all six with their scripts in both dialects, and
`strobe-bench --library tools/syn-probes` writes their frames (the bench runs
no scripts, so it reports `probe_inputs` as failed, C-05).

## The probes

| Probe | Question | Rows or picture |
|---|---|---|
| `probe_envelopes` | S11 (Q4) `bang smooth`'s envelope at `PARAMS` 0.05 and 0.3; `slider smooth`'s step response at 0.1; S12 (Q23) whether OSC names keep `_` | 0 `bang_a`, 1 `bang_b`, 2 `slide`, 3 `step_level`, 4 `fract(TIME)`, 5 `fract(TIME/16)`, 6 grey 0.5, 7 white |
| `probe_transitions` | S1 (Q33) the value at load, re-picks, the default `DURATION`, the fade's shape | 0 `hard` (0.1, 0.3, 0.5, 0.7, 0.9), 1-4 `s0`..`s3` (no `DURATION`), 5-6 `t0`, `t1` (`DURATION` 1), 7 `fract(TIME)`, 8 `fract(TIME/16)`, 9 white |
| `probe_inputs` | S2 (Q2) the mouse uniforms outside the preview; S4 (Q25) `syn_PrimeBang`, `syn_InputLevel`, `syn_BassExpoCurve` | every row `0.5 + 0.25 v`: 0 `syn_PrimeBang`, 1 `syn_InputLevel`, 2 `syn_BassExpoCurve` (script globals; magenta if undefined), 3 `_muv.x`, 4 `_muv.y`, 5 `_click.x`, 6 `_mouse.x / width`, 7 `_mouse.z / width`; 8 `fract(TIME)` raw, 9 white raw |
| `probe_dropdown_mismatch` | S10 (Q32) three `LABELS`, two `VALUES` | grey `value / 4` (0.25 for 1, 0.5 for 2), magenta otherwise; a bar along the bottom, 0..4 across |
| `probe_untyped_vec3` | S10 (Q32) a control with no `TYPE` and a three-number `DEFAULT` | the value as a colour; Strobe shows (0.2, 0.4, 0.6) and a colour picker |
| `probe_unknown_keys` | S6 (Q6) an invented root key and control key | green at the slider's level (0.5) if it loads |

## The T480 run

1. **Needs a signed-in, licensed Synesthesia.** The T480's trial (1.25.4,
   2026-12-02) lists user scenes with a padlock and plays none of them, and
   its Settings have no OSC section. Synesthesia finds user scenes only in a
   folder added under Settings > Scene Folders (copies in
   `%LOCALAPPDATA%\Synesthesia\Scenes` never appeared; there is no import),
   which is a settings change: ask the owner, and remove the folder after.
   With a folder added, all six probes listed, so each `scene.json` parsed,
   `probe_unknown_keys` and `probe_untyped_vec3` included. Note whether OSC
   input is on and its port; turning it on is a settings change too, so ask
   first, and fall back to clicks without it. The Transition meta control
   needs Settings > Legacy Features > the transition button
   (`ENABLE_TRANSITION_BUTTON`).
2. **Envelopes.** Open `probe_envelopes`. Click `bang_a` once, wait two
   seconds, turn on freeze, capture, read (8 rows). Freeze off. The same for
   `bang_b`. Then drag `slide` from 0 to its right end in one quick move (or
   OSC `/controls/scene/slide 1`), wait two seconds, capture. Back to 0 the
   same way and capture.
3. **OSC names (needs OSC).** With `probe_envelopes` open, send
   `/controls/scene/step_level 1`, capture; then `step_level` back to 0 and
   send `/controls/scene/steplevel 0.5`, capture. Row 3 shows which address
   moved it.
4. **Transitions.** Open `probe_transitions` fresh and capture within four
   seconds (the first columns are the first frames). Do it three times
   (reload the scene each time) and note row 0's value and which of rows 1-4
   and 5-6 is lit each time. Then press the **Transition** meta control (or
   OSC `/controls/meta/transition 1`) ten times, five seconds apart, and
   capture after each, before the next press. Each capture shows the
   jump of row 0 and the fades of rows 1-6, with time from rows 7-8.
5. **Inputs.** Open `probe_inputs`. Move the pointer inside the preview,
   press and hold, release, then move it off the preview and off the window,
   two seconds each; freeze, capture, read (10 rows; decode `(v - 0.5) / 0.25`).
   Then play music with drops for a minute and capture every few seconds for
   rows 0-2.
6. **Shapes.** Open `probe_dropdown_mismatch`, `probe_untyped_vec3` and
   `probe_unknown_keys` in turn. For each, a screenshot of the scene's
   control panel and a capture of the output. For the dropdown: which
   options it lists, and the screen for each option chosen. If a scene does
   not load, the error text.
7. Put every PNG and CSV in `target\syn-probes\<date>\` on the T480, and
   send the CSVs and a short note of each step back. The PNGs of these
   probes are original work and may be committed; captures of shipped
   scenes may not.

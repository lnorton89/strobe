# Test machine: AMD desktop, LIGHTNING (formerly DESKTOP-30KSOCM)

The owner's desktop, and Strobe's first AMD GPU. The T480 covers Intel's
driver and TORNADO covers NVIDIA's; this machine covers AMD's OpenGL
driver and ANGLE on AMD's D3D11 driver. A remote bridge session runs on it
(working copy `Documents\Development\strobe`), driven by the coordinating
cloud session. It writes only under `target\amd\`.

## Hardware and software (Task A1, 2026-10-13)

| | |
|---|---|
| OS | Windows 10 Pro 22H2, build 19045 |
| CPU | AMD Ryzen 5 5600X, 6 cores / 12 threads |
| RAM | 16 GB |
| GPU | AMD Radeon RX 580 Series, 8 GB |
| GPU driver | 31.0.21925.1001 (2026-05-19), CNVersion 23.19.25.01 |
| Native GL | `Radeon RX 580 Series \| 3.3.0 Core Profile Context 26.5.2.260413` |
| ANGLE | `ANGLE (AMD, Radeon RX 580 Series (0x000067DF) Direct3D11 ... D3D11-31.0.21925.1001)`, from Electron 38.2.0 via `scripts\fetch-angle.ps1` |
| Display | One, 1920x1080 @ 59 Hz |
| Toolchain | Rust 1.98.0 MSVC, Visual Studio 2022, Windows SDK 10.0.26100 (QuickJS builds) |

## Baseline (Task A1, commit 8cdd18a)

- **Build:** release, 0 warnings, 4 min 28 s.
- **Tests:** 1555 pass. 259 GL tests skip, because Windows has no EGL
  device, as on the T480.
  - Two or three failures came from a race between Shadertoy render tests
    importing the same fixture into one staging folder ("Access is
    denied", os error 5). With `--test-threads=1` they passed every time.
  - Fixed: each test now imports into its own folder.
- **Benchmark:** every scene renders on both backends at 720p and 1080p.
  Native and ANGLE contact sheets are pixel-identical (mean difference
  0.00, a few edge pixels in 03).
  - At 1080p the heaviest scenes, native/ANGLE, are 10-volume-clouds
    26.96/25.28 ms (the only one under 60 fps), 12-silicon-atlas
    5.49/5.56 ms and 09-sdf-cathedral 3.39/3.20 ms.
  - ANGLE was as fast as native or faster almost everywhere on this
    driver in October; on the December one it is slower on 04, 14 and 17
    (BENCHMARKS.md, 2026-12-18).
  - Native's p95 reaches about 2.6 ms on 04, 05 and 08 at 1080p.
  - ANGLE compiles 12-silicon-atlas in 1588 ms, against 8.8 ms native.
- **Corpus:** desktop 12/12, GLES 12/12.
- **Readback (D245):** all five checks pass on both backends. With the
  GPU busy, native dropped 87 of 90 reads (age 0) and ANGLE dropped 29
  (age 2.3).
- **App:** 158 s with three scenes, ending with a clean exit on `WM_CLOSE`
  and no crash files.
  - Perf lines: 59.9 fps, 3 late frames a minute, a worst gap of 43-49 ms,
    GPU 4-6 ms.
  - KHR_debug at the All level: 0 messages.

## Findings

- **No robust context on native WGL.** The driver refuses
  `WGL_ARB_create_context_robustness`, so a GPU reset on the native path
  is never reported here, and context-loss recovery (D66) cannot see one.
  ANGLE gets a robust context. Recorded in COMPATIBILITY.md. The reset drill
  is below (2026-12-19): a native reset freezes the main thread for good, so
  the stall watchdog restarts Strobe (D983).
- **Audio capture reopened about 70 times a second.** The microphone
  (High Definition Audio Device, 44.1 kHz) reported WASAPI buffer glitches
  ("A buffer underrun or overrun occurred"). Every stream error marked
  the stream failed, and the worker reopened at once with no backoff:
  11,200 reopens and 33,600 log lines in 158 s.
  - Fixed by D266: glitches are counted, not failures, and repeated quick
    failures back off.
  - **Re-checked in Task A2 (commit d722bb9):** 188 s with 0 failures, 0
    stream errors and 0 glitches. One "capturing" line, and the stream was
    kept. A1's glitches came from the reopen loop itself.
  - Whether the levels follow sound is untested here. The microphone hears
    nothing (-47 dBFS with speech playing, because output goes to
    headphones), and the app has no input-level meter to show it. "Audio
    live, 120 BPM" looks the same on a dead microphone.

## Task A2 (commit d722bb9)

- **Tests, in parallel:** 1559 passed, 0 failed; the strobe-shadertoy
  render tests are 14/14 with the per-test import folders. 266 GL tests
  skip, because Windows has no EGL device.
- **Benchmark tables:** in [BENCHMARKS.md](../BENCHMARKS.md).
- **App on ANGLE (`--gl angle`, 71 s):**
  - Robust context: "lose context on reset".
  - ANGLE 2.1.25847 on D3D11 31.0.21925.1001.
  - 05 loaded in 102 ms against 19 ms native.
  - 60.0 fps, 0 late frames, GPU 1.69 ms.
  - No WARN or ERROR lines.

## Synesthesia's 90 default scenes (Task A4, commit ed8ce70)

The owner's private corpus was cloned on this machine and never copied
into the repository.
- **Corpus run** (`cargo xtask corpus`, scripts on): 88 of 90 in both
  dialects, and all 48 scripted scenes ran.
  - The two failures were SkaiWalkerOG (its `#include` of Synesthesia's
    `hg_sdf.glsl`; no Synesthesia `lib` here) and hue_review
    (`_hueSaturationContrastLEGACY`). Both are fixed by D268.
- **Slowest frames, 160x90:**
  - neon_city: 57.7 ms native, 42.7 ms ANGLE.
  - bouncy_hexagons and entombed_silicon_dreams: 17-19 ms each.
  - The median is 1.76 ms native and 1.00 ms ANGLE.
- **Compile time:** 11.8 s native and 26.8 s on ANGLE in total; the worst
  single ANGLE compile is 2.08 s.
- **Black frames:** eight scenes are black, all of them media-driven
  (`_loadMedia`), and the harness supplies no media.
- **Native against ANGLE,** compared on the 47 scenes `strobe-bench` can
  render (the bench runs no scripts):
  - 25 frames are identical and 36 nearly so.
  - `PLUS` differs because of its own `pow` of a negative base, which is
    undefined in GLSL.
  - `canvas`'s feedback background differs: grey on native, black on
    ANGLE.
  - `turbo_encabulator_fluid` shows banding on ANGLE.
  - Four simulations diverge in detail (dynamical_flame, shrouded,
    gaussian_smoothlife, fuzzy_signal), and churning has a slight hue
    shift.

## The 90 again, and the banding (Task A5, commit 8dbc1bb)

- **Corpus:** with `STROBE_GLSL_PATH` set to Synesthesia's `lib` (the
  corpus copy), the run gives 90 of 90 in both dialects, with no notes.
  - SkaiWalkerOG renders in 5.45 ms native and 3.81 ms ANGLE.
  - hue_review renders in 0.32 / 0.52 ms.
  - thresholder's "uniforms.freezes" note is gone.
- **`turbo_encabulator_fluid`'s banding:** it does not come from the
  render-target format.
  - With `--full` (RGBA32F), ANGLE shows the same striated ripples as
    with RGBA16F, and native is smooth in both.
  - The ES preamble is `highp` and the buffers are the scene's literal
    1600x900 FLOAT passes.
  - Likely cause: the same class as canvas. Two `fract(sin(…))` hashes
    in the scene, where D3D's `sin` precision differs from the native
    driver's and the fluid feedback amplifies the difference.
  - Not confirmed: that needs a local copy with an integer hash.
- **Timings at 640x360, mean/p95 ms:**
  - native: Half 1.32/1.61, Full 1.54/1.79;
  - ANGLE: Half 1.09/1.31, Full 1.45/1.75.

## Against Synesthesia itself (Task A6, commit 8dbc1bb)

**Synesthesia 1.25.4.189** is installed at `C:\Program Files (x86)\Synesthesia`.
- Built-in scenes are in `release\` (87) and `default\` (welcome_scene).
- Includes are in `lib\`.
- There is no default folder for the user's own scenes. Those live in the
  folders listed under `sceneFolders` in
  `%LOCALAPPDATA%\Synesthesia\Data\vs.json`, with `PRIMARY_SCENE_FOLDER`
  and recursive search set in `preferences.json`. Both are empty on this
  machine.
- OSC input is a Pro-licence feature, off on this free install, so
  Synesthesia could not be driven. The comparison used Synesthesia's
  shipped thumbnails (the authors' own captures) against Strobe's output
  after 3 s.

Results for 17 scenes, all of which exit cleanly with no WARN or ERROR:
- **Same (3):** test_card, kifs_flythrough, terrain_lattice.
- **Close: colour, camera or time only (8):** SkaiWalkerOG, welcome_scene,
  alien_cavern, hexoplanet, glassier, stained_glass, fluid_body.
- **Different (5):**
  - **neon_city:** a striped plane with no buildings. A Strobe bug,
    found in A8 and A9 below: adaptive resolution lowers the render
    scale, and the scene's literal 1920x1080 passes are read with
    `texelFetch(passN, ivec2(_xy))`, so a smaller main pass reads only
    their corner.
  - **beamers:** a starburst, but with blue, orange and violet beams
    where the thumbnail's are white. Colour and time (A8).
  - **PLUS:** masked by media, and Synesthesia feeds `demo_media.mp4`
    by default where Strobe had none.
  - **canvas** and **turbo_encabulator_fluid:** the thumbnails match
    ANGLE's render (A4, A5), not AMD native's.
- **Inconclusive (2):** churning (its feedback has not formed by 3 s) and
  hue_review (no thumbnail).

Synesthesia's renderer is desktop GL 3.3 (GLFW, WGL). The authors' GPUs
therefore draw these `fract(sin(…))` hashes the way ANGLE/D3D11 does here,
and AMD's native driver is the one that differs.

## neon_city and beamers at 30 s, and neon_city at fixed scales (2026-10-14, commit 1d8cdb3, Tasks A8 and A9)

**A8.** Both scenes were run with `--frames 1800 --audio synthetic`,
native and ANGLE.
- **beamers:** a starburst on both backends, close to the thumbnail. The
  beams are tinted rather than white, and the focus is right of centre.
- **neon_city:** still the striped plane on both backends. Adaptive
  resolution logged 1.00 -> 0.50, and the output was 240x135.

**A9.** neon_city native, 180 frames:

| Run | Output | Picture |
|---|---|---|
| `--no-adaptive --render-scale 1.0` | 960x540 | buildings, a street canyon |
| `--no-adaptive --render-scale 0.5` | 480x270 | the bottom-left quarter of the 1.0 picture, magnified |
| adaptive (1.00 -> 0.50 -> 0.25) | 240x135 | the bottom-left sixteenth: the "striped plane" |

- **Cause:** the passes are a literal 1920x1080, absolute under D194, and
  the shader reads them with `texelFetch(passN, ivec2(_xy))`. Any main
  pass smaller than the passes reads only their corner.
- **Adaptive gains nothing here:** GPU time is 59.4 ms at 1.0 and 59.5 ms
  at 0.5, because the heavy passes do not shrink. Fixed by D280; see
  the section below.

## neon_city after D280 (2026-10-14, llvmpipe under Xvfb, not the RX 580)

The fix for A9 (D280): a scene with a root `WIDTH` x `HEIGHT`, a literal
buffer pass of that size, and a shader that reads such a pass with
`texelFetch` renders its final pass at that size. Run on the
private corpus, native GL, Xvfb at 1600x900, `--window-size 1280x720
--frames 180 --audio synthetic --no-panes`:

| Run | Before (A9, RX 580) | After (llvmpipe) |
|---|---|---|
| `--no-adaptive --render-scale 1.0` | 960x540, a quarter of the buffers | 1920x1080, the whole frame |
| `--render-scale 0.5` | 480x270, the bottom-left quarter | 1920x1080, the same picture byte for byte |
| adaptive on | 240x135, a sixteenth ("striped plane") | 1920x1080, the same picture; the log says "this scene renders at 1920x1080 whatever the render scale (D280), so the scale stays at 1.00" |

All three show the whole street of towers, noisy as a 180-frame path trace
is, with `scene.png`'s framing. Open: the same run on the RX 580, where GPU
time will show what the heavy passes cost at 1080p (59 ms at A9).

Re-checked after the rule was narrowed to texel reads (same setup, `--frames
30`, render scale 0.5): `neon_city` still draws 1920x1080 with the whole
street, and `entombed_silicon_dreams` (adaptive on) 1920x1080 with the whole
landscape; the log says the scale stays put (D280). `neuron_proximitors` and
`bouncy_hexagons`, no longer pinned, draw 480x270 at 0.5 and 960x540 at 1.0,
the same whole picture (RMSE 0.4% and 6.1% of full scale after upscaling,
the second from hexagon edges resolved at the higher size).

## D280 on the RX 580 (2026-10-14, commit 20b59d2, Task A10)

**neon_city**, native, 180 frames:
- All four A9 runs (no adaptive at 1.0, at 0.5, at 1.0 with a 1920x1080
  window, and adaptive on) now give a 1920x1080 picture of the whole city.
- With adaptive on, the log says once that the scene renders at 1920x1080
  whatever the render scale (D280), and the scale stays at 1.00.

**entombed_silicon_dreams**, the other pinned scene, adaptive on: 1920x1080
and the whole scene, with the same log line.

**bouncy_hexagons**, adaptive on, 1800 frames:
- Not pinned, so it is drawn at 960x540 and correct.
- The probe lowered it 1.00 -> 0.80 twice. Both times GPU time barely
  moved (17.9 -> 17.7 ms, then 17.9 -> 17.8 ms), so it went back up, then
  locked lowering for 1800 frames.
- That was the right call: the scene's heavy pass is a literal 1920x1080
  FLOAT pass, absolute under D194, so the render scale cannot reduce it.

**Corpus:** 90/90 in both dialects. Frame ms (desktop/GLES): neon_city
60.3/45.6, bouncy_hexagons 19.2/17.0, entombed_silicon_dreams 14.6/15.2.

## Desktop remote control, host side (2026-10-15, commit 22cbe8c, Task A11, D275)

The RX 580 was the host at 10.1.10.206:47812, on a Private Wi-Fi network,
with the T480 controlling (T480 Task 45). No firewall prompt appeared on
either machine.

- **Approval.** The pairing banner read "Full desktop: Strobe desktop at
  10.1.10.30 wants full control, files included", and the pairing was
  approved.
- **(a)** The title bar showed "Desktop controlled remotely · 1
  connected".
- **(b)** Remote Next loaded 02-plasma-pulse on the host. The controller
  also opened the Editor and loaded more scenes.
- **(c)** A remote "Pair a device" was refused: `refused
  OpenRemotePairing; it is host-only`, with the host-only banner shown.
- **(d)** Streaming had no measurable cost on the output: 59.9 fps,
  1-2 late frames a minute, control redraw 2.2-2.4 ms against 2.0-2.2 ms
  idle. Worst gaps of 72-92 ms came with scene loads and the Editor
  opening, and a local load costs as much (111 ms). This was not a clean
  same-scene comparison.
- **(e)** Switching desktop control off revoked the controller (`1
  desktop clients revoked`), and the viewer dropped within about 0.6 s.
- **(f)** A reconnect with no code was refused. A fresh code and a fresh
  approval gave a new client id.
- **Automation note, not a product issue:** posted mouse input lands only
  when the move, down and up messages are posted back to back.

## The rebuilt scenes 13-16 on the RX 580 (2026-10-15, commit 86434c3, Task A12)

strobe-bench `--context window` at 1920x1080, mean ms native / ANGLE:

| Scene | Native | ANGLE |
|---|---|---|
| 05-domain-warp (reference) | 1.54 | 1.48 |
| 13-chromatic-rise | 0.99 | 0.95 |
| 14-electric-bloom | 1.48 | 1.49 |
| 15-neon-ribbon-flow | 0.98 | 1.33 |
| 16-acid-mirror | 0.96 | 0.85 |

- **Cost:** all four run at 0.6-1.0x domain-warp on real hardware. llvmpipe
  overstated them (1.1-1.5x).
- **ANGLE:** compiles take 83-278 ms (native 38-72 ms). Neon Ribbon Flow is
  the only scene slower on ANGLE, by 0.35 ms.
- **Corpus:** 8/8 in both dialects.
- **Stability:** 1800 frames in the app, with no WARN or ERROR and no
  render-scale changes. All four are stable and vivid, with no fade or
  blow-out.
- **Minor, in Acid Mirror:** small mirrored dash fragments just below mid
  height, and hard, slightly aliased edges on the black voids.

## Linux under WSL2 (2026-10-15, Task A14, D295)

Debian 13 on WSL2 (WSLg), on the RX 580, running `scripts/check-linux.sh`.
`/dev/dxg` and Mesa's `d3d12_dri.so` were present.

| Step | Result |
|---|---|
| apt packages | SKIP (done beforehand) |
| Rust toolchain | PASS |
| Build (`cargo build --release -p strobe-app -p strobe-bench`) | PASS, 289 s |
| `strobe --help` | PASS |
| Headless bench (EGL device) | PASS, on llvmpipe |
| Bench on a window context | PASS |
| App window, default backend: screenshot | PASS |
| App window, X11 forced: screenshot | PASS |
| App window, Wayland forced: screenshot | PASS |
| MIDI | SKIP (no `/dev/snd/seq` on WSL2) |

- **Renderer.** Mesa chose llvmpipe by default. With `GALLIUM_DRIVER=d3d12`
  it is "D3D12 (Radeon RX 580 Series) | 4.2 Core", and the bench ran about
  3x faster at twice the pixels. The script now sets it when `/dev/dxg`
  exists (opt out with `STROBE_CHECK_NO_D3D12=1`).
- **Bench on D3D12 at 1280x720, ms per frame:** 05 0.90, 10 12.32, 12 2.84,
  16 0.69.
- **Audio was synthetic.** cpal opens ALSA `default`, which does not exist
  under WSLg (`arecord -D default`: "Unknown PCM default"), while
  `arecord -D pulse` works with WSLg's RDPSource. Fixed two ways: an
  `~/.asoundrc` with `pcm.!default pulse` and `ctl.!default pulse` (README,
  WSL2), and Strobe now tries an input named `pulse`, then `pipewire`, when
  the default will not open. The second is not yet re-run on this machine.
- **Not covered:** a real Linux GPU other than D3D12 under WSL2, and a
  physical audio input.

## Task A15, to run: `pow` of a negative base on ANGLE (D301)

> **Done 2026-12-02 on LIGHTNING (RX 580, native and ANGLE-D3D11), R24 in
> [OPEN_QUESTIONS.md](../OPEN_QUESTIONS.md).** Steps 1, 3 and 4 showed that
> Direct3D folds D301's `exp2(log2(x) * y)` back, so D301 is superseded by
> [D700](../decisions/D700.md): the ES dialect now writes `strobe_pow`, and
> step 5's `es300` dump holds that name where it expected `exp2(log2(`. The
> steps below are kept as they were written, for rerunning the probe on
> another machine (Intel is not measured).

D301 writes `pow(x, y)` as `exp2(log2(x) * (y))` in the ES dialect, on the
inference that native GL gives NaN for a negative base and ANGLE gives
`|x|^y`. llvmpipe has no Direct3D compiler, so this checks it here. Build the
commit before D301 and the D301 commit side by side, or run step 1 on both.

1. **Probe the drivers.** Make a scene folder `pow-probe.synScene` outside the
   repository with this `scene.json`:
   `{"CONTROLS": [{"NAME": "base", "TYPE": "slider", "MIN": -1.0, "MAX": 1.0, "DEFAULT": -0.25}]}`
   and this `main.glsl`:
   ```glsl
   vec4 renderMain() {
       float one = clamp(pow(base, 1.0) + 0.5, 0.0, 1.0);
       float half_power = clamp(pow(base, 0.5) * 2.0, 0.0, 1.0);
       float cube = clamp(pow(base, 3.0) + 0.5, 0.0, 1.0);
       return vec4(one, half_power, cube, 1.0);
   }
   ```
   Run `strobe-bench --library <folder> --context window --show-window --gl native`
   and again with `--gl angle`, `--frames 1 --warmup 1`, and read one pixel
   of each PNG. Red is 64 for `x`, 191 for `|x|` and 0 for NaN; green is 255
   for `|x|^0.5` and 0 for NaN; blue is about 124 for `x^3`, about 132 for `|x|^3` and 0
   for NaN. D301 expects native (0 or 64, 0, 124 or 0), ANGLE before D301
   (64, 255, 124 or 132), and ANGLE with D301 equal to native in red and
   green. For reference, llvmpipe (Mesa) gives (64, 0, 124) in both
   dialects, with and without D301: it folds `pow(x, 1.0)` to `x`.
2. **Corpus black lists:** `cargo xtask corpus -- --library <corpus>` with
   `STROBE_GLSL_PATH` at the corpus's `engine/lib`. Before: PLUS black on
   gles only. Expected after: PLUS black on neither, the other six
   unchanged.
3. **sprinkles at 600 frames:** `strobe-bench --library <corpus> --filter
   sprinkles --context window --show-window --gl native --size 1280x720
   --warmup 600 --frames 1 --out target/bench/sprinkles-native`, then with
   `--gl angle` and `--out target/bench/sprinkles-angle`. Expected: both fill
   the frame, where ANGLE showed a small centre ring before.
4. **PLUS:** the same with `--filter PLUS --warmup 60`. Expected: ANGLE no
   longer black, with a picture like native's.
5. **The sources:** with `STROBE_DUMP_GLSL=<dir>`, both scenes' `es300` dumps
   should hold `exp2(log2(` where `main.glsl` has `pow(`, and the `glsl330`
   dumps should still hold `pow(`.

If native red or green is not 0, or ANGLE with D301 still differs from
native in steps 3 and 4, reopen D301 and record the probe values in Q28.

## v0.3.0's own archives through `cargo xtask rc` (2026-11-05, LIGHTNING, D548)

The first release through D548's gate. The tag (e401d98) staged a draft
with all six assets, and the release-candidate harness ran here on the
draft's own program and symbols zips, downloaded with `gh release
download`. Both `.sha256` files matched, and `gh attestation verify` named
`refs/tags/v0.3.0` at e401d98 for build provenance; the SBOM attestation
verifies too.

Machine: this desktop (LIGHTNING), Radeon RX 580 Series, driver
31.0.21925.1001 (native GL 3.3.0 Core Profile Context 26.5.2.260413),
Windows 10 Pro 19045. Harness from e401d98.

**Verdict: pass, no problems** (`target\rc\evidence.json` on this machine,
archive SHA-256 e97a720c…).

| Step | Result |
|---|---|
| Package check | 11 of 11: the 11 files, the 17 scenes, the four pinned DLLs, the notices, version 0.3.0, the 28 direct imports all Windows' own, the PDB against the exe (GUID 8acc1bf9…, age 1), `--diagnose` with the pinned ANGLE |
| Native GL, 600 frames | ok in 11.0 s: `native (OpenGL 3.3 core) \| Radeon RX 580 Series \| 3.3.0 Core Profile Context 26.5.2.260413` |
| ANGLE-D3D11, 600 frames | ok in 10.8 s: `ANGLE (AMD, Radeon RX 580 Series (0x000067DF) Direct3D11 …, D3D11-31.0.21925.1001) \| OpenGL ES 3.0.0 (ANGLE 2.1.25847 git hash: a8c8a6febe63)` |
| `--diagnose`'s `angle.loaded` | the pinned ANGLE build, a8c8a6febe63 |
| `STROBE_FAULT=crash@120` | ok: `0xc00000fd` after 2.5 s; symbolicated against the archived PDB to `__chkstk`, then `strobe_app::fault::recurse() [fault.rs:170]` and `[fault.rs:173]` |

The first run failed only its crash step: this machine had neither
`dump_syms` nor `minidump-stackwalk`. Once they were installed
(`cargo install dump_syms minidump-stackwalk --locked`), the run above
passed.

The publish was approved at 01:24:44 UTC, before the harness had
finished. It passed at 01:30 on the same files, so the published bytes
are the ones checked. The manual checks it lists (playlist, audio replug,
fullscreen, `lose-context@60`) are covered on the mini PC (`MINIPC.md`,
2026-11-04 and 05), apart from fullscreen and back and the C270 replug,
which need a person there.

### The harness that "hung" after passing (2026-11-05, D551)

Run through a pipe, both v0.3.0 runs here (and the T480's) printed their
pass, and the pipe then never closed. Reproduced with `cargo xtask rc …
2>&1 | cat`. Once xtask had exited, the one process left was a hidden
`powershell.exe` showing `--diagnose`'s "Diagnostic report saved to" box,
from the package check. Closing it ended the pipe at once. With D551, on a
`release-fast` package of the fix, the same piped run passed and ended by
itself in 30 s, with no box left behind.

## v0.5.0's own archives through `cargo xtask rc` (2026-11-27, LIGHTNING, D548)

The tag (bb72512) staged a draft with all six assets, and the harness ran
here on the draft's own program and symbols zips, downloaded with `gh
release download`. Both `.sha256` files matched, and `gh attestation
verify` passed for the program zip.

Machine: this desktop (LIGHTNING), Radeon RX 580 Series (native GL 3.3.0
Core Profile Context 26.5.2.260413, D3D11 driver 31.0.21925.1001), Windows
10 Pro 19045. Harness from bb72512.

**Verdict: pass, no problems** (`target\rc\evidence.json`, archive
SHA-256 42fc3e7d…, symbols f33b7aa4…).

| Step | Result |
|---|---|
| Package check | 11 of 11: the 11 files, the 17 scenes, the four pinned DLLs, the notices, version 0.5.0, the 28 direct imports all Windows' own or in the package, the PDB against the exe (GUID 61e965f6…, age 1), `--diagnose` with the pinned ANGLE |
| Native GL, 600 frames | ok in 11.6 s: `native (OpenGL 3.3 core) \| Radeon RX 580 Series \| 3.3.0 Core Profile Context 26.5.2.260413` |
| ANGLE-D3D11, 600 frames | ok in 10.7 s: `ANGLE (AMD, Radeon RX 580 Series (0x000067DF) Direct3D11 …, D3D11-31.0.21925.1001) \| OpenGL ES 3.0.0 (ANGLE 2.1.25847 git hash: a8c8a6febe63)` |
| `STROBE_FAULT=crash@120` | ok: `0xc00000fd` after 2.4 s, symbolicated against the archived PDB to Strobe's own functions |

Of the manual checks, `STROBE_FAULT=lose-context@60` was run on the
packaged exe (`--scene 03-kaleido-tunnel --frames 200`, output hidden).
The context was lost after 60 frames, rebuilt on native (`outcome=recovered`),
and the output shot after the rebuild shows the scene, not black. The
playlist play-through, the audio replug, and fullscreen and back need a
person at the machine and were not run for this release.

The publish was approved after the harness and the context-loss check
had passed, on the same files.

## v0.6.0's own archives through `cargo xtask rc` (2026-12-11, LIGHTNING, D548)

The tag (5abc3ca) staged a draft with all six assets, and the harness ran
here on the draft's own program and symbols zips, downloaded with `gh
release download`. Both `.sha256` files matched, and `gh attestation
verify` passed for the program zip.

Machine: this desktop (LIGHTNING), Radeon RX 580 Series (native GL 3.3.0
Core Profile Context 26.5.2.260413, D3D11 driver 31.0.21925.1001), Windows
10 Pro 19045. Harness from 5abc3ca.

**Verdict: pass, no problems** (`target\rc\evidence.json`, archive
SHA-256 8b3747b5…, symbols 422f1b2f…).

| Step | Result |
|---|---|
| Package check | 14 of 14: the 13 files, the 22 scenes, the five pinned DLLs (ANGLE's three, the Vulkan loader, Spout's library), the notices, version 0.6.0, the 29 direct imports all Windows' own or in the package, the PDB against the exe (GUID 0753f3f5…, age 1), `--diagnose` with the pinned ANGLE and Spout library |
| Native GL, 600 frames | ok in 11.4 s: `native (OpenGL 3.3 core) \| Radeon RX 580 Series \| 3.3.0 Core Profile Context 26.5.2.260413` |
| ANGLE-D3D11, 600 frames | ok in 10.7 s: `ANGLE (AMD, Radeon RX 580 Series (0x000067DF) Direct3D11 …, D3D11-31.0.21925.1001) \| OpenGL ES 3.0.0 (ANGLE 2.1.25847 git hash: a8c8a6febe63)` |
| `STROBE_FAULT=crash@120` | ok: `0xc00000fd` after 2.5 s, symbolicated against the archived PDB to Strobe's own functions |
| `STROBE_FAULT=lose-context@60` (manual list, run by hand on the release exe) | recovered in place on both backends: native in 109 ms, ANGLE-D3D11 in 56 ms, `01-aurora-gradient` reloaded, the run finished its 600 frames, and the output screenshot after the loss shows the scene |

The mini PC could not take the draft this time: it has no GitHub login
for a draft's assets, and LIGHTNING was off the venue LAN. The
playlist play-through, the audio replug, and fullscreen and back need a
person at the machine and were not run for this release.

## A playlist's precompile in the background (2026-12-11, commit c9f7ad66 plus D859, G-08)

Machine: LIGHTNING (Windows 10, Radeon RX 580, AMD driver 31.0.21925.1001;
ANGLE 2.1.25847 on D3D11, and on Vulkan). Binary: `release-fast`, `before`
is master at `c9f7ad66`, `after` is that plus D859. Playlist: all 22 library
scenes, one cue each (30 minute cues), `--no-resume`.

```powershell
$env:STROBE_LOG_STDERR=1; $env:STROBE_LOG="info"
strobe.exe --library scenes --playlist g08.toml --no-resume --gl native|angle-d3d11|angle-vulkan   # 75 s, then killed
```

Precompile time is the log's "22 step(s) to compile" line to its
"22 scene(s) compiled" line. The worst gap is the first `perf:` line's
(the first minute, which holds the precompile and the first cue). The
driver's shader cache was cold in rep 1 and warm in rep 2, so both are
given. A gap from a busy PC shows in rep 1's native and Vulkan rows,
before and after alike.

| backend | rep | precompile before | after | worst gap before | after |
|---|---|---:|---:|---:|---:|
| ANGLE-D3D11 | 1 | 10.9 s | 4.0 s | 2,875 ms | 48 ms |
| ANGLE-D3D11 | 2 | 5.7 s | 3.5 s | 1,671 ms | 43 ms |
| ANGLE-Vulkan | 1 | 2.7 s | 2.3 s | 504 ms | 377 ms |
| ANGLE-Vulkan | 2 | 0.75 s | 0.75 s | 54 ms | 56 ms |
| native (AMD) | 1 | 4.5 s | 4.7 s | 718 ms | 715 ms |
| native (AMD) | 2 | 0.74 s | 0.78 s | 49 ms | 58 ms |

- ANGLE-D3D11 is where D859 matters: the precompile takes 37-61% as long
  and the output no longer stops for it (1.7-2.9 s worst gap before, 43-48
  ms after, 1 late frame in the minute against 19-23).
- ANGLE-Vulkan has no parallel compile (it links in a few ms and defers
  to the first draw), so it is unchanged beyond noise. Native AMD offers
  it but compiles these scenes in under a second warm, so there is
  nothing to see; the 0.4-0.7 s cold-run gaps are the same before and
  after, so they are not the precompile.
- The launch prerender (110 scenes: `scenes/` plus the Synesthesia
  library found here; ANGLE-D3D11, no playlist, 75 s): before, it was
  still running at the first minute's `perf:`, with a worst gap of
  2,053 ms and 58 late frames; after, it finished in 32.4 s with a worst
  gap of 587 ms and 74 late frames. The 587 ms is a scene's finish and
  first draw, which still run on the frame (D555's cold gap).

## Audio default-device changes (2026-12-18, LIGHTNING, R-01)

Machine: LIGHTNING (Windows 10, Radeon RX 580). Strobe on the default input,
with the Windows default capture device switched from the HD Audio
microphone to an NDI Webcam Audio input, then back 15 s later.

- Each switch gave one `stream configuration is no longer valid` error, then
  a reopen on the new default about 30 ms later, at that device's own rate
  (48 kHz, then back to 44.1 kHz). There was no retry loop.
- A `--watch-perf` watcher on the same host saw 59.0 fps throughout, with 0
  missed frames and a 17.9 ms worst gap across both switches.
- Not tested: a device that disappears and returns. That needs elevation to
  disable the device, or a USB input to unplug; the T480 has only its
  built-in microphone (backlog R-01 stays open for it).

## Auto-controls on real scenes, and the cube-map and keyboard fixtures (2026-12-19, LIGHTNING, I-03 and I-06)

Machine: LIGHTNING (Windows 10, Radeon RX 580, driver 26.5.2.260413), master
5077842, `release-fast` binaries, native GL 3.3 core and ANGLE on D3D11
(`ANGLE (AMD, Radeon RX 580 Series ... Direct3D11 vs_5_0 ps_5_0)`). Headless
runs, no window clicked. This stands in for the "on TORNADO" re-runs the
backlog names: a real desktop GPU is what matters.

### I-03: T26 again, on this machine's libraries

```text
strobe-autocontrol <scene> --dry-run --force-merge --context window --gl native --out C:/nonexistent
```

once per scene (nothing is written; `--force-merge` because many scenes have
authored controls), over the tracked `scenes/` (22), the owner's
`user-scenes/` (23, read in place) and Synesthesia 1.25.4's installed
`release\` and `default\` (88, read in place, nothing copied or changed).
Per-scene results were kept outside the repo; the table is the roll-up.

| Library | Scenes | Exit 0 | With controls kept | Controls kept | Slowest scene |
|---|---:|---:|---:|---:|---:|
| `scenes/` | 22 | 22 | 21 | 105 | 12 s |
| `user-scenes/` | 23 | 23 | 23 | 130 | 16 s |
| Synesthesia install | 88 | 88 | 69 | 260 | 31 s (`neon_city`) |
| **All** | **133** | **133** | **113** | **495** | |

- No scene refused, errored or hung: 0 of 133 read "the original scene does
  not compile" (8 of 90 did before D872), and the longest scene took 31 s for
  its whole measure.
- Names: 144 of 495 end in `_<n>`, but each is a descriptive stem
  (`sky_color_2`, `ribbons_freq_3`) numbered only to tell apart two literals
  that got the same name, against 116 of 266 bare stem-and-number names in
  T26 (D259's `Would reopen` condition does not hold).
- 20 scenes keep nothing:
  - `scenes/06-feedback-trails`: 3 candidates, all dead;
  - 11 scripted Synesthesia scenes (`PLUS`, `circles5`, `dark_twister`,
    `entombed_silicon_dreams`, `hills_eels`, `kaleidowhoa_man`,
    `mandelbrot_decoration`, `molten`, `primitiv_logik`, `thresholder`,
    `waterly`): every candidate is dead or there were none. The scoring
    declares a script's uniforms at zero and does not run the script (D259),
    so a picture the script drives probably does not move with a literal
    (not confirmed by a render of the baseline). 36 other scripted scenes
    did keep controls. Follow-up, not fixed: score such scenes with the
    script's first frame, or report "not measured" instead of "dead";
  - 8 unscripted ones: `canvas`, `equirectangular`, `myoplasm`, `pxl_sort_1`,
    `raw_video`, `square_shoals`, `sun_set`, `test_card`: 0 to 12 candidates,
    all dead (structural, media or input scenes, which the acceptance allows
    to report none);
  - `kaleidowhoa_man` says "not a pure function of time: renders of the
    original differ by 0.02986, so no control was generated", the engine's
    own gate working as designed.

### I-06: cube-map and keyboard fixtures, native and ANGLE-D3D11

The fixtures were imported with `strobe-import <fixture>.json --offline
--assets <dir>` into a scratch library. The cube fixture's six faces were
made for the run: 256x256 each in its own colour (+X red, -X green, +Y blue,
-Y yellow, +Z magenta, -Z cyan), a white band on the top edge and "<face>
UP" written on it, named `c0ffee...png` and `_1` to `_5` as the importer
looks for them. Rendered with

```text
strobe-bench --library <scratch> --context window --gl native|angle-d3d11 --size 640x360 --frames 5 --warmup 10 --start 1
```

and the PNGs looked at. **Verdict: pass on both.**

| Fixture | Result |
|---|---|
| Cube map | `6 texture(s) found, 0 still missing`. The frame shows the magenta +Z wall on the left with its "UP" upright and unmirrored and the red +X wall on the right, the white top bands meeting the blue +Y ceiling above, as GL's cube rule puts them (the same picture as on the T480). Nothing black. Native and ANGLE frames look identical (the bytes differ by filtering only) |
| Keyboard | `Image channel 1: keyboard input reads black (Strobe has no key feed, so every key reads as up (D553))` on import; the scene draws its all-keys-up gradient, and the native and ANGLE frames are byte-identical |

## Auto-controls: scripted and feedback scenes, before and after (2026-12-19, LIGHTNING, I-03, D995)

Machine: LIGHTNING (Radeon RX 580, native GL 3.3 core), `release-fast`. The
first sweep above left 20 of 133 scenes with no controls. Two causes were
confirmed and fixed (D995), then the same 133 scenes were swept again.

**Cause 1, scripted scenes.** Scoring declared a script's uniforms at zero and
never ran `script.js`. Without the script, `thresholder` draws an entirely
black baseline (`strobe-autocontrol thresholder --dry-run`: "the scene draws
black, and its script was not run here"), and `molten`'s candidates all scored
0.00000. With the script run for every probe (the app worker's
`generate_script`, the load frame first, then a frame per rendered frame),
`molten` keeps 6 controls instead of 0. The engine cannot link the script
host (browser build, D558), so the command line `strobe-autocontrol` still
runs no script: it now says "not measured" for those scenes instead of
"dead". The full measurement is the app's worker.

**Cause 2, feedback scenes.** `scenes/06-feedback-trails`' three candidates
scored 0.00205, 0.00202 and 0.00137 at 10 frames, under the 0.003 threshold,
because a trail has not built up. At 30 frames they score 0.0042, 0.0043 and
0.0157, and all three are kept. A scene with a double-buffered pass or
`syn_FinalPass` now renders 30 frames a probe.

Sweeps (one scene at a time, nothing written into the libraries):

```text
before: strobe-autocontrol <scene> --dry-run --force-merge --context window --gl native
after:  strobe --generate-controls <scene> --generate-library <scratch> --generate-report <json> --generate-merge
```

| | Scenes | With controls | Controls kept | Refused or failed | Slowest scene |
|---|---:|---:|---:|---:|---:|
| Before (no script run, 10 frames) | 133 | 113 | 495 | 0 | 31 s |
| After (script run, 30 frames for history) | 133 | 119 | 519 | 0 | 23 s |

- Recovered: `06-feedback-trails` (0 to 3), and the scripted `molten` (0 to
  6), `entombed_silicon_dreams` (0 to 4), `hills_eels` (0 to 2), `circles5`
  and `mandelbrot_decoration` (0 to 1 each). Other scenes moved by one control
  either way (`neon_city` 2 to 3, `deeper_v2` 8 to 7, and so on), as the
  script now moves what they draw.
- Still none, 14 scenes: `pxl_sort_1` reports "not measured: the scene draws
  black at the scoring frames". It is black in play too, not a probe gap: its
  `scene.json` says "This scene only works if you have selected 'Media'", it
  has no `MEDIA` of its own and its buffer feeds on the media picture, so with
  no media chosen the picture is black in the app as well (the same family as
  the seven black media scenes of I-05). The review now shows "Not measured:
  <reason>" for it, with Dismiss only; `kaleidowhoa_man` is not a pure function of
  time; `equirectangular`, `primitiv_logik`, `raw_video`, `test_card` and
  `waterly` have 0 candidates; `PLUS`, `canvas`, `dark_twister`,
  `myoplasm`, `square_shoals`, `sun_set` and `thresholder` have 1 to 12
  candidates, all dead with the script running (video or media inputs, or
  structural literals). Their scripts ran, so "dead" is the finding.
- Not verified on this machine: the new GL tests in
  `crates/strobe-autocontrol/tests/engine.rs` skip here (no headless EGL
  device on Windows AMD); CI's Linux job runs them. The sweep above is the
  real-GPU check.

## Synesthesia's installed scenes in the library (2026-12-19, LIGHTNING, I-05)

Synesthesia 1.25.4 is installed at `C:\Program Files (x86)\Synesthesia`
(data in `%LOCALAPPDATA%\Synesthesia\Data`). Strobe's detection finds it as
a standard install, with two scene folders (`release`, `default`) and no
notes. The library scan lists 88 scenes (87 in `release` plus the welcome
scene), every one read-only inside the install. Synesthesia was not run, and
nothing was written into the install or copied out of it. Not done: the
window half (tagging refused, Copy to my library, the Settings switch).

## A real GPU reset, native and ANGLE (2026-12-19, LIGHTNING, R-07, D983, D984)

Machine: LIGHTNING (Windows 10 19045, Radeon RX 580, driver 31.0.21925.1001,
`amdwddmg`). The scene `tdr_long` (a fragment loop that holds the GPU past
Windows' two-second timeout once, at `TIME` 2.0 to 2.2 s). Command:
`strobe.exe --library <dir> --scene tdr_long --gl native|angle-d3d11 --audio
synthetic --no-synesthesia --no-prerender`. Each run produced a real System
event 4101, "Display driver amdwddmg stopped responding and has
successfully recovered". Before: a `release-fast` build of master
(dbfaa4b1). After: this branch.

| | Before | After |
|---|---|---|
| ANGLE D3D11 (robust) | The reset is reported (`unknown context reset ... after: swap buffers: [300e] context loss`). The rebuild fails four times within 1 ms, `configs: argument does not name a valid config`, then `giving up: 4 rebuilds of the GL context within 60 s`. The app stops. | Reported at 4.8 s. `waiting 250 ms before the rebuild`, a new robust context and a new D3D11 device at 5.14 s, `Output recovered on angle in 412 ms; tdr_long reloaded`. The scene's clock resumes before its hang, so it resets the GPU again at 8.1 s; the second loss quarantines it (two losses): `Output recovered on angle in 400 ms; tdr_long could not be reloaded, showing black`. The run then continued for the full minute at 53 fps. |
| Native WGL (no robustness) | Context created with default attributes (`robustness refused`). Stall at 5 s (`hitch: 2.3 s`), then the main thread blocked in `atio6axx.dll` under the swap in housekeeping: `frame loop stalled for 3 s` at 10 s, `still stalled after 10 s: asked the monitor for a minidump` at 17 s, and nothing after. Frozen until killed. | Event 4101 at 6 s. At 15 s of stall: `the graphics driver reset (Windows event 4101) and froze this Strobe for 15 s ... Restart 1 of 3`, `replacement Strobe started`, the frozen process ends (no `unexplained` report: it said goodbye to the monitor). The replacement logs `restart 1 after a driver reset froze the previous Strobe (pid N); it has ended`. Total about 20 s dark from the reset. |

What the replacement did with this scene: it was started with the same
`--scene tdr_long`, so it loaded the scene again, and the scene hung the GPU
again at 5 s. No second event 4101 was written (two runs, 15:48 and 15:53
local, each time on the second freeze), so the watchdog could not
confirm a reset and said so: `the loop is frozen but Windows has not logged a
display driver reset ... Strobe was not restarted`, with the instruction to
close Strobe. That is the plain "cannot" the acceptance asks for; it is also a
limit: this scene on this command line cannot be recovered by a restart. A
restart that lands on a healthy scene (not a scene on the command line that
causes the reset) is the intended case, and was checked with the fault drill
`STROBE_FAULT=freeze@200` on `01-aurora-gradient`: freeze at 4.5 s, restart
at 20.2 s, the replacement up and playing at once with the monitor given
goodbye (no `unexplained` report).

Not verified: a reset in a playlist show (the resume point is the same file
P-12 tested, not exercised through a real TDR), the T480, and a freeze that
is not a TDR. Windows 10 only.

### The replacement skips the scene that froze (2026-12-19, later the same day, D983 amendment)

The first restart reloaded the scene that caused the reset (it was on the
command line) and froze again. The frozen Strobe now hands the scene that was
playing to its replacement (`STROBE_QUARANTINE`), which does not load it from
`--scene`, the last session or a playlist cue, and says so. A replacement
that freezes within two minutes of its start counts the earlier confirmed
reset as standing, so it can restart again inside the limit of three.
Real resets, the same machine and driver, `release-fast` of this branch:

| Run | Result |
|---|---|
| `--scene tdr_long` (native) | TDR at 5 s, restart at 20.3 s. The replacement logged `restart 1 ...`, `tdr_long hung the GPU and was skipped; the show goes on with another scene`, and loaded `01-aurora-gradient` at 0.37 s. It kept playing. |
| `--playlist` with `tdr_long`, then `01-aurora-gradient`, 30 s cues | TDR in cue 1, restart at 20.2 s. The replacement failed the cue's scene (`tdr_long hung the GPU and was skipped; the show goes on with the next cue`), skipped cue 1 and started cue 2 (`01-aurora-gradient`) 0.38 s after launch. It looped (cue 1 skipped again) at 30 s and 60 s. |
| Playlist `tdr_long`, `tdr_long2` (a copy), `01-aurora-gradient` | TDR in `tdr_long`, restart 1, the replacement started cue 2 (`tdr_long2`), which reset the GPU again; Windows logged a second event this time, restart 2 (limit 3) skipped both and played cue 3, `01-aurora-gradient`, through two loops. |

The "standing reset" rule (no event for the second freeze) was not reached
in these runs, since the second reset was logged; it is covered by the unit
tests with the fake world, and the earlier two runs (above) are the case it
is for.

## ANGLE on the owner's corpus, the Vulkan backend and soak, the forge's two dialects, and NDI's cap (2026-12-20, LIGHTNING, C-02, G-05, I-07, M-06)

Build: `release-fast` of master `dae97385`, built in its own worktree, all
builds before any timing. ANGLE is the pinned m159 build (D972): `ANGLE 2.1.1,
a7c669049dfa`, D3D11 on driver 31.0.21925.1001 and Vulkan 1.3.260 (AMD
proprietary driver 2.0.279, ES 3.1). The frame, compile and first-frame
tables, the picture comparison, the soak and the NDI runs are in
[BENCHMARKS.md](../BENCHMARKS.md) (2026-12-20); this page is the summary and
what each result settles.

**C-02, the owner's corpus on ANGLE since D261.** The 90 scenes, read in place
from the private checkout and not copied (third-party material; no name from it
is recorded here), `strobe-corpus --context window --dialect gles --gl
angle-d3d11` with `STROBE_GLSL_PATH` at the corpus's own library folder, scripts
on, 3 frames at 160x90:

| Backend | Scenes ok | Parse, script, compile, GL, timeout | Notes | All-black |
|---|---:|---|---:|---:|
| native (desktop dialect) | 90 of 90 | 0 | 0 | 6 |
| ANGLE-D3D11 (GLES dialect) | 90 of 90 | 0 | 0 | 6 |
| ANGLE-Vulkan (GLES dialect) | 90 of 90 | 0 | 0 | 6 |

The six black scenes are the same on all three, so they are not a dialect
difference. The October run (Task A4, 88 of 90) and D261's two source fixes now
give 90 of 90 in both dialects with nothing left to fail. The repo's own
`scenes/` (26): 26 of 26 on all three. This closes C-02's "not yet run".

**G-05, the same corpus on ANGLE-Vulkan.** 90 of 90 and 26 of 26, an identical
pass list with ANGLE-D3D11, and the renderer string names Vulkan. The bench at
1280x720 (3 repetitions, order rotated): the sum of the library's mean frame
times is 22.2 ms native, 22.3 D3D11, 22.4 Vulkan; compile 0.67 s (0.44 s warm),
6.79 s and 0.30 s. **Finding:** Vulkan's last frame differs from native and
D3D11 in two feedback scenes, `13-chromatic-rise` (17.9% mean difference) and
`25-ink-bloom` (2.5%, the ink missing); it grows with the warm-up, starts at
frame 1, and for `25-ink-bloom` goes away with `--full`. The reproduction is in
BENCHMARKS.md. A 30-minute soak on Vulkan (120 scene changes, output hidden):
59.0 fps in all 30 windows, 1 missed refresh (the launch), working set 110 then
99 MiB, private 153 to 170 MiB with no trend, handles 638 to 626, no WARN. The
verdict on Vulkan as a fallback is in BENCHMARKS.md: not before D3D11.

**I-07, the forge's two dialects on this machine.**
`strobe-forge check scenes/<scene>.synScene --gl angle|native` with no API key
in the environment and no network, on the five scenes the T480 page used (01,
11, 12, 14, 19). There is no EGL device on Windows, so it used a hidden window,
as on the T480. Every run ended `pass`, and every one said **GLSL ES 3.00:
compiles** and **desktop GLSL 330: compiles**.

| Scene | compile ANGLE-D3D11 | native | 1080p frame ANGLE | native | wall ANGLE | native |
|---|---:|---:|---:|---:|---:|---:|
| 01-aurora-gradient | 20.5 ms | 9.0 ms | 0.18 ms | 0.21 ms | 2 s | 1 s |
| 11-script-orbits | 40.0 ms | 9.1 ms | 0.27 ms | 0.32 ms | 2 s | 2 s |
| 12-silicon-atlas | 1,941.8 ms | 12.1 ms | 3.19 ms | 2.61 ms | 7 s | 4 s |
| 14-electric-bloom | 914.8 ms | 21.3 ms | 1.52 ms | 1.25 ms | 6 s | 4 s |
| 19-vr-orbital-nebula | 403.0 ms | 20.9 ms | 2.67 ms | 2.66 ms | 7 s | 6 s |

The gates were the same on both backends in all five (scene 14's `change`
differs in the fourth decimal, 0.2781 and 0.2782), and so were the warnings:
`11` flags `pull`, `chaos` and `kick_orbs` as doing little, `14` flags `stems`
and `hue`, `19` flags `stars`, and `12` and `19` are over the skill's 2.5 ms
budget at 1080p on both backends (`12` at 3.19 and 2.61 ms, `19` at 2.67 and
2.66). Each is one batch run, not repeated, and the machine's load was not
logged for these, so read the 1080p frames as indicative. The wall-time gap
between the backends is the D3D11 compile.

**M-06, the NDI cap's delivered rate.** Measured with a small receiver built on
`grafton-ndi` 3.0 against NDI Tools 6.4's runtime on this machine, three runs a
setting, order rotated, load 1 to 5%: `--ndi-fps 30` delivered 30.00, 30.00 and
30.00 fps; `--ndi-fps 60` 58.99, 59.00 and 58.99; no cap 58.99, 59.00 and 59.02
(the display runs the show at 59 fps). Frames were 1280x720. Details and the
frame gaps are in BENCHMARKS.md. Not measured: another machine, 30 minutes,
other receivers, a display faster than 60 Hz.

## A scene in preparation at two innocent resets, on every path (2026-12-20, LIGHTNING, R-22, D1113)

Radeon RX 580, native OpenGL, `release-fast`, own window minimised, output
hidden, synthetic audio, program cache off, `--no-prerender`, a four-scene
library (01, 03, 05, 06) in a scratch folder and `STROBE_DIAG_DIR`.
`STROBE_FAULT=lose-context-preparing:03-kaleido-tunnel[=status]`; 40 s a run.
No run ended in "Strobe stopped"; every process was alive at the end.

| Path | `=guilty` | no status | `=innocent` |
|---|---|---|---|
| Playlist (01, 03, 05, 06, timer cues) | 1 loss; 03 quarantined, cue 2 skipped, the rest play | 2 losses; quarantined at the second, cue 2 skipped | 2 losses; 03 left out, not quarantined; "the precompile ends here", the show starts at cue 1, 05 and 06 compile when their cues warm up; cue 2 skipped with "the graphics driver said another program caused the resets while it was being prepared" |
| Start-up scene (`--scene 03-kaleido-tunnel`) | 1 loss, quarantined | 2 losses, quarantined at the second | 2 losses, left out (log: "skipped for this run: not blamed, not quarantined"), Strobe usable |
| Scene asked for by hand (OSC `/playlist/next`) | 1 loss, quarantined | 2 losses, quarantined | 3 losses over three visits to 03 (each asked for by hand), left out after the second and still loaded when asked again; no stop |
| Thumbnail pass (`thumbnails@30`) | 1 loss, quarantined, other thumbnails written | 1 loss, 6 thumbnails | 1 loss, 4 thumbnails (the injector fires once per run in this pass) |

Before the change the innocent playlist (T480, `hardware/T480.md`) lost the
context at every recovery until the fourth rebuild in 60 s stopped Strobe. Not
checked here: the link helper's own loss (it is the helper's context), a
staged playlist, a restored session across two real restarts, and the T480.

## The scene before it comes back after a recovery that drops the playing one (2026-12-20, LIGHTNING, R-22, D1114)

Same setup as the D1113 runs (RX 580, native, minimised, synthetic audio, cache
off, `--no-prerender`, scratch library). 01 is the start-up scene, an OSC
`/playlist/next` at 8 s loads 03 by hand, `STROBE_FAULT=lose-context-preparing:03-kaleido-tunnel[=status]`.

| Status | Result |
|---|---|
| `=guilty` | 1 loss; 03 quarantined; "03-kaleido-tunnel could not be reloaded, so 01-aurora-gradient, the scene before it, is on the output instead"; 01 loaded again (9 ms) and the run went on to 05 and 06 |
| no status | 2 losses; the first reloads 03, the second quarantines it and 01 comes back |
| `=innocent` | 03 reloaded after the first loss, left out after the second and 01 comes back; the OSC cycle reached 03 twice more (each asked for by hand), each costing a rebuild and each ending on 01; 4 losses in the run, no stop |
| start-up scene 03 (`--scene`), `=innocent` | 2 losses, then black as before: nothing was before it |

Not checked here: a playlist in the same case (unchanged by design), the
earlier scene's controls on screen (the restore is the Ctrl+Z one, covered by
its own tests), a lost fallback scene live, and the T480.

## Which scene was it: suspects until the GPU is done and the read is healthy (2026-12-20, LIGHTNING, R-22, D1115, D1116)

Same setup as the D1113 runs (RX 580 native, minimised, synthetic audio, cache
off, `--no-prerender`, playlist 01, 03, 05, 06 on a timer; the injector on
03-kaleido-tunnel). Three timings: "at once" reads the loss right after 03's
own step, `late3` after two more scenes, `after2500` has the GPU hang (no
fence signals) and reports the loss 2.5 s after 03's preparation, with no
frames needed. Statuses: `=guilty`, `=innocent`, `=unknown` (a driver that
answers "unknown context reset", every real hang on the T480) and none (no
status at all, this PC's driver). Losses are `Output recovered` lines; no run
stopped. Each cell is the losses until the scene is out and the show plays.

| Status | At once | `late3` (suspects 03, 05, 06) | `after2500` (suspects 03, 05, 06) |
|---|---|---|---|
| `=guilty` | 1, quarantined | 2: several, then 03 alone, quarantined | 2: same |
| none | 2: deferred, then quarantined | 2: several, then 03 alone, left out (not quarantined) | 2: same |
| `=unknown` | 2: deferred, then quarantined | 2: several, then 03 alone, left out | 2: same |
| `=innocent` | 2: left out at the second, the precompile ends | 2: several, then 03 alone, left out, the precompile ends | 2: same |

None and unknown end alike in the policy (neither is guilty or innocent), and
both were driven separately: none as the context dying with no word, unknown
as a status the policy is handed. The hand-load case of D1114 again:
`=guilty` 1 loss and 01 back, none 2 and 01 back, `=innocent` 01 back after each
(4 losses over repeated hand requests, no stop). A loss mid-cue
(`lose-context@900`): "playlist ... loads again from where it was", then
"resumed the saved position (3.1 s into the cue)".

Not checked here: the T480 (robust context, real status reads, real hangs), a
driver that is late even with one scene at a time, the prerender and the
thumbnail pass with several suspects, a real GPU hang (the hang is injected: the
fence is held back, the GPU is not stalled), and several scenes compiled in one
frame at warm-up.

### Words for a set-aside scene (D1120, 2026-12-20)

A playlist with `STROBE_FAULT=lose-context-preparing:03-kaleido-tunnel=guilty`
(debug log): cue 2 reads "skipped: its scene was set aside after the graphics
context was lost while it was being prepared", the summary "3 scene(s)
compiled, 0 failed to compile, 1 set aside after a lost context", and each
healthy status read logs the scenes it clears with their fence times
("01-aurora-gradient (3 ms)"). Nothing says it failed to compile or hung the GPU.

### A loss at the playing scene's first frame (D1125, 2026-12-20)

`STROBE_FAULT=lose-context-playing:01-aurora-gradient=unknown` with the
four-cue playlist, after the precompile: the first loss has no suspects (the
four scenes were read healthy before cue 1 drew), so cue 1's scene is the
playing one and counts; the show loads again, the second loss quarantines it
("01-aurora-gradient was playing when the context was lost ... its cue is
passed over"), and from then on the cue reads "set aside after the graphics
context was lost while it was playing" and the summary "3 scene(s) compiled,
0 failed to compile, 1 set aside after a lost context". The T480's real hang
is the case this stands for; its stack and a run of the fix are still to come.

## What a Spout receiver gets from a minimised output (2026-12-22, #413 at 2c2459a6, D1176)

Radeon RX 580, native OpenGL, a `release-fast` build, a windowed output, synthetic
audio, 12 s cues with a 2 s crossfade, `--spout`. The receiver was a small program
on Strobe's own Spout receiver (`strobe-output`), taking a picture every 2 s and
comparing it with the one before, byte by byte. The output was minimised from
9.8 s to 49.8 s.

- **Size:** 960x540 in every picture, the output's own, before, during and after.
- **Content:** the 18 pictures taken while it was minimised were all different, by
  a mean of 8.5 to 76.3 of 255 from one to the next.
- **Rate:** 118 or 119 new frames in each 2 s while minimised.
- The cues changed at 12.3, 24.3, 36.3 and 48.3 s.

With the output shown, the same run gave about 60 new frames in 2 s: the windowed
output ran at half the refresh in this session, as D1139 describes. A build from
2026-12-19 did the same in runs taken in turn with this one (400 frames in 12.4
to 13.4 s for both), so it is not from this change.

**NDI, checked later the same day** (133b1ed5, `release-fast`, native, a windowed
960x540 output playing `playlists/perfrun.toml`). A receiver built on
`strobe_output::NdiReceiver`, on the same PC, compared the pixels of two frames
every 2 s. While the output was minimised, for 92 s and through seven cue changes,
it got 960x540 at 58 to 59 frames a second, and each sample differed from the
one before by a mean of 1.7 to 76 of 255; the smallest are a slow scene, which gave
1.8 to 1.9 with the output shown too. No frame was missing at the minimise or the
restore. Strobe's own lines: 59.2 fps, 0 missed, worst gap 21.1 ms in the minute
inside it. Not covered: a receiver on another computer. No firewall rule allows
these builds in from the network, and one PC does not need it.

## NDI and a preset after they left the frame (2026-12-23, ab76a54d, D1213, D1214)

Radeon RX 580, a `release-fast` build of master with #435, the output at 960x540, a real NDI
runtime and a receiver on the same PC. For 36 s it got 56 to 59 frames a second, and the
picture had changed in every sample. Quitting with the sender on took 0.17 s. A preset saved
with its button, and a quit right after it, left the file on the disk. A receiver on another
computer was not tried.

# Benchmarks

[↑ Docs index](README.md)

Measured with `strobe-bench`, which renders every scene in `scenes/` on
a headless or window-owned context and times each frame with `glFinish`. Frames are
deterministic: fixed `dt`, and synthetic 120 BPM audio from
`strobe_scene::synthetic`.

```bash
cargo run --release -p strobe-bench -- --size 1280x720 --frames 30 --warmup 90
#   --full      RGBA32F instead of the default RGBA16F for FLOAT passes
#   --shared    one program per scene with a PASSINDEX uniform (Synesthesia's way)
#   --api gles  compile in the GLSL ES dialect the ANGLE path uses (headless)
```

### Which context: headless or window

| `--context` | Context | Use |
|---|---|---|
| `headless` | An EGL device display, no window system | CI, cloud containers, Linux with Mesa |
| `window` | One hidden winit window through the app's `WindowedContext` | Windows with Intel or other drivers that expose no EGL devices; any real GPU through its normal driver |
| `auto` (default) | Headless if an EGL device exists, else the window | Everywhere |

Window mode runs the identical per-scene loop (load, compile timing,
warm-up, timed frames with `glFinish`, PNG readback, contact sheet,
`results.md`). The window exists only to own a context: scenes render
into the player's offscreen targets, nothing is swapped, and the
surface's vsync is off. `results.md` records the context line (headless
or window, hidden or tiny, and the backend) next to the renderer. If a
platform will not give a hidden window a GL surface, the bench retries
with a 16x16 undecorated window parked off-screen; `--show-window`
starts there.

**On Windows** (the T480, any machine whose driver has no EGL devices):

```powershell
cargo run --release -p strobe-bench -- --context window --size 1280x720
# ANGLE (GLES 3.0 on Direct3D 11): the build fetches its DLLs (D498)
cargo run --release -p strobe-bench -- --context window --gl angle --size 1280x720
```

`--gl native|angle|auto` picks the window's backend (`auto` is native,
then ANGLE). `--api gles` in window mode means ANGLE, and a `--gl` that
contradicts `--api` is an error. Use a different `--out` per run
(`--out target\bench-native`, `--out target\bench-angle`) to keep the
frames side by side. Window mode renders the same images as headless
(checked pixel for pixel on llvmpipe under Xvfb, native and GLES).

**Add a new section, at the top of "Results", for every run that
informs a decision.** Include the machine, the date, the commit, and
what the numbers changed. Don't overwrite old results.

## The scene library as a load ladder

| Tier | Scene | What it stresses |
|---|---|---|
| 1 | 01-aurora-gradient, 02-plasma-pulse, 03-kaleido-tunnel, 06-feedback-trails | Baseline cost per frame; `syn_FinalPass` bandwidth (06) |
| 2 | 07-reaction-diffusion | Five passes, four RGBA32F sim steps at half resolution |
| 3 | 05-domain-warp, 08-bloom-orbs, 13-chromatic-rise | Heavy ALU (before D310: about 60 noise evaluations per pixel; a 32-light loop plus a quarter-resolution blur chain; 13 a full-resolution feedback pass plus an emboss and posterise pass, about 1.35x 05). Since D310 05 evaluates its warp fields at a third of the size, 08 its lights at half, and 13 its broad noise at a quarter |
| 4 | 04-voronoi-glass, 09-sdf-cathedral | 3×3 + 5×5 cell search (since D310 cells that cannot change the pixel are skipped before hashing); about 110 march steps plus a soft shadow and AO |
| 5 | 10-volume-clouds | Volumetric raymarch, up to 56 steps × 6 density samples × 4-octave 3D noise |

The tiers are ranked by measured cost, not by intent. Voronoi turned out
heavier than domain warping on llvmpipe, so check the ranking on real
GPUs.

## Results

### 2026-12-24: the analyser with a frequency window to measure, before and after D1330, RX 580 desktop

`cargo run --release -p strobe-audio --example analyze-cost`, the two builds in turn, three runs
each, 3600 calls a run.

| | Before (818bbafe) | After |
|---|---|---|
| mean of a call | 92.8, 92.0 and 94.4 us | 90.3, 95.7 and 90.7 us |
| 99th percentile | 251.3, 251.1 and 252.2 us | 250.3, 254.2 and 250.6 us |
| share of one core at 60 calls a second | 0.55 to 0.57 % | 0.54 to 0.57 % |

A sixth channel over the same spectrum costs less than the runs differ by. `strobe-bench` at
1280x720 draws every scene byte for byte the same; the scenes' mean times add up to 23.8 and
23.6 ms before, 23.9 and 23.9 ms after.

### 2026-12-23: a scene's own full-size frame under the render scale, before and after D1240, RX 580

RX 580, `release-fast`, native GL, 59 Hz, synthetic audio, the output shown at 960x540, no
prerender. Two imported scenes whose picture is a literal 1920x1080 buffer: a path trace read
texel by texel (pinned, D280), and a ray march read by uv. The `perf:` line's minute.

| Run | Before (bbbbe806) | After |
|---|---|---|
| path trace, first minute | 15.5 and 14.3 fps, GPU 61 ms, scale 1.00 | 55.9 fps, GPU 11.6 ms, scale 1.00 to 0.40 |
| path trace, second minute | the same: nothing could lower it | 58.9 fps, 0 missed, GPU 10.4 ms, scale 0.40 |
| ray march, first minute | 36.0 fps, 62.8% missed, GPU 18.4 ms, every drop undone as futile | 55.2 fps, 6.3% missed, GPU 10.9 ms, scale 0.65 to 1.00 |

The first "before" run was on a quiet machine. The others shared it with builds that held the
CPU at 100%, with Strobe at high priority, and the best of the runs is given: the worst were
2.5 fps before and 38.7 after for the path trace, and 4.3 before for the ray march. On a quiet
machine the scale should settle higher.

Where the path trace's time goes (`strobe-bench`, 1920x1080, 90 frames, lowest of three): whole
61.9 ms; its buffers at 1280x720 29.0 ms, at 960x540 16.7 ms; without the traced pass 1.6 ms.
Half the march steps takes 30.5 ms. The same shader through ANGLE takes 45.0 ms on Direct3D 11
and 41.4 ms on Vulkan: on native, the driver's compiler does badly with a loop over an eight-slot
array of which two are used, and with that loop bounded at two, native takes 41.4 ms.

At scale 1 the bench's frame is byte for byte the same before and after.

### 2026-12-22: programs new to the graphics driver, before and after D1178 (G-15), RX 580

RX 580, `release-fast`, 06-feedback-trails playing on a shown output, a constant in every
shader changed for each run so that no program is in the driver's cache either
(DEBUGGING.md, "A truly cold run"). Gaps between output frames over 50 ms: how many, in
all, worst. 119 scenes for the library (our 29 and 90 imported), seven for the playlist and
the thumbnails, 24-midnight-rain for the preview.

| Case | Before (0e28f838) | After |
|---|---|---|
| library, native | 203, 20,251 ms, 1379 ms; ready in 37 s | 0; 34 s |
| library, native, the next start | 0 | 0 |
| library, ANGLE-D3D11 | 23, 2508 ms, 498 ms; 51 s | 0; 48 s |
| thumbnails, native | 9, 1818 ms, 393 ms | 0 (they wait for a free output) |
| thumbnails, ANGLE-D3D11 | 3, 339 ms, 142 ms | 0 |
| preview, native | 2, 614 ms, 399 ms | 3, 944 ms, 388 ms: not helped |
| preview, ANGLE-D3D11 | 1, 105 ms, 105 ms; there after 2.1 s | 0; there after 2.7 s |
| playlist's precompile, native | 2, 4756 ms, 2907 ms | 2, 4392 ms, 2604 ms: not helped, before the first cue |
| playlist's precompile, ANGLE-D3D11 | 5, 1346 ms, 502 ms | 7, 2254 ms, 524 ms: not helped, before the first cue |
| the playlist's cues and crossfades, both | 0 | 0 |

Native, the helper process holds about 160 MB while it works, and ends after a minute with
nothing to do. ANGLE has none: a scene waits there before its first draw. One native library
run of the two on the final build had 3 gaps of 57 to 66 ms while the output waited for the
display, the other none. The T480's runs, on the build before ANGLE's path was changed, are in
`hardware/T480.md`.

### 2026-12-22: the thumbnail pass behind a show, before and after D1177 (G-15), RX 580

RX 580, `release-fast`, 59 Hz, synthetic audio, output shown at 960x540, no prerender
unless said. 33 scenes: our 29 and four heavy ones made for this, one to four literal
1920x1080 passes each, the worst about 100 ms a frame. "Imported" is 22 scenes, 21 of them with
large literal passes. Gaps between output frames over 33.3 ms during the pass.

| Run | Before (91fcbb1d's rule): gaps, worst, pass | After: gaps, worst, pass |
|---|---|---|
| behind 06-feedback-trails | 31 to 49, 4645 to 7709 ms, 23.7 s | 1, 34 to 40 ms, 37 s |
| behind 27-leviathan | 31, 4646 ms, 23.6 s | 1, 49 ms, 41.5 s |
| ANGLE-D3D11, behind 06 | 25, 9368 ms, 33.7 s | 0, 48.2 s |
| behind 06, the library prepared too | 22, 7720 ms, 22.2 s | 2, 38 ms, 36.6 s |
| our 29 alone, behind 06 | 23 to 29, 107 ms, 3.8 s | 0, 7.9 s |
| imported, behind 06 | 47 to 62, 573 ms, 5.3 to 8.1 s | 3, 38 ms, 28.6 s |
| output hidden | 28, 9248 ms, 23.8 s | 3, 58 ms, 13.3 s |
| output hidden, our 29 | 20, 102 ms, 3.9 s | 0 to 1, 34 ms, 4.0 s |
| output hidden, imported | 33, 838 ms, 5.6 s | 0, 8.3 s |

The browser's preview of the heaviest scene for 30 s behind 06: 136 to 138 gaps, worst
216 ms, before; none after. The gaps left are at the making of 1920x1080 targets with mips.
These runs were on a driver that had seen the programs before. On one that has not, the first
draw of a program can hold the queue: up to 1.4 s native and 440 ms on ANGLE-D3D11 for the
worst of the imported scenes, once per program (D1177). The T480's figures are in
`hardware/T480.md`.

### 2026-12-21: the five slowest scenes before and after #391 on the ThinkPad T480 (UHD 620)

The change is D1151 (scenes 19, 21, 22 and 29) and D1152 (scene 20); the RX
580's figures are under "the library's slowest scenes (D1151, D1152)" below.

One `--release` bench binary, built at #391's head `9c88a7f6` (measured before it
merged), timed the scenes of its merge base `de45d3c2` (through `--library`)
against the head's: `--context window --gl native --frames 120 --warmup 90
--filter <n>-`, three runs each, old and new interleaved, the display on, mains,
High performance. The GPU's thermal zone read 92 to 96 °C before every run, both
versions alike, so the GPU was probably throttled throughout: the ratios compare
like with like, the absolute times may run high. Mean ms a frame, the average of
three runs:

| Scene | 1080p before | 1080p after | Change | 720p before | 720p after | Change |
|---|---:|---:|---:|---:|---:|---:|
| 19-vr-orbital-nebula | 40.47 | 20.76 | -49% | 18.74 | 10.22 | -45% |
| 20-vr-gyroid-temple | 31.14 | 16.37 | -47% | 14.55 | 8.45 | -42% |
| 21-vr-laser-hall | 34.02 | 22.58 | -34% | 15.70 | 10.38 | -34% |
| 22-vr-aurora-fjord | 40.17 | 26.60 | -34% | 18.39 | 12.28 | -33% |
| 29-cymatic-macro | 22.03 | 17.24 | -22% | 10.10 | 8.12 | -20% |

On ANGLE-D3D11 at 1080p, 29 went from 22.87 to 18.73 ms (-18%), and its compile
from 9.8 to 10.3 s to 5.4 to 6.2 s. All five are now under 16.7 ms at 720p; at
1080p 19 to 22 are 34 to 49% faster and 29 is 18 to 22% faster. The runs agreed
within 0.6 ms of each other.

The compile got longer for two scenes, a first-load cost only (native, ms):
19 from 289 to 325 to 604 to 691 (about double), 22 from 343 to 391 to 534 to 610
(about 1.6 times). It fell for 20 (410 to 456, now 333 to 342), 21 (164 to 169,
now 153 to 159) and 29 (1457 to 1496, now 1156 to 1302).

### 2026-12-21: the T480's floor, the five scenes the October sweep lacks, Cymatic Macro, and a four-hour soak (G-16, P-03)

ThinkPad T480 (UHD 620, driver 30.0.101.1122), a `--release` build of master
`d07b7c69`, mains power, High performance plan. The details, the soak's recipe
and its hourly table are in [hardware/T480.md](hardware/T480.md).

**The floor** (`strobe-bench --floor --size 1280x720 --context window`; of three
runs, the one whose whole frame is the middle value; ms per frame):

| Part | Native | ANGLE-D3D11 |
|---|---:|---:|
| Driver round trip (`glFinish`, nothing queued) | 0.009 | 0.124 |
| Queueing the frame's calls (16x16) | 0.005 | 0.004 |
| Waiting for the GPU to drain each frame | 0.544 | 0.155 |
| The picture's own size (720p less 16x16) | 0.141 | 0.260 |
| Audio textures' upload | 0.064 | 0.010 |
| The whole bench frame | 1.023 | 0.519 |

The floor is now 0.5 to 1.1 ms a frame, most of it native's per-frame drain at
`glFinish`. The 3 to 4 ms of the 2026-10-27 sweep below did not show: scene 01,
4.76 ms at 720p then, was 0.72 to 0.88 ms with today's bench and 0.84 to 1.20 ms
with the October commit's bench (`26b7d44`) rebuilt and run today with October's
settings. So the code is not the cause; what differed in October (power plan, GPU
clocks or temperature) was not recorded and is not established.

**Scenes, native, mean ms a frame** (120 timed frames after 90 warm-up, one run):

| Scene | 720p | 1080p |
|---|---:|---:|
| 01-aurora-gradient | 0.81 | 1.12 |
| 18-vr-neon-horizon | 4.95 | 10.79 |
| 19-vr-orbital-nebula | 16.31 | 36.60 |
| 20-vr-gyroid-temple | 12.82 | 28.42 |
| 21-vr-laser-hall | 13.78 | 31.10 |
| 22-vr-aurora-fjord | 16.32 | 36.57 |
| 29-cymatic-macro | 8.89 | 20.27 |

On ANGLE-D3D11, Cymatic Macro is 9.42 ms at 720p and 20.27 ms at 1080p. It fits a
60 Hz frame on this GPU at 720p, not at 1080p (about 49 fps).

**Four hours over the whole library (P-03).** 116 scenes in 30 to 60 s cues,
synthetic audio, windowed output in front, a 1-pixel mouse nudge every 30 s to
keep the display awake. No context lost, no scene set aside, memory flat after
the first ten minutes (working set 2493 to 2642 MiB, handles 1492 to 1493).
Median 58.8 to 59.3 fps each hour; 3.7% of frames late, all in heavy imported
scenes (a night city at about 2.5 fps is the worst). The GPU zone read 95 to
96 °C most of the time, so it probably ran throttled for much of it.

**A display that is off throttles the output.** With the display off, scene 01
ran at 17.5 to 23 fps, windowed, fullscreen and with a Spout share alike; with
it on, 60.0 fps whichever window was in front; one mouse event brought it back.
G-16's earlier reading of 30 fps in an unattended session is likely the same
effect (not re-captured).

### 2026-12-20: 23-liquid-chrome on the ThinkPad T480 (UHD 620), before and after D1085 and D1086

Native GL, `strobe-bench --context window --gl native --filter <scene>`, median
of 3 rotated runs [range]; full table and the in-app runs in
[`hardware/T480.md`](hardware/T480.md).

| Scene | 1280x720 | 1920x1080 | Compile |
|---|---|---|---|
| 23-liquid-chrome, before | 132.21 ms [129.57-183.31] | 288.00 [273.35-392.28] | 1705-1789 ms |
| 23-liquid-chrome, after | 14.19 [14.04-14.20] | 30.47 [30.45-30.99] | 441-531 ms |
| 24-midnight-rain | 9.14 [9.01-9.89] | 18.35 [18.12-18.81] | 1387-1462 ms |
| 27-leviathan | 9.05 [8.77-9.41] | 18.40 [18.21-18.42] | 337-388 ms |
| 09-sdf-cathedral | 20.43 [20.16-23.45] | 45.93 [43.70-48.69] | 338-413 ms |
| 12-silicon-atlas | 20.48 [20.44-21.20] | 43.31 [43.21-45.76] | 349-412 ms |

In the app at 1440x810: before, 52 to 56 fps at the lowest render scale (0.25),
8% of refreshes missed; after, 59.4 and 59.8 fps in the second minute at 0.80 to
0.85, 1.0% and 0.3% missed. The cause was two global arrays that Intel's GL
compiler keeps in scratch memory (D1085), not the amount of work; ANGLE on
D3D11 was already 16.2 ms at 720p before the change and 15.7 after.

### 2026-12-20: eight senders at once, five minutes (M-06, D1079)

`release-fast`, 1280x720 shared size, scene 09, synthetic audio, the control window minimised, a list of eight senders (four Spout, four NDI; two of each carrying the full output and two the clean picture), each read by its own receiver process for 300 s. LIGHTNING, a shared machine: other sessions started builds during the run (up to five compiler or linker processes were seen), so the CPU figure is high; the rates and the memory are not affected.

| | Result |
|---|---|
| Delivered by each of the eight receivers | 58.9 fps (17,671 to 17,676 frames) |
| Strobe's CPU | 135% of one core (machine load 21 to 32%) |
| Working set, start and end | 317 and 318 MB |
| Private bytes, start and end | 857 and 858 MB |

### 2026-12-20: ANGLE's three backends on the RX 580 (LIGHTNING), the corpus, a 30-minute Vulkan soak, the NDI cap, and a verdict on Vulkan as a fallback (G-05, C-02, M-06)

Machine: LIGHTNING (Windows 10, Radeon RX 580, driver 31.0.21925.1001).
Build: `release-fast` of master `dae97385`, built in its own worktree with
`CARGO_BUILD_JOBS=3`; every build finished before any timing. Renderers:

- native: `Radeon RX 580 Series | 3.3.0 Core Profile Context 26.5.2.260413`
- `angle-d3d11`: `ANGLE (AMD, Radeon RX 580 Series (0x000067DF) Direct3D11 vs_5_0 ps_5_0, D3D11-31.0.21925.1001)`, OpenGL ES 3.0 (ANGLE 2.1.1, a7c669049dfa)
- `angle-vulkan`: `ANGLE (AMD, Vulkan 1.3.260 (Radeon RX 580 Series (0x000067DF)), AMD proprietary driver-2.0.279)`, OpenGL ES **3.1** (same ANGLE)

This ANGLE is the m159 build the release ships (D972), with its own Vulkan
loader beside it; the October rows above used Electron 38's. Vulkan started
first time, with no loader trouble.

**Method.** `strobe-bench --library scenes --size 1280x720 --context window
--gl <backend>`, 26 scenes. Two modes per backend: steady (`--frames 120
--warmup 90`) and first frame (`--warmup 0 --frames 1`, whose "Max" is the
first frame's wall time after the compile). Three repetitions, the backend
order rotated each time (native, D3D11, Vulkan; D3D11, Vulkan, native;
Vulkan, native, D3D11). CPU load read before and after each of the 36 runs:
1 to 5% each time, no `cargo`, `rustc`, `link` or `cl` running; nothing else
was started by me while a run was going. Tables give the mean of the three
runs. Run to run, the sum of the 26 steady means was 22.1 to 22.3 ms native,
22.3 for all three D3D11 runs, 22.4 for all three Vulkan runs.

Frame time, mean (p95) ms:

| Scene | native | angle-d3d11 | angle-vulkan |
|---|---:|---:|---:|
| 01-aurora-gradient | 0.13 (0.14) | 0.10 (0.10) | 0.13 (0.14) |
| 02-plasma-pulse | 0.14 (0.16) | 0.11 (0.12) | 0.15 (0.16) |
| 03-kaleido-tunnel | 0.16 (0.18) | 0.12 (0.13) | 0.17 (0.19) |
| 04-voronoi-glass | 0.34 (0.36) | 0.44 (0.45) | 0.35 (0.37) |
| 05-domain-warp | 0.28 (0.29) | 0.26 (0.27) | 0.31 (0.33) |
| 06-feedback-trails | 0.18 (0.19) | 0.15 (0.16) | 0.17 (0.18) |
| 07-reaction-diffusion | 0.38 (0.40) | 0.35 (0.37) | 0.40 (0.41) |
| 08-bloom-orbs | 0.23 (0.24) | 0.21 (0.21) | 0.25 (0.26) |
| 09-sdf-cathedral | 1.53 (1.56) | 1.54 (1.58) | 1.56 (1.60) |
| 10-volume-clouds | 5.81 (6.21) | 5.42 (5.73) | 5.78 (6.14) |
| 11-script-orbits | 0.17 (0.18) | 0.15 (0.15) | 0.19 (0.20) |
| 12-silicon-atlas | 1.19 (1.20) | 1.45 (1.45) | 1.21 (1.22) |
| 13-chromatic-rise | 0.30 (0.31) | 0.29 (0.29) | 0.32 (0.34) |
| 14-electric-bloom | 0.59 (0.60) | 0.72 (0.72) | 0.61 (0.62) |
| 15-neon-ribbon-flow | 0.53 (0.52) | 0.64 (0.66) | 0.51 (0.53) |
| 16-acid-mirror | 0.44 (0.44) | 0.40 (0.41) | 0.45 (0.46) |
| 17-blacklight-carpet | 0.61 (0.62) | 0.72 (0.72) | 0.63 (0.64) |
| 18-vr-neon-horizon | 0.65 (0.65) | 0.47 (0.48) | 0.68 (0.69) |
| 19-vr-orbital-nebula | 1.27 (1.28) | 1.28 (1.28) | 1.29 (1.30) |
| 20-vr-gyroid-temple | 1.47 (1.51) | 1.65 (1.70) | 1.48 (1.53) |
| 21-vr-laser-hall | 1.30 (1.32) | 1.30 (1.31) | 1.31 (1.32) |
| 22-vr-aurora-fjord | 1.64 (1.66) | 1.67 (1.69) | 1.66 (1.67) |
| 25-ink-bloom | 0.54 (0.63) | 0.53 (0.60) | 0.47 (0.61) |
| 26-event-horizon | 0.99 (1.00) | 0.96 (0.96) | 1.00 (1.01) |
| 27-leviathan | 0.76 (0.77) | 0.71 (0.71) | 0.78 (0.79) |
| 28-paper-theatre | 0.57 (0.57) | 0.69 (0.70) | 0.59 (0.60) |
| **sum of means** | 22.2 | 22.3 | 22.4 |

Compile (the bench's load-and-link wall time, ms) and first frame (ms):

| Scene | native compile | d3d11 compile | vulkan compile | native first | d3d11 first | vulkan first |
|---|---:|---:|---:|---:|---:|---:|
| 01-aurora-gradient | 11 | 18 | 6 | 0 | 5 | 1 |
| 02-plasma-pulse | 10 | 16 | 4 | 0 | 3 | 0 |
| 03-kaleido-tunnel | 9 | 21 | 4 | 1 | 3 | 1 |
| 04-voronoi-glass | 10 | 59 | 4 | 2 | 4 | 2 |
| 05-domain-warp | 19 | 37 | 10 | 2 | 4 | 1 |
| 06-feedback-trails | 9 | 17 | 4 | 1 | 5 | 1 |
| 07-reaction-diffusion | 52 | 25 | 24 | 1 | 11 | 13 |
| 08-bloom-orbs | 39 | 19 | 16 | 1 | 2 | 1 |
| 09-sdf-cathedral | 11 | 82 | 5 | 7 | 7 | 7 |
| 10-volume-clouds | 10 | 170 | 5 | 18 | 16 | 18 |
| 11-script-orbits | 10 | 29 | 4 | 1 | 1 | 1 |
| 12-silicon-atlas | 16 | 1777 | 7 | 6 | 9 | 6 |
| 13-chromatic-rise | 53 | 55 | 23 | 1 | 8 | 2 |
| 14-electric-bloom | 31 | 834 | 13 | 3 | 4 | 4 |
| 15-neon-ribbon-flow | 24 | 80 | 10 | 2 | 3 | 3 |
| 16-acid-mirror | 44 | 136 | 18 | 2 | 6 | 2 |
| 17-blacklight-carpet | 32 | 576 | 14 | 3 | 4 | 4 |
| 18-vr-neon-horizon | 13 | 285 | 7 | 3 | 2 | 3 |
| 19-vr-orbital-nebula | 29 | 336 | 13 | 6 | 8 | 6 |
| 20-vr-gyroid-temple | 12 | 86 | 6 | 7 | 8 | 7 |
| 21-vr-laser-hall | 12 | 85 | 6 | 6 | 6 | 6 |
| 22-vr-aurora-fjord | 12 | 240 | 6 | 8 | 8 | 7 |
| 25-ink-bloom | 85 | 111 | 36 | 2 | 7 | 5 |
| 26-event-horizon | 37 | 541 | 16 | 5 | 5 | 6 |
| 27-leviathan | 41 | 498 | 18 | 3 | 4 | 6 |
| 28-paper-theatre | 39 | 655 | 17 | 3 | 4 | 5 |
| **sum** | 0.67 s (run 1 1.13 s, runs 2-3 0.44 s) | 6.79 s (6.77 to 6.81) | 0.30 s (run 1 0.32, runs 2-3 0.28) | 0.09 s | 0.15 s | 0.12 s (run 1 0.17, runs 2-3 0.10) |

- Steady frames are the same on all three (the sums are within 1%).
  ANGLE-D3D11 is 15 to 25% slower than native on 04, 12, 14, 15, 17, 20 and 28
  and faster on 01 to 03 and 18 (0.47 against native's 0.65). Vulkan follows
  native within a few percent everywhere.
- Compile is where they part. D3D11 takes 6.8 s for the library against
  Vulkan's 0.3 s and native's 0.4 to 1.1 s. D3D11's worst scene is
  `12-silicon-atlas` at 1,777 ms against Vulkan's 7 and native's 16. The
  first frame adds almost nothing on any backend here, so Vulkan's deferral
  of pipeline work to the first draw (seen on the T480, 413 ms for `12`) does
  not show on this driver. Native's run 1 and Vulkan's run 1 are the slowest
  of their three, the driver's caches; the machine had run each backend
  before (the corpus runs below), so a truly cold driver cache was not
  measured.
- Pictures. The last frame of each scene, compared with D3D11 (mean absolute
  difference over 255 / pixels off by more than 16): native matches in 25 of
  26 scenes to within 0.04 (`17-blacklight-carpet` 0.62 / 3.7%). **Vulkan
  matches in 24 of 26 and differs in two feedback scenes, the same on all
  three runs:** `13-chromatic-rise` 17.9 / 73% and `25-ink-bloom` 2.5 / 14.6%
  (the ink is gone from the Vulkan frame). See the finding below.

**The finding: ANGLE-Vulkan's feedback scenes drift from native and D3D11.**
Minimal reproduction, run on this machine:

```powershell
strobe-bench --library scenes --filter 25-ink-bloom --size 1280x720 --frames 1 --warmup N --context window --gl angle-d3d11 --out a
strobe-bench --library scenes --filter 25-ink-bloom --size 1280x720 --frames 1 --warmup N --context window --gl angle-vulkan --out b
# compare a\25-ink-bloom.png and b\25-ink-bloom.png
```

| Warm-up frames | `25-ink-bloom` MAD / px>16 | `13-chromatic-rise` MAD / px>16 |
|---:|---:|---:|
| 0 | 0.00 / 0.0% | 0.00 / 0.0% |
| 1 | 0.39 / 1.5% | 0.06 / 0.1% |
| 10 | 0.29 / 1.5% | 1.18 / 5.4% |
| 30 | 0.75 / 3.1% | 5.15 / 28.5% |
| 90 | 2.46 / 8.8% | 12.31 / 57.0% |

The first frame is identical, and the difference grows with the feedback.
Native and D3D11 agree with each other (0.00 and 0.04 at 90+60 frames), so it
is not float noise that every backend shares. With `--full` (RGBA32F passes)
`25-ink-bloom` is identical on D3D11 and Vulkan (0.000), so its drift is the
RGBA16F path on AMD's Vulkan driver; `13-chromatic-rise` still differs by
12.3% with `--full`, so its cause is something else (an ES 3.1 or Vulkan
rounding of a feedback value that the sim amplifies, not established). Not
fixed here. The October TORNADO table had the same class on a smaller scale
(`07-reaction-diffusion` 1.87, `05-domain-warp` 0.62 against D3D11).

**The corpus** (`strobe-corpus --context window --gl <backend> --dialect
gles`, native with `--dialect desktop`, 3 frames at 160x90, scripts on).
`STROBE_GLSL_PATH` pointed at the corpus's own `engine/lib`. The owner's
Synesthesia scene collection was read in place and not copied; it is
third-party material and no scene name from it is recorded here.

| Library | Backend | Scenes | ok | other statuses | all-black | compile + first frame, sum | slowest scene |
|---|---|---:|---:|---|---:|---:|---:|
| the owner's 90 | native | 90 | 90 | none | 6 | 16.0 s | 1.46 s |
| the owner's 90 | angle-d3d11 | 90 | 90 | none | 6 | 17.7 s | 1.38 s |
| the owner's 90 | angle-vulkan | 90 | 90 | none | 6 | 7.5 s | 1.47 s |
| `scenes/` | native | 26 | 26 | none | 0 | 3.6 s | 0.41 s |
| `scenes/` | angle-d3d11 | 26 | 26 | none | 0 | 8.0 s | 1.95 s |
| `scenes/` | angle-vulkan | 26 | 26 | none | 0 | 2.4 s | 0.38 s |

- No parse, script, compile, GL or timeout failure on any backend, and no
  note on any scene. The six all-black scenes are the same six on all three
  backends. The pass list is identical between ANGLE-D3D11 and ANGLE-Vulkan.
- The corpus's exact frame checksums agree between D3D11 and Vulkan for 38 of
  90 of the owner's scenes (13 of 26 library scenes), and between native and
  D3D11 for 45 of 90 (15 of 26). The checksum is exact, so this says only
  "not bit-identical", not "different pictures"; no tolerance was applied to
  the corpus frames, which it does not save. The picture comparison above
  is the library's.

**The 30-minute Vulkan soak.** `strobe.exe --library scenes --playlist soak.toml
--no-resume --audio synthetic --gl angle-vulkan`, `STROBE_DIAG_DIR` in a
scratch folder (the owner's settings, logs and resume untouched), output
window hidden (the default), the control window minimised. The playlist
loops all 26 scenes at 15 s a cue with a 2 s crossfade, so about 4.6 laps
and 120 transitions. 1,830 s, killed by me at the end (the crash folder's
one "unexplained exit" report is that kill, D898).

| | |
|---|---|
| `perf:` lines | 30, all 60 s windows |
| fps | 59.0 in every window (the display's rate) |
| missed refreshes | 1 in the first minute (the launch), 0 in the other 29 |
| late frames | 7 in the first minute, 0 after |
| worst gap | 46.5 ms in the first minute, 18.3 to 18.8 ms after |
| WARN or ERROR lines | 0 (the 80 s trial before it had one 274 ms hitch at 1.0 s, "scene none") |
| working set | 110 MiB for the first 5 minutes, then 99 to 100 MiB to the end |
| private bytes | 153 to 170 MiB, a three-level sawtooth with no trend (154, 162, 170 repeating) |
| handles | 638 at 20 s, 626 at the end |
| threads | 36 at 20 s, 29 from minute 3 |
| CPU | 61 s of process time in 1,844 s |
| machine load | 1% before and after |

No leak and no hitch over 30 minutes on ANGLE-Vulkan with a scene change every
15 s. **Read it for what it is:** one run, one GPU, with the output window
hidden, so the output's own swap chain was not presenting (the control window
was). It says nothing about a visible fullscreen output on Vulkan.

**NDI's frame-rate cap, delivered (M-06).** NDI Tools 6.4 is installed. The
receiver is a 60-line program using `grafton-ndi` 3.0 (`BgrxBgra`, highest
bandwidth) that finds the source, takes video frames for 20 s after the first
one, and reports the count over the span; it is not in the repo. Sender:
`strobe.exe --library scenes --playlist playlists/perfrun.toml --no-resume
--audio synthetic --ndi StrobeCap<n> --share-size 1280x720 [--ndi-fps N]`,
output hidden, `release-fast` of `dae97385`. The source appeared on the
machine's own addresses (the sender's NDI listener is not on loopback, as
NDI has no loopback-only mode; no firewall prompt came up). Three runs per
setting, order rotated (30, 60, none; 60, none, 30; none, 30, 60), 3 s between
runs; load 1 to 5% before and after each, nothing else running.

| Setting | Run 1 | Run 2 | Run 3 | frame gap p50 / p95 / worst, run 1 |
|---|---:|---:|---:|---|
| `--ndi-fps 30` | 30.00 fps (601 frames) | 30.00 | 30.00 | 34.0 / 35.1 / 69.5 ms |
| `--ndi-fps 60` | 58.99 | 59.00 | 58.99 | 17.0 / 18.2 / 20.0 ms |
| no cap (default) | 58.99 | 59.00 | 59.02 | 17.0 / 18.1 / 19.2 ms |

- The cap delivers 30.00 fps on a 59 fps show to within a frame in 20 s. A cap
  of 60 and no cap are the same (the show's own 59 fps).
- Worst gaps at a cap of 30 were 69.5, 47.7 and 46.7 ms; the 69.5 is one
  dropped slot in one run. Frames arrived 1280x720 and the receiver
  advertised the capped rate (30/1, 60/1).
- Not measured: a 75 or 144 Hz display (LIGHTNING's is 60 Hz; the synthetic
  clock test in `output::tests` covers those), a visible output window, a
  receiver on another machine, and NDI under load.

**Verdict: should Vulkan ever be the fallback before D3D11? No, not on this
evidence; keep D3D11 first, and offer Vulkan as an explicit choice (and at
most a third step after D3D11).**

For Vulkan:

- It works. It started first time on all three machines that have it (T480
  Intel, TORNADO NVIDIA with Electron's loader, LIGHTNING AMD with the one the
  release ships), 17/17 and 26/26 library scenes, and 90/90 of the owner's.
- Its pass list equals D3D11's on LIGHTNING (90/90, 26/26), and on the T480
  (17/17), and its frame times are close to D3D11's and native's on all three GPUs
  (the T480's `12-silicon-atlas` was 25% slower on Vulkan, 51.8 ms against 41.4).
- Its compile cost is far lower: 0.3 s for the library against D3D11's 6.8 s
  here, and the October T480 table has `12-silicon-atlas` at 28 ms against
  5,453 ms, the same shape. On a machine where D3D11 stalls a playlist
  transition for seconds (G-08), Vulkan would not.
- A 30-minute soak on it with 120 scene changes is flat.

Against:

- Fidelity. Two of the 26 library scenes (both feedback simulations) differ
  visibly from native and D3D11 here, one of them with the ink missing, while
  native and D3D11 agree with each other. A fallback is what a person gets when
  the good path is broken, and the first thing they see should be the show they
  built, not a different one. The drift is a single-GPU finding with a
  reproduction above, and it may well be a Strobe or an ANGLE bug that is
  fixable; until it is, Vulkan is the backend whose feedback scenes are least
  like the reference.
- Reach. D3D11 exists on every Windows machine Strobe targets, including the
  Intel HD 4000 floor and WARP; ANGLE-Vulkan needs a Vulkan driver, and a
  fallback should be the path with the fewest requirements. (Whether the HD
  4000's Windows driver exposes Vulkan was not checked.)
- Its extra moving part, the Vulkan loader DLL, failed to initialise on
  TORNADO with the NVIDIA System32 loader (D485).
- ES 3.1 against D3D11's ES 3.0 is a different feature level for scenes;
  every scene compiles in the ES 3.0 dialect either way, so this is minor.

Where the evidence is thin:

1. One AMD card for the corpus. TORNADO's 17-scene and the T480's 17-scene
   runs are older builds (Electron's ANGLE), one run each, and neither ran
   the owner's corpus or a soak on Vulkan.
2. The soak was one 30-minute run with the output hidden. Nothing here
   exercises a visible or fullscreen output, a second monitor, a GPU reset
   (R-07 was on native and D3D11) or a context loss on Vulkan.
3. Cold driver caches were not measured. Vulkan's compile numbers are for
   a driver whose pipeline cache had been used by the corpus runs before; the
   T480 saw a deferral to the first draw that this AMD driver did not show.
4. The picture drift was seen on two scenes at the library's last frame, not
   mapped across the owner's 90 (the corpus saves no frames). How many of
   those drift is unknown.
5. D3D11's "failure" modes (a broken WGL driver, which is the case the
   fallback is for) were not reproduced, so nothing here says whether Vulkan
   would be up when D3D11 is down.

### 2026-12-19: the library at 1080p on the RX 580, and the T480's newest figures and 30-minute soak

**RX 580 (LIGHTNING).** `strobe-bench --context window --gl native --size 1920x1080
--frames 5 --warmup 500`, a `--release` build of master `ff24c30e`, native GL 3.3
(`Radeon RX 580 Series 3.3.0 Core Profile Context 26.5.2.260413`), all 22 scenes,
mean ms a frame. Five timed frames a scene, one run: the order of scenes is
trustworthy, the third digit is not. The frames of this run are the still grid
(`docs/images/hero-scenes.jpg`) in `docs/FEATURES.md`; the README's moving hero is cut from `--sequence`
frames (`tools/hero-reel/`).

| Scene | 1920x1080 ms |
|---|---:|
| 04-voronoi-glass | 0.65 |
| 05-domain-warp | 0.53 |
| 14-electric-bloom | 1.29 |
| 12-silicon-atlas | 2.64 |
| 19-vr-orbital-nebula | 2.81 |
| 09-sdf-cathedral | 3.18 |
| 22-vr-aurora-fjord | 3.47 |
| 10-volume-clouds | 12.87 |

**T480 (UHD 620, Windows 11, native GL), supplied by its session.** The newest
figure for each scene, build and date as noted. 720p, mean ms a frame:
`09-sdf-cathedral` 18.75 (build dbfaa4b1, the sweep below),
`22-vr-aurora-fjord` 15.64 (same), `19-vr-orbital-nebula` 15.58 after #294's
half-resolution nebula (d482184f; 27.02 before; 1080p 34.39, 29.1 fps, from 59.94),
`10-volume-clouds` 70.18 at its defaults (14.2 fps) and 33.6 at its cheapest settings
(its "steps low" and "fast" settings; 1080p 74.5 ms), still under 30 fps on this GPU.

**The 30-minute soak (backlog L-10, run 1; T480, build dbfaa4b1, native GL, plain
run).** The 22-scene `g08` playlist, 30.25 minutes, log
`strobe-20261219-231317-7292.log`: 60.0 fps in every one-minute window after the
first; 36 missed refreshes in all, 33 of them in the first minute (the launch
prerender, see G-15); worst gap after the start 49.4 ms; working set 216 to 216 MiB,
private bytes 120 MiB flat, handles 682 to 672; zero runtime compiles. **Read it
for what it is:** that playlist ran one scene per 30-minute cue, so only two scenes
played in the whole run. It shows no leak and no hitch over half an hour, not 22
scenes' worth of transitions. The two runs below cycle all 22.

**The same soak with 22 scenes cycling, watched and unwatched (backlog L-10, T480,
UHD 620, build ff24c30e `release-fast`, 2026-12-19).** Host command `g08-60s.toml`:
22 scenes, 60 s cues, about 1.4 loops in 30 minutes, mains, High performance,
default windows. One run per arm, no repeat. The watcher (`--watch-perf` with
`--perf-csv`) ran **on the T480 itself**, a second process on the same 4-core CPU
and iGPU, not from another computer. Minutes 2 to 30, 103,764 frames watched and
103,942 unwatched:

| Arm | Late frames | Missed refreshes |
|---|---:|---:|
| Watched | 618 | 651 |
| Unwatched | 458 | 473 |

- Every light-scene minute was 0 late and 0 missed in both arms. All of the
  difference falls in minutes 9 to 13 and 19 to 23, the heavy scenes, where
  adaptive resolution was already at its lowest steps (scale 0.30 to 0.75). Worst
  gap in minute 10: 85.6 ms watched, 58.7 ms unwatched; minute 19: 47.3 against
  34.4. Minute 1: 290.2 against 256.3 (start-up).
- Memory, working set and private bytes: watched 214/116 to 224/128 MiB, unwatched
  213/116 to 224/127 MiB: up about 11 MiB over the half hour in both arms, with
  199 to 246 MiB in between depending on the scene and no steady climb.
- The CSV agreed with the host's `perf:` line for minute 10 (late 158, missed 185,
  worst 85.6 ms) and had 1784 rows with no gap, to 1799.3 s.
- Ctrl+C sent to the watcher's console, under `cmd /c` with redirected output,
  did not stop it; it ended on `--perf-seconds 1800`. That is fixed (D1055).

**What this does not show.** L-10's acceptance is "no more late frames with a
watcher than without". This does not meet it, and does not show it met: with a
watcher on the same machine the saturated minutes had about 35% more late frames
(+160) and 38% more missed (+178), one run each, so run-to-run noise is
unmeasured. A watcher on another computer, the case L-10 is about, is not run
(L-11 and a second pair of runs).

### 2026-12-20: the cost of an imported scene's 32-bit feedback buffer (I-10, D935), T480

See `hardware/T480.md`. UHD 620, native GL, `strobe-bench --context window --frames
600 --warmup 120`, median of 4 alternating runs, glFinish: one feedback buffer at
full against half precision costs +0.39 ms (+33%) at 720p and +0.77 ms (+37%) at
1080p (`buffer_feedback`); the four-buffer chain, with one fed-back buffer, +0.65
and +1.02 ms (23 to 29%). Memory is calculated: 1080p feedback 63.3 against 31.6 MiB.

### 2026-12-20: the library prepared behind a show, in steps and one texel (D1117 to D1122, G-15), T480

See `hardware/T480.md`. ThinkPad T480 (UHD 620), native GL, `release-fast`, 27-leviathan playing at 1440x810 with all 115 scenes prepared behind it, 64 s after the load; worst frame gap, cold cache then warm:

| Change | Worst gap, cold | Warm |
|---|---|---|
| one-texel targets (D1119, bad10cc8) | 229.9 ms | 59.4 ms |
| finals one texel, the prime timed (D1121, d9e94fe7) | 81.0 ms | 59.5 ms |
| files read on a worker (D1122, #353) | 63.3 ms | 44.8 ms |
| text built once, lookups spread, the helper's binary handed back (D1123, #354 at 3c90bef1) | 37.4 ms | 33.1 ms |

The finish in steps (D1117) and zero mip levels (D1118) took the 1080p five-pass scene's `player finish` from 46 to 57 ms to 0.0 ms behind the show; the first try at steps alone was worse (243 and 263 ms gaps, single allocates of 97 and 55 ms that wait for the show's queued GPU work), which is why D1119 builds nothing big behind a show. Showing a prepared scene by hand (12 to 23 ms for its real targets) is quicker than an unprepared load. Two cold gaps of about 50 ms remain, under investigation in #354 (open). The 81.0 and 63.3 ms rows differ by one cold disk read (`begin: read 51.0 ms`).

### 2026-12-20: scene programs linked in a helper process; the thread that came first, and what the T480 showed (D996, D1056 to D1059, G-15)

**Thread, tried and removed (D996).** A second context sharing objects with the
first, on a thread of the same process, linked scenes without the frame thread
touching the driver. RX 580 (native, parallel compile forced off, program cache
off, 110 scenes, a shared machine), with the library prepared behind scene 04:
109 scenes in 9.2 to 9.5 s, worst gap 92 to 111 ms; nothing playing, 16.8 s
falling to 9.4 s and the worst gap 313.9 to 96.3 ms; the thumbnail pass with the
output hidden, worst gap 82.8 to 31.4 ms and late frames 65 to 2. The RX 580
links in 6 to 26 ms, so those gaps say little about a slow driver. On the T480
(UHD 620, native) the same thread did not help: the driver holds a lock through
`glLinkProgram` (244 to 319 ms for four scenes), so any GL call on the frame
thread waits through a link on any thread of the process, and the hitch ended
1 to 2 ms after the worker's link. Five cold runs of 22 hand loads: hitches over
100 ms 23, 25, 23, 25, 20 with the thread against 37, 39, 38, 36, 37 without it,
worst gaps 365 to 479 ms against 375 to 493 ms, control-window redraws 266 to
435 ms against 7 to 76 ms.

**Another process does not stall the show (T480).** About 790 links of 355 to
558 ms in a second process beside a playing scene, three runs of 120 s: no gap
over 33 ms, 60.0 fps, worst 23.5 to 27.2 ms, the same as with nothing linking.
That is the design (D1056).

**Where a binary is made decides (T480, D1057).** A binary made by the presenting
context stalls about 200 ms at its first draw, on every later cache hit
(scenes 09, 12, 14 and three cache sources); one made by another context or
process loads in 5 to 19 ms with no first-draw stall: 22 loads, three runs, no
gap over 100 ms outside one scene's own adaptation, worst 38 to 42 ms. A warm-up
draw on the frame thread only moved the stall into the load (gaps over 100 ms
28, 25, 25 against 35, 36, 38). A warm-up draw in the helper with no uniforms
set hung the GPU on one third-party scene and reset the context about every 22 s,
so the helper never draws (D1059). Cause unknown; held on one GPU.

**The helper on the T480 (UHD 620, native GL, build b6f65d33, a fresh data folder
per run, D1056).** Cold, 22 hand loads (05 to 26) with 04 playing, three runs
each: hitches over 100 ms 8, 8 and 9 with the helper against 49, 52 and 51 with
`STROBE_NO_LINK_HELPER=1`; worst gap 248, 250 and 217 ms against 1256, 1369 and
1415 ms; the control window's worst redraw 73 to 123 ms against 70 to 124. The
hitches that remain are scenes' own frames (10-volume-clouds before adaptive
resolution settles, 23-liquid-chrome before #332). Cost: a load arrives later,
80 to 1000 ms after the frame-thread path (28-paper-theatre by hand: 654 and 720
ms against 485 and 480), though the show no longer waits for it. A second run on
the helper's cache is all hits, 4 to 22 ms, no first-draw stall. On a cache that
master filled (49 files) run 1 misses everything and rebuilds, as cold, and the
folder went to 98 files (the old entries are retired now, D1058); run 2 is all
hits at 5 to 43 ms. With `STROBE_BACKGROUND_LINKS=1`, 27 playing, 115 scenes
prepared in 45.2 and 47.8 s (the helper off: not finished by 152 s), 5 and 3
hitches, worst gap 403 and 397 ms (1780 and 1863 without), and in the second
minute no late frame, worst 22 to 24 ms. The 400 ms was the prerender's
priming draw, not a run-up: a scene with three 1920x1080 raymarch passes drew
them at full size behind the show (386.5 ms of GPU, measured with a `glFinish`
after the prime), and 100 to 165 ms for others with large literal passes. The
one-pixel prime (D1097) removed it: [hardware/T480.md](hardware/T480.md#the-library-prepared-behind-a-playing-scene-with-the-priming-fix-2026-12-20-c78c5ec8-d1095-to-d1097). ANGLE on D3D11
with parallel compile forced off, ten hand loads: 3 hitches, worst 372 ms, with
the helper (12-silicon-atlas took 5039 ms without a stall) against 5 hitches
and stalls of 3028 and 1310 ms. Working set of the helper: 65 MiB (33 private)
and 87% of a core while linking, 73/35 MiB and 0% idle. No helper is left after
a quit, a kill of the app, or a kill of the helper mid-link.

**The helper, function check on the RX 580 (this PC; a shared machine; not a
measurement of the gain, the T480 does that).** `STROBE_NO_PARALLEL_COMPILE=1`
makes the context report no parallel compile, as on the T480, so the helper path
runs here with the cache on and a fresh data folder:

| Run | Library ready | Hitches over 100 ms (worst) |
|---|---|---|
| helper, run 1 | 20.9 s | 1 (108 ms) |
| `STROBE_NO_LINK_HELPER=1`, run 1 | 22.4 s | 3 (200 ms) |
| helper, run 2 | 14.2 s | 0 |
| `STROBE_NO_LINK_HELPER=1`, run 2 | 29.2 s | 4 (325 ms) |

An earlier helper run saw 339, 183, 293 and 608 ms hitches while other sessions
were building; the runs above came later. No scene was playing (the gate holds
the library while one plays, D1059). Lifecycle, each checked by process list:
a quit through the control window, a kill of the app and a kill of the helper
all leave no helper behind (the killed helper is replaced once, its job built on
the frame thread, and the replacement ends with the app).

Parse the same: `begin:` and `assemble:` debug lines in `strobe_app::session`
time `Session::begin` per phase (scene read 0.4 to 2 ms, script start under
0.5 ms, hand-over up to 8.7 ms, the finish 1 ms; one 20 ms cold read). The 86 ms
once seen for a scripted scene did not reproduce, and the 100 to 135 ms hitches
that remain fall between prerender steps.

### 2026-12-19: the launch prerender on a driver that links on the frame thread (D994, G-15), RX 580 (LIGHTNING)

Machine: LIGHTNING (RX 580, native GL 3.3), `release-fast`, `--gl native`
with `STROBE_NO_PARALLEL_COMPILE=1` (this branch's switch; it makes the
context report no `KHR_parallel_shader_compile`, as on the T480) and
`STROBE_NO_PROGRAM_CACHE=1`. 60 s `perf:` window after launch, 110 scenes.
The T480's own run (Intel UHD 620, build dbfaa4b1) is the reference for the
problem: 111 of 112 scenes in 135.6 s, hitches every ~5 s of 102 to 778 ms,
worst gap per window 988.6, 878.1 and 778.2 ms.

| Run | Prerender | Worst gap | Control redraw worst | fps |
|---|---|---|---|---|
| Before: no scene playing, gate not in place (all of it runs) | 110 scenes in 70.4 s | 3311.3 ms | 941.5 ms | 35.5 |
| After, `--scene 04` playing | waits ("no scene is playing"), nothing compiled | 51.1 ms | 35.9 ms | 59.0 |
| After, no scene playing | 110 scenes in 23.0 s | 264.5 ms | 51.7 ms | 56.3 |

The first row ran the old rule (prerender whenever the step schedule allows)
on this branch's binary before the rule was tightened; the T480 is the
same shape at 778 to 988 ms. With a scene playing the output no longer stalls
for a prerender compile; with nothing playing the library still compiles on
the frame thread, so the control window sees the 264 ms. Not measured: the
T480 itself, and a worker-thread compile (D994 says why it was not built).

### 2026-12-18: the frame's floor, ANGLE against native and the readback row, RX 580 (LIGHTNING), G-16

Machine: LIGHTNING (Windows 10, Radeon RX 580, driver 31.0.21925.1001; native
`3.3.0 Core Profile Context 26.5.2.260413`, ANGLE 2.1.25847 on D3D11).
Binary: `release-fast`, commit `ccaa1689` plus the `--floor` mode and the
paced busy check (D933). `--context window`, 120 timed frames after 90
warm-up.

**The floor** (`strobe-bench --floor --size 1280x720`; ms per frame, the
faster of two runs of 300; a one-colour scene, nothing swapped):

| Part | Native | ANGLE-D3D11 |
|---|---:|---:|
| `glFinish` with nothing queued | 0.000 | 0.047 |
| Audio textures' upload (a scene that samples both) | 0.017 | 0.005 |
| Queueing the frame's calls (16x16) | 0.001 | 0.003 |
| Waiting for the GPU to drain, per frame (16x16 synced less queued) | 0.076 | 0.049 |
| The picture's own size (1280x720 synced less 16x16 synced) | 0.024 | 0.027 |
| The whole bench frame (upload, scene, `glFinish`) | 0.116 | 0.104 |

So on this card the floor is about a tenth of a millisecond, almost all of it
the wait for the GPU to drain at each frame's `glFinish`. The T480's 3 to 4 ms
floor is still to be split with the same mode on that laptop (the figures
above are this machine's, not the T480's).

**ANGLE against native** (mean ms a frame, `--filter` per scene):

| Scene | Native 720p | ANGLE 720p | ANGLE vs native | Native 1080p | ANGLE 1080p | ANGLE vs native |
|---|---:|---:|---:|---:|---:|---:|
| 04-voronoi-glass | 0.35 | 0.44 | +26% | 0.63 | 0.88 | +40% |
| 14-electric-bloom | 0.61 | 0.72 | +18% | 1.18 | 1.46 | +24% |
| 17-blacklight-carpet | 0.63 | 0.72 | +14% | 1.23 | 1.47 | +20% |
| 07-reaction-diffusion | 0.39 | 0.36 | -8% | 0.42 | 0.38 | -10% |
| 09-sdf-cathedral | 1.54 | 1.53 | level | 3.16 | 3.18 | level |

On this driver ANGLE is 14 to 40% slower than native on 04, 14 and 17 (the
2026-10-13 table below found 04 level; the driver and ANGLE are newer now),
level on 09 and a little faster on 07. The earlier statement that ANGLE is
level with native or faster is corrected accordingly; the other machines'
tables are unchanged and still say what they measured.

**`--readback`'s "Busy GPU" row** failed on native GL and passed on ANGLE.
It was the bench's loop, not a stall: with no `glFinish` and no swap, the
native driver queues a frame in 0.02 ms, so ninety frames were issued in
under two milliseconds and the loop ended before the GPU had finished the
first, so no picture had arrived. The check now paces its frames at 60 Hz as
the swap paces the app, and passes on both (native: age mean 2.0, max 2
frames, 0 reads dropped; ANGLE: mean 2.3, max 3, 29 reads dropped).

### 2026-12-17: a playlist's precompile in the background (D859, G-08), T480

Machine: the T480 (Windows 11 Pro 26300, Intel UHD Graphics 620, driver
30.0.101.1122; ANGLE 2.1.25847 on D3D11). Binary: `release-fast`, `before`
is 0419811 (D859's parent), `after` is master at a9de7ec. Same playlist and
command as LIGHTNING's run below, with four runs a backend: two with the
launch prerender on and two with `--no-prerender`. They agreed, since the
prerender waits while a playlist loads. The full table is in
[hardware/T480.md](hardware/T480.md).

| backend | precompile before | after | worst gap before | after |
|---|---:|---:|---:|---:|
| ANGLE-D3D11 | 8.9-9.8 s | 6.3-7.1 s | 2,569-2,670 ms | 93-101 ms (468 ms cold) |
| native (Intel) | 5.3-5.4 s | 5.3-5.5 s | 508-539 ms | 515-640 ms |

- ANGLE-D3D11 on Intel is where D859 shows most. Before, the 2.6 s gap
  was `12-silicon-atlas`'s compile on the frame. After, the minute ran at
  60.0 fps with 1 missed refresh, against 51.5 fps and 42.
- The 468 ms was the new build's first run, with its shaders not yet in
  the D3D cache.
- Native Intel offers no parallel compile, so it still compiles a scene a
  frame. Its worst gap is the slowest scene's compile, 0.5-0.64 s, before
  and after alike.

### 2026-12-11: a playlist's precompile in the background (D859, G-08), LIGHTNING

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

### 2026-12-24: the Editor with pins and line numbers (D1328, D1329), cloud container

The same count as below, for a fifth state: the Editor beside the side panel,
two ranges pinned. Before is master at a3daf12, which has no pins.

| State | Before | After | Ceiling |
|---|---:|---:|---:|
| Editor | 1128 | 1150 | 1170 |

The first version made 1225: the Pin selection button and each chip's two
Material widgets cost about 20 to 30 a frame. They are painted instead, one
string for each label. The gutter is one shared galley, laid out again only
when the line count, font or colour changes or egui drops its layouts, and
pins that did not move cost a text comparison. The other four states are
unchanged by this.

### 2026-12-10: control-window allocations per frame (D800), cloud container

Heap allocations a steady frame of the control window makes on the UI
thread, counted by `allocation-counter` around each headless shell pass
(`ui/shell_tests.rs`, `steady_frames_stay_under_their_allocation_ceilings`):
1366x768, a scene playing, macros pinned on the strip, frames 20 to 40 of
40. The debug test build, which is what the ceiling test checks. Steady
frames vary by 9 (egui's housekeeping); each ceiling is the worst frame
plus about 20, less than any one cache costs when it stops hitting.

The grouped control sections in responsive columns (D820, merged
afterwards) add 81 allocations wherever the inspector is drawn. They are
all egui containers: a boxed `Frame::show` per section card, an
`allocate_ui_with_layout` per cell, a `horizontal_top` per line. Strobe's
own code still makes about 6 a frame, and the layout's section cache
already allocates nothing while it is unchanged. The ceilings are set on
the new layout. Before is
master at 7254faa.

| State | Before | After | Ceiling |
|---|---:|---:|---:|
| Perform (play view and side panel) | 1335 | 862 (943 with D820; 964 with D931) | 990 |
| Library (grid and side panel) | 1709 | 1186 (1267 with D820; 1292 with D931; 1320 with D1270) | 1340 |
| Playlist (timeline and side panel) | 1605 | 1107 (1188 with D820; 1234 with D931; 1274 with D1300; 1293 with D1270) | 1315 |
| Settings (Output page) | 1334 | 990 (990 with D820; 1051 with D880; 1180 with D947 to D950) | 1220 |

D931 adds about 21 where the inspector is drawn (Perform, Library, Playlist): the Controls row, a count label from a cached string and one Sweep button whose menu (Reset all, Randomise all, Undo) is built only while open. What is left is egui's own: the row's child `Ui`, the label's layout job and the button's galley. Strobe's code allocates nothing in a steady frame (the count is an iterator, the words are rebuilt only when the count moves). A first version with three buttons added 57.

D1300 adds the Record moves button to Playlist. Without it and Generate beside it the state makes 1227, so a button there costs about 23 (its scope, label and galley, all egui's); Strobe's code allocates nothing for it.

D1270 adds 18 where the output controls are drawn (Perform 965 -> 983, Library 1302 -> 1320, Playlist 1244 -> 1262, measured with the group's drawing left out and in): the Palette group, a card with a title, the picker's row and one value bar. All of it is egui's own; the list of palettes is drawn only while open. The Library and Playlist ceilings keep the same room above it as before.

D947 to D950 add about 130 to the Output page: the Changes group (a dropdown and two value bars) and the Sharing and Rendering sliders drawn as value bars, which format their numbers each frame as the Controls pane's bars do. The spread across steady frames is unchanged.

D880's 61 more on Settings come from one more row (the clean feed's name, with its field) and the outlined dropdowns (not measured apart); the spread across steady frames is unchanged (9).

The test runs itself again in a child process of its own (D865): egui's
debug-build `Id` source map is shared by every `Context` in a process, and
other tests' passes made one steady frame 230 to 1,200 allocations bigger in
about half of the full-suite runs. A new test that counts allocations needs the
same isolation. When a count looks wrong, print every frame's count (the 40
numbers, not just min and max): one frame far over its neighbours is shared
state, a whole run over the ceiling is a regression.

The attribution comes from valgrind's DHAT on the same test binary, with
`FRAMES` in that test raised to 200-400 locally so that start-up is noise
(`STROBE_STEADY_FRAMES_ISOLATED=1` makes it measure in place):

```bash
STROBE_STEADY_FRAMES_ISOLATED=1 valgrind --tool=dhat --dhat-out-file=dhat.json \
  target/debug/deps/strobe_app-<hash> --exact \
  ui::shell_tests::steady_frames_stay_under_their_allocation_ceilings --test-threads=1
```

In Perform, about 70 of the 1335 were Strobe's own `format!`, `collect`
and `replace`; most of the rest were egui work that Strobe asked for
needlessly. Now Strobe's own are a handful. The rest is egui's per-widget
cost: an owned string per label, a layout job per text, a child `Ui` per
scope, an `Area` per resize handle, egui-material3's tabs and buttons.

### 2026-12-01: the meta stage after D578, RX 580 (LIGHTNING)

`strobe-bench --context window --gl native|angle --size 1920x1080 --post`,
the post stage on a still gradient, 1000 frames a row with one `glFinish`,
the faster of two runs. Before is master at a370be3 with the same bench
mode; after is D578's stage (HSV, Synesthesia's order).

| Row | Native before | Native after | ANGLE-D3D11 before | ANGLE-D3D11 after |
|---|---:|---:|---:|---:|
| Neutral (skipped) | 0 | 0 | 0 | 0 |
| Invert alone | 0.061 ms | 0.060-0.071 ms | 0.072 ms | 0.117 ms |
| Every pixel control | 0.059 ms | 0.103 ms | 0.064 ms | 0.119 ms |

Still a small fraction of a frame on this GPU. ANGLE pays for the HSV code
even when its branch is skipped, probably compiled flat by D3D. The number
that matters is an old Intel GPU's, not yet measured (C-01).

### 2026-11-26: sharing the picture (Spout and NDI), RX 580 (LIGHTNING)

`cargo run --release -p strobe-bench -- --share --size WxH --context window
--gl native` (D573). Each row prepares a still picture the way the app does
for one kind of sender, 120 times. **CPU** is the call itself, which is what
the frame thread pays. **Wall** adds a `glFinish`, so the GPU's share is
counted too. The last row is the first cut's NDI path (D570), for
comparison. The numbers are from the second of two runs; the first agreed
within noise. An earlier run while another session was compiling gave noisy
rows several times larger.

| Path | 1280x720 CPU / max / wall (ms) | 1920x1080 CPU / max / wall (ms) |
|---|---|---|
| Spout at the picture's size (its own texture) | 0.000 / 0.001 / 0.000 | 0.000 / 0.001 / 0.000 |
| Spout at a fixed size (one scaled draw) | 0.005 / 0.014 / 0.252 | 0.005 / 0.013 / 0.276 |
| Blackout (one clear) | 0.002 / 0.011 / 0.132 | 0.002 / 0.003 / 0.097 |
| NDI: UYVY pack on the GPU + asynchronous readback | 0.167 / 0.512 / 0.400 | 0.543 / 1.170 / 0.765 |
| First cut: synchronous RGBA readback + flip | 2.540 / 8.318 / 2.540 | 5.832 / 45.089 / 5.832 |

- At 1080p the new NDI path costs the frame about a tenth of the old one on
  average. Its worst case is 1.2 ms against 45 ms: the synchronous read
  waited for the whole GPU queue.
- Paced at 60 Hz with no `glFinish`, as the show runs, the first NDI picture
  arrives on frame 3, and every frame after it delivers one. No read was
  dropped; each picture is two frames old.
- Still wanted: the same on the T480 (backlog M-06's acceptance), where the
  bus and the GPU are much slower.

### 2026-10-16: the presented rate against the GPU mean, venue mini PC (Vega 3), Task M16

In the app, not the bench: `13-chromatic-rise` held fullscreen at 1920x1080,
vsync at 60 Hz, numbers from the per-minute `perf:` lines (full table in
[hardware/MINIPC.md](hardware/MINIPC.md), M16).

| Setup | fps | GPU ms | Late frames |
|---|---|---|---|
| Adaptive on | 42.6-44.6 | 12.41-13.62 | 7.0-10.2% |
| `--no-adaptive --render-scale 1` | 42.2 | 13.6 | about 9% |

- **What it changed:** a mean GPU time under budget is not a smooth show.
  At 0.82 of the frame, about one frame in eleven still missed vertical
  blank, and the adaptive controller, which watched only the mean, never
  lowered the scale. Scenes 04, 05, 08, 14 and 16 (12.6-13.8 ms) did the
  same at about 47 fps. D314 adds the missed-refresh rule: the controller
  now steps the scale down when about 4% or more of the presented frames miss
  for four seconds with the GPU at 60% of the cadence or more, and the perf
  line carries the scale. Before and after on the projector is Task M18.
- **For reading GPU times in this file:** on a vsynced display, a scene needs
  real headroom under 16.7 ms, not just a mean under it, to present every
  frame. On this machine 12.4-13.8 ms was not enough.

### 2026-10-15: venue-GPU pass on 04, 05, 08, 13, 14 and 16 (D310), Mesa llvmpipe

Target: the venue mini PC's Vega 3 at 1920x1080. The owner's figures for
it were 04 17.1 ms, 05 21.2, 08 14.2, 13 13.7, 14 16.8 and 16 12.6 (60 fps
needs under 16.7). Aim: about 10 ms or less without a visible change.

**Method.** The container as above: Mesa llvmpipe 25.2.8, headless EGL,
desktop GLSL 3.30. Other jobs loaded the four shared cores (load average 6
to 12), so the runs used **one llvmpipe thread** (`LP_NUM_THREADS=1`).
Each run was 1280x720, 60 timed frames after 90 warm-up. Master's scenes and
the branch's alternated, twice each; the table gives the lower mean.
Absolute times are CPU rasterisation; read the ratio.

| Scene | Master ms | D310 ms | D310 / master | Vega 3 ms if the ratio carried over (owner's figure) | Image change at 720p (mean abs diff of 255; pixels off by >16) |
|---|---:|---:|---:|---:|---|
| 04-voronoi-glass | 144.5 | 78.2 | 0.54 | 9.2 (17.1) | 0.000%; 13 pixels off by 1 level |
| 05-domain-warp | 98.7 | 41.0 | 0.42 | 8.9 (21.2) | 0.34%; 0.08% |
| 08-bloom-orbs | 115.3 | 41.6 | 0.36 | 5.1 (14.2) | 0.03%; 0% |
| 13-chromatic-rise | 137.2 | 95.8 | 0.70 | 9.6 (13.7) | 0.27%; 0.30% |
| 14-electric-bloom | 153.2 | 126.1 | 0.82 | 13.8 (16.8) | 0.000%; max 1 level |
| 16-acid-mirror | 108.0 | 109.6 | 1.01 (noise) | 12.6 (12.6) | 0.000%; max 1 level |

**The fourth column is a projection, not a measurement.** It applies an
llvmpipe ratio to the owner's Vega 3 figures. llvmpipe is a CPU, bound by
texture sampling and transcendentals; a GCN GPU's balance of ALU against
texture is different, so the real ratios will differ. Re-measure on the
mini PC (`hardware/MINIPC.md`, "Re-measuring the D310 scene pass") before
ticking anything in STATUS_AUDIT.

**Measured on the Vega 3 (2026-10-16, MINIPC.md Task M17),** 1920x1080,
native WGL, `--show-window --window-size 1920x1080`, before (4589908) and
after (bdc1b70) alternating. Image difference on a 4-pixel grid, per channel
of 255.

| Scene | Before ms (p95) | After ms (p95) | After / before | Image change |
|---|---|---|---|---|
| 04-voronoi-glass | 21.00 (28.75) | 10.68 (12.57) | 0.51 | identical |
| 05-domain-warp | 25.62 (33.10) | 9.96 (11.88) | 0.39 | mean 0.37, max 16 |
| 08-bloom-orbs | 17.50 (25.78) | 7.71 (13.22) | 0.44 | mean 0.04, max 5 |
| 13-chromatic-rise | 16.04 (18.23) | 8.51 (12.50) | 0.53 | mean 0.66; isolated pixels flip between posterise bands |
| 14-electric-bloom | 22.17 (30.28) | 18.74 (26.88) | 0.85 | mean 0.01, max 4 |
| 16-acid-mirror | 15.51 (24.11) | 14.92 (17.83) | 0.96 | identical |

The GPU ratios came out better than llvmpipe's for 05, 08 and 13 and about
the same for the rest. Compile times fell too (14 729 → 63 ms, 13 428 →
121 ms).

**Per scene:**
- **04** is exact. A cell is skipped before it is hashed when its box is
  already farther than the best point (nearest search), or when it cannot
  bring the border distance below `edge + 0.02`, the largest value that
  changes the lead (border search). 34 hashed cells per pixel become about
  10.
- **05:** the two inner warp fields (4 of the 5 fbm calls) run in a
  `$WIDTH/3` pass, stored as `q - 0.5` and `r - 0.5` in RGBA16F. In the first pass, divisors 2,
  3 and 4 measured 0.57, 0.45 and 0.41 of master's time, with 0.17%, 0.34%
  and 0.47% mean error, so 3. At 3x zoom the finest dark creases are a
  little softer; at 1x they read the same.
- **08:** the light pass runs at `$WIDTH/2`, and `d*d` is a dot product. A
  32x2 texture of per-light data was tried and dropped: it was exact, but
  slower on llvmpipe, and it costs RGBA32F fetches per light per pixel on a
  small GPU.
- **13:** the broad noise (flow, tint islands, height islands) moved into a
  `$WIDTH/4` pass: 11 noise lookups per pixel become 2. Bubbles do their work
  only in cells born this frame, which is exact (a mix by weight 0 returns
  `h` unchanged). The output pass reads the field with `texelFetch`, which is
  exact because the field is always the final pass's size (`$WIDTH` scales by
  1); the edge taps wrap as the repeat sampler did.
- **14:** the first version drew the back and front layers into half-size
  buffers. That blurred the beaded centres and their rings on every back and
  front flower; at 720p the large front flower's centre turned to mush. All
  three layers are back at full size. What remains is exact: the layers are
  drawn front to back and a layer is skipped where those in front are opaque
  (to within 0.05%). Candidate and pollen cells are rejected before hashing.
  Without the back layer at all the scene measured 86 ms, so a half-size back
  layer would bring it to about 0.65 of master, if the owner accepts softer
  far-layer centres.
- **16:** the first version moved the ink-mask, accent and dye-line noise
  into a quarter-size pass. That measured 0.94 here and moved the feedback
  picture (1.5% mean error, 7.9% of pixels off by more than 16), so it was
  reverted. What remains is exact and in the final pass only: the palette is
  a sum of steps instead of a chain of mixes, the three `pow` calls are
  squarings, and a streak's colour is only looked up where it has a line. On
  llvmpipe the gain is within the noise.

**Checks:**
- `--api gles` renders the same pixels as desktop for all six (max 0).
- At 160x90: 04, 14 and 16 are identical to master and 08 is close (0.34%).
  05's warp fields are then 53x30, and the picture is visibly blockier (2.9%
  mean error). 13 is equivalent in kind but differs pixel for pixel (4.5%),
  as its feedback loop amplifies a 40x22 flow field's error. Render scales
  that shows use (1080p at 0.5 and up) keep the reduced passes at 320x180 or
  more.
- 1800 warm-up frames (30 s of scene time) at 720p: 13 is 0.30% from master
  and neither blows out nor dies to black. 16 matches master to 1 level.

### 2026-10-15: scenes 13-16 after the pre-merge review, Mesa llvmpipe

The review's changes (D276-D279 "Revised" notes) measured against the
scenes as cherry-picked, on the same container: Mesa llvmpipe 25.2.8,
headless EGL, desktop GLSL 3.30, half-float buffers, scene time 2 s plus 60
warm-up frames, 40 timed frames at 720p (30 at 1080p), synthetic 120 BPM
audio, 4 shared cores (load average 3.5 to 4.5). Ratios are to
`05-domain-warp` in the same run; absolute times are CPU rasterisation.

| Scene | Before, 720p ms (ratio) | After, 720p ms, two runs (ratio) | After, 1080p ms (ratio) |
|---|---:|---:|---:|
| 05-domain-warp | 25.12 (1.00) | 24.70 / 24.66 (1.00) | 55.46 (1.00) |
| 13-chromatic-rise | 34.64 (1.38) | 34.49 / 33.24 (1.37) | 72.76 (1.31) |
| 14-electric-bloom | 43.79 (1.74) | 36.54 / 36.76 (1.48) | 80.74 (1.46) |
| 15-neon-ribbon-flow | 31.91 (1.27) | 31.97 / 31.83 (1.29) | 69.99 (1.26) |
| 16-acid-mirror | 25.20 (1.00) | 27.44 / 26.89 (1.10) | 60.85 (1.10) |

- **13** holds its cost while adding a clock pass, shear lanes and a
  palette lookup: the curl potential dropped from two noise octaves to one
  (37.3 -> 32.0 ms in an A/B pair, 15%), and the cross-flow fix reuses the
  seed-check read, so the field pass still takes six taps.
- **14**: skipping the petal rings past the longest petal saved 9% (40.2
  -> 36.7 ms in an A/B pair). What remains is the 3 layers x 4 cells of
  hashes and glow every pixel pays (27 ms with petals and pollen both off)
  and the pollen (5.5 ms).
- **16** pays about 10% for the hairline streaks (one more `fwidth` and the
  streak line), less one tap the final pass no longer repeats.
- Projected on the venue's Vega 3, where 05 ran about 23 ms at 1920x1200 on
  ANGLE: 13 about 30 ms, 14 about 34, 15 about 29, 16 about 25, so each
  settles near the same 0.7 render scale 05 does. **Not measured on real
  hardware**; llvmpipe under-weights the bandwidth of 13's and 16's
  full-resolution float feedback, which matters more on a shared-memory
  iGPU.
- `cargo xtask corpus -- --library scenes --filter 1`: 8 of 8 ok in desktop
  and GLES 3.0; 640x360 frames of 13-16 at 5 s are identical in the two
  dialects (RMSE 0). 13 and 16 rendered at 60, 180 and 300 s show no
  blow-out, fade or NaN; all four still move and fill the frame with
  reactivity 0.

### 2026-10-14: Chromatic Rise rebuilt as a feedback loop (D276), Mesa llvmpipe

Cloud container, no GPU, headless EGL, 4 cores shared with other jobs
(load average 5 to 7, so absolute numbers wobble by up to 30%). Interleaved
runs of `strobe-bench --filter 05` / `--filter 13`, 1280x720, 40 timed
frames after 90 warm-up, per-pass programs, half-float buffers. The rebuild
is two passes: a full-resolution double-buffered `field` pass (about 14 noise
reads, 5 taps) and a post pass (5 taps, no noise but the grit hash). Budget:
no more than 2x 05-domain-warp.

| Scene | Run 1 ms | Run 2 ms | Run 3 ms | Mean ms | Ratio to 05 |
|---|---:|---:|---:|---:|---:|
| 05-domain-warp | 20.83 | 21.98 | 21.85 | 21.55 | 1.00 |
| 13-chromatic-rise (rebuilt) | 29.16 | 29.74 | 28.56 | 29.15 | 1.35 |

- `--api gles` (GLSL ES 3.0, one run each): 05 39.7 ms, 13 53.3 ms (1.34x).
- 1920x1080 interleaved runs were too disturbed by the load to quote
  (13 ran from 0.8x to 1.4x of 05 across three pairs); the 1.35x figure is
  the one to trust. The cost scales with pixels, so expect about 2.25x the
  720p time at 1080p for both scenes.
- The first draft (stateless, one pass) cost 0.44 ms on the RX 580. The
  rebuild adds a full-resolution float read-modify-write of a 16-bit RGBA
  buffer per frame, which is cheap on that card and the first thing to
  halve (`$WIDTH/2`) if the HD 4000 or Vega 3 cannot hold 60 fps.
  **Not measured on real hardware yet.**
- `cargo xtask corpus -- --library scenes --filter 13`: desktop ok,
  GLES 3.0 ok. Renders at 2 s, 10 s and 30 s showed no blow-out or fade to
  black; a run with every audio uniform forced to 0 still flows.

### 2026-10-13: AMD Radeon RX 580 (AMD desktop), commit 8cdd18a

Driver 31.0.21925.1001, Windows 10 19045. Native GL reports `3.3.0 Core
Profile Context 26.5.2.260413`; ANGLE is Electron 38.2.0's, on D3D11.
`--context window`, as above. Details are in
[hardware/AMD.md](hardware/AMD.md). Mean / p95 ms:

| Scene | Native 720p | ANGLE 720p | Native 1080p | ANGLE 1080p |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 0.13 / 0.14 | 0.09 / 0.10 | 0.16 / 0.19 | 0.13 / 0.15 |
| 02-plasma-pulse | 0.14 / 0.14 | 0.12 / 0.14 | 0.19 / 0.20 | 0.16 / 0.19 |
| 03-kaleido-tunnel | 0.16 / 0.17 | 0.12 / 0.12 | 0.25 / 0.25 | 0.16 / 0.17 |
| 04-voronoi-glass | 0.65 / 0.67 | 0.64 / 0.76 | 1.48 / 2.59 | 1.36 / 1.49 |
| 05-domain-warp | 0.71 / 0.76 | 0.69 / 0.70 | 1.63 / 2.73 | 1.49 / 1.66 |
| 06-feedback-trails | 0.14 / 0.17 | 0.14 / 0.15 | 0.17 / 0.18 | 0.16 / 0.17 |
| 07-reaction-diffusion | 0.34 / 0.34 | 0.32 / 0.33 | 0.37 / 0.38 | 0.36 / 0.40 |
| 08-bloom-orbs | 0.54 / 0.55 | 0.51 / 0.52 | 1.40 / 2.52 | 1.19 / 1.48 |
| 09-sdf-cathedral | 1.62 / 2.73 | 1.53 / 1.72 | 3.39 / 4.40 | 3.20 / 3.40 |
| 10-volume-clouds | 12.69 / 13.35 | 11.43 / 11.65 | 26.96 / 27.30 | 25.28 / 25.62 |
| 11-script-orbits | 0.17 / 0.18 | 0.13 / 0.14 | 0.25 / 0.27 | 0.22 / 0.26 |
| 12-silicon-atlas | 2.71 / 3.74 | 2.49 / 2.64 | 5.49 / 5.68 | 5.56 / 5.87 |

- **Relative cost:** an RX 580 takes about twice a 1080 Ti's time per frame.
- **The one heavy scene:** `10-volume-clouds` is the only scene under
  60 fps at 1080p (37 fps), and adaptive resolution would carry it.
- **ANGLE against native:** ANGLE was level with native or faster per
  frame, as on NVIDIA, on this driver in October; on the December driver it
  is 14 to 40% slower on 04, 14 and 17 (2026-12-18, above).
  - Native's p95 rises to 2.5-2.7 ms on 04, 05 and 08 at 1080p, where
    ANGLE stays flat.
  - ANGLE compiles 12-silicon-atlas in 1588 ms against 8.8 ms native.
- `11-script-orbits` runs without its `script.js` here (C-05).

### 2026-10-11: NVIDIA GTX 1080 Ti (TORNADO), commit 202e635

Driver 582.78, Windows 10 19045. `--context window` (hidden window), 60
timed frames after 90 warm-up, as above. Details are in
[hardware/TORNADO.md](hardware/TORNADO.md).

1920x1080:

| Scene | Native compile ms | Native mean ms | Native p95 ms | ANGLE compile ms | ANGLE mean ms | ANGLE p95 ms |
|---|---:|---:|---:|---:|---:|---:|
| 01-aurora-gradient | 52.0 | 0.08 | 0.09 | 28.8 | 0.07 | 0.09 |
| 02-plasma-pulse | 19.3 | 0.09 | 0.10 | 17.3 | 0.08 | 0.09 |
| 03-kaleido-tunnel | 23.3 | 0.12 | 0.13 | 22.0 | 0.09 | 0.10 |
| 04-voronoi-glass | 38.0 | 0.70 | 0.78 | 44.7 | 0.53 | 0.54 |
| 05-domain-warp | 44.2 | 0.95 | 0.99 | 106.0 | 0.77 | 1.16 |
| 06-feedback-trails | 20.7 | 0.11 | 0.17 | 24.9 | 0.11 | 0.28 |
| 07-reaction-diffusion | 114.8 | 0.25 | 0.30 | 96.1 | 0.17 | 0.19 |
| 08-bloom-orbs | 102.2 | 0.50 | 0.54 | 50.7 | 0.36 | 0.38 |
| 09-sdf-cathedral | 57.2 | 1.44 | 1.50 | 103.5 | 1.20 | 1.64 |
| 10-volume-clouds | 49.6 | 13.33 | 13.46 | 294.4 | 11.97 | 13.52 |
| 11-script-orbits | 25.9 | 0.13 | 0.13 | 33.3 | 0.16 | 0.13 |

At 3840x2160 on native GL the costs scale with the pixel count;
`10-volume-clouds` goes from 13.33 ms to 52.91 ms (18.9 fps), the only
scene a 1080 Ti cannot run at 60 fps in 4K. On this card ANGLE matches or
beats native per frame but compiles up to six times slower, so it costs
load time, not frames. These 07 numbers predate D191 (`FIXED_SIZE`), so
its simulation then ran at a quarter of the output's pixels at each size.

### 2026-10-09: first real GPU, ThinkPad T480 (Intel UHD 620), commit d1286ab

Intel UHD 620, driver 30.0.101.1122, Windows 11 26300, on AC power.
`--context window` (hidden window), 60 timed frames after 90 warm-up
frames. Times are mean ms per frame. Native means WGL with GLSL 330;
ANGLE means GLES 3.0 on D3D11 (ANGLE 2.1.25847, from Electron 38.2.0).
32F and 16F are the float-pass formats; "shared" is one program per
scene instead of one per pass.

| Scene | Native 720p 32F | Native 720p 16F | Native 720p shared | ANGLE 720p 32F | Native 1440p 32F |
|---|---:|---:|---:|---:|---:|
| 01-aurora-gradient | 0.80 | 0.74 | 0.69 | 0.71 | 1.64 |
| 02-plasma-pulse | 0.80 | 0.67 | 0.63 | 0.69 | 2.18 |
| 03-kaleido-tunnel | 1.03 | 0.84 | 0.95 | 0.86 | 3.17 |
| 04-voronoi-glass | 7.65 | 8.33 | 8.61 | 8.66 | 32.12 |
| 05-domain-warp | 11.77 | 10.67 | 10.79 | 10.40 | 42.67 |
| 06-feedback-trails | 1.20 | 1.16 | 1.13 | 0.83 | 3.24 |
| 07-reaction-diffusion | 4.47 | **1.59** | 3.98 | 3.79 | 15.49 |
| 08-bloom-orbs | 4.14 | 3.82 | 3.88 | 4.42 | 16.51 |
| 09-sdf-cathedral | 20.44 | 20.01 | 20.01 | 20.14 | 82.27 |
| 10-volume-clouds | 193.26 | 191.43 | 188.31 | 186.00 | 743.40 |

All 10 scenes compile and render identically on native and ANGLE, judged
from the contact sheets.

**What this run decided:**

- **RGBA16F is now the default for float passes (D13).** Reaction
  diffusion, the bandwidth-bound scene, is **2.8× faster** (4.47 → 1.59
  ms), and nothing is meaningfully slower. This is exactly the
  integrated-GPU bandwidth wall that llvmpipe couldn't show. Use
  `--full` for RGBA32F.
- **Per-pass specialisation is neutral on Intel (D14).** Frame time is
  within run-to-run noise either way. Unlike llvmpipe, Intel's compiler
  handles uniform branches well. Specialisation stays the default
  because it is a 35% win elsewhere and never a loss, but it costs
  compile time on multi-pass scenes (07: 154 ms specialised vs 57 ms
  shared). Precompiling playlists hides that cost.
- **ANGLE performs on par with native** (within 5–10%, sometimes faster).
  It is a full-quality fallback, not a degraded mode.
- **At the panel's native 1440p**, only the tier-1 scenes hold 60 fps
  with headroom. 07 and 08 sit at about 60, 04, 05 and 09 fall well
  short, and 10 runs at 1.3 fps. Cost scales almost exactly with pixel
  count, so render scale and adaptive resolution are the lever on this
  machine. Volume Clouds, the tier-5 stress scene, needs about scale 0.35
  to reach 30 fps at 720p.


### 2026-10-08: baseline, Mesa llvmpipe (no GPU), cloud container, commit 0455ffc

llvmpipe (LLVM 20.1.2, 256-bit), 4 vCPU, desktop GL 4.5 core context,
GLSL 330. 1280×720, 30 timed frames after 90 warm-up frames. Times are
mean ms per frame.

| Scene | Per-pass programs, RGBA32F | Per-pass, RGBA16F | Shared program, RGBA32F |
|---|---:|---:|---:|
| 01-aurora-gradient | 2.59 | 2.63 | 2.72 |
| 02-plasma-pulse | 3.95 | 3.52 | 3.55 |
| 03-kaleido-tunnel | 2.40 | 2.36 | 2.25 |
| 04-voronoi-glass | 34.13 | 33.50 | 32.48 |
| 05-domain-warp | 23.02 | 23.51 | 22.36 |
| 06-feedback-trails | 3.83 | 3.73 | 3.50 |
| 07-reaction-diffusion | 14.52 | 17.06 | 13.84 |
| 08-bloom-orbs | **27.18** | 26.55 | **41.95** |
| 09-sdf-cathedral | 58.11 | 58.07 | 57.82 |
| 10-volume-clouds | 319.41 | 318.87 | 337.04 |

GLES 3.0 dialect (the ANGLE path), 640×360: all 10 scenes compile and
render.

**What this run says:**

- **Per-pass specialisation (D7) pays off where it should.** Bloom Orbs
  pairs a 32-light loop pass with cheap blur passes, and runs **35%
  faster** with one program per pass. Single-pass scenes are within
  noise of each other, as expected, because there's nothing to
  specialise.
- **RGBA16F shows no gain on llvmpipe, and Reaction Diffusion is 17%
  slower.** That's expected on a CPU rasteriser: half floats get
  converted in software, and there's no memory-bandwidth wall to relieve.
  **This says nothing about integrated GPUs, where bandwidth is the
  wall. Measure on real hardware before choosing the default.**
- Compile and link time is 5–30 ms per scene (up to about 90 ms for the
  5-pass scene on GLES). Precompiling a 100-scene playlist takes a few
  seconds.
- llvmpipe's absolute numbers are CPU rasterisation, so use them only to
  rank scenes and to measure the delta of a change.

### 2026-10-13: Chromatic Rise, Windows RX 580

Native GL 3.3 (driver 26.5.2.260413), hidden window, 1280x720,
per-pass programs, half-float buffers, 60 timed frames after 90 warm-up.
Before: `cargo xtask bench -- --size 1280x720`, twelve scenes.
After: same settings with `--out target/bench/chromatic-rise-final`,
thirteen scenes. Existing renderer code and scenes were unchanged.

| Scene | Before mean ms | After mean ms | Delta ms |
|---|---:|---:|---:|
| 01-aurora-gradient | 0.13 | 0.14 | +0.01 |
| 02-plasma-pulse | 0.16 | 0.16 | 0.00 |
| 03-kaleido-tunnel | 0.21 | 0.17 | -0.04 |
| 04-voronoi-glass | 0.68 | 0.72 | +0.04 |
| 05-domain-warp | 0.74 | 0.73 | -0.01 |
| 06-feedback-trails | 0.18 | 0.16 | -0.02 |
| 07-reaction-diffusion | 0.37 | 0.36 | -0.01 |
| 08-bloom-orbs | 0.64 | 0.57 | -0.07 |
| 09-sdf-cathedral | 1.57 | 1.54 | -0.03 |
| 10-volume-clouds | 12.28 | 12.15 | -0.13 |
| 11-script-orbits (no script execution) | 0.18 | 0.16 | -0.02 |
| 12-silicon-atlas | 2.59 | 2.52 | -0.07 |
| 13-chromatic-rise | absent | 0.44 | new scene |

Existing-scene differences are run variation, not an engine speedup.
Chromatic Rise's first draft cost 0.65 ms; reducing nested noise octaves
and tuning its defaults reduced it to 0.44 ms (-0.21 ms, approximately
32%), with a more readable visual. Final p95: 0.47 ms native.
The final shader also compiles and renders on ANGLE GLES 3.0 / D3D11
(ANGLE 2.1.25847), mean 0.35 ms, p95 0.36 ms, same frame settings.
These synchronized benchmark frame times are not app presentation FPS
or evidence for HD 4000 performance.

Local reports/frames: `target/bench/before-chromatic-rise.md`,
`target/bench/chromatic-rise-final/`,
`target/bench/chromatic-rise-angle-final/`. The scene thumbnail preserves
the inspected native rendered frame.

## 2026-10-14: Desktop remote integration on the updated PR base, Windows RX 580

Before and after `cargo xtask bench -- --size 1280x720` on upstream
`3b3844c`, native GL 3.3 26.5.2.260413, hidden window, half-float
buffers, per-pass programs, 90 warmup / 60 timed frames. Reports:
`target/bench/desktop-remote-pr-base/results.md` and
`target/bench/desktop-remote-pr-after/results.md`.

| Scene | Before mean ms | After mean ms | Delta ms |
|---|---:|---:|---:|
| 01-aurora-gradient | 0.14 | 0.13 | -0.01 |
| 02-plasma-pulse | 0.16 | 0.16 | 0.00 |
| 03-kaleido-tunnel | 0.17 | 0.17 | 0.00 |
| 04-voronoi-glass | 0.67 | 0.66 | -0.01 |
| 05-domain-warp | 0.72 | 0.73 | +0.01 |
| 06-feedback-trails | 0.16 | 0.17 | +0.01 |
| 07-reaction-diffusion | 0.36 | 0.39 | +0.03 |
| 08-bloom-orbs | 0.55 | 0.55 | 0.00 |
| 09-sdf-cathedral | 1.56 | 1.53 | -0.03 |
| 10-volume-clouds | 12.28 | 12.23 | -0.05 |
| 11-script-orbits * | 0.16 | 0.16 | 0.00 |
| 12-silicon-atlas | 2.58 | 2.54 | -0.04 |
| 13-chromatic-rise | 0.43 | 0.42 | -0.01 |

Scripts are not run by this bench. Only the thirteen committed base scenes
were included; unrelated local scene work is excluded from this comparison.
No renderer or base shader changed in this feature. Changes range from
-0.05 ms to +0.03 ms and are run variation, not evidence of an optimization.
The bench does not link the app UI stream and cannot measure enabled
desktop-streaming overhead.

Desktop capture is capped at five frames per second and skipped without an
active viewer. Compression, socket transfer and decoding run on workers;
active capture reads the control window into a pixel-pack buffer behind a
fence and collects it on a later frame, so it never waits for the GPU
(review hardening, D275). Native RX 580
GL connection/viewer fixtures are committed in `docs/images/perform/`.
Loopback tests exercise host input/edit/save paths. Two physical desktops,
Wi-Fi loss/sleep, ANGLE capture and older-GPU CPU/frame-time/memory soak
remain unverified (STATUS_AUDIT.md).
### 2026-10-15: Electric Bloom, Neon Ribbon Flow, Acid Mirror, llvmpipe

Rebuilt from Codex drafts (D277-D279). Mesa llvmpipe 25.2.8 (CPU), headless
EGL, native GL 3.3, half-float buffers, 1920x1080, 30 timed frames after 60
warm-up at scene time 5 s, synthetic 120 BPM audio, two runs each. The
target was no more than about 2x `05-domain-warp` at 1080p. Absolute times are
CPU rasterisation; the ratio is the evidence. None of this is real-GPU
(Vega 3, HD 4000) data.

| Scene | Mean ms (run 1 / run 2) | Ratio to 05-domain-warp | Passes |
|---|---:|---:|---|
| 05-domain-warp | 54.3 / 54.0 | 1.00 | 1 |
| 14-electric-bloom | 97.6 / 97.5 | 1.80 | clock + final |
| 15-neon-ribbon-flow | 68.4 / 69.8 | 1.28 | clock + final |
| 16-acid-mirror | 57.5 / 58.3 | 1.07 | feedback + clock + final |

Both dialects render identical pixels (a GLSL ES 3.0 render at 640x360 and
the desktop one compared with RMSE 0 for 14 and 15; `strobe-corpus` reports
8 of 8 scenes ok in both for the 01 and 10-16 filter). The Codex drafts were cheaper but
flat; the rebuilds spend the budget on depth layers (14), five translucent
layers with glow (15) and a flow-advected feedback buffer at half width (16).
Optimisations that mattered: early-outs for empty cells and for pixels far
from a ribbon's glow (14: 108 -> 98 ms at first; 15: 103 -> 68 ms), and
colour work done only where a petal ring covers the pixel.
Silence is cheaper than the audio-on numbers above (bloom 42, ribbon 29,
acid 26 ms at 1280x720 against 114, 67 and 53 with audio) because the
synthetic track's kick drives larger flowers and wider glow.

### 2026-10-19: Blacklight Carpet, GTX 1080 Ti (TORNADO)

New scene (D439). TORNADO, driver 582.78, hidden-window context,
half-float buffers, 1920x1080, 300 timed frames after 90 warm-up at scene
time 5 s, synthetic 120 BPM audio, two runs each. Not llvmpipe (no EGL
device on Windows) and not old-GPU data.

| Scene | Native GL 3.3 mean ms (run 1 / run 2) | Ratio | ANGLE GLES 3.0 mean ms | Ratio |
|---|---:|---:|---:|---:|
| 05-domain-warp | 0.39 / 0.34 | 1.00 | 0.33 / 0.29 | 1.00 |
| 15-neon-ribbon-flow | 0.42 / 0.40 | 1.12 | 0.50 / 0.50 | 1.61 |
| 17-blacklight-carpet | 0.83 / 0.81 | 2.25 | 0.77 / 0.80 | 2.53 |

The first draft was 1.37 ms (3.6x). Turning one layer off at a time put
0.35-0.45 ms on each of sprinkles, small confetti, streamers and the
per-layer fibre texture. Applying the texture once per layer only where a
piece covers the pixel, one cell per sprinkle instead of four, a bound test
before each piece's wobble and one pile octave brought it to 0.81 ms; what
remains is spread at 0.1-0.17 ms per layer. Native and ANGLE frames differ
by at most 1/255.

### 2026-10-28: Jester Totem, RX 580 (LIGHTNING)

New scene (D520), since withdrawn from the library (D526); the numbers stay
as a record. LIGHTNING, RX 580, driver 26.5.2, hidden-window
context, half-float buffers, 1920x1080, 300 timed frames after 90 warm-up
at scene time 5 s, synthetic 120 BPM audio, one run each, release-fast.
Not llvmpipe and not old-GPU data.

| Scene | Native GL 3.3 mean ms (p95) | Ratio | ANGLE D3D11 GLES 3.0 mean ms (p95) |
|---|---:|---:|---:|
| 05-domain-warp | 0.54 (0.76) | 1.00 | |
| 17-blacklight-carpet | 1.49 (2.97) | 2.76 | |
| 18-jester-totem, first draft | 0.77 (1.35) | 1.43 | |
| 18-jester-totem | 1.01 (2.32) | 1.87 | 0.83 (1.28) |

The rise from the first draft is mostly the twins (D520), which draw a
whole totem on each of their planks; the ray fan is one `atan` and an
`exp` a pixel. Native and ANGLE both compile.

### 2026-10-26: ANGLE's backends, GTX 1080 Ti (TORNADO)

`--gl angle-*` (D485, G-05 and G-06). TORNADO, driver 582.78, Electron
38.2.0's ANGLE (a8c8a6febe63) and Vulkan loader beside a **debug**
`strobe-bench`, hidden-window context, half-float buffers, 1280x720, 240
timed frames after 30 warm-up, the 17 library scenes. GPU times from timer
queries, so the debug build costs CPU, not these numbers; still one run
each, and on a GPU this fast every scene is far inside its budget. The
renderers:

- native: `NVIDIA GeForce GTX 1080 Ti/PCIe/SSE2 (3.3.0 NVIDIA 582.78)`
- `angle-d3d11`: `ANGLE (NVIDIA, ... Direct3D11 vs_5_0 ps_5_0, D3D11-32.0.15.8278)`
- `angle-vulkan`: `ANGLE (NVIDIA, Vulkan 1.4.312 (NVIDIA NVIDIA GeForce GTX 1080 Ti (0x00001B06)), NVIDIA-582.78.0.0)`, OpenGL ES 3.1
- `angle-gl`: `ANGLE (NVIDIA Corporation, NVIDIA GeForce GTX 1080 Ti/PCIe/SSE2, OpenGL ES 3.2 NVIDIA 582.78)`
- `angle-metal`: refused, "asked ANGLE for Metal, and it started on another backend (... D3D11 ...)".

ANGLE-Vulkan did not start with the loader the NVIDIA driver installs in
System32 (`VK_ERROR_INITIALIZATION_FAILED` in `vk::Renderer::initialize`);
with Electron's `vulkan-1.dll` beside it, it did. The release now ships it.

Frame time, mean (p95) ms:

| Scene | native mean (p95) | angle-d3d11 mean (p95) | angle-vulkan mean (p95) | angle-gl mean (p95) |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 0.08 (0.10) | 0.07 (0.09) | 0.10 (0.17) | 0.07 (0.09) |
| 02-plasma-pulse | 0.09 (0.11) | 0.07 (0.08) | 0.11 (0.18) | 0.07 (0.09) |
| 03-kaleido-tunnel | 0.11 (0.13) | 0.07 (0.08) | 0.15 (0.22) | 0.08 (0.10) |
| 04-voronoi-glass | 0.26 (0.30) | 0.28 (0.39) | 0.26 (0.33) | 0.22 (0.24) |
| 05-domain-warp | 0.23 (0.30) | 0.18 (0.31) | 0.20 (0.27) | 0.22 (0.29) |
| 06-feedback-trails | 0.11 (0.13) | 0.07 (0.09) | 0.11 (0.16) | 0.08 (0.10) |
| 07-reaction-diffusion | 0.25 (0.37) | 0.17 (0.20) | 0.21 (0.28) | 0.20 (0.26) |
| 08-bloom-orbs | 0.19 (0.22) | 0.14 (0.17) | 0.18 (0.25) | 0.19 (0.29) |
| 09-sdf-cathedral | 0.75 (0.87) | 0.61 (0.72) | 0.63 (0.72) | 0.62 (0.76) |
| 10-volume-clouds | 6.51 (7.04) | 5.53 (6.10) | 5.54 (5.72) | 6.45 (7.01) |
| 11-script-orbits * | 0.10 (0.13) | 0.08 (0.10) | 0.12 (0.17) | 0.09 (0.12) |
| 12-silicon-atlas | 1.49 (2.14) | 1.36 (1.66) | 1.45 (1.54) | 1.49 (2.12) |
| 13-chromatic-rise | 0.23 (0.32) | 0.18 (0.27) | 0.21 (0.28) | 0.21 (0.25) |
| 14-electric-bloom | 0.44 (0.56) | 0.41 (0.51) | 0.48 (0.56) | 0.44 (0.52) |
| 15-neon-ribbon-flow | 0.24 (0.28) | 0.26 (0.36) | 0.23 (0.30) | 0.26 (0.31) |
| 16-acid-mirror | 0.31 (0.44) | 0.23 (0.26) | 0.29 (0.37) | 0.28 (0.34) |
| 17-blacklight-carpet | 0.46 (0.58) | 0.42 (0.52) | 0.45 (0.54) | 0.43 (0.52) |

Compile ms as each backend reports it. ANGLE-Vulkan and ANGLE-GL return
from the link far sooner than ANGLE-D3D11 (12-silicon-atlas: 2155 ms
against 16 ms), but a Vulkan driver can defer pipeline work to the first
draw, so this column says when `link` returned, not what the first frame
cost:

| Scene | native compile | angle-d3d11 compile | angle-vulkan compile | angle-gl compile |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 46.7 | 20.9 | 9.2 | 10.6 |
| 02-plasma-pulse | 22.0 | 21.4 | 8.4 | 10.4 |
| 03-kaleido-tunnel | 25.3 | 26.7 | 8.5 | 10.7 |
| 04-voronoi-glass | 29.9 | 72.6 | 9.6 | 11.7 |
| 05-domain-warp | 12.5 | 102.2 | 23.1 | 20.0 |
| 06-feedback-trails | 23.4 | 23.8 | 8.4 | 11.1 |
| 07-reaction-diffusion | 134.8 | 115.3 | 43.2 | 46.1 |
| 08-bloom-orbs | 91.1 | 63.7 | 37.8 | 42.9 |
| 09-sdf-cathedral | 45.4 | 108.8 | 10.5 | 14.1 |
| 10-volume-clouds | 41.7 | 243.4 | 9.3 | 11.8 |
| 11-script-orbits * | 24.8 | 38.0 | 8.7 | 10.9 |
| 12-silicon-atlas | 124.6 | 2154.7 | 15.8 | 22.4 |
| 13-chromatic-rise | 242.6 | 270.2 | 55.4 | 58.1 |
| 14-electric-bloom | 473.8 | 1058.5 | 33.7 | 42.7 |
| 15-neon-ribbon-flow | 16.5 | 119.8 | 23.1 | 27.1 |
| 16-acid-mirror | 225.6 | 358.6 | 43.2 | 49.7 |
| 17-blacklight-carpet | 31.7 | 781.5 | 34.1 | 40.8 |

Images against ANGLE-D3D11, mean absolute difference over 255 / pixels
off by more than 16:

| Scene | native vs D3D11 | angle-vulkan vs D3D11 | angle-gl vs D3D11 |
|---|---:|---:|---:|
| 01-aurora-gradient | 0.00 / 0.0% | 0.00 / 0.0% | 0.00 / 0.0% |
| 02-plasma-pulse | 0.00 / 0.0% | 0.00 / 0.0% | 0.00 / 0.0% |
| 03-kaleido-tunnel | 0.01 / 0.0% | 0.01 / 0.0% | 0.01 / 0.0% |
| 04-voronoi-glass | 0.00 / 0.0% | 0.17 / 0.3% | 0.00 / 0.0% |
| 05-domain-warp | 0.00 / 0.0% | 0.62 / 0.5% | 0.00 / 0.0% |
| 06-feedback-trails | 0.00 / 0.0% | 0.00 / 0.0% | 0.00 / 0.0% |
| 07-reaction-diffusion | 1.38 / 2.6% | 1.87 / 2.9% | 1.38 / 2.6% |
| 08-bloom-orbs | 0.00 / 0.0% | 0.00 / 0.0% | 0.00 / 0.0% |
| 09-sdf-cathedral | 0.00 / 0.0% | 0.00 / 0.0% | 0.00 / 0.0% |
| 10-volume-clouds | 0.00 / 0.0% | 0.09 / 0.0% | 0.00 / 0.0% |
| 11-script-orbits | 0.00 / 0.0% | 0.00 / 0.0% | 0.00 / 0.0% |
| 12-silicon-atlas | 0.00 / 0.0% | 0.24 / 1.1% | 0.00 / 0.0% |
| 13-chromatic-rise | 3.04 / 5.5% | 5.51 / 9.0% | 3.04 / 5.5% |
| 14-electric-bloom | 0.00 / 0.0% | 0.22 / 0.3% | 0.00 / 0.0% |
| 15-neon-ribbon-flow | 0.00 / 0.0% | 0.45 / 0.0% | 0.00 / 0.0% |
| 16-acid-mirror | 2.12 / 3.4% | 3.52 / 5.4% | 2.12 / 3.4% |
| 17-blacklight-carpet | 0.00 / 0.0% | 0.09 / 0.1% | 0.00 / 0.0% |

The scenes that differ (07, 13, 16) build on their own previous frames
and drift between native and D3D11 as much; elsewhere Vulkan differs from
D3D11 by under 1/255 on average.

### 2026-10-26: render-scale sweep, GTX 1080 Ti (TORNADO)

`--scales 1,0.75,0.5` (D496), the first run with the synthetic audio
textures uploaded inside each timed frame. TORNADO, driver 582.78, native
OpenGL 3.3 core, hidden-window context, `release-fast` build, half-float
buffers, 1280x720 and its 0.75 and 0.5 scales, 60 timed frames after 90
warm-up, wall time around a `glFinish` per frame. One run each; the 17
library scenes:

| Scene | 1 (1280x720) | 0.75 (960x540) | 0.5 (640x360) | Saved |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 0.09 | 0.09 | 0.12 | -24% |
| 02-plasma-pulse | 0.09 | 0.09 | 0.09 | 8% |
| 03-kaleido-tunnel | 0.14 | 0.11 | 0.14 | 1% |
| 04-voronoi-glass | 0.28 | 0.22 | 0.15 | 45% |
| 05-domain-warp | 0.20 | 0.16 | 0.15 | 26% |
| 06-feedback-trails | 0.11 | 0.11 | 0.09 | 21% |
| 07-reaction-diffusion | 0.24 | 0.24 | 0.22 | 9% |
| 08-bloom-orbs | 0.21 | 0.17 | 0.22 | -7% |
| 09-sdf-cathedral | 1.19 | 0.49 | 0.33 | 73% |
| 10-volume-clouds | 5.72 | 3.30 | 1.66 | 71% |
| 11-script-orbits | 0.15 | 0.11 | 0.09 | 38% |
| 12-silicon-atlas | 1.52 | 0.85 | 0.43 | 72% |
| 13-chromatic-rise | 0.24 | 0.21 | 0.20 | 17% |
| 14-electric-bloom | 0.44 | 0.35 | 0.21 | 52% |
| 15-neon-ribbon-flow | 0.22 | 0.16 | 0.12 | 45% |
| 16-acid-mirror | 0.27 | 0.25 | 0.16 | 43% |
| 17-blacklight-carpet | 0.45 | 0.32 | 0.20 | 55% |

On a GPU this fast the light scenes are fixed cost (well under a
millisecond whatever the scale, so their "saved" is noise, negative
included). Where the pixels are the cost, the raymarched and volumetric
scenes, half scale (a quarter of the pixels) saves 71-73%, close to the 75%
that pixel count predicts, which is the lever adaptive resolution pulls on
a slow GPU (D64). The T480 sweep is below; llvmpipe is still wanted.

### 2026-10-27: render-scale sweep, ThinkPad T480 (Intel UHD 620), commit 26b7d44

`--scales 1,0.75,0.5` (D496), the sweep the 1080 Ti section above asked
for. T480, Intel UHD 620, driver build 30.0.101.1122, hidden-window
context, **`release`** build (not `release-fast`, because `cargo xtask
bench` shells out to `--release`), half-float buffers, 1280x720 and its
0.75 and 0.5 scales, 60 timed frames after 90 warm-up, wall time around a
`glFinish` per frame. One run each; the 17 library scenes.

Native OpenGL 3.3 core, `Intel(R) UHD Graphics 620 (3.3.0 - Build
30.0.101.1122)`:

| Scene | 1 (1280x720) | 0.75 (960x540) | 0.5 (640x360) | Saved |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 4.76 | 4.04 | 3.37 | 29% |
| 02-plasma-pulse | 5.13 | 4.52 | 3.57 | 31% |
| 03-kaleido-tunnel | 5.12 | 4.47 | 4.00 | 22% |
| 04-voronoi-glass | 10.36 | 9.28 | 5.89 | 43% |
| 05-domain-warp | 9.59 | 8.46 | 5.31 | 45% |
| 06-feedback-trails | 5.03 | 4.15 | 3.92 | 22% |
| 07-reaction-diffusion | 8.85 | 8.64 | 8.88 | -0% |
| 08-bloom-orbs | 6.94 | 5.78 | 4.75 | 32% |
| 09-sdf-cathedral | 24.09 | 17.39 | 10.90 | 55% |
| 10-volume-clouds | 210.31 | 122.26 | 57.61 | 73% |
| 11-script-orbits * | 6.81 | 5.30 | 4.61 | 32% |
| 12-silicon-atlas | 41.50 | 26.17 | 15.67 | 62% |
| 13-chromatic-rise | 9.00 | 7.58 | 5.88 | 35% |
| 14-electric-bloom | 14.58 | 10.68 | 8.69 | 40% |
| 15-neon-ribbon-flow | 10.21 | 8.66 | 7.30 | 29% |
| 16-acid-mirror | 12.17 | 10.01 | 7.67 | 37% |
| 17-blacklight-carpet | 13.43 | 9.92 | 8.42 | 37% |

ANGLE on Direct3D 11, `ANGLE (Intel, Intel(R) UHD Graphics 620
(0x00005917) Direct3D11 vs_5_0 ps_5_0, D3D11-30.0.101.1122)`, OpenGL ES
3.0.0:

| Scene | 1 (1280x720) | 0.75 (960x540) | 0.5 (640x360) | Saved |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 4.27 | 3.87 | 2.98 | 30% |
| 02-plasma-pulse | 5.15 | 3.86 | 3.15 | 39% |
| 03-kaleido-tunnel | 5.29 | 3.78 | 3.23 | 39% |
| 04-voronoi-glass | 10.95 | 7.86 | 5.24 | 52% |
| 05-domain-warp | 8.82 | 7.26 | 5.18 | 41% |
| 06-feedback-trails | 4.60 | 4.28 | 3.29 | 28% |
| 07-reaction-diffusion | 8.48 | 8.37 | 8.40 | 1% |
| 08-bloom-orbs | 7.04 | 5.57 | 5.07 | 28% |
| 09-sdf-cathedral | 24.01 | 17.66 | 11.55 | 52% |
| 10-volume-clouds | 188.32 | 107.98 | 51.79 | 72% |
| 11-script-orbits * | 5.62 | 4.39 | 4.02 | 29% |
| 12-silicon-atlas | 41.36 | 25.45 | 15.05 | 64% |
| 13-chromatic-rise | 8.55 | 7.30 | 5.76 | 33% |
| 14-electric-bloom | 15.34 | 11.62 | 8.81 | 43% |
| 15-neon-ribbon-flow | 12.43 | 9.57 | 8.03 | 35% |
| 16-acid-mirror | 11.06 | 9.63 | 7.30 | 34% |
| 17-blacklight-carpet | 14.21 | 10.72 | 8.59 | 40% |

This is the sweep that matters, and it reads nothing like the 1080 Ti's.
There, the light scenes were fixed cost and their "saved" was noise. Here
**every scene pays for its pixels**: the smallest saving across the whole
library is 22%, and the median is around 35%. Half scale is a real lever
on this machine, which is what adaptive resolution (D64) was built for,
and the T480 is the machine it was built for.

Two things to take from it:

- **`10-volume-clouds` does not run on this GPU at 720p.** 210 ms a frame
  is 4.8 fps; half scale brings it to 57.6 ms, still only 17 fps. No
  render scale rescues it. It is a scene for a discrete GPU, and a
  playlist aimed at Intel should leave it out rather than rely on adaptive
  resolution to cope.
- **`07-reaction-diffusion` is the one scene the lever does not move**:
  -0% native, 1% on ANGLE, flat across all three scales while every other
  scene tracks pixel count. Worth finding out why before trusting adaptive
  resolution to help a feedback scene; a fixed-size pass would explain it
  (D191 `FIXED_SIZE`, and literal pass sizes are absolute pixels, D194).

`10-volume-clouds`' 73% native is the closest any scene here gets to the
75% that pixel count predicts, and it matches the 1080 Ti's 71-73% on its
own heavy scenes.

### 2026-10-27: ANGLE's backends, ThinkPad T480 (Intel UHD 620), commit 26b7d44

`--gl angle-*` (D485, G-05). The scale-1 columns of the sweep above, plus
an `angle-vulkan` run. `release` build, hidden-window context, half-float
buffers, 1280x720, 60 timed frames after 90 warm-up. Electron 38.2.0's
ANGLE (a8c8a6febe63) and its Vulkan loader beside the binaries.
Wall-clock times, not timer queries, so these include CPU. One run each.
`angle-gl` and `angle-metal` were not run here.

The renderers:

- native: `Intel(R) UHD Graphics 620 (3.3.0 - Build 30.0.101.1122)`
- `angle-d3d11`: `ANGLE (Intel, Intel(R) UHD Graphics 620 (0x00005917) Direct3D11 vs_5_0 ps_5_0, D3D11-30.0.101.1122)`, OpenGL ES 3.0.0
- `angle-vulkan`: `ANGLE (Intel, Vulkan 1.2.196 (Intel(R) UHD Graphics 620 (0x00005917)), Intel Corporation-101.1122)`, OpenGL ES **3.1.0**

**ANGLE-Vulkan starts on Intel** (G-05), and unlike the 1080 Ti it needed
no fight: with Electron's `vulkan-1.dll` already beside the binaries from
`scripts\fetch-angle.ps1`, it came up first try, with no
`VK_ERROR_INITIALIZATION_FAILED`. It reports ES 3.1 where D3D11 reports
ES 3.0.

Frame time, mean (p95) ms:

| Scene | native mean (p95) | angle-d3d11 mean (p95) | angle-vulkan mean (p95) |
|---|---:|---:|---:|
| 01-aurora-gradient | 4.76 (17.62) | 4.27 (17.70) | 5.00 (18.45) |
| 02-plasma-pulse | 5.13 (18.60) | 5.15 (17.90) | 5.00 (18.86) |
| 03-kaleido-tunnel | 5.12 (17.62) | 5.29 (17.95) | 5.45 (17.66) |
| 04-voronoi-glass | 10.36 (21.46) | 10.95 (21.96) | 9.28 (20.39) |
| 05-domain-warp | 9.59 (20.88) | 8.82 (20.30) | 9.57 (20.42) |
| 06-feedback-trails | 5.03 (20.57) | 4.60 (17.82) | 5.14 (16.98) |
| 07-reaction-diffusion | 8.85 (19.90) | 8.48 (19.13) | 8.93 (19.93) |
| 08-bloom-orbs | 6.94 (18.41) | 7.04 (18.89) | 6.70 (18.80) |
| 09-sdf-cathedral | 24.09 (36.02) | 24.01 (35.93) | 24.25 (36.45) |
| 10-volume-clouds | 210.31 (222.51) | 188.32 (201.49) | 201.59 (213.29) |
| 11-script-orbits * | 6.81 (18.50) | 5.62 (17.77) | 5.59 (17.35) |
| 12-silicon-atlas | 41.50 (53.50) | 41.36 (54.19) | 51.80 (63.30) |
| 13-chromatic-rise | 9.00 (20.35) | 8.55 (19.63) | 9.26 (19.71) |
| 14-electric-bloom | 14.58 (25.43) | 15.34 (25.48) | 15.81 (26.41) |
| 15-neon-ribbon-flow | 10.21 (21.49) | 12.43 (23.26) | 11.42 (22.67) |
| 16-acid-mirror | 12.17 (26.24) | 11.06 (22.87) | 12.07 (22.69) |
| 17-blacklight-carpet | 13.43 (24.09) | 14.21 (26.16) | 13.72 (24.83) |

The three backends are within noise of each other on almost everything.
Where they part: ANGLE-D3D11 is the fastest on the heaviest scene
(`10-volume-clouds`, 188 against native's 210), and ANGLE-Vulkan is
clearly the worst on `12-silicon-atlas` (51.8 against about 41.4 for both
others, a 25% penalty).

Compile ms as each backend reports it, and this is the sharp difference:

| Scene | native compile | angle-d3d11 compile | angle-vulkan compile |
|---|---:|---:|---:|
| 01-aurora-gradient | 43.2 | 35.1 | 22.6 |
| 02-plasma-pulse | 27.9 | 32.3 | 15.0 |
| 03-kaleido-tunnel | 39.6 | 41.1 | 18.9 |
| 04-voronoi-glass | 146.6 | 143.0 | 22.0 |
| 05-domain-warp | 219.6 | 157.5 | 20.9 |
| 06-feedback-trails | 45.0 | 57.5 | 29.6 |
| 07-reaction-diffusion | 169.1 | 189.5 | 81.2 |
| 08-bloom-orbs | 226.4 | 108.1 | 57.3 |
| 09-sdf-cathedral | 475.7 | 231.8 | 19.3 |
| 10-volume-clouds | 267.2 | 514.6 | 22.7 |
| 11-script-orbits * | 61.8 | 94.9 | 21.1 |
| 12-silicon-atlas | 420.1 | 5453.3 | 28.3 |
| 13-chromatic-rise | 212.7 | 431.3 | 81.6 |
| 14-electric-bloom | 554.1 | 2605.7 | 51.9 |
| 15-neon-ribbon-flow | 192.5 | 269.0 | 34.7 |
| 16-acid-mirror | 244.9 | 667.2 | 52.5 |
| 17-blacklight-carpet | 480.4 | 1722.0 | 38.9 |

**ANGLE-D3D11's compile cost is the thing to worry about on this machine.**
`12-silicon-atlas` takes 5.45 s to compile through D3D11 against 0.42 s
native, `14-electric-bloom` 2.61 s against 0.55 s, `17-blacklight-carpet`
1.72 s against 0.48 s. That is the same shape TORNADO recorded (D3D11
2155 ms on the same scene), so it is ANGLE's HLSL path and not this GPU.
On a machine where ANGLE is the fallback for a broken WGL driver, a scene
change can therefore stall for seconds. That is a load-time cost, not a
frame cost, but it sits on the critical path of a playlist transition.

ANGLE-Vulkan returns from `link` fastest of the three, by a lot
(`12-silicon-atlas` 28 ms against D3D11's 5453 ms). As on the 1080 Ti,
this column says when `link` returned and not what the first frame cost:
the corpus run in T480.md Task 47 shows Vulkan's first frame for the same
scene at 413 ms against D3D11's 5.5 ms, so the pipeline work is deferred,
not avoided.

One thing left open on all three backends: the light scenes report a mean
near 5 ms but a p95 near 18 ms, so roughly 3 to 5 frames in every 60 take
about 18 ms while the rest take about 3. The stall is periodic, appears on
native, D3D11 and Vulkan alike, and so is more likely the driver, the
compositor or the per-frame audio-texture upload than any one scene. It is
not explained here, and it matters for a 60 fps target (16.7 ms) because
an 18 ms frame is a dropped one.

### 2026-11-03: build times, ThinkPad T480, commit 9abc3e6

Not a frame-time result: how long the workspace takes to build on the
slowest machine it is developed on, for the audit's question of where an
edit's time goes (D535). Intel Core i7-8550U (4 cores, 8 threads), 32 GB,
Samsung 860 EVO SATA SSD, Windows 11 Pro 26300, rustc 1.98.0. Each figure
is one run, timed with `Measure-Command`, nothing else running. Each warm
row appends one comment line to the file, builds, and restores it.

| Build | `release-fast` | dev |
|---|---:|---:|
| Cold, from `cargo clean` | 556.6 s | 398.1 s |
| One line in `strobe-app/src/ui/side.rs` (UI) | 6.7 s | 8.2 s |
| One line in `strobe-scene/src/scene.rs` (scene model) | 9.3 s | 11.7 s |
| One line in `strobe-gfx/src/player.rs` (graphics) | 8.7 s | 11.5 s |

`release-fast`'s incremental setup (D487) keeps every one-line edit under
ten seconds, even one in the scene model that several crates above it
depend on; the dev profile is slower to relink here, because its debug
information is larger. A cold build is nine minutes, and the timing
report (`cargo build --timings`) is the place to look before anyone
splits a crate to shorten it. Nothing here argues for sccache on a
developer machine: the warm rebuilds are already linker-bound.

### 2026-11-04: fat against thin LTO, ThinkPad T480 (Intel UHD 620), commit 9f016fb

The audit asked whether thin LTO costs frame time before the shipping
profile changes (D535). `strobe-bench` at 1280x720, native GL 3.3 core in a
hidden window, driver 30.0.101.1122, AC power, 60 timed frames after 90
warm-up, built `--release` (fat LTO, as shipped) and `--profile
release-thin`, two runs each. Mean frame time, ms:

| Scene | fat 1 | fat 2 | thin 1 | thin 2 |
|---|---:|---:|---:|---:|
| 01-aurora-gradient | 0.93 | 0.74 | 0.87 | 0.76 |
| 02-plasma-pulse | 0.91 | 0.81 | 0.83 | 0.81 |
| 03-kaleido-tunnel | 1.03 | 1.02 | 0.99 | 1.04 |
| 04-voronoi-glass | 3.55 | 3.56 | 3.81 | 3.58 |
| 05-domain-warp | 2.55 | 2.53 | 2.73 | 2.56 |
| 06-feedback-trails | 0.95 | 0.94 | 0.98 | 0.96 |
| 07-reaction-diffusion | 2.38 | 2.30 | 2.44 | 2.31 |
| 08-bloom-orbs | 1.45 | 1.45 | 1.47 | 1.41 |
| 09-sdf-cathedral | 19.15 | 19.12 | 20.27 | 19.27 |
| 10-volume-clouds | 199.93 | 197.12 | 201.40 | 198.36 |
| 11-script-orbits | 1.44 | 1.38 | 1.40 | 1.41 |
| 12-silicon-atlas | 35.17 | 34.89 | 35.43 | 35.20 |
| 13-chromatic-rise | 2.73 | 2.67 | 2.75 | 2.78 |
| 14-electric-bloom | 8.20 | 8.21 | 8.53 | 8.21 |
| 15-neon-ribbon-flow | 4.55 | 4.55 | 4.58 | 4.52 |
| 16-acid-mirror | 5.20 | 5.25 | 5.21 | 5.17 |
| 17-blacklight-carpet | 6.96 | 6.93 | 7.03 | 7.02 |

The frames are GPU-bound, and the linker's choice does not show in them:
thin's second run is within about 1% of both fat runs on every scene. Its
first run was 1-6% slower on 04, 05, 09 and 14, which its second run did
not repeat, so it is run-to-run noise. The first run of each pair is
noisier on the lightest scenes. (11 has a script the bench does not run.)

Build cost on this machine: the app `--release` took 497 s; `strobe-bench`
alone took about 85 s fat (inside the first bench run) and 80 s thin,
after the fat build, so some dependencies may have been reused. Frame
time therefore gives no reason to keep fat LTO, and the build saving is
what would decide a change; CI's Experiments workflow measures that on a
cold runner.

On a cold `windows-latest` runner (Experiments, run 41917572704) the app
took 677 s fat and 517 s thin, and `strobe.exe` was 16.86 MB and 17.50 MB.
Shipping keeps fat LTO all the same (D545): the 160 s is saved only in
master's post-merge job and in releases, and this bench measured GPU-bound
frames, not the CPU-side paths LTO could change.

### 2026-12-17: the desktop controller's scene preview, RX 580 (LIGHTNING), D878

What the host pays while a controller has the preview on (D878), measured in
its parts on the RX 580 (Radeon RX 580, driver 26.5.2, native OpenGL 3.3
core, window context, 1920x1080 output).

| Part | Where | Cost |
|---|---|---|
| Downsample and asynchronous read-back of the output (`FinalPassReader`, pixel-buffer ring and fences), measured with `strobe-bench --readback --context window --gl native --size 1920x1080`, every frame, `glFinish` after each | render thread | +0.041 ms a frame (2.85 ms off, 2.89 ms on). The preview takes one in six frames at 60 fps, so about 0.007 ms a frame on average. |
| Copy of the 384x216 RGB picture into a pooled buffer | render thread | a 249 KB memcpy per picture, a few hundredths of a ms, ten a second |
| Flip, fingerprint and JPEG q70 of a 384x216 picture (busy, noisy picture, release build) | worker thread | 0.008 + 0.041 + 3.4 ms; 30.7 KB. A still scene skips the JPEG. About 3% of one core at 10 pictures a second. |
| Sending | session thread | at most 10 x 31 KB, about 300 KB/s, and 1 per second for a still scene |

Not measured: a full app run with the stream on against off (frame times in the
`perf:` lines), and the T480 or a network. `--readback` also reported its
"Busy GPU" row as a failure on this driver ("no picture arrived in 90 frames
without glFinish"); that row is the existing `textureFinalPass` check on
code this change does not touch.

### 2026-12-18: early-outs in three library scenes, RX 580 (LIGHTNING), G-13

`cargo xtask bench -- --size 1280x720` (and `--api gles`, ANGLE D3D11), the
old scenes read from `origin/master` through `--library`, new against old
interleaved, `--frames 200`, mean ms a frame. The GPU was shared with other
sessions, and the first runs were two to ten times slower and useless; the
table is the quietest of four interleaved rounds (the other rounds agree on
the direction: the old scenes 12.8 to 19.4, 2.6 to 13.8 and 2.4 to 13.2 ms
native, the new 6.1 to 8.0, 1.3 to 2.4 and 1.7 to 1.9).

| Scene | Native before | Native after | ANGLE before | ANGLE after |
|---|---:|---:|---:|---:|
| 10-volume-clouds | 12.77 | 6.12 (-52%) | 12.00 | 5.60 (-53%) |
| 12-silicon-atlas | 2.56 | 1.30 (-49%) | 2.53 | 1.52 (-40%) |
| 22-vr-aurora-fjord | 2.41 | 1.70 (-29%) | 2.23 | 1.79 (-20%) |

- `10-volume-clouds`: `density` computes the slab first and returns 0
  where it is 0 (the threshold is above zero, so the answer is the same),
  before the four-octave noise.
- `12-silicon-atlas`: `chip`, `passive` and `via` return black outside a
  box that holds everything they draw, and the board's copper traces are
  skipped where the board mask is 0. Each bound is past the last non-zero
  smoothstep, so the result is the same.
- `22-vr-aurora-fjord`: a ribbon more than 4 widths from a curtain's
  centre (under 1e-7) skips the noise it multiplies.
- Frames, 1280x720 at the bench's fixed time, before against after
  (`target/bn` against `target/an`, `target/bg` against `target/ag`):
  scenes 10 and 12 are byte-identical in both dialects; scene 22 differs in
  one pixel, by 1/255, in both.
- Not done: the T480 and 1080p figures, scene 19's half-resolution
  restructure, and the heavy tags on 09, 20 and 21 (no measured win found).

## 2026-12-18: the program cache, cold and warm (G-14, D938)

`strobe-bench --cache` loads the library twice with the on-disk program cache
on (each scene built as the app builds one, then dropped): once with the
folder emptied first, once against the files that run wrote. Windows 10, AMD
Radeon RX 580 (driver 26.5.2), release-fast, the 22 scenes and their 38
programs:

| Backend | Cold | Warm | Warm as a share of cold |
|---|---:|---:|---:|
| native OpenGL 3.3 | 1000 ms | 50 ms | 5.0% |
| ANGLE on D3D11 | 8596 ms | 382 ms | 4.4% |

Every program hit on the warm run (38 of 38) and none was refused. The target
was under 15%. The T480 figure (its cold library load is 5.3 to 5.5 s, above)
is still to be taken. A damaged file and a binary the driver refuses are both
covered by `strobe-gfx/tests/progcache.rs` (which needs headless EGL) and were
checked by hand in the app on this machine: a corrupted cache file fell back
to source and the screenshot was byte-identical.

## 2026-12-18: an idle drawn session, ten minutes over loopback (L-22, D967)

Windows 10, LIGHTNING, `release-fast`, the host's server and a client in one
test process over loopback. `strobe-remote/tests/server.rs`'s ignored
`an_idle_drawn_session_costs_almost_nothing` opens a desktop session that
asked for the UI as drawing data, then does nothing for 600 s but receive the
host's keepalive, a 40-byte paint frame once a second. It counts how many
times the session thread's wait returns. A second run of the same process with
no session (`STROBE_IDLE_CONTROL=1`) is the control for the rig's own fake app.

| | Wake-ups of the session thread | Frames |
|---|---:|---:|
| Before D945 (polled its socket at 4 ms) | about 250 a second | |
| D945 (a quiet session polled at 16 ms) | about 62 a second | |
| D967 (waits on the host's publish and its reader thread) | 5995 in 600 s: **10.0 a second** | 600 sent, 600 received |

The 10 a second are the session's 100 ms tick (its timers, and the state it
pushes that the host does not wake it for); the keepalive's own wake is the
other one a second. The "before" rows are from the code's polling intervals,
not measured. CPU: process CPU over the ten minutes was 0.39 s with the session
and 0.52 s for the control (about 0.07% of one core, below what separates one
run from another), from the first of two ten-minute runs, whose test ended in
an error only after its measured time (the client's last wait, fixed); the
second run's wake count is the one above, and its CPU was not read. Not
measured: a real host's frame loop.

The controller's worker, the same way (`desktop::tests::rigged::an_idle_drawn_controller_sleeps_between_the_hosts_keepalives`,
a real `Controller` against the scripted host, `STROBE_IDLE_SECS=120`): it
woke 1200 times in 120 s, **10.0 a second**, with the host's keepalive once a
second. Before, it polled its socket every 4 ms and every 16 ms once quiet
(about 62 a second, D945). Its reader thread blocks in the socket and is not
counted; the worker's wake is notified by that thread, by the viewer queuing
input, an edit or the preview switch, and otherwise ticks every 100 ms.
## 2026-12-18: the second live slot (U-32, D974)

Not measured on a GPU yet. By construction the staged scene costs nothing
more than the old preview while the fader is at 0 (a 384-wide render at the
control window's 30 Hz), and above 0 it is a second full-size scene plus the
compositor's mix, as a playlist transition is (D154): about double the scene
cost for as long as the fader is off 0. `strobe --stage-mix 0.5 --preview
<scene>` holds that state for a run; its frame time and `GPU timing` lines
are the figure to take on the T480 and an HD 4000 (screenshot mode steps a
fixed clock, so it is not the place to time it). The mix itself is covered
by `strobe-gfx/tests/compositor.rs`.

## 2026-12-19: scene 19 in a half-resolution pass, scene 07's steps, and the picture load, RX 580 (LIGHTNING), G-13, G-16, G-10

Native OpenGL 3.3, 1920x1080, `strobe-bench --context window --gl native`,
`--frames 300` (200 for the first rows), mean ms a frame; the old scenes read
from `origin/master` through `--library`, old and new interleaved, three
rounds, which agree to 0.1 ms. The GPU was shared with other sessions.

| Scene and setting | ms a frame |
|---|---:|
| 19-vr-orbital-nebula, before (full-resolution nebula) | 4.42 |
| 19-vr-orbital-nebula, after, `mote_quality` 1 (the default) | 2.72 (-38%) |
| 19-vr-orbital-nebula, after, `mote_quality` 0 | 2.79 |
| 07-reaction-diffusion, `sim_steps` 4 (the default, unchanged) | 0.43 to 0.48 |
| 07-reaction-diffusion, `sim_steps` 1 | 0.32 to 0.35 |

- **19**: the nebula (the domain-warped fbm, pass 0, `nebulaBuf`, half the
  output's width and height, `FLOAT`) is drawn once there and read back
  bilinearly; the stars, the star's flare, the planet, the rings and the
  motes stay at full resolution. The nebula is smooth and only a function
  of direction, so the look holds: against the old frame at the bench's
  fixed time the largest difference is 25/255 on 0.02% of pixels and the
  mean 0.02/255 (viewed side by side, the same picture). `mote_quality`
  (0 to 1, default 1) sets how many grid cells a ray steps, 28 at 1 down to 8
  at 0, the farthest motes going first. On this GPU the motes loop costs
  nothing measurable (the 0 setting is no faster than the default), so the
  gain is the nebula's alone; the control is for the T480, where the loop
  is thought to weigh more. That is not measured: the T480 figures are owed.
- **07**: `sim_steps` (1 to 4, default 4) runs that many Gray-Scott steps a
  frame; a later pass copies the one before it (one fetch). The default frame
  is byte-identical to the old one (the bench's frame at 300 frames, 0
  difference). Growth slows with fewer steps, so it is a quality control,
  not a free one. The RX 580 runs 07 in under half a millisecond at any
  setting, so what it saves on the T480's 8.85 ms (1080p, 960x540 float
  passes the render scale cannot reduce) is owed there.
- **The T480 figures for 19 and 07 are not here** and are owed on that
  hardware (G-13, G-16).

- **10-volume-clouds** (`light_taps`, a new quality dropdown beside `steps`,
  default `full`): the sun-ward light march takes 2, 3 or all 5 of its
  samples, the sum scaled back to five so the brightness holds. At `full` the
  frame matches the old one to 1/255 (mean 1e-6). 1080p, native, quietest of
  four interleaved rounds (the GPU was shared and single rounds ranged 14 to
  31 ms): old 14.5 ms, new at defaults 15.2 ms (the same within the noise),
  `steps` low with `light_taps` fast 7.9 ms (-46%). The low setting is
  noisier in the cloud edges and softer in shading (largest difference 125/255,
  mean 4/255, viewed: the same sky and clouds, grainier).
- **07 and the T480**: the T480 sweep of 2026-12-19 (below) has 07 at 2.34 ms
  (720p) and 2.57 ms (1080p), so it is not heavy there; the 8.85 ms the
  backlog's G-16 quotes is the older 2026-10-27 sweep (commit 26b7d44),
  and this sweep disagrees with it without an explanation here (a different
  build or load on the laptop, not established). `sim_steps` stays as a cheap lever but the scene G-16 means may be another;
  see the T480 table for the ones that are heavy.

### T480 (UHD 620) sweep, 2026-12-19, build dbfaa4b1, native GL (supplied by the owner's T480 session)

Mean ms a frame at 720p and 1080p. Not measured by this change, which ran
only on the RX 580 above: it shows the order of the work still to do.

| Scene | 720p | 1080p |
|---|---:|---:|
| 10-volume-clouds | 70.18 (14.2 fps) | 155.85 (6.4 fps) |
| 19-vr-orbital-nebula (before this change) | 27.02 | 59.94 |
| 09-sdf-cathedral | 18.75 | 40.83 |
| 12-silicon-atlas | 18.37 | 40.82 |
| 22-vr-aurora-fjord | 15.64 | 34.30 |
| 21-vr-laser-hall | 13.37 | 29.28 |
| 07-reaction-diffusion | 2.34 | 2.57 |

On ANGLE D3D11 at 720p, 10 is 61.99 ms and 19 is 27.20. At 1080p, 10, 19, 09,
12 and 22 are under 30 fps. Scene 19's figures here are from before the
half-resolution nebula; its new T480 figure is owed. Scenes 09 and 12 have no
cheap lower setting added here.

### The frame gap while a 4096-square picture loads (G-10)

`strobe-bench --picture-load --context window --gl native --size 1920x1080`
(and `--gl angle`) plays a cheap scene at 60 Hz, begins a scene naming a
4096x4096 mipmapped JPEG (noise, so the decode is real) behind it, and times
each frame (the playing scene's draw, the load's step, a `glFinish`) until the
load finishes, once with `stage_pictures` as the app does it (8 MiB of rows a
frame) and once with everything uploaded in `finish`.

| Backend and upload | Steady median | Median while loading | Longest frame | Frames over 16.7 ms | Frames loading |
|---|---:|---:|---:|---:|---:|
| Native, in bands | 0.49 | 1.48 | 40.5 | 2 | 15 |
| Native, all in `finish` | 0.52 | 0.56 | 253.6 | 1 | 9 |
| ANGLE D3D11, in bands | 0.41 | 2.43 | 31.5 | 1 | 16 |
| ANGLE D3D11, all in `finish` | 0.43 | 0.46 | 31.6 | 1 | 8 |

- Decoding on the worker costs the playing scene nothing here: the frames
  before the upload are at the steady median, and the picture is ready in
  8 to 16 frames. What a frame pays is the upload: native, all at once, is one
  frame of about 250 ms; in bands the worst is about 40 ms (a frame or two
  over 16.7 ms, from the 64 MiB texture's first allocation or its mipmaps
  when the last band is in, not measured apart) and every other frame is
  1 to 3 ms. ANGLE takes the whole upload in 32 ms either way, so bands do
  not help it here.
- Repeats on native agreed: longest 37.5 to 40.5 ms in bands and 233 to 254 ms
  whole. This CPU decodes a 4096-square JPEG far faster than the T480 (100 to
  300 ms there), so the decode share is owed on the T480 (G-10).

## 2026-12-19: no frame over one budget while a 4096-square picture loads, RX 580 (LIGHTNING), G-10

Follow-up to the entry above, whose staged path had a longest frame of about
40 ms (native) and 32 ms (ANGLE D3D11), over two budgets at 60 Hz.

**Which part it was.** A temporary timer round each step with a `glFinish`
(so the GPU's share shows), native, at 8 MiB a frame: the texture's storage
call with no data took 20 microseconds (the driver defers the memory), each
8 MiB band took 20 to 80 ms, and the single `glGenerateMipmap` after the last
band took 60 to 90 ms. ANGLE: bands 4 to 19 ms, the mipmap call 25 to 58 ms.
So it was the mip call and the size of a band, not the allocation. (The
RX 580 was shared while this was taken; the order of the parts held across
runs, the figures moved.)

**The fix.** The mip chain is cut on the decoding thread (a 2x2 box filter
per level, `halve`), the texture is allocated with storage for every level
(`Gl::texture_2d_mipped`) and each level goes up in bands
(`Gl::upload_level_rows`), level by level, so `glGenerateMipmap` is gone from
a scene's pictures. `PICTURE_UPLOAD_BUDGET` goes from 8 MiB to 1 MiB: the
picture and its chain go up in about 100 frames, 1.7 s at 60 Hz. At 2 MiB
the longest frame was 11 to 17 ms and one run in three went over a budget;
at 0.5 MiB it was no better and the load took twice as long.

`strobe-bench --picture-load --size 1920x1080`, three runs each:

| Backend | Upload | Longest frame before | Longest frame after | Frames over 16.7 ms after |
|---|---|---:|---:|---:|
| Native | In bands (the app) | 37.5 to 40.5 ms | 13.1 to 13.7 ms | 0, 0, 0 |
| ANGLE D3D11 | In bands (the app) | 31.5 ms | 7.3 to 9.0 ms | 0, 0, 0 |

Median frame while loading is 0.9 to 1.0 ms against a steady 0.3 to 0.6.
Everything uploaded at once in `finish` (what a host that never stages does,
and what a synchronous `ScenePlayer::new` does) still takes one frame of
about 250 to 275 ms native and 17 to 34 ms ANGLE: the bytes are the same, the
frame is one. The T480's figure is owed (the decode share and a slower
upload both bite harder there). `a_staged_picture_carries_its_whole_mip_chain`
(`strobe-gfx/tests/render.rs`) checks a 64x32 picture staged in 3-row bands has
its 1x1 level equal to the picture's average; it skips where the machine has
no headless GL, and the same check was made by hand through the bench on
native and ANGLE here.

**T480 (UHD 620), supplied by its session, master d482184f, `--picture-load`
at 640x360, with the 8 MiB bands and `glGenerateMipmap`** (before this fix):

| Backend | Upload | Worst frame | Long frames | Frames loading |
|---|---|---:|---:|---:|
| Native | In bands | 47.29 ms | 8 | 21 |
| Native | All in `finish` | 33.42 ms | 1 | 14 |
| ANGLE D3D11 | In bands | 22.98 ms | 8 | n/a |
| ANGLE D3D11 | All in `finish` | 28.05 ms | 1 | n/a |

On native Intel the banded path was worse than the whole upload (47 against
33 ms), the same cause as on the RX 580: the bands were too big and the mip
call too long for one frame. The 1 MiB bands and CPU-cut mips were
**not run on the T480**; the worst frame there must come in under one budget
(16.7 ms), and that run is owed (G-10 stays open until it is made).

**Scene 19 on the T480 after #294** (half-resolution nebula, supplied by its
session): 27.02 -> 15.58 ms at 720p and 59.94 -> 34.39 ms at 1080p. 07 and 10 are
unchanged at their defaults.

`strobe-bench --set <name>=<value>` (repeatable; a dropdown takes its option
index) overrides scene controls for a run, so the lowest settings can be
timed: `--filter 10- --set steps=0 --set light_taps=0` is scene 10 at its
cheapest.

### Measured: `strobe-bench --deck` (2026-12-19, U-33, D975)

`strobe-bench --context window --gl <native|angle-d3d11> --size 1920x1080
--deck <live> --stage <staged> --mix 0.5` times the live scene alone against
the live scene, the staged scene and one compositor draw (300 frames after 60
untimed, a `glFinish` per frame; it writes `deck.md`). Radeon RX 580,
1920x1080, mean ms per frame (p95 in brackets):

| Pair (live / staged) | Backend | Live alone | Live + staged + mix | The deck adds |
|---|---|---:|---:|---:|
| 09-sdf-cathedral / 05-domain-warp | native GL 3.3 | 3.395 (4.576) | 4.143 (5.347) | 0.748 (1.22x) |
| 09-sdf-cathedral / 05-domain-warp | ANGLE d3d11 | 3.379 (4.658) | 4.702 (6.458) | 1.322 (1.39x) |
| 02-plasma-pulse / 03-kaleido-tunnel | native GL 3.3 | 0.247 (0.260) | 0.436 (0.560) | 0.189 (1.76x) |
| 02-plasma-pulse / 03-kaleido-tunnel | ANGLE d3d11 | 0.191 (0.244) | 0.371 (0.420) | 0.180 (1.94x) |

So the deck costs the staged scene's own cost plus a small fixed mix (the
cheap pair shows it: roughly 0.1 ms at 1080p), well inside a 16.7 ms frame on
this card. The T480 and an HD 4000 are still to run (`--size 1280x720`).

## 2026-12-19: which step is a long frame in `--picture-load` (G-10)

The T480 saw one frame of 505 to 514 ms in 2 of 7 banded runs, which then
loaded in 87 frames against 101 to 103 for the clean ones (about 86 bands of
1 MiB make the 85 MiB chain, so 87 frames means no frame spent waiting for the
decoder, and the other runs wait about 15). `--picture-load` now prints, for
each frame over 50 ms in `picture-load.md`, the frame number, the time of the
draw, `ready`, the staging call and `finish`, the final `glFinish`, whether any
picture was still pending when `finish` ran, and each staging step
(`join`, `alloc`, and each band with its level, rows, bytes and ms).

Changes in the staging path with it: a staging call no longer waits for the
decoder (it returns `false` until the decoder is done; only `finish` waits),
the band planner is a pure function (`next_band`) and a unit test plays it
against every ordering of decoder-done and frames, asserting no frame sends
over its budget plus one row and every texel of every level goes up exactly
once. On the RX 580 (native, 1920x1080) ten banded runs had no frame over
50 ms (longest 6.4 to 13.1 ms); the all-in-`finish` path shows its one
frame (260 to 405 ms, `pictures pending at finish: true`, in `finish`), as
expected. The T480's spike is not reproduced here; its trace is owed.

### Where the T480's frame-0 stall is not (G-10)

The T480's trace (10 native runs) put the 505 ms in `glFinish` on frame 0 of
two banded runs, before any staging call (the line says `stage -`), which is
why those lines have no join, alloc or band entries: staging had not run, and
the trace is not broken. The third spike was in the all-in-`finish` path
(`finish` 27 ms, `glFinish` 490 ms), which is its upload draining as on the
RX 580 (250 to 400 ms there) and expected. So the frame-0 stall is something
queued before the loop: `--picture-load` now times, with a `glFinish` after each,
`ScenePlayer::begin` for a scene with no picture (the program link alone) and
for the picture scene, and prints them as the "set-up" line of each run. If
the stall moves into a set-up figure, it is the driver's link or storage; if
it stays on frame 0 with set-up near zero, it is not ours to queue (a clock
state change: the spikes came with the 1.33 ms steady median, the slower GPU
clock). RX 580: set-up is 0.6 to 15 ms with `glFinish` after it 0.0 ms.

### Is the decode the 500 ms? (G-10)

The T480 still stalled on frame 0 (478 to 516 ms in `glFinish`, nothing
staged, set-up clean) in 6 of 20 native load passes and never on ANGLE. The
lead hypothesis is that the decoder, started right after `begin`, starves the
driver's worker thread on a 4-core laptop. Checked: nothing here is
multi-threaded (`Cargo.lock` has no `rayon`; the `image` crate's JPEG and PNG
decoders and the mip cut run on the one decoder thread). Two switches test it:
`--decode-low-priority` runs the decoder at below-normal Windows thread
priority (`strobe_diag::threads::lower_current_priority`, one unsafe leaf in
`native.rs`; the app now does this for every scene's decoder), and
`--decode-delay N` makes the decoder wait N frames before it starts. If the
frame-0 stall moves with the delay, the decode causes it; if low priority
removes it, the cause is CPU contention; if neither changes it, it is not the
decoder and the stall is the driver's own.

### Frame 0 on the swap, and a warm-up (G-10)

T480 results on the decoder switches (10 native runs each): plain 3 of 10
spiked, `--decode-low-priority` 5 of 10, `--decode-delay 30` 6 of 10 with the
stall still on frame 0. So it is neither CPU contention nor the decode start: it
is the Intel native driver's deferred first-use work, about 480 to 530 ms, all in
`glFinish`, never on ANGLE. A second instance in the all-in-`finish` path: the
frame after the whole upload (the new texture's first use) sometimes waits
about 500 ms after a 27 to 29 ms `finish`. The low-priority decoder stays: it
shows no benefit and no harm in these counts (5 against 3 of 10 is inside the
spread of 10 runs), it only gives the cores to the frame loop and the driver, and
nothing else changes.

Two more switches for the T480 to run, `--picture-load --context window`:

- `--present` ends each frame with the window's swap and no `glFinish`
  (`offscreen::run_window_presenting`), the app's real frame path, timed
  frame to frame; `--picture-load` also draws the new scene for 30 frames after
  the load, so the first use of the picture is a frame of its own ("The new
  scene's first 30 frames after the load: longest ...").
- `--warm-up` draws a 1x1 scene after `begin` and reads a pixel back, and draws one
  frame of the new scene right after `finish`, each timed apart in the set-up
  line, to see whether the driver's deferred work moves there. If it does, the
  stall cannot be kept off the render thread (the driver does it on the
  context's own thread); it can only be moved to a moment that costs less,
  such as the load's first frame behind the playing scene.

RX 580 (native, 1920x1080): `--present` ends the same runs with no band frame
over 8 ms (a frame is 0.07 to 0.20 ms with no drain); the banded run once showed
a 109 ms frame on the new scene's second frame (the first use of the new scene,
not seen in the other two); `--warm-up` moves the new scene's first-use cost into
a "warm frame" of 17.8 ms. The T480 figures are owed.

## Screen-reader support (D999, U-10)

AccessKit's platform adapter (`egui-winit`'s `accesskit` feature) is on.
LIGHTNING, Windows 10, release-fast, `--scene 01-aurora-gradient --audio
synthetic --no-prerender`, the control window maximised, 60 s of the app's
own perf log (control window = the "control" figures in its `perf:` line),
the first window of each run:

| Build | Binary | Control redraw (layout / paint) | Working set | Private |
|---|---:|---:|---:|---:|
| Before (master 141c8812) | 26 077 696 B | 1.37 ms (0.66 / 0.60) | 149 MiB | 133 MiB |
| After, no screen reader | 26 391 040 B (+313 344 B, +1.2%) | 1.69 ms (1.01 / 0.57) | 151 MiB | 134 MiB |
| After, a UI Automation client walking the whole tree twice a second | same | 1.41 ms (0.84 / 0.47) | 128 MiB | 132 MiB |

The three redraw figures differ by less than the run-to-run noise on this
machine (the second 60 s window of the client run read 1.35 ms, and
earlier idle runs of the old binary read 1.77 to 1.92 ms): with no client
connected egui builds no tree, so the adapter adds a binary that is 1.2%
larger and nothing measurable per frame. Connected, a client walking all
229 elements about 200 times in 105 s did not move the control window's
cost, and frames stayed at 59.0 fps with 0 missed refreshes. The working
set is within a few MiB either way (it moves with the allocator, not with
the adapter). Not measured: a real screen reader (Narrator, NVDA), the
T480 or any other OS.

## Wanted

- [x] A real-GPU run on the T480: native vs ANGLE, 32F vs 16F, 720p and
  1440p (2026-10-09, above). This machine has no discrete GPU.
- [x] Render-scale sweep (1.0 / 0.75 / 0.5): `--scales` (D496), run on
  the GTX 1080 Ti (2026-10-26, above).
- [x] The same sweep on the T480 (2026-10-27, above): every scene pays for
  its pixels there, 22% to 73% saved at half scale.
- [ ] The same sweep on llvmpipe.

## 2026-12-20: the list of senders against the fixed ones (D1079, M-06)

On LIGHTNING, a shared machine (load 1 to 100% from other work), `release-fast`
of `dae97385` against this branch, `--scene 09`, synthetic audio, 1280x720
shared size, one receiver process per sender. Strobe's CPU time over 15 s, as a
percent of one core, three runs in order:

| Senders (flags) | before | after |
|---|---|---|
| none | 91.9, 35.5, 47.1 | 30.8, 38.8, 35.4 |
| NDI | 31.6, 61.2, 46.5 | 41.9, 42.2, 40.5 |
| Spout + NDI | 57.4, 81.2, 80.5 | 66.8, 76.4, 67.1 |
| Spout + clean Spout + NDI | 72.5, 77.4, 81.0 | 83.4, 73.2, 61.0 |

No difference outside the noise. Five senders from a saved list at once
(Spout full and clean, NDI full capped at 30, NDI clean, a second NDI full)
delivered 58.6, 58.6, 30.0, 59.0 and 59.0 fps to their receivers. Taken on a
loaded machine: repeat on a quiet one and on the T480 before quoting a number.


## 2026-12-20: sound in an NDI stream (D1100 to D1102, M-06)

On an RX 580 desktop, with no rustc running, `strobe-bench --share --size 1920x1080`
built from `origin/master` against the branch, two runs each:

| Path | before CPU mean (ms) | after CPU mean (ms) |
|---|---:|---:|
| NDI: UYVY pack + asynchronous readback | 0.377 | 0.385 |
| Spout, fixed 1280x720 | 0.002 | 0.002 |
| Blackout | 0.001 | 0.001 |

The only change on the picture's path is one `u64` the readback ring carries
with each picture (the timecode, D1101), so a send with sound off costs what it
did. The sound's own cost, measured with a real `NdiSender` and receiver in one
process at 1280x720 and 60 fps: `send_audio` 40 us at the median, 62 us at
the 99th percentile, 86 us at the worst of about 480 sends, on the frame
thread; while no receiver is connected or the switch is off, the audio callback
does one atomic load and nothing else. Not measured: the ThinkPad T480, and a
real input device's callback.

## 2026-12-21: the library's slowest scenes (D1151, D1152)

`strobe-bench --context window --frames 15 --warmup 8 --filter <scene>-`, the old scene and the new one
interleaved in alternating order, 8 to 24 rounds each, the lowest mean of each. An RX 580 desktop
shared with other builds and measurements, so read the ratios, not the
milliseconds; about 0.4 ms of each figure is the bench's fixed cost, which hides part
of the gain.

| Scene | 1080p native, before -> after (ms) | Ratio | 720p native | 1080p ANGLE D3D11 | llvmpipe 640x360 |
|---|---:|---:|---:|---:|---:|
| 19-vr-orbital-nebula | 3.21 -> 2.04 | 0.64 | 0.85 | 0.67 | 0.87 |
| 20-vr-gyroid-temple | 3.36 -> 2.57 | 0.76 | 0.78 | 0.69 | 0.70 |
| 21-vr-laser-hall | 3.23 -> 2.04 | 0.63 | 0.67 | 0.90 | 0.48 |
| 22-vr-aurora-fjord | 3.70 -> 2.74 | 0.74 | 0.79 | 0.79 | 0.58 |
| 29-cymatic-macro (ripples) | 1.70 -> 1.46 | 0.86 | 0.97 | 1.08 | 0.78 |

CPU time of a whole D3D11 run at 64x36, nearly all of it the shader compile
(before -> after, lowest of three): 19 0.97 -> 1.17 s, 20 0.20 -> 0.33, 21
0.25 -> 0.28, 22 0.59 -> 0.39, 29 7.59 -> 3.95.

Largest difference in any channel from the old frame, over seven times, every
control's extremes and combinations of them, on native GL, D3D11 and a
lopsided headset view: 19 8/255, 21 3, 22 1, 29 4. Scene 20's differences are single
pixels on rims and vein edges, up to 194 (D1152).

The ThinkPad T480 was measured afterwards, before and after with one binary
(under Results, "before and after #391"). In an earlier run, before this change,
its means at 1080p were
36.6 (19), 28.4 (20), 31.1 (21), 36.6 (22) and 20.3 ms (29), and at 720p 16.3,
12.8, 13.8, 16.3 and 8.9.

## 2026-12-23: controls that react (D1219)

`cargo run --release -p strobe-scene --example reactions-cost` on an RX 580
desktop: a bank of forty `slider smooth` controls stepped a million times, the
lowest of seven rounds, CPU time for one frame. The sources are a band, a beat
and an LFO in turn.

| Reacting | ns a frame |
|---|---:|
| the same bank on `origin/master` | 136 |
| none | 137 |
| 1 | 170 |
| 40 | 772 |

Forty reactions are 0.005 % of a 60 fps frame. No frame allocates
(`react::tests::a_frame_of_forty_reactions_allocates_nothing`), and none asks
the driver anything. Not measured: the ThinkPad T480.

## 2026-12-27: reactions that step along (D1358)

The same bank and command as D1219 above, on TORNADO (Ryzen 9 3900X, GTX 1080
Ti), in use: before and after in turn, two runs each, the lowest of seven
rounds, CPU time for one frame.

| Reacting | Before, ns a frame | After, ns a frame |
|---|---:|---:|
| none | 172 / 170 | 170 / 168 |
| 1 | 232 / 229 | 220 / 225 |
| 40 | 1067 / 1067 | 1167 / 1168 |
| 40, all stepping along | - | 2003 / 1946 |

A bank with no reactions costs what it did. Forty stepping are 2 µs, 0.012 % of
a 60 fps frame. Compare within this table only: D1219's runs were on another
machine. Not measured: the ThinkPad T480.

## 2026-12-23: palettes on the output (D1271)

`strobe-bench --context window --gl native --size 1920x1080 --post` on an RX 580
desktop shared with other builds: the post stage on a still gradient, 1000
frames a row, `origin/master` and the branch in turn, the lowest of three runs
each.

| Row | Before | After |
|---|---:|---:|
| Neutral, no palette (skipped) | 0 | 0 |
| Invert alone | 0.069 ms | 0.064 ms |
| A palette alone | - | 0.100 ms |
| Every pixel control | 0.116 ms | 0.120 ms |
| Every pixel control and a palette | - | 0.144 ms |

With no palette the stage does what it did, within the runs' spread (0.069 to
0.072 and 0.064 to 0.081 for Invert), and at neutral the pass is still not run.
A palette's 0.1 ms is 0.6 % of a 60 fps frame. Not measured: ANGLE, the ThinkPad T480 and an
HD 4000 (U-37).

The scene library (`--size 1280x720 --frames 30 --warmup 20`, old and new in
turn scene by scene, lowest mean of six each) sums to 28.46 ms before and
28.72 ms after over its 29 scenes, with 11 scenes slower, 13 faster and 5 the
same: the spread of a shared machine, as the library's timings do not include
the output stage.

## 2026-12-23: the staged deck's blend modes (U-36, D1325)

`strobe-bench --context window --gl <native|angle-d3d11> --size 1920x1080
--deck 02-plasma --stage 03-kaleido --mix 0.5`, before (`bbbbe806`) and after,
the two binaries in turn, on an RX 580 desktop at 1080p. The cheap pair, so the
mix is not lost in the scenes. Mean ms a frame (p95 in brackets), a `glFinish`
per frame.

**The machine was compiling other work throughout.** Single runs moved by up to
ninety times, so each figure is the run with the lowest mean, of 5 on native
(one of the after runs timed out) and 10 on ANGLE. The native figures agree with
the quiet ones of 2026-12-19 above (0.247 and 0.436).

| Row | Native, before | Native, after | ANGLE D3D11, before | ANGLE D3D11, after |
|---|---:|---:|---:|---:|
| Live scene alone | 0.213 (0.249) | 0.223 (0.258) | 0.195 (0.231) | 0.197 (0.226) |
| Live + staged, Mix | 0.454 (0.604) | 0.391 (0.422) | 0.379 (0.433) | 0.390 (0.410) |
| Screen | | 0.534 (0.938) | | 0.424 (0.588) |
| Add | | 0.427 (0.666) | | 0.495 (1.039) |
| Multiply | | 0.391 (0.409) | | 0.570 (1.201) |
| Mask | | 0.398 (0.441) | | 0.421 (0.624) |

Mix costs what it did. The other four run one program with different numbers in
it, so what differs between them here is the noise (their p95 says so): native
Multiply and Mask, the quietest rows, cost what Mix costs. Not measured: the
ThinkPad T480, and a quiet machine.

## 2026-12-24: pause (D1342)

A running scene takes the same path as before: one flag is read, and the
advance is the same call. `cargo run --release -p strobe-bench -- --size
1280x720` on llvmpipe in a cloud container, master at bbbbe80 against the
branch: all 30 PNGs byte-identical; mean frame times differ by up to 22 % in
both directions, which is this machine's noise. The bench does not run the
app's frame loop. The pause button under the preview is one more icon button with a tooltip:
a steady Perform frame makes 15 more allocations (974..983 on master at
aa62ddf, 989..998 with it), so its ceiling (D800) went from 990 to 1005. The
Editor state, added since, pays the same (1159..1168 without the button,
1174..1183 with it): 1170 to 1190.
Not measured: any real GPU.

## Scene audio and fixed Cymatic views (2026-12-27)

Windows, GTX 1080 Ti, native GL 3.3, 1280x720, 90 warmup and 60 timed
frames, synthetic audio, per-pass programs. Measured separately before and
after the shader edits; one run each, so the small differences are noisy.
The benchmark does not apply startup reaction presets and therefore does not
measure their runtime cost.

| Scene | Before mean | After mean | Change |
|---|---:|---:|---:|
| 12-silicon-atlas | 1.14 ms | 1.04 ms | -0.10 ms |
| 29-cymatic-macro (ripples) | 0.73 ms | 0.64 ms | -0.09 ms |

All five Cymatic views also compiled and rendered at 320x180, each producing
a different image. These timings do not measure the other views or real audio.

## Voronoi Glass: calm response and faux depth (2026-12-27)

GTX 1080 Ti, Windows native GL 3.3, 1280x720, 90 warmup and 60 timed
frames, while Strobe was open. Single runs: the original shader was 0.32 ms
mean (p95 0.57 ms); the calmer intermediate was 0.45 ms (p95 1.27 ms);
the controls and faux depth were 0.42 ms (p95 1.08 ms), a -0.03 ms mean
change against that intermediate, or +0.10 ms against the original. The
small timing differences are noisy with the live app sharing the GPU. The
bench does not apply startup control reactions. A 120-frame synthetic
sequence contained no pixels with all RGB channels over 0.9, but is not a
flash-safety certification or a test against the owner's music.

Scale control follow-up, same GPU and settings with Strobe open: 0.39 ms
mean before and 0.36 ms after (-0.03 ms); these single runs are noisy. The
0.5 and 2.0 scale extremes both rendered at 320x180.

Lighting, colour and automated-pan follow-up, same GPU and settings: mean
0.36 ms before and 0.36 ms after, p95 0.76 and 0.81 ms respectively. The
bench does not apply the new pan reaction. A combined rotation, softness,
colour-range and light-angle extreme also rendered at 640x360.

Review follow-up: the border search reaches as far as the glint and bevel read,
and the spin of 17-blacklight-carpet and the stems of 14-electric-bloom are
integrated in their clocks. Same GPU and size, 600 timed frames, median of three
interleaved runs, with Strobe open and a build running, so differences this
small are noise:

| Scene | Before mean | After mean |
|---|---|---|
| 04-voronoi-glass | 0.47 ms | 0.50 ms |
| 14-electric-bloom | 0.74 ms | 0.82 ms |
| 17-blacklight-carpet | 0.71 ms | 0.72 ms |

Not measured: any low-end GPU.

## Aether of Escha beside its neighbours (2026-12-27)

`strobe-bench --context window --size 1280x720 --frames 300 --warmup 300`, one run
each, on TORNADO (GTX 1080 Ti) with other work running. Mean and p95, ms a frame:

| Scene | Native | ANGLE (D3D11) |
|---|---:|---:|
| 06-feedback-trails | 0.11 / 0.19 | 0.08 / 0.12 |
| 07-reaction-diffusion | 0.23 / 0.35 | 0.18 / 0.21 |
| 25-ink-bloom | 0.30 / 0.37 | 0.28 / 0.40 |
| 29-cymatic-macro | 0.34 / 0.49 | 0.30 / 0.40 |
| 30-aether-of-escha | 0.48 / 0.64 | 0.40 / 0.52 |

Its fluid is a fixed 1280x720 full-precision pass, so render scale lightens only the
picture. Ten hours into its clock it still moves and costs the same (0.46 ms). Its
author measured 0.80 ms native and 0.72 ms on ANGLE on an RX 6600.

Not measured: any low-end GPU.

## 2026-12-27: the Assistant tab (D1360)

The Editor's side panel has a fifth tab. A steady Editor frame on the
Controls tab makes 16 more allocations for it (1174..1183 without the tab,
1190..1199 with it, the tab's own label, tooltip and cell), so that state's
ceiling (D800) went from 1190 to 1206. The other four states are unchanged:
the tab is not drawn away from the Editor. The panel itself is drawn only on
its tab, and with nothing in flight its once-a-frame tick allocates nothing
(`a_hidden_panel_with_no_turn_does_no_work`). Measured in a debug test
build on Windows; no GPU and no frame times are involved.

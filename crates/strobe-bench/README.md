# strobe-bench

The performance baseline and the way to see a renderer change without a
window. `strobe-bench` renders every scene folder in a library (by default
`scenes/`), times each one, and writes a PNG per scene, a contact sheet and a
`results.md` table. Frames are a pure function of time (fixed `dt`, the
synthetic 120 BPM audio from `strobe_scene::synthetic`), so two runs on one
machine produce identical images, which makes the PNGs usable as a visual
regression check.

## Role in the workspace

- **Depends on:** `strobe-gfx` (contexts and the scene player),
  `strobe-scene` (loading, controls, the synthetic audio) and `strobe-diag`
  (the stderr log), plus `clap`, `anyhow` and `image`. The window context is `strobe_gfx::offscreen`, so it
  needs no `winit` of its own.
- **Depended on by:** nothing. It is a binary; `cargo xtask bench` wraps it and
  CI runs it.
- **Does not:** run scripts, capture audio or swap a window. Scenes render
  into the player's offscreen targets, so a scene whose shader needs a
  script-created uniform does not compile here (D62). `syn_Spectrum` and
  `syn_LevelTrail` come from the synthetic 120 BPM track at the app's sizes,
  uploaded inside each timed frame (D496).

## Main types / entry points

This is a binary (`src/main.rs`). The pieces worth knowing:

| Item | What |
|---|---|
| `Cli` (clap) | The flags below. |
| `run` | The per-scene loop used by both context modes: load and compile (timed), untimed warm-up, timed frames each followed by `glFinish`, PNG readback. |
| `strobe_gfx::offscreen::run` | Picks headless or window (D70-D72) and runs the same job on either: one hidden winit window through `WindowedContext`, inside the event loop. Shared with `strobe-autocontrol` (D140). |

## Usage

```bash
cargo run --release -p strobe-bench -- --size 1280x720
cargo xtask bench -- --size 1280x720      # the same, via the xtask alias
```

Every flag is defined in the clap `Cli`:

| Flag | Default | Meaning |
|---|---|---|
| `--library <dir>` | `scenes` | Folder of scene folders. |
| `--size WxH` | `640x360` | Render resolution, each edge 1 to 16384. |
| `--frames <n>` | `60` | Timed frames per scene, at least 1. |
| `--warmup <n>` | `90` | Untimed frames first, so feedback scenes have history. |
| `--scales <list>` | `1` | Render scales to time every scene at, comma-separated fractions of `--size` (`1,0.75,0.5`). The first gives the frames, the contact sheet and the main table; with more than one, `results.md` adds each scene's mean frame time per scale (D496). |
| `--start <seconds>` | `2.0` | Scene time at the first frame. |
| `--context auto\|headless\|window` | `auto` | An EGL device with no window system, one hidden window, or headless if a device exists and the window otherwise. |
| `--gl auto\|native\|angle\|angle-d3d11\|angle-vulkan\|angle-gl\|angle-metal` | `auto` | Backend for `--context window`; `angle-*` names ANGLE's backend too (D485). |
| `--show-window` | off | Start with the tiny off-screen window instead of a hidden one. |
| `--window-size WxH` | `16x16` | Window contexts: the stand-in window's client size. Renders never depend on it; it is a bisection tool for drivers that draw black above some size (D296). Windows caps it at about the screen size; the report's context line gives the size the window got. |
| `--probe` | off | Instead of benchmarking, clear, draw into and read back targets at a ladder of sizes plus `--size`, and print the viewport the driver keeps. Writes `probe.md` (D296). |
| `--share` | off | Instead of benchmarking, time preparing a `--size` picture for Spout and NDI (a fixed-size draw, blackout, the UYVY pack and its asynchronous readback) against the first cut's synchronous readback, and check the NDI ring's pacing at 60 Hz. Writes `share.md` (D573). |
| `--readback` | off | Instead of benchmarking, check the `textureFinalPass` readback on this context (latency, cost, a busy GPU, a resize, a lost context). Writes `readback.md` (D245). |
| `--set NAME=VALUE` | none | Override a scene control for the run, in its own units (repeatable; a dropdown takes its index, a colour `r:g:b`): `--set steps=0 --set light_taps=0`. A scene without the control is left alone, with a warning. |
| `--picture-load` | off | Instead of benchmarking, play a cheap scene while a scene naming a 4096-square JPEG loads behind it, once in bands (`stage_pictures`) and once whole in `finish`, and time each frame. Writes `picture-load.md` (G-10). |
| `--decode-delay <frames>`, `--present`, `--warm-up`, `--decode-low-priority` | off | With `--picture-load`: delay the decode, end frames with the window's swap as the app does, time the driver's first-use work apart, or decode at below-normal priority (Windows) (G-10). |
| `--cache` | off | Instead of benchmarking, load the library twice with the on-disk program cache, cold then warm, and report each total. Writes `cache.md` (G-14). |
| `--floor` | off | Instead of benchmarking, time what a frame costs before any scene work, with a one-colour scene: the driver round trip, the audio textures' upload, the picture's size and the per-frame `glFinish`, as rows and a split. Writes `floor.md` (G-16, D933). |
| `--post` | off | Instead of benchmarking, time the output post stage (the meta controls) at `--size`: skipped at neutral, invert alone, a palette alone, every pixel control at once, and with a palette as well. Writes `post.md` (C-01). |
| `--deck <scene>` with `--stage <scene>` and `--mix` (0.5) | Instead of benchmarking, time the staged deck at `--size`: the live scene alone against it plus the staged scene and the compositor's mix, then the same in each blend mode. Writes `deck.md` (U-32, U-33, U-36). |
| `--meta <pairs>` | none | Meta control values each saved frame is drawn through, `name=value` pairs joined by commas, a colour as three values joined by `:` (`hue=0.75,low_color=1:0:0`), in the stored `0..1` range (D578), and `palette=<name>` for a built-in palette (D1270). Only the PNG goes through the meta stage; the timings and the all-black check use the scene's own frame. |
| `--api desktop\|gles` | unset | Dialect for headless (desktop by default). In window mode the backend decides, and a contradiction with `--gl` is an error (D72). |
| `--full` | off | RGBA32F instead of the default RGBA16F for `FLOAT` passes. |
| `--shared` | off | One shared program per scene with a `PASSINDEX` uniform, instead of one specialised program per pass. |
| `--sequence` | off | Save every timed frame as `sequence/<scene>/NNNNNN.png` under `--out`, 1/60 s apart. |
| `--filter <text>` | none | Only scenes whose folder name contains the text. |
| `--out <dir>` | `target/bench` | Output folder: `<scene>.png`, `contact-sheet.png`, `results.md`; or the one report a mode writes (`probe.md`, `post.md`, `share.md`, `readback.md`). |

`--probe`, `--floor`, `--picture-load`, `--post`, `--deck`, `--share`, `--cache` and `--readback` are modes: at most one at a time.

Environment: `STROBE_LOG` filters the renderer's log lines on stderr;
`STROBE_GL_DEBUG=1` shows the driver's own messages; `STROBE_GL_TRACE=1` records
the framebuffer, viewport and size of every bind, clear, draw, blit and read, and
prints the distinct set at the end (D296, [`DEBUGGING.md`](../../docs/DEBUGGING.md)).
`STROBE_REQUIRE_HEADLESS_GL` is read by tests, not by this binary.

On a Windows laptop whose driver exposes no EGL devices (the T480's Intel UHD
620):

```powershell
cargo run --release -p strobe-bench -- --context window --size 1280x720
# ANGLE's DLLs are fetched by the build when missing (D498)
cargo run --release -p strobe-bench -- --context window --gl angle --size 1280x720
```

Use a different `--out` per run to keep the frames side by side. CI runs the
bench twice (desktop and `--api gles`) at 640x360 and uploads both output
folders as artifacts (D56). Numbers and method are in
[`BENCHMARKS.md`](../../docs/BENCHMARKS.md).

## Testing

Running it is the main test:

```bash
apt-get install -y libegl1 libegl-mesa0 mesa-utils      # headless Mesa llvmpipe
cargo run --release -p strobe-bench -- --size 640x360 --frames 10 --warmup 60
cargo run --release -p strobe-bench -- --size 640x360 --frames 10 --warmup 60 --api gles
```

Open `target/bench/contact-sheet.png` to check the visuals. Frames are a pure
function of time (fixed `dt`, synthetic 120 BPM audio), so two runs give
identical images. `--api gles` compiles every scene in the GLSL ES dialect that
the ANGLE path uses. On a machine with
no GPU the context is llvmpipe: the timings are CPU rasterisation, but the
ranking between scenes and the before/after delta of a change are meaningful.
`cargo test -p strobe-bench` runs the unit tests: the argument parsing, the
p95, the exit verdict (a scene failing at any `--scales` scale, no scene at
all, a context that drew nothing) and the readback checks' verdicts, plus two
on a headless context (an earlier scene's GL error does not fail the next; the
probe's start state is read before its rows). Those skip without EGL unless
`STROBE_REQUIRE_HEADLESS_GL` is set.

## Design notes

- **A window context rather than a different GL path** (D70): the bench
  measures the same native (WGL) and ANGLE contexts the show runs on. The
  window owns a context and nothing else; nothing is ever swapped. The code
  is `strobe_gfx::offscreen` since D140, shared with `strobe-autocontrol`;
  the bench's flags and output did not change, and `--context window` writes
  PNGs byte-identical to `--context headless` (checked under Xvfb).
- **Hidden window first, tiny off-screen window as the fallback** (D71).
- **`--api` is optional** (D72), because in window mode the backend decides
  the dialect.
- **Float passes default to RGBA16F** (D13) and **per-pass programs stay the
  default** (D14), both from bench runs on the T480; `--full` and `--shared`
  exist to re-measure the alternatives.
- **Original scenes** (D10): the library being timed is `scenes/`, written to
  span five load tiers.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- Real-GPU numbers are in [`BENCHMARKS.md`](../../docs/BENCHMARKS.md): the
  T480 (Intel UHD 620, native and ANGLE, 720p and 1440p), the AMD
  desktop's RX 580, TORNADO's GTX 1080 Ti (ANGLE's backends included) and
  the venue mini-PC's Vega 3. The other baseline is llvmpipe in a cloud
  container. `--scales 1,0.75,0.5` adds a render-scale sweep table (D496).
- **A failed scene fails the run.** A scene that fails to compile, raises
  a GL error or cannot save its frame, at the first scale or any other
  `--scales` scale, is printed as `FAILED`, recorded in `results.md` and
  left out of the contact sheet. After every frame and the report are
  written, the process exits non-zero with `N of M scenes failed: <names>`,
  which is what fails CI's bench step (D56). A run that benchmarks no scene
  fails too.
- No scripts run, by design (D239): `11-script-orbits` renders as a still
  with default controls, and `results.md` says so and marks such scenes
  `*`; `cargo xtask corpus` runs scripts. The audio textures come from the
  synthetic track, not a microphone, so frames stay a pure function of time.
- Not built for macOS yet: `strobe-gfx` has no CGL provider (D55; backlog
  G-07).
- The T480's floor (`--floor`, 0.5 to 1.1 ms) and the five library scenes its
  October sweep lacked are measured (2026-12-21,
  [`BENCHMARKS.md`](../../docs/BENCHMARKS.md)); left there is `cargo xtask
  perfrun` at the desk (backlog G-16). Scene 07 has `sim_steps` and costs
  2.3 ms there.

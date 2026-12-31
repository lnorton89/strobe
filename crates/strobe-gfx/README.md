# strobe-gfx

The GL renderer, and the crate that holds almost all of the workspace's
`unsafe` (the rest is one file in `strobe-diag` and two in `strobe-output`). It creates GL contexts (native OpenGL
3.3 core, ANGLE/GLES 3.0 through EGL, or a headless EGL device), wraps every
GL call in a safe function, and runs a loaded scene: it compiles one program
per pass, owns the render targets, renders every pass each frame, and blits
the result to a window. It also measures GPU time and turns that into an
adaptive render scale.

## Role in the workspace

- **Depends on:** `strobe-scene` (what to render, and the shader text),
  `glow` (bindings), `glutin` / `glutin-winit` / `winit` /
  `raw-window-handle` (context and window creation), `image` (scene image
  files), `log`, `thiserror`, and, behind the `xr` feature, `openxr` and
  (on Windows) `windows-sys`; the browser build adds `web-sys`. It uses only the `log` facade, so it does not
  depend on `strobe-diag`.
- **Depended on by:** `strobe-app`, `strobe-bench`, `strobe-autocontrol`,
  `strobe-forge` and `strobe-web` (without its `native` feature, which holds glutin, winit and
  context creation, so the browser build takes only the GL boundary and the
  player, D524); `strobe-shadertoy` uses it as a dev-dependency.
- **Build script:** on a Windows host building for Windows, `build.rs` puts
  the pinned ANGLE DLLs beside the executables when they are missing, by
  running the hash-checked `scripts/fetch-angle.ps1` with `-Destination`.
  It skips under `CI` (the release workflow fetches explicitly) or with
  `STROBE_NO_ANGLE_FETCH` set, and a failed fetch is a warning (D498)
  unless `STROBE_REQUIRE_ANGLE` is set, which makes it fail the build
  (D544).
- **Does not:** know about audio capture, scripts or playlists. It renders a
  scene given a `FrameInputs` (time, audio scalars, a `ControlBank`, mouse)
  and, optionally, `AudioTextures` (plain `[f32; 4]` slices) and script
  uniform values. Producing those values is the app's job.

## The unsafe boundary

This rule comes from [`CONTRIBUTING.md`](../../CONTRIBUTING.md) and is checked by
`strobe-conventions`:

- `unsafe` lives only in `crates/strobe-gfx/src/gl/` (the other permitted places are `crates/strobe-diag/src/native.rs` and
  the two Spout files in `crates/strobe-output/src/`).
- One named, private, **safe** function per unsafe operation. The `unsafe`
  block holds that one call and nothing else; argument checks and
  conversions happen outside it.
- Every block carries a `// SAFETY:` comment stating the real reasoning. For
  GL calls that is the current-context invariant (`Gl` is built only by
  `gl::context` / `gl::window`, right after making a context current, and
  `Gl` is `!Send`) plus, for pointer-taking calls, the checked slice length.
  Clippy's `undocumented_unsafe_blocks` enforces the comment.
- Every GL object has an owning type with a `Drop` (`Program`, `Texture`,
  `Framebuffer`, `VertexArray`, `Shader`, `TimerQuery`). A lost context sets
  a shared flag so these skip their deletes (D66).
- No `pub unsafe fn`, and no `unsafe` in tests.
- Need a new GL call? Add a leaf wrapper in `src/gl/mod.rs` next to its
  siblings. Do not call `glow` methods from anywhere else.

Per-frame paths do not allocate or ask the driver: uniform locations and
sampler units are resolved when a program links, and capabilities are decided
once in `Caps`. The one deliberate exception is `GpuTimer`, whose whole job
is a non-blocking timer-query read (D64).

## Main types / entry points

| Item | What |
|---|---|
| `gl::Gl` | The safe GL handle: one wrapper per call, `!Send`, cloneable. Also `reset_status()` and `mark_lost()` for context-loss handling. |
| `Headless`, `Api` | A surfaceless EGL device context (`Api::DesktopCore33` or `Api::Gles30`). Used by tests, CI and the bench on Linux with Mesa. |
| `WindowedContext`, `SwapWindow` | One GL context drawing to several winit windows (the app's control and output windows). `make_current`, `swap_buffers`, `set_vsync`, `resize`. |
| `Backend`, `GlChoice` | `Native` or `Angle`; `GlChoice::Auto` tries native then ANGLE, `Only(backend)` forces one. `WindowedContext::robust()` says whether a robust context was granted. |
| `gl::angle` | ANGLE's backend (D3D11, Vulkan, GL, Metal) from `--gl angle-*`: `choose_from_args`, the first call in each binary's `main`, sets `ANGLE_DEFAULT_PLATFORM`, and `check_renderer` fails a context that started on another backend (D485). |
| `offscreen::run`, `Request`, `ContextMode` | A context for work that draws nothing: an EGL device if the machine has one, else one hidden window (hidden, then tiny off-screen). Calls a job with `&Gl`, `&Caps` and a description and returns its value. Main thread, once per process. Used by `strobe-bench` and `strobe-autocontrol` (D140). |
| `Caps` | Dialect, 1D-texture support and float-render support, decided once per context. `FloatPrecision` (`Half` default, `Full`). |
| `ScenePlayer` | `new` / `with_extras` compile a `SceneFolder`; `render(&FrameInputs)`, `upload_audio`, `set_script_uniforms`, `resize`, `present`, `read_output`, `enable_final_pass_readback` / `final_pass_pixels`. |
| `Compositor`, `Blend`, `Layer` (`compositor`) | Two finished frames into one: a transition's blend (D154), and the staged deck's Screen, Add, Multiply or Mask in one branchless program that `prepare_layers` builds when a scene is staged (D1325). |
| `Post`, `PostError` (`post`) | The output post stage (D180), in Synesthesia's order and methods since D578: the mirrors, Limit Colors, Strobe's palette (D1271), invert, HSV hue and saturation, contrast, gamma, brightness and master in **one program compiled once**, applied to the finished frame (after the compositor). `apply(&mut self, src, &MetaValues)` does **nothing** and returns `false` when every value is neutral; otherwise one full-screen pass into its own target (`output_texture`, `present`, `read_output`). `render` always runs the program (tests). `ScenePlayer::set_fill` feeds the Fit or Fill meta control to `_Fit_or_Fill`. |
| `assets` (`AssetProblem`, `MediaRequest`) | CPU-side decoding with no GL: cube map faces from six files or a strip/cross picture (`load_cubemap`, D185, or from bytes, `cubemap_from_bytes`, D564), and the `syn_Media` decoder thread (`spawn_decoder`, D186). The browser sandbox swaps them in from pictures the page holds with `ScenePlayer::replace_image`, `replace_cubemap` and `replace_media_still` (D554, D564). `ScenePlayer::take_asset_problems()` hands back what failed to load so the host can report it; the scene runs on with a black cube or black media. |
| `ScenePlayer::set_media`, `finish_media_loading` | Show a user-chosen picture or folder behind `syn_Media` (decoded off the frame thread, one upload per frame at most, swapped in when its first picture lands); `finish_media_loading` blocks until done, for tests and the bench only. |
| `live` (`LiveSources`, `Mailbox`, `install`) | Live sources behind `syn_Media` (D528, D575): a media request for `camera:<name>`, `spout:<name>` or `ndi:<name>` asks the `LiveSources` the host installed once for that source's one-picture mailbox, and the newest picture is uploaded into one reused texture at most once a frame, `syn_MediaType` 3. Without a host it reads black and says so once. |
| `readback::FinalPassReader` | The asynchronous 64x36 final-pass readback behind `textureFinalPass` (D162): a chain of 2:1 blits, a ring of three pixel-pack buffers with fences, the oldest collected only when already signalled. Two frames late, never a stall, nothing queried with `glGet*`. Off unless asked for. |
| `share::ShareStage`, `share::Want` | The picture prepared for Spout and NDI (D573): `prepare(source, want)` returns the texture to share (the source itself at its own size, else one scaled draw into the stage's target, or black), and with `want.pixels` packs UYVY 4:2:2 (BT.709 limited, one pair per texel, rows top first) on the GPU and reads it back through a three-buffer fenced ring; `take_pixels` hands over the newest frame, `take_tagged` with the `want.tag` the read began with (the senders that were due, D1076), and `captures` counts packs. Allocates only when a size changes. |
| `gl::Buffer`, `gl::Fence` | Owning wrappers for pixel-pack buffers and sync objects; `Drop` skips the delete on a lost context. `Gl::shader_compiles()` counts compiles, so a test can prove none happen mid-show (D161). |
| `Options` | `specialise_passes` (default true) and `float_precision`. |
| `FrameInputs`, `Mouse`, `AudioTextures` | The per-frame values the player is handed. |
| `GpuTimer` | A four-slot ring of `GL_TIME_ELAPSED` queries read without ever waiting. |
| `slices` (`Pacer`, `Budget`, `SliceTimer`), `ScenePlayer::render_slices` | A frame drawn in slices behind a playing scene, bit for bit the whole one: how many pixels the next step may shade, learnt from the GPU time the last ones took, and the poll that says when they are done (D1177). |
| `readback::PictureRead`, `ScenePlayer::start_reading_output` | One finished frame read back without waiting, for a picture of the scene (D1177). |
| `adaptive::AdaptiveScale` | Pure controller: GPU milliseconds in, render scale out. |
| `gl::debug` | `enable_debug_output(&mut Gl, DebugLevel)` routes `KHR_debug` messages to the `log` target `gl_driver`. |
| `vr` (`Surround`, `Eye`, `Placement`, `Shape`, `Mode`, `surface_uv`, `asks_for_rays`) | What each eye of a headset sees (D760, D761): `Surround::draw` is one full-screen pass per eye that casts the eye's rays onto a cylindrical screen, a tilted fisheye dome or a mirrored sphere; `Surround::present` copies an eye that rendered itself. `Eye::screen_camera` is the forward camera a VR scene sees on a screen; `asks_for_rays` says whether a scene calls `strobe_VrOrigin`/`strobe_VrDir`. `surface_uv` is the surface mapping on the CPU, for tests. Always built; it talks to no headset. |
| `ScenePlayer::set_view` | The headset eye a player draws for in immersive mode (D761), or `None` for the forward camera: sets `strobe_VrEye`, `strobe_VrBasis` and `strobe_VrTan`, whose locations are resolved at link time. |
| `gl::xr::XrOutput`, `Frame`, `Step` (the `xr` feature) | Experimental VR output through OpenXR (D760), off unless asked for: `open(&Gl)` loads Khronos's loader at run time and makes a session on the current WGL context with a swapchain per eye; `frame(draw)` waits for the headset's slot (it blocks: that paces a headset), calls `draw` per eye with `Step::Render` and then `Step::Present` with the eye's framebuffer bound, and submits one projection layer. Native WGL only. |
| `gl::xr::Hand`, `XrOutput::hands`, `pulse`, `recentre`, `head` | The controllers (D762): an action set bound for the Vive wand, Index and Touch, read once a frame into two `Hand`s (trigger, trackpad, touch, click, grip, menu); a haptic pulse per hand; a recentre that draws every eye relative to Strobe's own `vr::Origin`, leaving the poses handed to the compositor untouched. |
| `vr_label` (`Label`, `rasterize`), `vr::Overlay` | The label the controllers write (D762): two lines and a value bar from a built-in 5x7 font, rasterised on the CPU and uploaded only when its words change, then hung in the headset's space and drawn by `Surround` in the eye pass itself. |

## Usage

Render one frame of a library scene on a headless context and read it back
(this compiles against the current API and runs wherever `Headless::new`
finds an EGL device):

```rust
use std::path::Path;
use strobe_gfx::{Api, Caps, FrameInputs, Headless, Mouse, Options, ScenePlayer};
use strobe_scene::SceneFolder;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::ControlBank;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let headless = Headless::new(Api::DesktopCore33)?;
    let gl = headless.gl();
    let caps = Caps::from_info(gl.info());
    let scene = SceneFolder::load(Path::new("scenes/01-aurora-gradient.synScene"))?;
    let controls = ControlBank::new(scene.def.controls.clone())?;
    let audio = vec![0.0; SCALARS.len()];
    let mut player = ScenePlayer::new(gl, &caps, &scene, [320, 180], Options::default())?;
    player.render(&FrameInputs {
        time: 0.0,
        frame: 0,
        mouse: Mouse::default(),
        audio: &audio,
        controls: &controls,
        transitions: &[],
    });
    let rgba = player.read_output(); // 320 * 180 * 4 bytes
    println!("{} bytes", rgba.len());
    Ok(())
}
```

For a window, the app's frame loop is the reference
(`crates/strobe-app/src/app.rs`, `redraw_output`) and the frame order is
written out in [`ARCHITECTURE.md`](../../docs/ARCHITECTURE.md). The bench
(`crates/strobe-bench/src/main.rs`) shows both headless and windowed use
through `offscreen::run`.

## Testing

```bash
cargo test -p strobe-gfx                                       # unit tests + render tests
apt-get install -y libegl1 libegl-mesa0 mesa-utils             # headless EGL on Linux (Mesa llvmpipe)
STROBE_REQUIRE_HEADLESS_GL=1 cargo test -p strobe-gfx --test render
```

- `tests/render.rs` opens a headless context in both dialects, compiles
  and renders real scenes, and asserts on pixels. Among what it covers are
  control values reaching the shader, the SSF library compiling in both
  dialects, buffer and double-buffered passes, `syn_FinalPass`, compile
  errors mapping to `main.glsl` lines, audio texture upload, the GPU timer
  never waiting, and reset status on a healthy context.
- `tests/post.rs` (both dialects): a neutral pass through the
  post program equals its input bit for bit and `apply` draws nothing at
  neutral; invert, master, hue, saturation, brightness, contrast, gamma and
  both mirrors do what they say on known colours.
- `tests/assets.rs` (both dialects): a cube-map fixture where each
  of +X..-Z returns its face colour (six files and a 4:3 cross), a missing and
  a mismatched cube map reporting a problem and reading black, `syn_Media`
  reading a still upright with `syn_MediaType` 1, an image sequence playing
  and looping, a user-chosen file replacing the scene's, and the failure
  cases.
- `tests/live.rs` (both dialects): a fake camera's pictures shown upright
  as `syn_MediaType` 3 in one texture, and a failing camera reading black,
  said once, and coming back.
- `tests/compositor.rs`: the transitions' mix of two scenes, and the staged
  deck's layers (both dialects).
- `tests/share.rs`: the share stage's UYVY packing (BT.709, limited range, top
  row first), scaling, an odd width, blackout, and a steady state that asks
  the driver nothing (D573).
- `tests/vr.rs`: the surround screen's halves where they hang, a blacked-out
  eye, the screen camera until a headset eye is set, the controller label,
  and eyes begun together (D760-D762).
- Without an EGL device they print a skip and pass. Set
  `STROBE_REQUIRE_HEADLESS_GL=1` to make that a failure (CI's Linux job does).
- Intel's Windows driver exposes no EGL devices, so on Windows these tests
  skip (T480, [`T480.md`](../../docs/hardware/T480.md)); use
  `strobe-bench --context window` there instead.
- The windowed providers are not exercised by these tests; they are covered by
  running `strobe-app`, the bench's window mode and
  `crates/strobe-autocontrol/tests/window.rs` (which spawns the CLI on a hidden
  window under Xvfb). `offscreen`'s unit tests cover the `--api`/`--gl` folding.
- Unit tests cover the adaptive controller, capability decisions,
  reset-status name selection, the debug rate limiter and backend selection.

## Design notes

- **Native GL via glow, not wgpu** (D1), with **ANGLE as the fallback
  context** (D2) through the same glutin EGL code. GL 3.3 is the hardware
  floor (D3).
- **`#version 330 core` on every desktop context** (D6); GLES 3.0 on ANGLE.
- **One program per pass, `PASSINDEX` a constant** (D7). On the T480 this is
  neutral, on llvmpipe it was faster, so it stays the default (D14).
  `Options::specialise_passes = false` selects the shared-program mode.
- **Float passes default to RGBA16F** (D13), from T480 measurements.
- **Debug output through `&mut Gl`** (D44): call `enable_debug_output` right
  after creating the context, before cloning the `Gl`.
- **GPU timing never waits** (D64), and **a lost context is never touched
  again** (D66): robust contexts are requested first, `Gl::reset_status` is a
  driver round trip that the app calls after a failed swap and at most once
  a second, and `mark_lost` makes every `Drop` skip its delete.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- Renderer, multipass, ping-pong, `syn_FinalPass`, images, audio textures,
  script uniforms and transition uniforms work, and are tested on llvmpipe
  (headless Mesa) in both dialects ([`ROADMAP.md`](../../docs/ROADMAP.md)).
- Real-hardware evidence is the ThinkPad T480 (Intel UHD 620) and TORNADO
  (GTX 1080 Ti, [`TORNADO.md`](../../docs/hardware/TORNADO.md)): native and
  ANGLE render the scene library on both, and ANGLE's Vulkan backend on
  TORNADO (D485). On the T480, `10-volume-clouds` ran at 3.8 fps on native
  at full scale ([`T480.md`](../../docs/hardware/T480.md),
  [`BENCHMARKS.md`](../../docs/BENCHMARKS.md)).
- T480 bug 1: native `make_current` failed after 13 to 16 seconds on
  `09-sdf-cathedral` at full render scale. Adaptive resolution avoids it and
  context recovery (D66) is built. T480 Task 8 ran it on real WGL with
  injected losses: a native rebuild, the ANGLE fail-over and the give-up.
  A real driver reset has now been seen: the RX 580 recovers on both backends and restarts a frozen native show (D983, D984); the T480 rebuilds on ANGLE, and on native GL a silent loss is noticed too, whether or not a frame is drawn, and a context that cannot be rebuilt restarts Strobe (D1170). A hang recovers there with the output shown, hidden or minimised; what is left is in backlog R-07. The cause of the first T480 failure was never confirmed.
- Cube maps load (D185) and `syn_Media` shows a still or an image sequence
  (D186), verified on llvmpipe in both dialects and, for media per cue and
  by hand, on the T480 (Tasks 26 and 27). A webcam shows through `live`
  (D528), tested with a fake camera only; video is not built (backlog
  M-04). The post stage's GPU cost on an HD 4000 is
  unmeasured (backlog P-03). `MEDIA`, `CUBEMAPS` and `syn_MediaType` are
  checked against SSF's documentation (TORNADO T21; R22, was Q22), and chosen media
  is sampled as the scene's `MEDIA` slot says (D238). `textureFinalPass`
  data (Q14) comes from the asynchronous readback (D162), verified on
  llvmpipe in both dialects and on the T480's window context on native and
  ANGLE (C-04, Task 33, D245).
- Compiled programs are kept on disk (D938, 5% of a cold load on the RX 580
  on native and ANGLE); the T480's figure is not recorded (backlog G-16).
  Pictures upload in bands (D961) and the 1D audio textures update in place
  (D963); the frame gap while a 4096-square picture loads is measured (13 ms banded on the RX 580, under 10 ms on the T480; the real app showed no hitch at 63 cue changes), and `reallocate` is a recovery path with no frame figure (backlog G-10, G-12, done). The T480's compiled-program figure is not recorded (backlog G-16).
- VR output (`gl::xr`, the `xr` feature, D760, D761), immersive mode included, is experimental. It has been run on the owner's Vive Pro under SteamVR (owner report, 2026-12-19); its frame-rate and per-mode measurements are not yet taken (backlog M-08).
- macOS is not built yet: glutin compiles its EGL backend out on Apple
  targets and there is no CGL headless provider (D55; backlog G-07).
- The audio textures' layout is unverified against real Synesthesia (Q10,
  backlog C-07; the sampler type is settled, R10). Implicit int-to-float,
  the main desktop-only SSF idiom, is written out by `strobe-scene`'s typed
  pass on every dialect, ANGLE included (D199, D261, R8); see
  [`OPEN_QUESTIONS.md`](../../docs/OPEN_QUESTIONS.md).

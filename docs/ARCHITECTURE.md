# Architecture

[↑ Docs index](README.md)

![How Strobe makes a frame: scene folders, show control and audio feed one event-loop thread that owns the GPU; it compiles scenes before they play, then each frame drains input, ticks the playlist clock, advances and renders the scenes, and mixes them for the output and control windows](images/architecture.svg)

The diagram is [`images/architecture.svg`](images/architecture.svg), drawn by
hand in the brand palette; edit the SVG itself when the frame changes. "A
frame" below is the step-by-step version, with the code that does each step.

This document covers how Strobe is put together and why the boundaries
sit where they do. For *what's built so far*, see [ROADMAP.md](ROADMAP.md).

## Overview

A Cargo workspace of 22 crates. The rules that matter:
- **Only the app knows about everything.**
- **Only `strobe-gfx` touches the GPU.**
- **Everything that can be tested without a GPU is.**

### Crate guide

| Crate | What it owns |
|---|---|
| [`strobe-app`](../crates/strobe-app/README.md) | The `strobe` binary. Two windows on one GL context, the frame loop, the egui UI (`ui/`), the show runner (`show/`), the editor, context-loss recovery. Also `strobe-corpus`, the compatibility harness: it loads, compiles and renders every scene of a library, scripts included, in both GL dialects, and writes a report. |
| [`strobe-gfx`](../crates/strobe-gfx/README.md) | The GL boundary (its `unsafe` is all in `gl/`), context providers (native, ANGLE, headless, offscreen), the scene player, compositor, post stage, GPU timing and adaptive resolution. |
| [`strobe-scene`](../crates/strobe-scene/README.md) | The SSF model: `scene.json` into a checked `SceneDef`, the control runtime, meta controls, presets, tags, and the shader assembler with its GLSL ES rewrites. No GL, no clock. |
| [`strobe-ssf-lib`](../crates/strobe-ssf-lib/README.md) | The SSF GLSL function library and preambles. |
| [`strobe-script`](../crates/strobe-script/README.md) | The QuickJS host for Synesthesia's JavaScript API, with an interrupt budget and a conformance suite. |
| [`strobe-audio`](../crates/strobe-audio/README.md) | Capture on its own thread, FFT, bands, onsets, BPM, and the audio textures; a synthetic 120 BPM track for tests. |
| [`strobe-playlist`](../crates/strobe-playlist/README.md) | Playlists: the model, TOML, inheritance, the seeded generator, the timeline and the playback clock. Pure. |
| [`strobe-io`](../crates/strobe-io/README.md) | Show control: MIDI, game controller and OSC workers, mappings with learn and soft takeover, macros, OSC feedback, `show-control.json`. Never touches GL. |
| [`strobe-net`](../crates/strobe-net/README.md) | TCP and UDP sockets read with a timeout that lose nothing when it runs out, which Windows' own do (D1143). Every socket that waits is one of these. std only. |
| [`strobe-shadertoy`](../crates/strobe-shadertoy/README.md) | Shadertoy import: URL and id parsing, the converter to a scene folder, the REST client, texture cache, the loopback listener, and `strobe-import`. |
| [`strobe-autocontrol`](../crates/strobe-autocontrol/README.md) | Control generation: finds candidate literals, rewrites them to uniforms, renders to score each one, keeps those that matter. Also the `strobe-autocontrol` binary. |
| [`strobe-diag`](../crates/strobe-diag/README.md) | Logging, the session context, structured failures, the panic hook and out-of-process crash capture with minidumps. |
| [`strobe-remote`](../crates/strobe-remote/README.md) | LAN control from phones and other Strobe desktops: typed protocol, bounded app bridge, scoped pairing and revocation, phone controller page and optional full desktop UI streaming (trusted networks only). |
| [`strobe-projector`](../crates/strobe-projector/README.md) | Projector power for the show PC: PJLink with a Panasonic NTCONTROL fallback, never a command mid-transition, a token-protected web page for a phone, Settings > Projectors in the app, and `pj` as the CLI and headless service. |
| [`strobe-capture`](../crates/strobe-capture/README.md) | Webcams behind `syn_Media` (Windows, Media Foundation): listing, a capture thread with a watchdog and reconnect by name, and conversion to RGBA. Never touches GL. |
| [`strobe-output`](../crates/strobe-output/README.md) | Sharing the finished picture with other programs by Spout and NDI, and receiving their senders for `syn_Media`. |
| [`strobe-llm`](../crates/strobe-llm/README.md) | Streaming clients for LLM providers (Anthropic, Google, OpenAI and compatible servers) with cancellation and typed errors, shared by the forge and the app (D1284). |
| [`strobe-forge`](../crates/strobe-forge/README.md) | The scene forge (D562): `check` renders a scene and judges it against its reference photo, gates and controls; `make` runs the scene-from-image loop with a model. |
| [`strobe-web`](../crates/strobe-web/README.md) | The website's `/play` sandbox engine: the scene player on a browser's WebGL2 canvas and the audio DSP, compiled to wasm. |
| [`strobe-bench`](../crates/strobe-bench/README.md) | Renders every scene in `scenes/`, times it, and writes frames, a contact sheet and `results.md`. |
| [`strobe-conventions`](../crates/strobe-conventions/README.md) | The house rules as tests: file headers, the `unsafe` boundary, the crate layers, the toolchain pin, the docs' links and decision numbers. |
| [`xtask`](../crates/xtask/README.md) | `cargo xtask ci`, `changelog`, `bench`, `corpus`, `symbolicate`, `brand`, `credits`, `decisions`, `nightly-notes`, and the release package's `package`, `package-check`, `rc` and `sbom-native`. |

### Graphics: native OpenGL, ANGLE as the fallback

Scenes are GLSL, and native GL hands GLSL straight to the driver's compiler,
as Synesthesia does. That is why Strobe does not use wgpu: its GLSL frontend
rejects too much real shader code. On Windows the native (WGL) path is the
one that breaks on hybrid-graphics laptops and old drivers, so the context is
a provider. Strobe tries native GL 3.3 core first. If that fails, or if
`--gl angle` asks, it opens OpenGL ES 3.0 through
[ANGLE](https://chromium.googlesource.com/angle/angle) on Direct3D 11, the
path Chrome uses. `--gl angle-vulkan`, `angle-gl` or `angle-d3d11` names
ANGLE's backend, and a backend ANGLE cannot start on is reported, never
quietly swapped (D485). Everything above the context is the same code.

Every scene, imported Shadertoy shaders included, compiles as
`#version 330 core` on desktop GL and `#version 300 es` on ANGLE. The
assembler makes real SSF code valid GLSL ES:
- it writes out the implicit int-to-float conversions desktop drivers allow;
- it moves global initializers that are not constant into `main`;
- it reads an `#if` on an undefined name as 0.

### A frame in brief

One thread owns the GL context and runs the frame. Workers for audio,
MIDI, game controllers, OSC, OSC feedback, the import listener, the LAN remote and its
discovery, webcam capture, file dialogs, file saving and the crash monitor
only hand values to it, through bounded queues it never waits on.
Each output frame, in order:

1. Drain MIDI, game controllers and OSC into the control banks and commands,
   and queue OSC feedback for what has changed.
2. Advance the playlist clock: start cues, warm up the next scene, and run
   transitions.
3. Advance each live scene:
   - read its audio;
   - run its script;
   - tick its controls;
   - render its passes.
4. Mix the outgoing and incoming scenes while a transition runs.
5. Apply the meta post stage. It is skipped entirely when every value is
   neutral.
6. Present to the output window, which is the only vsynced swap.
7. Read the GPU timer of an earlier frame and adapt the render scale.

The control window redraws at 30 Hz in its own event, never inside the
output frame, and less often while the output covers it (D206, D315). Nothing
a playlist needs compiles while it plays, because every scene is compiled
before it starts. Per-frame paths do not allocate or
query the driver. Once a minute a `perf:` log line records:
- the frame rate;
- late frames;
- GPU time;
- the control window's cost.

The step-by-step version, with the code that does each step, is "A frame" below.

## Crates

```
crates/
├── strobe-scene        SSF model: scene.json → SceneDef, controls runtime, shader assembly
├── strobe-ssf-lib      The SSF GLSL function library (one .glsl file, include_str!)
├── strobe-gfx          GL boundary (only unsafe), context providers, scene player
├── strobe-audio        FFT, bands, onsets, BPM → the syn_* values; cpal capture thread
├── strobe-script       QuickJS host for the Synesthesia JavaScript API
├── strobe-bench        Benchmark + visual regression frames (headless or hidden-window context)
├── strobe-llm          LLM provider clients: streaming turns, cancel, typed errors, model lists (D1284)
├── strobe-forge        Scene forge: checks a scene (frames, sheet, gates, timing, controls) and runs the picture-to-scene LLM loop, streaming each provider's answer (D562, D864)
├── strobe-conventions  The house rules as tests (headers, unsafe boundary, GL owners, driver queries, crate layers, toolchain pin, docs links, README gaps)
├── strobe-diag         Logger, session context, panic hook, native crash capture
├── strobe-shadertoy    Shadertoy export JSON → scene folder (id parser, model, dialect rewrite, converter, strobe-import)
├── strobe-autocontrol  Auto-generated controls: finds tunable literals, rewrites them to uniforms, keeps those that measurably change the image
├── strobe-app          winit event loop, control window (egui) + output window, wiring
├── strobe-playlist     Playlist model, TOML, generator, timeline, playback clock (pure)
├── strobe-io           Show control: MIDI, gamepad and OSC workers, mappings, learn, soft takeover, macros (no GL)
├── strobe-net          Sockets with a read timeout that lose no data on Windows (std only)
├── strobe-remote       LAN remote: protocol, app-thread bridge, pairing, and the opt-in listener
├── strobe-projector    Projector power: PJLink + NTCONTROL, the token-protected web page, `pj` and its headless service
├── strobe-capture      Webcams for syn_Media: listing, a capture thread with a watchdog and reconnect by name, RGBA conversion (no GL)
├── strobe-output       Sharing the finished picture (NDI, Spout): the output frame, BGRA and UYVY packing, the sender seam and its failure policy (no GL)
├── strobe-web          The website's /play sandbox: the scene player on a WebGL2 canvas and the audio DSP, as wasm
└── xtask               `cargo xtask`: CI lanes, changelog, release-notes, nightly-notes, bench, corpus, symbolicate, brand, credits, decisions, rc (a dev tool, not shipped)
```

(`vendor/` holds third-party crates carried with a fix of ours, wired in by
`[patch.crates-io]`: today nokhwa's Media Foundation binding, D529. They
are not workspace members.)

(The localhost import listener stayed in `strobe-shadertoy`, D114. Presets and
fav slots are in `strobe-scene::preset`, D176; tags in `strobe-scene::tags`,
D205; OSC feedback in `strobe-io::feedback`, D209.)

### Dependency direction

```mermaid
flowchart TD
    app[strobe-app] --> shadertoy[strobe-shadertoy] & autocontrol[strobe-autocontrol] & script[strobe-script] & audio[strobe-audio] & io[strobe-io] & gfx[strobe-gfx] & scene[strobe-scene] & playlist[strobe-playlist] & remote[strobe-remote] & projector[strobe-projector] & capture[strobe-capture] & output[strobe-output] & diag[strobe-diag]
    projector --> diag
    app & remote & io & projector & shadertoy --> net[strobe-net]
    autocontrol --> gfx & scene & ssf[strobe-ssf-lib]
    autocontrol -. "dev-dependency: converted fixtures" .-> shadertoy
    shadertoy --> scene & ssf & diag
    shadertoy -. "dev-dependency: render tests" .-> gfx
    script & audio & io & gfx --> scene
    scene --> ssf
    bench[strobe-bench] --> gfx & scene & diag
    forge[strobe-forge] --> gfx & scene & autocontrol & diag & llm[strobe-llm]
    app --> llm
    llm -. "dev-dependency: tests" .-> diag
    web[strobe-web] --> gfx & audio & scene & autocontrol
```

Arrows point at what a crate depends on; this is `cargo metadata`'s
workspace graph. `strobe-playlist`, `strobe-net`, `strobe-capture`,
`strobe-output`,
`strobe-llm` and `strobe-diag` depend on no Strobe crate, and `strobe-remote` only on
`strobe-net`; `strobe-io` brings in `midir`, `rosc` and, on Windows and macOS, `gilrs`, and
`strobe-remote` `serde`, `serde_json`, `sha1`, `sha2`, `hmac` and `getrandom`. The app runs
`strobe-autocontrol` in a worker process (D202); the browser build runs it on
the page's one context, a step at a time (D558).

- `strobe-scene` knows nothing about GL, threads, or clocks: `dt` is
  passed in. Every SSF rule (control types, smoothing, pass layout, name
  matching, shader text) is tested there with no GPU.
- `strobe-gfx` knows nothing about audio capture, scripts, or playlists.
  It renders a scene given a `FrameInputs` (time, audio values, controls).
- `strobe-audio` and `strobe-script` must not depend on `strobe-gfx`.
  They produce values, and the app hands those values to the player.
- `strobe-shadertoy` depends on `strobe-scene`, to validate what it
  generates with `SceneDef::parse`, and on `strobe-ssf-lib`, to alias away
  a shader's names that the library compiled ahead of it also declares
  (D360). `strobe-gfx` must never depend on it;
  its render tests take `strobe-gfx` as a dev-dependency instead.
- `strobe-autocontrol` depends on `strobe-scene` (which holds the GLSL
  tokenizer and the tab markers the importer writes, D558), `strobe-ssf-lib`
  and `strobe-gfx` (to render for scoring). `strobe-gfx` must never depend on
  it, and the app's frame loop never calls it: scoring runs at import time
  (D123). Its command line and that line's offscreen contexts are a `cli`
  feature, off for every crate that links it, so the library also builds for
  the browser.
- `strobe-io` depends on `strobe-scene` (for `ControlBank`, name matching
  and presets) and on `rosc`, `midir` and `gilrs`, and **never on `strobe-gfx`**, a
  window or egui. It writes controls only through `ControlBank`, so toggle,
  bang and smoothing semantics have one implementation (D170). Its three worker
  threads own every blocking call and hand typed events to the app through
  bounded queues the app drains once per frame: notes, OSC and status in
  order, and the latest value of each MIDI fader, stick and trigger (D171, D421,
  D1323).
- `strobe-remote` depends on `strobe-net` alone among Strobe's crates and never on a window,
  egui or `strobe-gfx`. Its listener runs on threads of its own and reaches
  the app only through `bridge`: commands in on a bounded queue, a
  revisioned state snapshot out (D232, D250). The app drains it in step 1c.
  Its optional desktop bridge (D275) separately queues bounded UI events
  for the control-window egui pass and holds one shared latest JPEG frame,
  or, for a controller that asks (D870), an ordered queue of paint frames:
  the UI pass's shapes and texture changes, encoded by
  `strobe_app::desktop::paint` and sent as binary WebSocket messages.
  Only explicitly desktop-approved tokens can acquire the exclusive lease.
  `strobe-app::desktop` owns input translation, capture encoding and the
  native controller's decoding worker. No UI or renderer dependency enters
  `strobe-remote`; the original phone command bridge remains unchanged.
- `strobe-projector` depends only on `strobe-diag` (the data directory and
  the headless service's log), never on a window, egui or `strobe-gfx`. Its
  calls block for seconds (a projector answering, a 90 s cool-down), so the
  app runs them on worker threads and takes their results once a frame;
  its web page runs on threads of its own (D502).
- `strobe-capture` depends on no other Strobe crate and never on GL, a
  window or egui (D528). Its threads list, open and read cameras (nokhwa on
  Media Foundation, Windows only; no backend elsewhere yet) and convert each
  picture to RGBA into a `Sink`. The app's sink writes into a
  `strobe_gfx::live::Mailbox`, so neither crate knows the other, and the
  player asks for a live source through the `LiveSources` hook the app
  installs at start (`strobe_app::live`). Spout and NDI input run on the
  same supervisor as two more `Backend`s (`strobe_app::share_input`), over
  `strobe-output`'s receivers; a media choice names its kind as
  `camera:`, `spout:` or `ndi:` (`strobe_scene::live`, D575).
- `strobe-output` is the seam a finished picture leaves through (D570):
  the frame, the BGRA and UYVY packing a sender wants, `Sink` for one
  destination and `Output` with the show's failure policy, plus probes for
  the optional NDI and Spout runtimes. No GL, no Strobe crate, no window:
  the renderer hands it pixels, or lends it a texture for Spout's
  zero-copy path. Spout (Windows) calls the installed `SpoutLibrary.dll`'s
  vtable through `libloading` (D571, D572); NDI is behind the crate's `ndi`
  feature and loads its runtime at run time. `strobe_gfx::share::ShareStage`
  prepares the picture for them on the GPU: scaled to a fixed size, black
  in blackout, and packed to UYVY for NDI and read back through a fenced
  ring (D573). The app taps it in `strobe_app::output`, after the post stage
  and on the picture rather than the letterboxed window; the stage and the
  Spout sender live in the context stack (`GpuShare`) and go with it.
  Settings > Output > Sharing (saved) or `--spout`, `--ndi` and friends (one
  run) turn a sender on.
- `strobe-web` is the website's sandbox engine, built for
  `wasm32-unknown-unknown` (D524). It takes `strobe-gfx` without its
  `native` feature (no glutin, winit or offscreen worker: a `Gl` comes from
  the canvas's WebGL2 context through `Gl::from_webgl2`) and `strobe-audio`
  without `capture` (the page pushes samples). It never takes
  `strobe-script`, `strobe-diag` or anything that compiles C: QuickJS does
  not build for the browser, so the page runs `script.js` in a Web Worker.
  It takes `strobe-autocontrol` without `cli`, for Generate controls (D558).
  The workspace therefore names `strobe-gfx` and `strobe-audio` with
  default features off, and the native crates ask for `native` and
  `capture` themselves.
- `strobe-diag` depends on no other Strobe crate, so every crate may
  depend on it (for `log` output, `context::set`, `failure::report`).
  `strobe-gfx` itself only uses the `log` facade; the app is what installs
  the backend.

## The GL boundary

All GL `unsafe` lives in `strobe-gfx/src/gl/`. Three files outside it hold
the only other unsafe: `strobe-diag/src/native.rs` (the call that installs
the native crash handler, D41, Windows' power request that keeps a
show awake, D556, other Windows calls for windows, threads and processes, the display's state and the event that wakes it, D1167, and
the reduced-motion query, D715, and the hidden window that hears a shutdown,
D1291), and
`strobe-output/src/spout.rs` and `spout_receive.rs` (the Spout library's
vtable, D571). `strobe-conventions` allows exactly those four places
(`unsafe_boundary::ALLOWED`).
Within the GL module:

- `gl/context.rs` creates headless contexts and `gl/window.rs` windowed ones:
  the only places that make a context current. A `Gl` is made immediately
  afterwards, by `Gl::from_loader`, or by `Gl::from_webgl2` in a browser.
- `gl/mod.rs` holds `Gl`, the safe wrappers (one GL call each), and the
  owning resource types (`Program`, `Texture`, `Framebuffer`,
  `VertexArray`, `Shader`), each released on `Drop`.
- `gl/prime.rs` runs once per context, from `Gl::from_loader` (which both
  the headless and the windowed providers call): one 16x16 draw before
  anything else draws, with the state put back, because AMD's WGL driver
  drops draws into large targets until a context has drawn into a small
  one (D311). It holds no `unsafe`.
- `gl/xr.rs`, only with strobe-gfx's off-by-default `xr` feature, is
  experimental VR output through OpenXR (D760). It has four `unsafe`
  leaves: the run-time loader, the current WGL device context and context,
  and the session made on them. Each eye's swapchain image gets one of our
  `Framebuffer`s. The app calls it from `scene_frame` after the frame's
  timing, with the show's picture (strobe-app's `vr` feature, `--vr`),
  and while its session runs `xrWaitFrame` paces the loop and the output
  window's vsync is off. `strobe_gfx::vr` draws each eye and is always
  built. In immersive mode (D761), a scene that calls the preamble's
  `strobe_VrOrigin()`/`strobe_VrDir()` is also rendered by two more
  players, one per eye, held in the VR stack and rebuilt when
  `Session::id` changes. The eyes compile beside the scene's load (D860):
  `Session::begin_view_players` hands both eyes' shaders to the driver
  without waiting (`ScenePlayer::begin`), a hand load begins them with its
  own, and the headset shows the scene on the screen until
  `PendingPlayer::ready` says the driver is done. The eyes show the media
  the output shows (`ScenePlayer::follow_media`). `Session::render_view`
  feeds them the live scene's inputs for the frame without advancing
  anything.

`Gl` is `!Send`. A GL call is only defined on the thread where the
context is current, so the type system keeps `Gl` on that thread.

### Context providers

| Provider | Where | Dialect |
|---|---|---|
| `Headless::new(Api::DesktopCore33)` | Linux CI and the bench (Mesa llvmpipe via an EGL device display) | GLSL 330 core |
| `Headless::new(Api::Gles30)` | the same, for testing the ANGLE dialect | GLSL ES 300 |
| Windowed native | glutin: WGL on Windows, GLX/EGL on Linux (CGL on macOS is not built) | GLSL 330 core |
| Windowed ANGLE | glutin EGL with ANGLE's `libEGL.dll`/`libGLESv2.dll` beside the exe; its backend (D3D11 by default, or Vulkan, GL or Metal) chosen with `--gl angle-*` through `gl::angle` before any thread starts and checked against the renderer string once the context exists (D485); Vulkan also needs the `vulkan-1.dll` the release ships | GLSL ES 300 |
| `offscreen::run` | The bench and `strobe-autocontrol` (D140): `Headless` when an EGL device exists, else one hidden window's `WindowedContext` (Intel on Windows has no EGL device). Runs a job with `&Gl` and `&Caps`; main thread, once per process | whichever it opened |

## A frame

The **scene frame** (`strobe-app/src/app.rs`, `scene_frame`) is the frame. It
runs on the `next_output` schedule whether or not the output window can be
seen, because the control window's preview paints the scene's output texture
(D96). The output window starts hidden, and a hidden window may never get a
`RedrawRequested`, so `Running::schedule` decides who calls it:

- **output shown**: it requests a redraw (up to 144 Hz apart) and the redraw
  (`redraw_output`) runs `scene_frame` on the output surface, which includes
  steps 5 and 8 below, then one playlist compile step if the control window
  has gone quiet (D290). The swap's vsync paces the loop.
- **output hidden**: `schedule` (from `about_to_wait`) runs `scene_frame`
  itself on the *control* surface, one refresh period of the output's monitor
  apart (60 Hz if unknown), and skips steps 5 and 8. Nothing is swapped, so
  nothing paces the CPU against the GPU; instead the frame is skipped while
  all four GPU timer slots are still waiting (`Performance::backlogged`),
  which bounds the queue to four frames when the context has a timer.

Before either, each turn of the loop looks at whether the GPU is still
finishing work (`Running::watch_gpu`, `app::gpuwatch`, D1170): a hidden output
whose timers never answer again draws no frame, so nothing at a frame's end can
be relied on to notice. The loop wakes at least once a second whatever the two
schedules say.

Everything below runs on the event-loop thread, in this order; worker
threads only ever hand values *to* it.

```
0. window size (the last real one while the output is minimised, which
   otherwise runs as a hidden output does, D1176);
   fault check (STROBE_FAULT), then make_current on
   the output surface (shown) or the control surface (hidden); a failure skips
   the frame and goes to the recovery policy (see "Context loss"). Hidden
   only: poll the timer ring and stop here if it is full
1. dt from the clock (fixed in screenshot mode); shown only, the interval since
   the last presented frame goes to AdaptiveScale's missed-refresh count (D314,
   D315: counted from each window's span, so CPU-timestamp jitter cancels);
   the perf: line's counting and the live perf feed (D206, D567); render-size
   housekeeping (`settle_resize`)
1b. Show control (`Running::drain_remote`, `app::remote`): take up to 256 queued
    MIDI, game controller and OSC events (never blocks), run each through `strobe_io::Engine`,
    which writes the live session's scene and meta `ControlBank`s directly and
    returns commands, cue jumps, fav-slot and preset recalls, which the app
    carries out through the same `Action`s the buttons send (D171, D173); then
    `Engine::tick` moves what a held stick is pushing (D1322)
1c. LAN remote, only while it is on (`Running::drain_lan`, `app::lan`): take
    up to 8 commands off `strobe_remote::bridge` (never blocks), check each
    against the app's state, run it through its command's `Action`, answer
    it; every 100 ms publish the state a phone shows (D254). Then the
    projectors' worker results are taken (`projectors.maintain`)
2. GpuTimer::begin (when a scene or a ready playlist is there)    (strobe-gfx::timing)
2b. Meta reactivity and audio speed (live session's meta bank) multiply the
    audio panel's gains on the analyser (AudioInput::set_meta_gains, D184), so
    the frame's audio is already scaled; then the run clock advances the
    synthetic track (`AudioInput::advance`, D701)
3a. Song watch (app::song, D489): one listen a frame to the live audio for a
    new track (a gap, or a new tempo that holds), or the operator's
    `new_song`; a song heard goes to Show::song_changed when a playlist is
    loaded (the live scene's transitions, and the clock's `audio-song` event,
    D237), else to the playing session's transitions
3b. With a playlist loaded and compiled (Show::frame, app::show::run):
     a. the show clock advances by the wall step (capped, D300); unless the
        anchor is pacing it, beat = BeatReader::read(the audio frame's
        scalars) (show::beat); breakdowns and drops heard in the audio's
        energy go to the clock as audio events (D226)
     b. PlaylistClock::tick(wall, &beat); drain_events into a buffer
        kept between frames; for each event:
          CueStarted        swap the cue's session into Stack::session (the old
                            one becomes `outgoing`); a warmed scene is grown
                            with resize_keeping, a cold one is resized; control
                            defaults, then the cue's overrides, then its
                            recorded moves matched to the controls (D1300)
          WarmUp            take the next scene from the cache, apply its
                            overrides, render it at half each edge
          TransitionStarted pick the Blend (crossfade, fade-through-black or a
                            custom transition compiled at load)
          CueSkipped, HoldChanged, PlaylistEnded   console, banner
          BlackoutChanged   the app's blackout flag
     c. a finished transition parks the outgoing scene (targets cut to 1x1);
        a warming scene the clock no longer goes to next is parked too (D434)
     d. step 4 below for the live scene, the outgoing scene and the warming
        scene, each with its own clock
     e. while clock.transition() is Some: Compositor::render(outgoing, live,
        blend, progress) into the compositor's own target (Show::composite)
     f. shader-compile counter check; SaveTimer (resume point to its thread)
        (Show::account); then, in the app, the file watcher poll (once a
        second) and `sync_playing`
   With no playlist this step is absent and the live scene is advanced by step 4,
   with the mouse uniforms from the pointer over the output window (app::mouse;
   the show path takes them from its `Env`).
4. Session::advance, skipped altogether while the scene is paused, when the
   frame already drawn is presented again; a step runs it once at 1/60 s
   (app::pause, D1342):
     a. scene clock += dt
     b. audio frame at that time: live snapshot (one atomic load + copy) or
        the synthetic track                                       (app::audio)
     c. script, if the scene has one: events, then update(dt), then control
        writes (scene and meta/ banks) and uniforms harvested, then
        ScenePlayer::set_script_uniforms with those values; the script
        reads textureFinalPass from the readback of two frames ago
                                                                  (strobe-script)
     d. ControlBank::tick(dt) (at the import clock's rate for a Shadertoy
        import), the meta bank's tick, the meta Transition and Fit/Fill
        controls, and Transitions::step(dt): a smooth transition's
        exponential fade (D703)                                   (strobe-scene)
     e. set_date, set_sample_rate, then ScenePlayer::upload_audio: spectrum
        and level-trail texels (and the Shadertoy audio texture)
     f. ScenePlayer::render(&FrameInputs): every pass, then, only for a
        script that names textureFinalPass, the final-pass readback: a
        chain of <=2:1 blits down to 64x36, glReadPixels into the next of 3
        pixel-pack buffers, a fence behind it, and the oldest buffer mapped
        only if its fence has already signalled        (strobe-gfx::readback)
4c. Output post stage (App::apply_post, strobe-gfx::post, D180): the live
    session's meta bank is read into a Copy `MetaValues`, with the palette its
    `Choice` names, looked up once (D1270). If every value is
    neutral, NOTHING runs and the frame stays as step 4/3b left it. Otherwise
    one full-screen pass reads the final frame (the compositor's mix while a
    transition runs, else the scene's output) into Post's own RGBA8 target.
    Then `share_picture` hands the finished picture to the NDI and Spout
    senders that are on (D573) and `preview_picture` to a watching phone (D765)
5. Post::present, or Compositor::present while a transition runs, or
   ScenePlayer::present: letterboxed blit to the output window (shown only).
   Blackout (D135) clears instead, after the post stage (D181); with nothing
   playing the window is cleared to black
6. GpuTimer::end: results of earlier frames that are ready (never
   waited for) go to AdaptiveScale; a new scale triggers a resize next frame
   (the live scene restarts its feedback, D64; a playlist's outgoing and
   warming scenes keep theirs with resize_keeping, D440). Then the frame
   counter, the `--screenshot` read-back if due, and the frame's stats; then
   `vr_frame` when the `vr` feature is on, after the timing
7. reset-status health check (`check_reset`), at most once a second, on a
   robust context only
8. swap (`present`, shown only; vsync paces the loop); a failure asks the
   driver for the reset status and tells the recovery policy, a success tells
   it the window presented; `glFinish` after it where the swap policy asks
   (D221)
```

The GPU timer brackets steps 3b to 5 (begun at step 2, ended at step 6), so hidden it brackets the scene alone;
the budget it is judged against is the same one refresh period, so adaptive
resolution behaves the same either way. In screenshot mode a shown output is
read back from its own back buffer and a hidden one from the scene's output
texture.

The control window redraws at 30 Hz in its own event, never inside the output
frame: it refreshes the console from `strobe-diag`'s ring (only if the record
count moved), reads the audio status (at most twice a second), runs one egui
pass over a `Model` and applies the `Action`s it returns, and paints the
scene's output texture as the preview.

**Where the post stage sits.** It is the last thing that touches pixels and it
is after the compositor, so a crossfade between two scenes is faded as one
picture, not twice. The compositor mixes the two scenes' frames; post then
applies the output's master, colour and mirror to the mix. Its target is the
same size as its source, so the preview, the letterboxed present and a
screenshot all read the post stage's target when it ran this frame
(`App::posted`) and the scene's or the compositor's otherwise. At neutral
there is no pass and no extra target traffic, which is what an HD 4000
needs. Step order inside it is documented in `strobe_gfx::post`.

Loading a playlist is not in the frame at all. `Running::compile_show_step`
runs once per control-window frame, after that frame is painted, and calls
`Show::compile_step` with the context current on the control surface; the
scene frame does not tick the clock until every step is done. On a driver
that compiles in the background (`Gl::compiles_in_parallel`) a step hands up
to three scenes to the driver at once (`Session::begin`, one per call) and
polls them, parking the first that is done, or returns `Step::Waiting`; a
driver without it compiles one scene (or one custom transition) per step, as
before, unless the app started a link helper for it (`Gl::links_off_thread`,
D1056; on a native driver with background compiles it prepares only the library and
also makes first draws, D1178): a child process of the same executable that links the programs the
program cache misses on a context of its own and stores their binaries, which
the frame thread loads as cache hits, so the same hand-over and poll apply (a
thread of the same process cannot do this: the driver's link lock stalls the
show, D996). See D150-D158, D859, D996 and D1056 to D1059.

Prerendering the library is not in the frame either (D542).
`Running::schedule` calls `step_prerender`, which loads one scene at 1x1,
draws it once and parks it lean in `Stack::prerendered`, at most one every
50 ms, and none while a playlist is loaded. Where the driver compiles in the
background the scene is handed over and held in `Stack::prerendering`, polled
every control-window frame and parked when done (D859). Loading a parked
scene is a resize and a restart, not a compile.

## The control window's UI (`strobe-app`)

**Contextual Perform** (D120, built in stage 1 as D130 to D138). The UI is a
pure function of a borrowed `ui::Model` that returns `Action`s; the app owns
every piece of state and carries the actions out after the frame is painted.

The window has followed Synesthesia's layout since D281, and its panes were
rebuilt on one form grammar in D464 to D484 (docs/UI_REVIEW.md):

```
title bar: brand, crumb, frame rate, output, audio, remote; other readouts only when they need attention (D472)
---------------------------------------------------------------------------------------------------------
rail (84 pt, words) | main view: the view the rail chose          | side panel (31%): preview, status strip,
Library, Controls,  | (Library, Controls, Import, Playlist,       | fav slots, Playlist / Controls /
Import, Playlist,   |  Editor, Mappings, Diagnostics, Settings)   | Presets / Scene tabs
Editor, Mappings,   |                                             |
Diagnostics, Settings                                             |
---------------------------------------------------------------------------------------------------------
transport strip: prev, hold, next, NOW and NEXT, time, BPM, BLACKOUT
macros: the operator's pinned Performance Macros (the scene's first controls until there is one)
help bar: what the control under the pointer does
```
The Mappings view (`ui::map`) holds the OSC, MIDI and game controller connections, the macro
set, the mappings with learn and the activity monitor (D177, D467); the
side panel's Presets tab holds the presets and, in a short window, the eight
fav slots (`ui::presets`, D176, D484).

Layers (UI_IMPLEMENTATION_PLAN section 3), and where they are:

| Layer | Code |
|---|---|
| product state | `app.rs` (`Running`), `session.rs`, `audio.rs`; per-scene `library::Health` |
| presentation state | `ui::state::UiState`, saved by `prefs` (a debounced writer thread, D133) |
| adapters | `ui::model`: `Model` and its panels, borrowed for one frame |
| commands | `ui::model::Action`, and `commands` (the keyboard table and focus rule, D134) |
| rendering | the preview paints the scene's output texture as a native egui texture; there is no readback |

Portable modules (no egui, unit-tested anywhere): `color`, `palette`,
`motion`, `icon`, `workspace` (the pane model and how it fits a window),
`prefs`, `commands`, and `library` (search, filter, health and stepping). The
egui layer is `ui/`: `theme`, `motion` and `icon` bind the portable ones;
`fonts` installs the bundled Google Sans Flex and the system's Segoe UI
behind it (D465, D1250); `widgets`, `form` (pages, group
cards, setting rows, toggles, fields: the grammar every pane uses, D466) and
`modal` are the shared vocabulary; `shell` composes `chrome` (title bar and
rail), `side` (the side panel), `perform`, `transport`, `macros` and `help`
with the views `browser`, `inspector` (with `controls`, the Controls view and
tab, and `presets`), `import`, `playlist`, `editor`, `map`, `diagnostics` and
`settings` (with `audio`, `lan`, the Remote page, and `projectors`, the
Projectors page); `command_palette`, `tags` and `thumbs` serve several of
them; `keys` turns key events into commands; `host` runs egui on the control
window. The rest of `ui/`: `model` and `state` (the borrowed `Model` and the
saved `UiState`, above), `cache` (what the window derives from slow-changing
data and keeps between frames: display names, mapping marks, spacing
styles), `control_layout` (how a scene's controls fall into sections, grids
and columns, built once per scene and column width, D820), `credits` (the
About page's credits and licences), `m3` (the Material 3 adapter: icons,
colour roles and density as the egui-material3 theme) and `testing` (a
headless egui pass for tests). Outside `ui/`, `picker`
opens the native file and folder dialogs (`rfd`) on a thread of their own
and is polled for the choice (D470), and `lan` runs the remote
listener and the LAN discovery responder and scanner (D468).

What a control-window frame does (30 Hz, off the output frame's path):

1. refresh the console and the audio status (cheap, as before);
2. if a load or a preview was asked for last frame, remember it (the UI shows
   "preparing" this frame);
3. advance the browser's preview session, if there is one;
4. register the preview textures, and build the `Model` (no allocation beyond
   the model's own borrows);
5. one egui pass: `shell::show` (hashing `UiState` to notice a change, reading
   key events, drawing), then paint;
6. `UiState::tick` (debounced save), the `--screenshot` capture if due,
   present, then apply the actions;
7. only now, run the blocking load or preview preparation, so the frame that
   said "preparing" has been on screen.

New in the frame path, all in `app.rs`:

- **Scene stepping** (`library::step`: wraps, skips scenes known to fail).
- **Blackout**: when the output is shown, `scene_frame` clears it to black
  instead of calling `present`. The scene keeps rendering. With a *Blackout
  fade* set, `fade` dims the finished picture over that time first.
- **The staged scene** (`deck`): mixed or laid over the live one after the scene
  or playlist has advanced and before the post stage (D974, D977, D1325). `fade`
  also holds the change between two scenes loaded by hand.
- **Two-phase load** and a **per-scene health** vector, so a failed load
  leaves the old scene live and marks the row.
- **A second `Session` for Preview**, kept in the `Stack` before the context
  in drop order, rendered at 384 px and dropped on a context rebuild.
- **A notice** after a context rebuild ("rebuilt on ANGLE in 181 ms; the scene
  is playing again").
- **The title bar**: `Layout::initial` opens the control window undecorated
  when `custom_title_bar` is set, and `Action::SetCustomTitleBar` flips it
  live (D132).

The rules that keep it cheap and honest, each a test: the drawing modules
hold no colour literal, hand-picked gap, hand-rolled animation or font icon;
no fixed panel has a dead resize handle; nothing in them touches the disk,
the driver or a socket; `shell_tests` draws every state at ten window sizes
and asserts it fits; `palette` checks every theme's contrast. The per-frame
cost is measured and shown (`Control UI` in the diagnostics: the egui layout pass, about 1 ms in a
debug build; the GL paint is the driver's and the T480 number is open).

## The Editor assistant (`strobe-app/src/assistant`)

The engine behind the Editor's Assistant tab (D1355), with no egui in it. The tab
is `ui/assistant.rs`; `llm_settings` holds the provider's settings, with the key
in the system's credential store.

- `Assistant` holds the `Conversation` (each request with its pinned excerpts,
  and its reply: streaming, done, failed or cancelled) and one
  `strobe_llm::Author`, which keeps the provider's history.
- `service` sends one turn on its own thread. The author moves there and comes
  back with the last event; `poll`, once a frame, never waits and allocates
  nothing when nothing has arrived. Dropping it cancels without joining.
- `prompt` holds every word sent to a model; `reply` reads the search-and-replace
  blocks out of the answer.
- `proposal` applies the blocks to copies of the Editor's tabs. Accepting puts
  the text in the tabs as unsaved edits (`Doc::replace_text`), which the text
  field takes as undo points; nothing here writes a file.

## Context loss

A projector must never go dark because one driver call failed (D66).

- **Detection** (`strobe-gfx`): both backends request a robust
  (`RobustLoseContextOnReset`) context and fall back to default attributes if
  the driver refuses, logging which they got (`WindowedContext::robust`).
  `Gl::reset_status()` loads `glGetGraphicsResetStatus` (plain, `ARB`, `KHR` or
  `EXT` name, chosen by version and extensions) through the glow loader. It is
  a driver round trip: it runs after a failed swap and as a once-a-second
  health check, never per frame, and never after a failed `make_current`.
- **Lost flag**: `Gl::mark_lost()` sets a flag shared by every clone; every
  owning type (`Program`, `Texture`, `Framebuffer`, `Shader`, `TimerQuery`,
  `VertexArray`) skips its delete on drop when it is set, and egui's painter is
  abandoned rather than destroyed. The driver frees a destroyed context.
- **A loss nobody reports** (`strobe-app/src/gpuwatch.rs`, D1170): checked once
  a turn of the event loop, not once a frame. Nothing finished for 8 s, or a
  small draw that does not land after a turn of 2 s or more, is a loss without
  a reset status.
- **Policy** (`strobe-app/src/recovery.rs`): a pure state machine, fed
  failures, reset statuses, successes, rebuild results and time. Three failed
  frames on a window, or any reset report, mean rebuild; a second native
  rebuild within 60 s, or a failed native rebuild, means ANGLE (only when
  `--gl auto`); ANGLE failing too, or more than four rebuilds in 60 s, means
  give up: a replacement process, three at most, then the normal failure
  dialog (D1170).
- **Rebuild** (`Running::recover`, run from `App::settle` where the
  `ActiveEventLoop` is available): mark lost, drop the session, timers, egui,
  **both windows** and the context, in that order (WGL sets a window's pixel
  format once, so windows are never reused), release the context from the
  thread (glvnd refuses an EGL context while a GLX one is current), build a new
  `Stack` on the chosen backend, restore fullscreen, monitor, maximized and
  shown/hidden state (the output window is recreated with the same
  visibility), resume the adaptive render scale, and reload the scene at its clock
  with its control values. Audio, library, console and screenshot state are
  not GL state and carry over untouched.
- **Records**: each loss and rebuild is a `CONTEXT` failure record, plus an
  `INFO` line the console shows. `STROBE_FAULT` injects a loss for testing
  (DEBUGGING.md).

## Diagnostics wiring

`main` follows `strobe_diag`'s documented order: register the notifier (the
same `dialog::show_error` the startup-failure path uses), run as the crash
monitor if asked, `strobe_diag::init_as(role)`, `--diagnose`, then
`crash::start_monitor()` held for the run. After the GL context exists its
vendor, renderer, version and backend go into the session context, driver
debug output is switched on (`gldebug`), and the scene name, render size and
frame counter are kept current. Shader compile failures, scene load errors,
script faults, resize failures and startup failures are `strobe_diag::failure`
records (`failures.rs`), so the log, the console and a crash report agree.

## Audio, scripts and performance

- **Audio** (`audio.rs`): one `AudioInput` for the run. Capture opens on a
  thread; until it is up, and whenever capture is in `SilentFallback`, the scene
  hears silence (D1227). Synthetic audio plays only when `--audio` asks for it.
  Settings (device, reactivity, speed, tap tempo) live in
  the app and are applied through the capture's atomics.
- **Scripts** (`script.rs`, `session.rs`): one `ScriptHost` per scene. Its
  first frame runs at load so the uniforms it creates are compiled into the
  shaders (`ScenePlayer::with_extras`), after which the uniforms are sealed:
  a later new name is refused and nothing compiles mid-show (D62, D161).
  Writes to `meta/` controls go to the session's meta bank
  (`strobe_scene::meta`, D160), which the output post stage renders from
  (D180).
- **Performance** (`perf.rs`): GPU time from a four-slot ring of timer
  queries feeds `AdaptiveScale`; budget is one refresh period of the output
  monitor; the render-scale slider is the ceiling; nothing changes in the
  first second after a scene load. See D64. Shown with vsync and a known
  refresh rate, each presented frame's interval feeds it too, and sustained
  missed refreshes step the scale down even with the mean under budget
  (D314).

## Scene player internals (`strobe-gfx/src/player.rs`)

- **Programs.** By default there is one program per pass, with
  `const int PASSINDEX = n;`. The alternative is one shared program with
  `uniform int PASSINDEX`. Uniform locations and sampler units are
  resolved when the program links and stored in `Compiled`.
- **Targets.** Each listed pass gets one texture plus FBO, or two when
  `DOUBLE_BUFFER` is set (ping-pong). The final pass always ping-pongs,
  so `syn_FinalPass` is the previous frame. Every new target is cleared
  to `vec4(0)`.
- **Read rule.** When pass `i` samples target `j`: for `j < i` it reads
  this frame's output; for `j >= i` it reads last frame's.
- **Audio textures.** `upload_audio(&AudioTextures)` quantises the spectrum
  and level-trail texels into staging buffers kept between frames and
  uploads only a texture some pass samples (1D on desktop, one-texel-high 2D
  on GLES).
- **Final-pass readback.** `enable_final_pass_readback` builds a
  `readback::FinalPassReader`: the downsample chain and a ring of three
  pixel-pack buffers, each with a fence. `render` ends with `capture`: blit
  down, start a read, poll the oldest slot with a zero-timeout wait and
  copy it out only if signalled. `final_pass_pixels` is the frame two
  renders ago (D162). No `glGet*`, no allocation, no wait.
- **Two-step build.** `ScenePlayer::begin` hands every pass's shader to the
  driver and returns a `PendingPlayer`; `PendingPlayer::ready` polls it
  (not a counted driver query) and `finish` resolves locations and
  allocates. `with_extras` is `begin` then `finish`. Hand loads, the
  playlist precompile, the launch prerender and VR's eyes use the split
  (D555, D859, D860).
- **Script uniforms.** `with_extras` declares the script's uniforms in every
  program and resolves their locations at link time; `set_script_uniforms`
  copies this frame's values into a reused buffer.
- **Cube maps.** Loaded at scene load by `assets::load_cubemap` (six faces,
  or one strip/cross picture) into a `gl::Texture` whose target is
  `TEXTURE_CUBE_MAP`. A cube that fails stays `None`, its sampler reads a
  1x1 black cube, and the reason is returned by `take_asset_problems()` for
  the host's failure path (D185).
- **Media.** `media::Media` holds the `syn_Media` picture: a decoder thread
  (`assets::spawn_decoder`) sends decoded pictures, `render` uploads at most
  one per frame (`poll_media`), and `current(time)` only picks which
  already-uploaded texture to bind. `set_media` swaps in a user-chosen file
  once its first picture lands (D186).
- **Sampler units.** Units are assigned in a fixed order: `syn_FinalPass`,
  `syn_Media`, `syn_Spectrum`, `syn_LevelTrail`, `strobe_ShadertoyAudio`,
  pass targets, images,
  cubemaps. Each sampler gets its own unit even when the driver optimised
  it out, so a `samplerCube` never shares a unit with a `sampler2D`,
  which GL rejects at draw time.

## Shader assembly (`strobe-scene/src/assemble.rs`)

```
#version 330 core | #version 300 es (+ precision statements)
uniforms: standard, audio scalars, syn_Spectrum/LevelTrail, controls,
          pass targets, images, cubemaps, transition uniforms, script extras
const float PI; vec2 _xy, _uv, _uvc; out vec4 strobe_FragColor;
#define texture2D texture
<strobe-ssf-lib>
#line 1 1        ← user code is source string 1
<main.glsl>
#line 1 2
void main() { _xy/_uv/_uvc setup; strobe_FragColor = renderMain(); }
```

`map_error_line` reads Mesa, NVIDIA and ANGLE/AMD/Intel log formats, so
an error points at `main.glsl:N`. Where the driver gives a column (Mesa
only), `driver_column`, `compiled_column` and `original_column` put it
back on the user's line, and the error reads `main.glsl:N:C` (D263).

## Playlists (`strobe-playlist`)

Pure: no GL, no threads, no system clock, no I/O except `file::load` / `save`
and `ResumePoint::save` / `load` (both atomic). Depends on serde, toml, toml_edit and
thiserror only; it does not depend on `strobe-audio` or `strobe-scene`
(the clock takes a `BeatInfo`, overrides use its own `ControlValue`).

| Part | Module | Entry points |
|---|---|---|
| model | `model`, `duration` | `Playlist`, `Section`, `Cue`, `CueSettings`, `DurationSpec` (`90s`, `1:30`, `32 bars`, `rand(a, b)`) |
| inheritance | `resolve` | `resolve()` to `ResolvedCue`, `identity()`, `distinct_scenes()` |
| file | `parse`, `write`, `file` | `parse::parse`, `write::to_toml`, `file::load` / `save`; errors carry line and column |
| generator | `generate`, `rng` | `generate(&LibrarySnapshot, &GenerateSpec)` to a `Section`; `SplitMix64` |
| timeline | `timeline`, `schedule` | `Timeline::from_playlist`, `total_runtime`, `locate`, `place`, `wall_time` |
| playback | `clock`, `tempo` | `PlaylistClock::tick(dt, &BeatInfo)`, `apply(Command)`, `drain_events()` |
| resume | `resume` | `PlaylistClock::resume_point()` / `restore()`, `ResumePoint` TOML |

The playlist tick sits where the frame section above says it will (step 3b):
after input, before the scene renders. It lives in `strobe-app`'s `show`
module, which is the glue and the only place the pure crate meets a GPU:

| Module | What |
|---|---|
| `show::run` | `Show`: the precompile (one step per control frame), the frame, warm-up, transitions, commands, the compile counter. Lent an `Env` (context, the live scene's slot, the compositor, audio) per call. |
| `show::cache` | `SceneCache<T>`: a slot per distinct scene, progress, take and put back. Each slot holds a parked `Session` (targets at 1x1, D151). |
| `show::resolve` | Scene references to folders (exact library names, paths beside the playlist); control overrides to `ControlBank` writes, with a reason for each refusal. |
| `show::start` | Wall clock, then resume point, then the first cue. |
| `show::resume`, `show::watch` | The resume file on its own thread, every 5 s; the file watcher (a `stat` a second). |
| `show::view`, `show::generate` | Timeline rows for the Playlist view; the Generate form and the library snapshot. |
| `ui::playlist` | The Playlist view. |

Where a scene is at any moment: the cache (parked, 1x1), `Stack::session` (the
clock's current cue, full size), `Show::outgoing` (during a transition, full
size) or `Show::warming` (from `WarmUp` to its cue, half each edge). A scene is
in exactly one of them. `strobe-gfx`'s `Compositor` mixes live and outgoing at
the clock's `progress`; its program is compiled once when the context opens.
`Gl::shader_compiles()` is how a test or the show itself proves nothing
compiled after the load. See D73-D77 for the clock's rules and D150-D158 for
the app side.

## Shadertoy import (`strobe-shadertoy`)

Four layers, kept apart (AGENT_RESEARCH section 9). Acquisition (D110-D117)
ends in the same JSON the converter reads, so a shader fetched by id, sent
by the userscript or dropped as a file is converted the same way.

```
(a) id        ShaderId::parse        URL / embed link / bare id          id.rs
(b) model     Shader::from_json      API {"Shader":..} or bare export     model.rs
    acquisition  REST API by id (path B), loopback listener for the       acquire/, listener/
                 userscript (path A), textures into a shared cache
(c) convert   convert(&Shader, &Options) -> Converted                    convert/
      plan      order buffers A..D, bind channels, decide the clock       plan.rs
      dialect   token-level rewrite of each tab's code (D94)              dialect.rs, glsl.rs
      shim      per-pass GLSL: shim + Common + tab + entry (D91)          shim.rs
      scene_json  scene.json from Serialize structs (deterministic)       scene_json.rs
      write     hidden staging folder, one rename                         write.rs
(e) strobe-import <file.json> [--out DIR] [--name N] [--assets DIR] [--strict] [--force]
```

What it writes, and how the player runs it:

```
<name>-<id>.synScene/
  scene.json            PASSES [st_clock?, st_buf_a..d], PASS_SOURCES, IMAGES,
                        CONTROLS (the five "Strobe" controls), SOURCE
  main.glsl             the Image pass (the final PASS_SOURCES entry)
  passes/*.glsl         st_clock (when a pass reads time), buffer_a..buffer_d
  images/               fetched textures, st_black.png, pending-assets.json
```

- The player builds one program per pass from that pass's own file
  (`SceneFolder::shader_for`), names the file in compile errors
  (`file_for`), and ignores a request for a shared program (D90).
- `st_clock` is an ordinary one-pixel float pass; nothing in the frame loop
  knows about it (D91).
- Audio inputs sample `strobe_ShadertoyAudio`, filled inside
  `upload_audio` only when a pass samples it; `iDate` is `strobe_Date`
  (D93).
- Every fixture under `crates/strobe-shadertoy/tests/fixtures/` is original
  and in exact export shape; the render tests convert, write, load and
  render them on both dialects.

## Auto-generated controls (`strobe-autocontrol`)

Pure analysis, a rewrite that keeps line numbers, and one stage that needs a
GL context. See D123-D126 for the rules. The library takes the context from
its caller (`generate(&Gl, &Caps, ..)`); the CLI gets one from
`strobe_gfx::offscreen`, headless or a hidden window (D140). `generate` is a
`Job` run to its end; the browser takes a `Job::step` per animation frame
(D558).

```
Sources (per-pass GLSL)          source.rs     Scan: tokens + offsets + depth;
   │                                           Shadertoy shim/entry excluded
   v
analyze()  -> Candidate[]        analyze/      consts (#define/const), expr
   │                                           (time, loops, colour, scale/freq)
   v rewrite::apply (ALL as uniforms, placeholder names)
   v score::Rig::new  (compile once)
   │   per probe: reset history, fresh ControlBank, 10 frames @160x90,
   │   synthetic audio; score = mean |diff| to baseline, nudged down and up
   v
dead / black / does-not-compile dropped, top K kept   generate.rs
   v naming::assign, rewrite::apply (only the kept), verify compile + fidelity
Generated { report, sources, control_lines, folder }
   v output::write_scene           <name>-auto.synScene (a copy; the worker never
                                   writes the scene it measured, D202)
```

- `Rig` compiles the scene once; probes only change uniform values.
- The original scene is compiled and rendered first, so a broken scene is
  reported as such, and the finished scene's default picture is compared with
  the original (`Report::fidelity`).
- The app runs it in a worker process (`strobe-autocontrol` as a child,
  D202), so a slow or crashing measurement never touches the show. Its
  review (D219) keeps, drops, renames and re-ranges each control; the
  result is opened as the copy or, on *Save to this scene*, copied back
  over the files it rewrote, each backed up first (`generate::save_into`,
  D488).
- The browser sandbox runs it on the page's context between the scene's own
  frames (`Sandbox::generate_step`, D558). A build is polled rather than
  waited for where the browser offers `KHR_parallel_shader_compile`, and the
  result comes back as files (`output::rewritten_files`), not a folder.

## Deliberate, not oversights

Read [`DECISIONS.md`](DECISIONS.md) for the full reasoning.
The short list:

- **Native OpenGL via glow, not wgpu.** naga's GLSL frontend rejects too
  much real Shadertoy/SSF code. ANGLE (GLES 3.0 on D3D11) is the
  fallback for machines with a broken WGL driver. It goes through the
  same glutin EGL code path, pointed at ANGLE's `libEGL.dll`.
  `--gl angle-vulkan|angle-gl|angle-d3d11` picks ANGLE's backend through
  `ANGLE_DEFAULT_PLATFORM`, set by `gl::angle::choose_from_args` as the
  first call in each binary's `main` (before any thread), and the renderer
  string is checked afterwards (D485). Keep that call first.
- **`#version 330 core` on every desktop context.** SSF code relies on
  desktop GLSL's implicit int→float conversion (`PASSINDEX == 0.0`
  appears in real scenes), which GLSL ES rejects.
- **One program per pass, with `PASSINDEX` a compile-time constant.**
  Register allocation follows the heaviest path in a program. `--shared`
  in the bench measures the Synesthesia-faithful alternative.
- **The final pass is implicit.** `PASSES` lists buffer passes, and
  `renderMain` then runs once more with `PASSINDEX == PASSES.len()` to
  produce the output. This is confirmed against real scenes.
- **`color` controls are `vec3`.** The SSF docs say so, even though ISF
  uses `vec4`.
- **Smoothing is frame-rate independent:**
  `alpha = 1 - (1 - PARAMS)^(dt*60)`. That equals SSF's per-frame
  behaviour at 60 fps and covers the same wall-clock time at any rate.
- **Literal pass sizes are absolute pixels, as in Synesthesia (D194).**
  `$WIDTH`/`$HEIGHT` expressions are fractions of the design resolution
  (D11), so they follow the output and render scale; `FIXED_SIZE`
  overrides either way (D191). Our own scenes use expressions where they
  want the render-scale lever.
- **The scene library in `scenes/` is original work.** Shadertoy is
  unreachable from cloud containers (Cloudflare 403), and the community
  Synesthesia scenes found so far carry no license. Don't commit
  third-party scenes without a license that allows it.

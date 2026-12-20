<div align="center">

<img src="assets/brand/banner.png" alt="Strobe, shader visualizer: the ribbon mark beside the wordmark">

**A VJ engine for audio-reactive GLSL scenes, in Rust. Native OpenGL 3.3, built to hold 60 fps on a 2012 laptop.**

[![CI](https://github.com/lnorton89/strobe/actions/workflows/ci.yml/badge.svg)](https://github.com/lnorton89/strobe/actions/workflows/ci.yml)
&nbsp;[Release v0.6.0](https://github.com/lnorton89/strobe/releases/latest)
&nbsp;·&nbsp;[MIT + Commons Clause](LICENSE)
&nbsp;·&nbsp;[Browser sandbox](https://strobe.lnorton89.workers.dev)

[Docs](docs/README.md) · [Getting started](docs/GETTING_STARTED.md) · [User guide](docs/USER_GUIDE.md) · [Building](docs/BUILDING.md) · [Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Contributing](CONTRIBUTING.md)

![Fifteen of Strobe's own scenes, rendered by strobe-bench](docs/images/hero-scenes.png)

<sub>Fifteen of the library's scenes, rendered by `strobe-bench` on an NVIDIA GTX 1080 Ti.</sub>

</div>

Strobe plays Synesthesia's `.synScene` scenes (GLSL plus a JavaScript API)
unchanged, imports Shadertoy shaders from the page, and runs long
playlists on a projector or LED wall. It draws through native OpenGL 3.3
core, with ANGLE on Direct3D 11 for machines whose GL driver fails.
Source-available, Windows first, with Linux building and running too.

> **Status: for testing, not yet for production.** Windows is the target and
> has been checked on four real machines: a ThinkPad T480 (Intel UHD 620),
> desktops with a GTX 1080 Ti and an RX 580, and a venue mini-PC (Ryzen 3
> 3200U, Vega 3) driving a projector. Linux builds and runs on X11 and
> Wayland (checked on Mesa's software renderer, not yet on a real Linux
> GPU). macOS does not run yet. What is verified, and where, is in
> [`STATUS_AUDIT.md`](docs/STATUS_AUDIT.md); what is not yet (MIDI hardware,
> live Shadertoy import, phones, an HD 4000) is in
> [`COMPATIBILITY.md`](docs/COMPATIBILITY.md).

## Why Strobe

- **Native GL, not wgpu.** Scenes are GLSL handed straight to the driver's
  compiler, because naga's frontend rejects too much real Shadertoy and SSF
  code. The floor is OpenGL 3.3 core, roughly a 2012 Intel HD 4000 (not yet
  tested on one; the slowest measured are an Intel UHD 620 and an AMD Vega 3).
- **`.synScene` with its JS API.** Multi-pass scenes, every control type,
  images, cube maps, media, transitions and `script.js` (QuickJS, with an
  interrupt budget so a `while(true){}` cannot hang the show).
- **Shadertoy import.** A userscript posts a shader from its page; buffers
  A to D become passes and the audio channel is your live sound. Controls can
  be generated for scenes that have none.
- **Long playlists.** TOML you can write by hand or generate from scene tags;
  every scene is compiled before it plays, the next one warms up off screen,
  and the show resumes after a crash.
- **Show safety.** BLACKOUT always in the same place, the last good scene keeps
  playing if an edit fails to compile, a lost GL context is rebuilt, a frame-loop
  watchdog, and crashes leave a report and a minidump.
- **A deck, and remotes.** Stage a scene and mix it over the running show;
  drive it from MIDI and OSC, or from a phone or another Strobe over the LAN
  (opt-in, trusted networks only).
- **VR, Spout and NDI.** An experimental OpenXR output (screen, dome, sphere,
  immersive; run on a Vive Pro, built from source), and the finished picture
  shared by Spout and NDI.
- **A browser `/play`.** [Strobe's own player compiled to wasm](https://strobe.lnorton89.workers.dev),
  as a Shadertoy-style sandbox on WebGL2.

| | Synesthesia | Strobe |
|---|---|---|
| Scene format | SSF | SSF, read as-is; Strobe's extensions are extra keys Synesthesia ignores |
| Shadertoy | Ported by hand | Imported from the page, multipass, live audio |
| Playlists | Each item carries its own settings | Inherited settings, a tag-based generator, beat-locked lengths, a wall-clock anchor |
| Broken GL driver | Does not start | Falls back to ANGLE |
| A `while(true){}` in a script | Hangs | Interrupted; the scene keeps rendering |

Strobe is an independent project: it is not made by, endorsed by or
affiliated with Synesthesia's makers, and it ships none of their scenes.
Details of everything above are in [`docs/FEATURES.md`](docs/FEATURES.md).

## Quick start

**Run it (Windows).** Download the zip from
[Releases](https://github.com/lnorton89/strobe/releases), unzip, run
`strobe.exe`. Click a scene, press **F11** to put the output on the second
screen, pick your input under **Settings > Audio**. New to VJing? Start at
[Getting started](docs/GETTING_STARTED.md).

**Build it.** rustup fetches the toolchain pinned in `rust-toolchain.toml`; on
Windows that needs the MSVC build tools, on Linux a few packages
([Building](docs/BUILDING.md)).

```bash
git clone https://github.com/lnorton89/strobe && cd strobe
cargo run --profile release-fast -p strobe-app                      # optimised, quick to rebuild
cargo run --release -p strobe-app -- --scene 05-domain-warp --show-output
cargo run --release -p strobe-app -- --playlist playlists/example.toml
cargo run --release -p strobe-app -- --gl angle                     # force ANGLE
cargo run --release -p strobe-app -- --diagnose                     # GPU, driver and audio report
cargo xtask bench -- --size 1280x720                                # render and time every scene
```

Keys: Left and Right step the scene, Space holds, B blacks out, T taps tempo,
Ctrl+K opens the command palette. `strobe --help` lists every flag.

## Architecture at a glance

A Cargo workspace of twenty crates with enforced layers: **only the app knows
about everything, only `strobe-gfx` touches the GPU, and everything that can be
tested without a GPU is.** One thread owns the GL context and runs the frame;
workers for audio, MIDI, OSC, the remote and the rest hand it values through
bounded queues it never waits on.

```mermaid
flowchart TD
    app["strobe-app<br/>windows, frame loop, UI"]
    shadertoy["strobe-shadertoy<br/>Shadertoy to a scene folder"]
    autocontrol["strobe-autocontrol<br/>control generation"]
    script["strobe-script<br/>QuickJS, the JS API"]
    audio["strobe-audio<br/>capture, FFT, BPM"]
    io["strobe-io<br/>MIDI and OSC"]
    gfx["strobe-gfx<br/>GL"]
    scene["strobe-scene<br/>scene.json, controls, shaders"]
    ssf["strobe-ssf-lib<br/>SSF GLSL library"]
    others["playlist, remote, projector,<br/>capture, output, diag"]

    app --> shadertoy & autocontrol & script & audio & io & gfx & others
    autocontrol --> gfx
    shadertoy --> scene
    script & audio & io & gfx --> scene
    scene --> ssf
```

Arrows point at what a crate depends on (the main edges;
[`ARCHITECTURE.md`](docs/ARCHITECTURE.md) has every one). Beside the app sit
`strobe-bench`, `strobe-forge` (the scene-from-image checker), `strobe-web`
(the website's sandbox), `strobe-conventions` (the house rules as tests) and
`xtask`.

| Crate | Owns |
|---|---|
| [`strobe-gfx`](crates/strobe-gfx/README.md) | The GL boundary (all `unsafe` is in `gl/`), context providers (native, ANGLE, headless), the scene player, compositor, post stage, adaptive resolution |
| [`strobe-scene`](crates/strobe-scene/README.md) | The SSF model, control runtime, meta controls, presets and the shader assembler. No GL, no clock |
| [`strobe-script`](crates/strobe-script/README.md) | The QuickJS host for Synesthesia's JavaScript API |
| [`strobe-audio`](crates/strobe-audio/README.md) | Capture, FFT, bands, onsets, BPM, the audio textures |
| [`strobe-playlist`](crates/strobe-playlist/README.md) | Playlists, TOML, inheritance, the generator and the clock. Pure |
| [`strobe-io`](crates/strobe-io/README.md) | MIDI and OSC, mappings with learn and soft takeover, macros, OSC feedback |
| [`strobe-shadertoy`](crates/strobe-shadertoy/README.md) | Shadertoy import and its loopback listener |
| [`strobe-app`](crates/strobe-app/README.md) | The `strobe` binary, the frame loop and the egui UI |

The rest, with the frame step by step, is in
[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md); the reason behind each
non-obvious choice is a file in [`docs/decisions/`](docs/decisions/).

## Performance

Performance is a feature: the per-frame path does not allocate or ask the
driver anything, and adaptive resolution lowers the render scale when a scene
goes over its budget. Measured with `strobe-bench` (frame time in ms, 60 fps
needs under 16.7):

| Machine | Scene | Setting | Frame |
|---|---|---|---:|
| RX 580 (LIGHTNING) | 04-voronoi-glass | 1280x720, native GL | 0.35 ms |
| RX 580 (LIGHTNING) | 09-sdf-cathedral | 1920x1080, native GL | 3.16 ms |
| Ryzen 3 3200U, Vega 3 (venue mini-PC) | 05-domain-warp | 1920x1080, native GL | 9.96 ms |
| Ryzen 3 3200U, Vega 3 (venue mini-PC) | 14-electric-bloom | 1920x1080, native GL | 18.74 ms |
| ThinkPad T480, UHD 620 | 04-voronoi-glass | 1280x720, native GL | 7.65 ms |
| ThinkPad T480, UHD 620 | 09-sdf-cathedral | 1280x720, native GL | 20.44 ms |
| ThinkPad T480, UHD 620 | 10-volume-clouds | 1280x720, native GL | 193.26 ms |

The rows come from different dates and builds, so read each against its own
section of [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md), which has the full
tables, the render-scale sweeps and the ANGLE comparison. `10-volume-clouds`
is the stress scene at the top of the load ladder and does not run at 60 fps
on the UHD 620 at any scale. The T480 rows are an early run (2026-10-09, before
the D310 scene optimisations); render
scale and adaptive resolution are the lever on that class of GPU.

## Compatibility

Windows is the supported target; Linux runs on Mesa; macOS is not built. The
supported, degraded and unsupported matrix, each status with its evidence, is
[`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md).

## Status and roadmap

[`ROADMAP.md`](docs/ROADMAP.md) shows what is done and what is next,
[`IMPLEMENTATION_BACKLOG.md`](docs/IMPLEMENTATION_BACKLOG.md) is the one
register of open work, and [`STATUS_AUDIT.md`](docs/STATUS_AUDIT.md) holds the
evidence for each verified claim.

## Contributing

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`CLAUDE.md`](CLAUDE.md) first.
The house rules are enforced by the build: file headers, no `unwrap` or `panic`,
`unsafe` only at the GL boundary and a few named native calls, warnings are
errors. One command runs what CI runs, as lanes:

```bash
cargo xtask ci          # fmt, lint, check, test, deny, generated, render, build, package, site
cargo test --workspace
```

Open a pull request from the [template](.github/pull_request_template.md) with
a conventional commit subject (`feat:`, `fix:`, `docs:` ...): they build the
changelog. Logs, crash reports and `STROBE_LOG` are in
[`docs/DEBUGGING.md`](docs/DEBUGGING.md).

## Licence and credits

MIT with the [Commons Clause](https://commonsclause.com/) and an added
permission. You may use, change and share Strobe, and run it for pay:
performances, installations, events, hosting it for others. You may not sell
Strobe itself: its source, programs built from it (modified or not), or a
product that includes it or a substantial part of it, under its own name
or any other. That makes it source-available, not open source. See
[LICENSE](LICENSE) for the exact terms. Releases up to v0.1.0 were MIT alone.

Every Shadertoy shader carries its author's licence, and most are
non-commercial (CC BY-NC-SA 3.0 by default). Strobe records the source and
author of every import; check the licence before showing an imported shader in
a paid setting. Strobe ships only its own scenes, and Synesthesia's scenes are
covered by Synesthesia's EULA.

Strobe is built on many open-source projects. [THIRD_PARTY.md](THIRD_PARTY.md)
credits the contributors and lists every crate in the program with its licence
(generated by `cargo xtask credits`); the app shows it under Settings > About.

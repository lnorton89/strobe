# Strobe: hub for agents and contributors

Start here, then open the ONE page your task needs. Its *Status and known gaps*
section, where it has one, names the open work.

## What Strobe is

A Synesthesia-style VJ engine in Rust. It plays audio-reactive GLSL scenes (the
`.synScene` format, JavaScript API included), imports Shadertoy shaders and runs
long playlists. Windows first, on old laptops (OpenGL 3.3, roughly a 2012 Intel
HD 4000); Linux builds and runs; macOS later. Performance is a feature.

A cargo workspace: the app (`strobe-app`) sits on top, one crate per subsystem
below it, and lower crates never reach up. `scenes/` is the scene library, `site/`
the website, `cargo xtask` the tooling.

## Every session

1. **Update the docs in the same change as the code.** The page that owns the topic
   says what is true now: correct it, do not add a note under it. A new or changed
   setting also changes [USER_GUIDE](docs/USER_GUIDE.md), with its name, range,
   default and unit taken from the code.
2. Open work goes in the [backlog](docs/IMPLEMENTATION_BACKLOG.md), and only there.
   Search it for your item (`U-35`); do not read it through. When an item is finished,
   move it to the [ledger](docs/ledger/IMPLEMENTATION_BACKLOG.md) in the same change.
3. A choice that is not obvious gets a file in [decisions/](docs/DECISIONS.md). If it
   overturns an older one, say so at the top of the older one too.
4. "Compiled" is not "verified". Say which machine and backend proved a claim.
5. `git status` first. Stage files by name, never `git add -A`. Others may be working here.
6. Before you finish: `cargo xtask ci`. A frame path changed: `cargo xtask bench` before and after.
7. Commit subjects start `feat:`, `fix:`, `perf:`, `refactor:`, `docs:`, `test:`,
   `build:` or `ci:`. They become `CHANGELOG.md`, which is generated: never edit it.

To iterate: `cargo run --profile release-fast -p strobe-app`, not `--release`.

## Rules the build enforces

No `unwrap`, `expect`, `panic!`, `todo!` or `unreachable!`, not even in tests. No
`#[allow]`, no wildcard enum arms. `unsafe` only in its few files. Every source file
opens with the header banner. No allocation and no `glGet*` in a frame. Crates keep
their layers. Links and `D<n>` numbers resolve. In full:
[CONTRIBUTING](CONTRIBUTING.md#rules-the-codebase-enforces).

## Things that are deliberate, not oversights

OpenGL through glow and not wgpu, `#version 330 core`, one program per pass, `vec3`
colours, and more. Before "fixing" an odd choice, read
[the list](docs/ARCHITECTURE.md#deliberate-not-oversights) and search
[decisions/](docs/DECISIONS.md).

## Map

### The app
- [strobe-app](crates/strobe-app/README.md): windows, panes, settings, command line
  - [UI_DESIGN](docs/UI_DESIGN.md): how the UI is meant to work; find your pane's section
  - [UI_REVIEW](docs/UI_REVIEW.md): the form grammar new panes use
  - [branding](docs/branding.md): theme colours, icon, mark
- [ARCHITECTURE](docs/ARCHITECTURE.md): crate layers, the frame loop, context loss

### Picture
- [strobe-gfx](crates/strobe-gfx/README.md): the GL renderer and scene player
  - [RENDERER_SEAM](docs/RENDERER_SEAM.md): what the app may ask of a renderer
- [strobe-output](crates/strobe-output/README.md): NDI and Spout
- [strobe-capture](crates/strobe-capture/README.md): webcams
- [VR](docs/VR.md): output in a headset

### Scenes
- [strobe-scene](crates/strobe-scene/README.md): the scene format, controls, reactions, presets
  - [strobe-ssf-lib](crates/strobe-ssf-lib/README.md): the GLSL functions scenes call
  - [strobe-script](crates/strobe-script/README.md): `script.js`
- [strobe-shadertoy](crates/strobe-shadertoy/README.md): Shadertoy import
- [strobe-autocontrol](crates/strobe-autocontrol/README.md): controls found in a shader by themselves
- [strobe-forge](crates/strobe-forge/README.md): checking a scene; a scene from a picture
- [strobe-llm](crates/strobe-llm/README.md): AI providers
- [AGENT_RESEARCH](docs/AGENT_RESEARCH.md): how Synesthesia and Shadertoy really behave, checked upstream
- [COMPATIBILITY](docs/COMPATIBILITY.md): what matches Synesthesia; [OPEN_QUESTIONS](docs/OPEN_QUESTIONS.md): what nobody has checked

### Sound and show
- [strobe-audio](crates/strobe-audio/README.md): bands, hits, tempo
- [strobe-playlist](crates/strobe-playlist/README.md): playlists, cues, timing
- [strobe-io](crates/strobe-io/README.md): MIDI, OSC, game controllers, mappings, macros
- [strobe-remote](crates/strobe-remote/README.md): phone and desktop remote
- [strobe-projector](crates/strobe-projector/README.md): projector power
- [strobe-net](crates/strobe-net/README.md): sockets; use these, not std's

### When it breaks, and how fast it is
- [DEBUGGING](docs/DEBUGGING.md): logs, crashes, `STROBE_*` switches
  - [strobe-diag](crates/strobe-diag/README.md): the crate behind them
- [strobe-bench](crates/strobe-bench/README.md): frames and timings without a window
  - [BENCHMARKS](docs/BENCHMARKS.md): measured numbers; search for your scene or machine
- [hardware/](docs/hardware/README.md): the test machines

### Building and shipping
- [BUILDING](docs/BUILDING.md): from source, per system
- [CONTRIBUTING](CONTRIBUTING.md): rules, branches, pull requests, releases
  - [strobe-conventions](crates/strobe-conventions/README.md): the rules as tests
  - [xtask](crates/xtask/README.md): every `cargo xtask` command
- [site/](site/README.md): the website; [strobe-web](crates/strobe-web/README.md): its `/play` engine

### Where the project stands
- [ROADMAP](docs/ROADMAP.md): now and next; update it when you finish something, and move merged work to its
  [ledger](docs/ledger/ROADMAP.md)
- [STATUS_AUDIT](docs/STATUS_AUDIT.md): what is proven, on which machine; tick only with evidence
- [docs/README](docs/README.md): every document, research and history included

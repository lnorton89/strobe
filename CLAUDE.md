# Strobe: working notes for agents

Strobe is a Synesthesia-style VJ engine in Rust. It plays audio-reactive
GLSL scenes (the `.synScene` format, JavaScript API included), imports
Shadertoy shaders, and runs long playlists. It targets **Windows first,
on old laptops** (OpenGL 3.3 floor, roughly a 2012 Intel HD 4000), with
macOS and Linux later. Performance is a feature, not a polish step.

**Read these before changing anything:**

| Doc | When |
|---|---|
| [`docs/README.md`](docs/README.md) | To find a document. It is the map of `docs/`, grouped by purpose (use, write scenes, hack, project state, design and research); a new `docs/*.md` is listed there or the build fails (D932, D998). |
| [`docs/BUILDING.md`](docs/BUILDING.md) | Building from source, the Linux package lists, Nix and WSL2. The README keeps only the quick start (D998). |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | Always. It shows what's done, what's next, and the current state of each phase. **Update it when you finish something.** |
| [`docs/IMPLEMENTATION_BACKLOG.md`](docs/IMPLEMENTATION_BACKLOG.md) | Before writing down a gap anywhere. It is the one register of open work. A crate README's "Status and known gaps" only points at it: each gap names its item (`backlog X-NN`), a question (`Qnn`) or "by design" with its decision, and `strobe_conventions::known_gaps` fails the build otherwise (D490). |
| [`docs/STATUS_AUDIT.md`](docs/STATUS_AUDIT.md) | Before claiming something works. The evidence-based gap list: what is verified, on which machine, and each item's acceptance test. Tick an item only with evidence. |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Before adding a crate, moving code between crates, or touching the frame loop. |
| [`docs/DECISIONS.md`](docs/DECISIONS.md) | Before reversing a choice. Every non-obvious decision and its reason is logged in [`docs/decisions/`](docs/decisions/), one file each. Add one when you make one. |
| [`docs/OPEN_QUESTIONS.md`](docs/OPEN_QUESTIONS.md) | Things not yet verified against real Synesthesia behaviour. Check here before assuming. |
| [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md) | Before and after any change on a per-frame path. |
| [`docs/DEBUGGING.md`](docs/DEBUGGING.md) | When something hangs, crashes or misbehaves: where logs and crash reports go, `STROBE_LOG`, GL debug output, symbolicating a `.dmp`, and the T480 crash-report checklist. |
| [`docs/PLAN.md`](docs/PLAN.md) | The original design plan and its research sources. It's historical. Where it disagrees with DECISIONS.md, DECISIONS.md wins. |
| [`docs/AGENT_RESEARCH.md`](docs/AGENT_RESEARCH.md) | Before starting app, script, audio, Shadertoy, playlist, diagnostics, or performance work. It records verified upstream behaviour and integration contracts. |
| [`docs/UI_DESIGN.md`](docs/UI_DESIGN.md) | Before touching strobe-app UI. It defines the Perform-first information architecture, control UX, workspaces, theme/motion rules, and UI acceptance criteria. |
| [`docs/UI_REVIEW.md`](docs/UI_REVIEW.md) | Before UI work, alongside UI_DESIGN.md. An audit of what the app actually draws (screenshot evidence), the systemic problems, the order of fixes and their progress (all done, D464-D484). New panes use its form grammar (`ui::form`). Where the two disagree about the current state, this one was checked against the screen. |
| [`docs/branding.md`](docs/branding.md) | Before touching the theme colours, the icon, the title-bar mark, README imagery or release graphics. The SVGs in `assets/brand/` are the sources; run `cargo xtask brand` after editing one. |

## Commands

```bash
cargo xtask ci [lanes] [--strict]                         # what CI runs, as lanes (D533); `doctor` lists what can run here
cargo xtask changelog [--check | --release vX.Y.Z]       # CHANGELOG.md is generated; never hand-edit it
cargo xtask nightly-notes --to <commit> [--from <commit>]  # what changed in a nightly, as its release page says it (D1370)
cargo xtask bench -- --size 1280x720                      # strobe-bench in release; args forwarded
cargo xtask corpus -- --library <dir>                     # load+compile+render every scene (scripts too), both dialects
cargo xtask symbolicate <crash.dmp>                       # minidump -> stack with function names and file:line
cargo run --profile release-fast -p strobe-forge -- check <scene> --reference <photo>   # frames, gates, timing, controls (D562)
cargo xtask brand [--check]                               # icon PNGs + .ico from assets/brand/*.svg
cargo xtask credits [--check]                             # THIRD_PARTY.md (About's credits) from git + Cargo.lock (D491)
cargo xtask decisions                                     # docs/DECISIONS_BY_AREA.md, the decisions by crate; not committed (D539, D851)
cargo xtask rc --zip <zip> --symbols <symbols.zip>        # release-candidate harness on a real Windows machine (D537)
cargo run --profile release-fast -p strobe-app            # optimised and incremental: iterate with this, not --release (D487)
cargo test --workspace --all-features                     # everything
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cargo clippy -p strobe-io --no-default-features --all-targets -- -D warnings   # Linux; the build with MIDI off
cargo clippy -p strobe-llm --no-default-features --all-targets -- -D warnings    # the LLM types without their HTTP client
cargo clippy -p strobe-forge --no-default-features --all-targets -- -D warnings  # the forge without its LLM client
cargo clippy -p strobe-web -p strobe-gfx --no-default-features --target wasm32-unknown-unknown -- -D warnings   # Linux; the browser engine (D544, D552)
cargo clippy --workspace --exclude strobe-script --exclude strobe-app --exclude strobe-shadertoy --exclude strobe-forge --exclude strobe-llm --all-targets --all-features --target x86_64-pc-windows-msvc -- -D warnings
cargo clippy -p strobe-shadertoy -p strobe-forge -p strobe-llm --no-default-features --all-targets --target x86_64-pc-windows-msvc -- -D warnings
cargo run --release -p strobe-bench -- --size 1280x720     # benchmark + frames
```

All of these are clean on the branch, and CI enforces them. A warning is
a build failure. CI's jobs run `cargo --locked xtask ci --strict <lanes>`,
so `cargo xtask ci` runs the same commands: the lanes `fmt`, `lint`
(actionlint and shellcheck on Linux, PSScriptAnalyzer on Windows, D541),
`check` (clippy; on Linux also `strobe-io`, `strobe-audio`,
`strobe-shadertoy`, `strobe-llm`, `strobe-forge` and `strobe-output` without their
default features, `strobe-web` and `strobe-gfx` for wasm32, rustdoc and the Windows
cross-check), `test`, `deny`, `generated`
(changelog, brand, credits), `render` (Linux: Xvfb, the scene
library and the corpus gate, D534), `build` (Windows: the optimised
binaries), `package` (Windows: the release zip, unpacked and checked,
D537) and `site` (the website: lint, types, unit tests, the static build
with its wasm engine, then the Playwright suite as an `e2e` step and the
`/play` smoke test on its own, D552, D863), with each host's
policy in `crates/xtask/src/ci.rs` (D533). On Linux and Windows CI runs
`test` in jobs of its own, dealt over two runners each with
`test --nextest --shard N/OF` (D1361).
`conventions` runs the conventions tests alone, which is all a docs-only
pull request runs (D531). A
step that does not apply here says `n/a`; one whose tool is missing says
`MISSING` and makes the run "partial", and `--strict` fails it. A dependency that arrives or leaves, or a new
contributor, needs `cargo xtask credits` and the regenerated
`THIRD_PARTY.md` committed.

`CHANGELOG.md` is **generated** from conventional-commit subjects by
`cargo xtask changelog`, so commit subjects matter and the file is never
edited by hand. Releases follow the order in `CONTRIBUTING.md`: write the
section with `--release` first, tag after, never move a tag.

The Windows cross-check excludes `strobe-script`, and `strobe-app` with
it because the app depends on the script crate. `strobe-shadertoy`, `strobe-llm` and
`strobe-forge` are checked separately without their `net` and `llm` features, whose TLS
(`aws-lc-rs`, D867) also compiles C for MSVC (D110); `cargo xtask ci` runs both steps. QuickJS is C, and
compiling it for MSVC needs the Windows SDK, so only a real Windows build
checks those two for Windows: CI's `windows` job, or the T480. The app has
no `#[cfg(windows)]` code of its own (its Windows branches are `cfg!`
values, which every host type-checks), so little is lost; keep it that
way.

### Seeing what you changed without a window

`strobe-bench` renders every scene in `scenes/` on a **headless** context
and writes a PNG per scene, `contact-sheet.png`, and `results.md` to
`target/bench/`. Open the PNGs to check visuals. Frames are a pure
function of time (fixed `dt`, synthetic 120 BPM audio), so two runs give
identical images.

In a cloud container with no GPU, the context is Mesa's llvmpipe. Install
it with `apt-get install -y libegl1 libegl-mesa0 mesa-utils`. Absolute
timings are CPU rasterisation, but the ranking between scenes and the
before/after delta of a change are meaningful. `--api gles` compiles
every scene in the GLSL ES dialect that the ANGLE path uses.

The renderer tests (`crates/strobe-gfx/tests/render.rs`) compile and
render against that same headless context in both dialects. Without
EGL they print a skip and pass. Set `STROBE_REQUIRE_HEADLESS_GL=1`
(CI's Linux job does) to make a missing driver fail instead.

Tests bind loopback only. The few that must bind every interface
(`0.0.0.0`) skip unless `STROBE_TEST_LAN=1`, which CI sets: on Windows
such a bind makes the firewall prompt once per test binary and worktree
(D503). A new test that needs one checks the variable the same way.

## Commit only what you changed

More than one agent may work here at a time. Run `git status` before
staging. Stage files by name. Never `git add -A`, `git add .`, or
`git commit -a`. Commit subjects use `feat:` / `fix:` / `refactor:` /
`docs:` / `test:` / `build:` / `perf:` / `ci:`.

PR bodies follow `.github/pull_request_template.md` (D985): open with
`gh pr create --body-file`, every section filled or marked n/a with a reason.

Line endings are `.gitattributes`' job: LF everywhere, Windows
included.

---

## Rules the build enforces

These are inherited from the owner's `rustaman` project and enforced by
lints or by tests in `crates/strobe-conventions`.

### Every source file opens with the header banner

A ruled block naming `Module:`, `Description:` and `Dependencies:`,
then a blank line, then the `//!` docs. `Module:` must match the file's
path: `crates/strobe-scene/src/control/kind.rs` is
`strobe_scene::control::kind`, a `lib.rs` is
`strobe_scene (library crate root)`, a `main.rs` is
`strobe_bench (binary crate root)`, and `tests/x.rs` is
`x (integration test)`. Copy an existing header and fix all three
fields. The banner is plain `//`; the reasoning belongs in the `//!`
block below it.

### No `unwrap`, `expect`, `panic!`, `todo!`, `unreachable!`, not even in tests

These are denied workspace-wide. Use `?`, `let … else`, or an explicit
fallback. Tests return `anyhow::Result<()>`, and every `assert!` carries
a message. Release builds use `panic = "abort"`, and the output window
is on a projector.

### `unsafe` lives only in `crates/strobe-gfx/src/gl/` (and `strobe-diag/src/native.rs`, and strobe-output's two Spout files)

- One named, private, **safe** function per unsafe operation. The
  `unsafe` block holds that one call and nothing else.
- Every block gets a `// SAFETY:` comment stating the actual reasoning.
  For GL calls that is the current-context invariant (`Gl` is built only
  by `gl::context` right after making a context current, and `Gl` is
  `!Send`) plus, for pointer-taking calls, the checked slice length.
- Every GL object has an owning type with a `Drop` (`Program`, `Texture`,
  `Framebuffer`, `VertexArray`, `Shader`); nothing outside `gl/` stores a
  raw handle. `strobe_conventions::gl_objects` checks it.
- No `pub unsafe fn`, and no unsafe in tests.
  `strobe_conventions::unsafe_boundary` fails the build otherwise.
- The compiler enforces it too: `unsafe_code` is denied workspace-wide,
  and the allowed modules say so with `#[expect(unsafe_code)]` (D541).

Need a new GL call? Add a leaf wrapper in `gl/mod.rs` next to its
siblings. Don't reach for `glow` from anywhere else.

The other places are `crates/strobe-diag/src/native.rs` (the crash
handler's callback, decision D41, Windows' power request that keeps a
fullscreen show awake, D556, and the reduced-motion query, D715) and
`crates/strobe-output/src/spout.rs` and `spout_receive.rs` (the Spout
library's vtable, D571), under the same leaf rules. Debug logging and
crash reports are described in
[`docs/DEBUGGING.md`](docs/DEBUGGING.md); use `log::` macros, not
`println!`, and `strobe_diag::failure::report` for anything a person
should see.

### `allow` is denied; use `#[expect(lint, reason = "…")]`

### `wildcard_enum_match_arm` is denied

Name every variant. That's what catches a new control type silently
rendering nothing.

### Constants live with what they govern

There is no `constants.rs`. Use a function-local `const` first, then a
module-private one, then `pub` in the module that owns the concept.

### Per-frame paths do not allocate or query the driver

Uniform locations and sampler units are resolved at link time
(`player::build_program`). Capabilities are decided once (`caps`). If a
draw path needs a fact, cache it when the scene loads. Never call
`glGet*` in the frame loop. Every state-query leaf in `gl/` starts with
`self.count_query();` (`strobe_conventions::driver_queries` fails the
build otherwise), and `render.rs`'s `a_playing_scene_asks_the_driver_nothing`
asserts `Gl::state_queries` stays still while a scene plays (D497).

### A socket that waits is `strobe-net`'s

A std socket with `set_read_timeout` loses data on Windows when the timeout
runs out as something arrives (D1143). Use `strobe_net::TimedStream` or
`TimedUdp` and `set_wait`; `strobe_conventions::timed_reads` fails the build
for `set_read_timeout` anywhere else outside tests (D1159).

### The crate graph keeps its layers

`strobe_conventions::architecture` walks `cargo metadata`'s graph and fails
when a crate reaches one its layer must not: the scene model a GPU, a
subsystem the renderer, the renderer an importer, anything the app
(D541). Move the code to a lower crate rather than adding the edge.

### Docs links and decision numbers are checked

A relative link in the Markdown must resolve, and a cited `D<n>` must have
its file, `docs/decisions/D<n>.md`, whose heading names the same number
(`strobe_conventions::docs`). One file per decision, so branches don't
collide (D531); take the next number after the highest on master and open
PRs. Every crate's
`build.rs` carries the header banner too, as `build (build script)`.

---

## Things that are deliberate, not oversights

Read [`docs/DECISIONS.md`](docs/DECISIONS.md) for the full reasoning.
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

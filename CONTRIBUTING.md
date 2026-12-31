# Contributing to Strobe

Strobe is a Synesthesia-style VJ engine in Rust: a GL renderer for
audio-reactive GLSL scenes, with an OpenGL 3.3 floor.

Start with [`CLAUDE.md`](CLAUDE.md), the hub: what every session needs, and
one line on each page, so you open the one your task is about. The rules in
full are [below](#rules-the-codebase-enforces).

## Reporting bugs

Use the bug report form on the
[issue tracker](https://github.com/lnorton89/strobe/issues). For a
graphics problem it asks for your GPU and driver version, which context
backend ran (native OpenGL or the ANGLE fallback), the scene, and the
render resolution, because the same scene can be right on one and wrong
on the other. Attach the output of `strobe --diagnose`, the newest crash
report from `%LOCALAPPDATA%\strobe\crashes\` if it crashed, and the
latest log from `%LOCALAPPDATA%\strobe\logs\`. Security vulnerabilities
are *not* reported there; see [`SECURITY.md`](SECURITY.md).

## Building and running

The toolchain is pinned in `rust-toolchain.toml`, and rustup fetches it
automatically.

```bash
cargo run -p strobe-app                               # debug: quick to rebuild
cargo run --profile release-fast -p strobe-app        # optimised, incremental: the one to iterate with
cargo run --release -p strobe-app                     # what users get: fat LTO, slow to rebuild
cargo test --workspace
cargo run --release -p strobe-bench -- --size 1280x720   # renders scenes/ headless
```

`--release` rebuilds slowly by design: fat LTO over one codegen unit
re-optimises every dependency after any edit, about five minutes on a
fast desktop and longer on a laptop. `release-fast` (D487) has the same
optimisation level, `panic = "abort"` and symbols without the LTO, and
rebuilds in seconds. Measured on a GTX 1080 Ti desktop after a
one-character edit in `strobe-app`, up to a linked binary: `--release`
290 s, `release-fast` 9 s, debug 5 s; a clean `release-fast` build is
about two minutes. It is not the shipped binary, so benchmark and release
with `--release`.

Two more things help on Windows, and both are your call rather than the
repository's (as in rustaman):

- **`rust-lld`**, which ships with the toolchain. Set
  `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=rust-lld.exe`, or put
  `linker = "rust-lld.exe"` under `[target.x86_64-pc-windows-msvc]` in your
  user-level `~/.cargo/config.toml`. It still needs the MSVC build tools.
  It is not set here because CI and the release build use `link.exe`, and
  a linker change there would change what ships.
- **Keep `target/` out of real-time antivirus scanning**: a Dev Drive, or a
  Defender exclusion for the checkout. A build writes thousands of files,
  and scanning each one can cost more than compiling it.

On Linux, the renderer tests and the bench need Mesa's EGL:
`apt-get install -y libegl1 libegl-mesa0`. Building the app also needs
`build-essential pkg-config libasound2-dev libpulse-dev`. [docs/BUILDING.md](docs/BUILDING.md)'s Linux section has
the full package list, and `nix develop` (see `flake.nix`) provides all of it.

## Before you submit

One command runs what CI runs, and stops at the first failure:

```bash
cargo xtask ci                 # every lane CI runs on this kind of host
cargo xtask ci check test      # just those lanes
cargo xtask ci doctor          # what can run here, and how to install the rest
```

CI's jobs run the very same lanes, `cargo --locked xtask ci --strict
<lanes>`, so the commands are written once, in `crates/xtask/src/ci.rs`
(D533): `fmt`, `lint` (the workflows and scripts: actionlint and
shellcheck on Linux, PSScriptAnalyzer on Windows), `check` (clippy; on
Linux also six crates without their default features, the browser
engine for wasm32, rustdoc and the Windows cross-check), `test`, `deny`,
`generated` (the changelog, release-notes, icon and credits checks),
`render` (Linux: the app on Xvfb, the scene library in both dialects and
the corpus gate), `build` (Windows: the optimised binaries), `package`
(Windows: the release zip, unpacked and checked) and `site` (the website:
`npm ci`, lint, typecheck, unit tests, the build with the wasm engine and
the whole Playwright suite (D863); it needs Node, the wasm target and
`wasm-bindgen` at Cargo.lock's version, D552). `conventions` runs the
conventions tests alone; a docs-only pull request runs only that (D531).

A step that does not apply to your host says `n/a`, as CI's job for that
host would. One whose tool is missing (the Windows target, `cargo-deny`,
`xvfb-run`) says `MISSING` with the command that installs it, and the run
ends as "partial", never as a pass. `--strict`, which CI passes, fails it
instead, and also fails a run that changed a tracked file. CI runs the
lanes on Windows, Linux and macOS, and its `ci-ok` check passes only when
every job that should have run passed. A warning is a build failure.

### What CI can and can't prove

The Linux jobs compile and render every test shader on a real GLSL
compiler (Mesa llvmpipe), in both the desktop GL 3.3 and GLES 3.0
dialects. Linux and Windows each run the tests in two jobs beside the one
for everything else, half of them in each (`cargo xtask ci test --nextest
--shard 1/2`, D1361). The Windows job proves the build, the context code, and the
optimised settings compile and link: a pull request builds
`release-fast`, and the shipping `release` build (fat LTO, about six
minutes on a runner) runs once the change is on master, and again for a
tag (D504). **Neither runner has a GPU or a
display.** Anything visual, and anything that depends on a real driver
(WGL, ANGLE, a real GPU's timing), needs a run on a real machine, and a
screenshot or bench result in the pull request.

## Rules the codebase enforces

Lints and `crates/strobe-conventions` fail the build for:

- a source file without the module header banner, or with a `Module:`
  that doesn't match its path;
- `unwrap`, `expect`, `panic!`, `todo!`, or `unreachable!` anywhere,
  including tests;
- `unsafe` outside `crates/strobe-gfx/src/gl/`,
  `crates/strobe-diag/src/native.rs` and `strobe-output`'s two Spout files
  (`spout.rs`, `spout_receive.rs`, D571), more than one unsafe operation in a
  function, a `pub unsafe fn`, or unsafe in a test;
- a crate that depends on one its layer must not (D541);
- a relative Markdown link that does not resolve, or a cited decision with
  no file in `docs/decisions/` (D497);
- `#[allow]` (use `#[expect(lint, reason = "…")]`) and wildcard enum
  match arms;
- a result thrown away with `let _ =` or `.ok();` outside tests and
  without a comment saying why (D267);
- a crate README gap that names no backlog item, open question or decision
  (D490);
- a CI workflow whose Rust version disagrees with `rust-toolchain.toml`,
  an action not pinned to a full commit SHA with a version comment, or a
  workflow with no top-level `permissions:`.

### The rules in detail

These are inherited from the owner's `rustaman` project. How each check works,
and how to fix a failure, is in
[`crates/strobe-conventions`](crates/strobe-conventions/README.md).

#### Every source file opens with the header banner

A ruled block naming `Module:`, `Description:` and `Dependencies:`,
then a blank line, then the `//!` docs. `Module:` must match the file's
path: `crates/strobe-scene/src/control/kind.rs` is
`strobe_scene::control::kind`, a `lib.rs` is
`strobe_scene (library crate root)`, a `main.rs` is
`strobe_bench (binary crate root)`, and `tests/x.rs` is
`x (integration test)`. Copy an existing header and fix all three
fields. The banner is plain `//`; the reasoning belongs in the `//!`
block below it.

#### No `unwrap`, `expect`, `panic!`, `todo!`, `unreachable!`, not even in tests

These are denied workspace-wide. Use `?`, `let … else`, or an explicit
fallback. Tests return `anyhow::Result<()>`, and every `assert!` carries
a message. Release builds use `panic = "abort"`, and the output window
is on a projector.

#### `unsafe` lives only in `crates/strobe-gfx/src/gl/` (and `strobe-diag/src/native.rs`, and strobe-output's two Spout files)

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

#### `allow` is denied; use `#[expect(lint, reason = "…")]`

#### `wildcard_enum_match_arm` is denied

Name every variant. That's what catches a new control type silently
rendering nothing.

#### Constants live with what they govern

There is no `constants.rs`. Use a function-local `const` first, then a
module-private one, then `pub` in the module that owns the concept.

#### Per-frame paths do not allocate or query the driver

Uniform locations and sampler units are resolved at link time
(`player::build_program`). Capabilities are decided once (`caps`). If a
draw path needs a fact, cache it when the scene loads. Never call
`glGet*` in the frame loop. Every state-query leaf in `gl/` starts with
`self.count_query();` (`strobe_conventions::driver_queries` fails the
build otherwise), and `render.rs`'s `a_playing_scene_asks_the_driver_nothing`
asserts `Gl::state_queries` stays still while a scene plays (D497).

#### A socket that waits is `strobe-net`'s

A std socket with `set_read_timeout` loses data on Windows when the timeout
runs out as something arrives (D1143). Use `strobe_net::TimedStream` or
`TimedUdp` and `set_wait`; `strobe_conventions::timed_reads` fails the build
for `set_read_timeout` anywhere else outside tests (D1159).

#### The crate graph keeps its layers

`strobe_conventions::architecture` walks the resolved graph (`Cargo.lock`'s
edges, with `cargo metadata` for the workspace's own) and fails
when a crate reaches one its layer must not: the scene model a GPU, a
subsystem the renderer, the renderer an importer, anything the app
(D541). Move the code to a lower crate rather than adding the edge.

#### Docs links and decision numbers are checked

A relative link in the Markdown must resolve, and a cited `D<n>` must have
its file, `docs/decisions/D<n>.md`, whose heading names the same number
(`strobe_conventions::docs`). One file per decision, so branches don't
collide (D531); take the next number after the highest on master and open
PRs. Every crate's
`build.rs` carries the header banner too, as `build (build script)`.

#### A test that binds every interface asks first

Tests bind loopback only. The few that must bind every interface
(`0.0.0.0`) skip unless `STROBE_TEST_LAN=1`, which CI sets: on Windows
such a bind makes the firewall prompt once per test binary and worktree
(D503). A new test that needs one checks the variable the same way.

#### Line endings

`.gitattributes` sets them: LF everywhere, Windows included.

## Writing docs

Update the page that owns the topic in the same change as the code (D1375).
Correct what is no longer true rather than adding a note under it; git keeps the
old text. A decision that overturns an older one is named at the top of the
older file too.

Reader-facing pages (the README, `docs/FEATURES.md`, `docs/GETTING_STARTED.md`,
`docs/USER_GUIDE.md`, `docs/COMPATIBILITY.md`, `docs/DEBUGGING.md`, this file and
anything the website shows) name the hardware, never the machine: "an RX 580
desktop", not its hostname, and no internal run labels. Hostnames belong in
`docs/hardware/`, the benchmarks, the backlog and the decisions, which are
engineering records.

## Scenes

`scenes/` is the base library and the benchmark set. Only commit scenes
you wrote, or scenes whose license allows redistribution, with the
license recorded in `scene.json`'s `CREDIT`/`DESCRIPTION`. If you change
a scene, re-run the bench and update `docs/BENCHMARKS.md`.

The corpus gate (D534) holds every library scene to an expected status in
`crates/strobe-app/tests/corpus-gate/library.json`, so a new scene needs a
line there (`"ok"` in both dialects), and a removed one loses its line. For
the scenes it lists under `images`, the final frame must also match the
baseline in `library.baselines/`. A change that is meant to alter one of
those frames takes the new frame from the `corpus-gate` artefact of the
pull request's CI run (`frames/<scene>.<dialect>.png`), since the baselines
are what Mesa's llvmpipe draws there. `strobe-corpus --expect <file>
--bless` rewrites the file and baselines from a local run, for when the
local driver is the one being checked.

## Branches

`master` is the default branch and always passes `cargo xtask ci`.

- **Everyone, dependabot and the owner's agent sessions included:** work on
  a topic branch and reach `master` through a pull request. `master`'s
  ruleset requires a pull request and the `ci-ok` check alone (D533, D869), so one merges
  once every job that should have run has passed. Ordinary pull requests are
  squash-merged; a release pull request is merged with a merge commit (see
  Releasing).

Delete a branch once it is merged. Never force-push `master`, and never
move a release tag (see Releasing).

## Pull request descriptions

A pull request's body follows
[`.github/pull_request_template.md`](.github/pull_request_template.md)
(D985): what and why with the backlog items and decisions, what changed,
how it was tested (the `cargo xtask ci` lanes, whether headless-GL tests ran,
screenshots for UI, the machine for any hardware run), per-frame numbers
where a frame path changed, the docs updated, and the risks. Anything found
and not fixed becomes a backlog item, named there. With `gh`, write the body
to a file from the template and run `gh pr create --body-file <file>`.

## Commit messages

Use conventional prefixes: `feat:`, `fix:`, `perf:`, `refactor:`,
`docs:`, `test:`, `build:`, `ci:`. They are not decoration: they build
`CHANGELOG.md`.

## The changelog

`CHANGELOG.md` is **generated** from the commit history by
`cargo xtask changelog`: every entry is a conventional-commit subject,
grouped under the release tag that shipped it, so do not edit it by
hand (released sections are rewritten on every run). A subject that does
not parse still appears, but under "Other". Merge commits are not listed;
the commits they bring in are. CI runs the check form:

```bash
cargo xtask changelog --check
```

It compares the **released** sections only. `Unreleased` is exempt on
purpose: it moves with every merge, and a rebase or squash rewrites the
very hashes it pins.

A subject that turned out wrong after it was pushed (a decision number
that moved before the merge, say) is not fixed by rewording the commit,
which would rewrite every hash after it. Add a line to
`CHANGELOG.corrections` instead, `<full hash> <corrected subject>`, and
the generator uses that subject (D544).

## Releasing

Releases are tags, and the changelog is finished *before* the tag exists.
In this order:

1. On a release branch off `master`: bump `version` in the workspace
   `Cargo.toml` (`[workspace.package]`) and commit.
2. Write the release's section: `cargo xtask changelog --release v0.2.0`,
   and commit it. The generator refuses a version that does not match
   `Cargo.toml`, already has a tag, or is not newer than the latest
   release.
3. Write the release notes (D997): `cargo xtask release-notes v0.2.0`
   drafts `docs/release-notes/v0.2.0.md` from
   [`.github/release-notes-template.md`](.github/release-notes-template.md),
   filling the counts, dates, links and decisions range, and leaving
   `{{WRITE}}` in every prose section. Write them for a VJ or an operator
   (the guidance is in the file's comments; the drafting material at the top
   lists the pull requests by type and the backlog codes), put the numbers
   table's machine next to each number, delete the drafting-material comment,
   and commit the file with the changelog. `cargo xtask release-notes --check`
   fails while any prose is a placeholder, and CI runs it. The release body
   is this file, with the changelog section inside a collapsed "Every
   change".
4. Open the pull request and let the checks pass. The changelog check
   recognises a leading section whose tag does not exist yet and
   validates it as the release being cut, rather than calling it drift.
5. Merge (a merge commit, never a squash, since the changelog pins
   individual commit hashes), then tag the merge commit, annotated:
   `git tag -a v0.2.0 -m "strobe v0.2.0"`, and push the tag.
6. Wait for the release workflow to stage the draft, run the
   release-candidate harness on the draft's own archives yourself (below;
   the workflow does not run it), and then approve the `publish` job on
   the run's page on GitHub. **Before you approve, press what is new.** Unpack
   the draft's zip and use each button and dialog this release added, in the
   packaged program, on a machine set up as its user's would be (an older
   version's folder beside it, that version's settings). Check what each one
   did, on the disk or on the output, and not only that the window went away.
   A script can press them: with a screen reader's interface on (D999), UI
   Automation finds every control by its name. The harness does not do this, and tests
   of the parts did not find that v0.7.0's **Copy them here** copied nothing
   (D1202). If either fails, reject the job or leave it:
   the release stays a draft. After `publish`, the workflow starts
   `.github/workflows/deploy-site.yml` (D1370), which rebuilds the website so
   it names the new release, and deploys it once the `site` environment holds
   its Cloudflare secrets (D863).
7. Once master has something the release does not, write the website's "In
   the next release" list: the headings under `<!-- @next-release -->` in
   `site/src/app/roadmap/content.md`, by hand, and under
   `<!-- @next-release-until -->` the folder name of a scene they promise, or
   the number of a decision behind them (`D1219`) when there is no new scene.
   The site built for this release leaves the old list out by itself, since
   the release ships what it names (D1196, D1226).

   **If the run goes red with nothing wrong.** The release workflow runs
   all of CI on the tagged commit (`CI on the tagged commit`), the macOS job
   included, and GitHub sometimes cancels a macOS job after 15 minutes
   because it had no runner to give (D1162). That job then shows
   *cancelled* with no step run, `ci-ok` fails, and `Stage the draft` is
   skipped, so the draft has no archives. `ci-rerun.yml` does not watch
   this workflow. Open the run and press **Re-run failed jobs**: only the
   jobs that failed and the ones that waited for them run again, the
   draft and the Windows build are kept as they are, and `publish` still
   waits for your approval. Nothing is published twice,
   because `publish` cannot have run while `stage` was skipped. Do not
   re-run *all* jobs, and do not move or re-push the tag. If anything that
   did run failed, that is a real failure: fix it and cut the next patch.

   **If the draft is rejected.** The tag stays where it is and its number is
   spent. Add it to `CHANGELOG.withdrawn` with the reason, rename its notes to the
   next version's file, say near the top of them that it was never published,
   and start again at step 1. The next version's changelog and
   notes then reach back to the last release people could download (D1217).

### Nightly builds

`.github/workflows/nightly.yml` builds `master` every night and publishes it
as a pre-release named for its date and commit, `nightly-20261227-b2d247a2`
(D1370). There is nothing to do by hand:

- It takes the newest commit CI passed on, and builds, packages and checks it
  with the steps a release uses. Nobody approves it and no real GPU runs it
  first, and its notes say so.
- A night is skipped when nothing that ships changed: only Markdown, `docs/`,
  `site/` or the workflows. The run's summary gives the reason. **Run
  workflow** with *force* builds anyway.
- The notes are `cargo xtask nightly-notes`: the changes since the nightly
  before it, then everything since the last release, each with its pull request
  and commit. They come from the commit subjects, so a squashed pull request's
  title is what people read.
- The newest fourteen are kept. A nightly's tag never moves, and an older
  one's is deleted with its release.
- "Latest" stays the last release. The website, the README's link and
  `strobe --check-for-updates` never name a nightly.

The build says which one it is in Settings > About, the log and every crash
report: `0.7.1 nightly-20261227 (b2d247a28fff, release, …)`. The number is the
last release's, since the version moves only when a release is made.

For the first tag, [`docs/archive/RELEASE_PLAN.md`](docs/archive/RELEASE_PLAN.md)
sequences this order around the checks the workflow has never exercised,
including a dry run on a throwaway tag before the real one exists.

CI builds and checks the package on every pull request (the Windows job's
`package` lane, D537), but a runner has no GPU. Before publishing, run the
draft's own archives on a real Windows machine with a GPU (the T480, or the
mini PC). A draft's files download with the repository's own access:

```bash
gh release download v0.2.0 -R lnorton89/strobe --pattern "strobe-*.zip"
cargo xtask rc --zip strobe-v0.2.0-x86_64-pc-windows-msvc.zip --symbols strobe-v0.2.0-x86_64-pc-windows-msvc-symbols.zip
```

It runs the package check, draws on native GL and ANGLE-D3D11, crashes the
program on purpose and symbolicates the dump against the archived PDB, and
writes `target/rc/evidence.json`. That file goes with the machine's
record in `docs/hardware/`. The checks it lists as manual are still done
by hand.

The tag push triggers `.github/workflows/release.yml`. It resolves the tag
to one commit and works from that SHA throughout, checks the tag
against `Cargo.toml`, runs all of `ci.yml` on that commit (D521), creates a **draft** release whose body is the finished notes file (the
changelog section is the fallback, with a warning), builds `strobe.exe` on Windows, and packages
`strobe-<tag>-x86_64-pc-windows-msvc.zip` (the exe, the three ANGLE DLLs and the Vulkan loader for `--gl angle-vulkan`,
and `LICENSE.angle.txt`, Spout's `SpoutLibrary.dll` and `LICENSE.spout.txt` (D576), `scenes/`, README, LICENSE, `THIRD_PARTY.md`, and
`THIRD-PARTY-NOTICES.txt` with every crate's licence text, written by
`cargo xtask credits --notices`). Alongside it
go a separate `-symbols.zip` holding `strobe.pdb` (keep it: it is what
symbolicates a crash minidump from that exact build), a CycloneDX SBOM,
and SHA-256 checksums. Once the build and every CI job have passed,
`stage` attests build provenance and the SBOM
(`gh attestation verify <file> -R lnorton89/strobe`), uploads every
file to the draft and fills the notes' checksum marker with the `.sha256` files, so a failed build or a red test leaves a draft and not
a half-populated or untested public release. `publish` then waits for the
owner's approval in the `release` environment (D548), which only `v*`
tags may use, and only undrafts the release. Re-running the workflow resumes a draft; it
refuses a release that is already published. To run it by hand, start it
from the tag itself, so the provenance names the commit that was built:
`gh workflow run release.yml --ref v0.2.0 -f tag=v0.2.0`.

**Never move or re-push a tag, and never amend or rebase a commit after
tagging it.** The tag keeps pointing at the copy you discarded, which
then sits on no branch at all, and since each release is computed as
`<previous>..<tag>`, every range from that point on is wrong. The
changelog check fails on any version tag no branch can reach. A second
push of a `v*` tag also re-runs the release workflow; since D521 that run
stops before building if the release is already published, but a tag
moved while its draft is still unpublished rebuilds the draft from the new
commit. If a release is wrong, cut the next patch version.

ANGLE is built from Google's source (the commit in `scripts/angle-build.json`)
and pinned in `scripts/native-deps.json` (D536, D972): version, source (a
release asset of this repository), and the archive's and each DLL's SHA-256. Everything
that touches the DLLs reads that one file:
- `scripts/fetch-angle.ps1`, which the release workflow runs;
- `strobe-gfx`'s build script, which runs the fetch script on a Windows dev
  build whose DLLs are missing, or whose `angle.stamp` names another
  version (D498);
- the release's SBOM, through `cargo xtask sbom-native`;
- `strobe --diagnose`, which says whether the DLLs beside the program match
  the pin.

To move ANGLE: edit `scripts/angle-build.json` (the commit, its branch and
Chromium milestone), run the ANGLE workflow (`.github/workflows/angle.yml`)
with `publish` ticked, and copy the version, source and hashes it prints into
the manifest in one commit. Every profile's DLLs then refresh on its next
build. The Scheduled workflow checks the pinned archive weekly, names a newer
commit on the pinned ANGLE branch, and fails when the pin is more than six
Chromium milestones behind Chrome's stable (D973). Electron, Chrome and CEF no
longer ship the DLLs, so there is no vendor archive to bump to (see
`docs/AGENT_RESEARCH.md`, section 8).

## Dependency updates

Dependabot opens weekly PRs for crates and GitHub Actions
(`.github/dependabot.yml`). Only patch bumps are grouped; for the
egui/glow/glutin/winit stack the PRs for individual crates will not build
alone, so take them together as one deliberate upgrade. Actions are
pinned to full commit SHAs with a version comment, which
`strobe-conventions` enforces; `dtolnay/rust-toolchain` and
`rust-toolchain.toml` move together, by hand.

A bump that adds, removes or relicenses a crate changes `THIRD_PARTY.md`
(the About page's credits, D491): run `cargo xtask credits` and commit the
result, or CI's `credits --check` fails. A patch bump alone changes nothing
there.

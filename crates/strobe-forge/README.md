# strobe-forge

The scene forge (D562). It does two jobs for the scene-from-image skill
(`.claude/skills/scene-from-image/`), which turns a photographed artwork
into a `.synScene`:

- **`check`** renders a scene the way the skill's step 4 asks and judges it:
  frames at chosen times, a sheet with the reference photo beside them, the
  frame time at 1080p, the quality gates, both GLSL dialects, and every
  control moved to its extremes.
- **`make`** runs the skill as a reproducible loop with a model: the picture
  and the skill go in, the model answers with `main.glsl` and `scene.json`,
  and each answer is checked, repaired and critiqued in turn.

## Role in the workspace

- **Depends on:** `strobe-gfx` (the scene player and `offscreen`'s headless
  or hidden-window context, as `strobe-bench` uses), `strobe-scene` (the
  folder, controls, the synthetic audio track), `strobe-autocontrol` (its
  image difference and the uniforms a `script.js` declares), `strobe-diag`
  (the stderr log), `strobe-llm` (the provider clients, D1284), plus clap,
  anyhow, image, serde, serde_json and base64. The default `llm` feature
  turns on `strobe-llm`'s HTTP client (ureq with rustls, on aws-lc-rs since
  ureq 3.6, D867), which `make` needs; `--no-default-features` builds without it and without C, which is
  how the Windows cross-check builds it, as it does `strobe-shadertoy`
  without `net`.
- **Used by:** nothing links it; it is a binary, run by hand and by agents
  following the skill.

## `check`

```text
cargo run --profile release-fast -p strobe-forge -- check <scene-dir> [--reference <photo>]
    [--out <dir>] [--size 1280x720] [--times 2,7,15,40,300] [--gl native|angle|auto]
    [--context auto|headless|window] [--no-dialect] [--no-timing]
```

Output goes to `--out`, by default `target/forge/<slug>/` (the folder name
without `.synScene`):

- `frame-<t>s.png` at each time. A frame "at" a time is the last of 1.5 s of
  frames at a fixed 1/60 s ending there, with the bench's synthetic 120 BPM
  audio, so a clock pass has history and two runs give identical pictures.
- `sheet.png`: the reference, turned upright by its EXIF orientation and
  letterboxed into the first cell, then the frames, three across. The
  photo itself is never copied into the output folder, but the sheet holds
  a scaled copy of it, so keep `sheet.png` local like the photo
  (`target/` is gitignored).
- `controls.png`: one row per probed control, its default render first,
  then each probe (sliders, knobs, toggles and pads at MIN and MAX, every
  other dropdown value, one bang press 1.25 s before the frame, since a
  smooth bang shows its press only after about 0.28 s; colours are
  skipped). There is no font in the workspace, so `report.md` lists the
  rows in order.
- `report.md` and `report.json`: title, control count, compile time and
  log, both dialects, the timing at 1920x1080 with the renderer (three
  batches of 30 frames; the lowest batch mean and its p95 are reported,
  since other GPU work only adds time, with a warning when the batches
  differ by more than 2x), each gate with its measured number and limit,
  each control's change from the default render, warnings and failures.

The gates are the website's (`site/src/lib/play/image/gate.ts`, D560),
ported: almost black, one flat colour, blown out, frozen (no frame differs
from the first) and the WCAG 2.3.1 / ITU-R BT.1702 flash rule (more than
three luminance flashes a second over a quarter of the screen), measured
over four seconds sampled at 30 fps.

The exit status is non-zero only for a hard failure: a compile error in
either dialect, black, frozen or flashing. Flat, blown out, a control that
does little and an extreme that blacks or blows out the picture are
warnings in the report. A control does little when every probe is small
both over the whole frame (under `strobe-autocontrol`'s visibility
threshold, 0.003 of full scale) and locally (the largest tile of a 16x16
grid under 0.02), so a control that moves only a pupil or a sparkle
is not flagged; the report gives both numbers and the share of pixels
that changed.

On Windows a running `strobe-forge.exe` is locked, so `cargo run` fails
with "Access is denied" while another check is going (cargo cannot replace
the file). Run the built binary directly instead:
`target/release-fast/strobe-forge.exe check <scene-dir> ...`.

The second dialect needs a second context, and winit allows one window
event loop per process, so `check` runs itself again with a hidden
`dialect` subcommand: headless GLES when the check ran headless, an ANGLE
window when it ran on native GL (or native when it ran on ANGLE). Where
that context cannot be had, the report says "not checked" and the check
does not fail. A child that takes longer than four minutes is stopped and
counted the same way.

## `make`

```text
cargo run --profile release-fast -p strobe-forge -- make <photo> --out <scene-dir>
    [--model claude-opus-5-5] [--rounds 2] [--max-tokens 1500000] [--overwrite]
    [--skill .claude/skills/scene-from-image]
```

`--rounds` is at most 8. A non-empty `--out` is refused before anything is
sent unless `--overwrite` (which also clears the old `rounds/`). A request
that is turned away (429, 503 or 529) or cannot connect is tried again three
times, after the provider's `retry-after` or 2, 4 and 8 seconds. One that was
sent and got no whole answer (a wait that ran out, a dropped connection, a 500
or 502) is not: it may have been billed, and the error says so (D1168). No
redirect is followed, so the key goes only to the provider's own address
(D1195). The tokens
the provider billed are printed and written to `forge-log.md`, and
`--max-tokens` (input and output together) stops further repairs and rounds
once reached; the scene that stands is still written (D937).

1. The system prompt is the skill: `SKILL.md`, then every file in
   `reference/` in name order (the Markdown guides and the template's GLSL
   and JSON), read **at run time** from `--skill`, so an edit to the skill
   reaches the next run without a rebuild. A short contract follows it: no
   tools, answer with two tagged blocks.
2. The picture goes as a JPEG, resized to at most 1568 pixels on its long
   side.
3. The answer must hold exactly `<file name="main.glsl">` and
   `<file name="scene.json">`. Any other file (`script.js` included), and
   any `scene.json` key outside TITLE, CREDIT, DESCRIPTION, WIDTH, HEIGHT,
   PASSES, CONTROLS, TAGS, HARD_TRANSITIONS and SMOOTH_TRANSITIONS (`IMAGES`,
   `CUBEMAPS`, `MEDIA` and `PASS_SOURCES` by name), is refused, as is a
   `scene.json` the scene format rejects.
4. A refused or non-compiling answer goes back with the reason or the
   compile log, up to three repairs a round. A scene that compiles is
   checked; the report and the sheet go back with the skill's critique step
   for `--rounds` rounds. A revision that fails a hard gate does not replace
   a scene that passed, and the model is told so. A sheet that cannot be
   read or decoded is left out of the critique, with a line in the log; the
   report still goes (D1194).
5. Every round is written to `<out>/rounds/<n>/` with its check in
   `check/`; the scene that stands is written to `<out>/` with
   `forge-log.md`. Both files are written beside their places and synced
   before either is moved in, so a full disk leaves the scene that was there and
   neither file is ever half written (D1194). They are moved one after the other:
   a failure between the two leaves the new first file with the old second one.

`--provider` picks who answers (D600): `anthropic` (the default, the Messages
API), `openai` (Chat Completions, default model `gpt-5`) or `google`
(`generateContent`, default `gemini-2.5-pro`), each called over HTTPS with its
own key (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY` or
`GOOGLE_API_KEY`) and no SDK. The Anthropic model is `claude-opus-5-5` unless
`--model` names another; its requests ask for effort `high`, leave thinking at the model's
adaptive default, and on the models that take it turn on the server-side
fallback (`fallbacks: "default"`) so a classifier's false positive is rerun
rather than ending the run. Every provider streams its answer as
server-sent events (D864, `strobe-llm`'s `stream.rs`): a reader thread feeds the loop,
which gives up after 5 minutes without a byte (idle) or 20 minutes in all,
refuses one event of more than 16 MiB or a stream of more than 256 MiB (far
above any answer; the reader thread also waits for the loop once 64 chunks
are queued, so a body is never kept in memory unread, D1194),
names a refusal or a mid-stream error, refuses a stream that ends without its
end marker, and prints progress to stderr every five seconds. Replies are
replayed unchanged, so the conversation stays append-only. `strobe-llm`'s `Author` trait is the provider-neutral
boundary (`docs/LLM_SHADER_CREATION.md`).

**Privacy.** `make` sends the picture, the skill's text and every rendered
sheet to the provider, with your own key from the provider's variable; it
refuses to start when it is unset. The key is sent only as a
request header and is never logged or written: the HTTP client's `trace`
lines, which print a request as it was sent, are refused by the log filter
whatever `STROBE_LOG` asks (D1197). Photos of other people's
art stay private: write the output under `user-scenes/` (D526, D532).
`check` sends nothing anywhere.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- **Verified:** `check` on LIGHTNING's RX 580 through a hidden window (no
  headless EGL on Windows), on the skill's template and on a library scene.
  The loop, the reply parser, the prompt and the Anthropic request and
  response shapes are unit-tested with fakes; no test needs a key, a
  network or a GPU, and the one test that renders skips without a headless
  context unless `STROBE_REQUIRE_HEADLESS_GL` is set.
- **`make` has not run against any real API yet.** The OpenAI and Google
  providers (D600) are tested with canned request and response bodies only;
  answers are streamed (D864) and tested with canned streams and a
  loopback server only (D866 made that test race-free). The real-key runs on
  all three providers, ANGLE's GLSL ES dialect and the gates' thresholds stay
  open (backlog I-07).
- Not built for macOS yet: `strobe-gfx` has no CGL provider (backlog G-07).

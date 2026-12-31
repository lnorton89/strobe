# strobe-scene

The Synesthesia Shader Format (SSF) as data. This crate turns a
`.synScene` folder (`main.glsl`, `scene.json`, optional `script.js`) into
checked Rust values, runs the per-frame control logic (smoothing, speed
integration, bangs, counters), and assembles the GLSL text the driver
compiles. It owns every SSF rule that can be decided without a GPU.

## Role in the workspace

- **Depends on:** `strobe-ssf-lib` (the GLSL function library, which the
  assembler embeds), plus `serde`, `serde_json`, `thiserror` and `log`.
- **Depended on by:** `strobe-gfx`, `strobe-audio`, `strobe-script`,
  `strobe-io`, `strobe-shadertoy`, `strobe-autocontrol`, `strobe-forge`,
  `strobe-web`, `strobe-app` and `strobe-bench`. It is the bottom of the dependency graph
  in [`ARCHITECTURE.md`](../../docs/ARCHITECTURE.md).
- **Does not:** touch GL, spawn threads, or read a clock (`dt` is always
  passed in). The only file access is in `load`. It does not parse
  JavaScript (that is `strobe-script`), analyse audio (`strobe-audio`), or
  compile a shader (`strobe-gfx`).

## Main types / entry points

| Item | What |
|---|---|
| `SceneFolder` (`load`) | `SceneFolder::load(dir)` reads and validates a scene folder: `def`, `shader`, optional `script`. `load::scan(library)` lists scene folders in a library directory. |
| `glsl` | A lossless GLSL tokenizer, and the marker lines of a converted Shadertoy pass file: the converter writes them and `strobe-autocontrol` reads them, and neither may depend on the other's dependencies (D558). |
| `SceneDef` (`scene`) | The validated `scene.json`: controls, passes (always ending with the implicit final pass), images, cubemaps, transition uniforms. `SceneDef::parse(json, fallback_title)`. |
| `json` | `Raw*` structs that mirror the file as written, tolerant of a number where an array is allowed and of unknown keys. |
| `control::ControlDef`, `ControlKind` | A validated control and its parsed `TYPE` (slider, knob, toggle, bang, xy, color, dropdown, with the smooth / speed / counter modifiers each accepts). |
| `control::ControlBank` | The live values of one scene instance: `set`, `set_normalized`, `press`, `set_default`, `randomize`, `reset`, `tick(dt)`, and `uniforms()` for the renderer. `carry_unchanged_from` hands the meta settings to a scene going live (D207); `alias` lets `find` reach a renamed control by its old name (D578). |
| `control::react`, `Reaction`, `Signals` | What moves a control by itself (D1219 to D1224): a band, the operator's frequency window (D1330), an event or an LFO, shaped by an attack and a release and added to the control's output, never to its target. `Steps` moves it one step a hit instead, 1 to 256 to a turn (D1358). `ControlBank::set_reaction`, `clear_reaction`, `tick_with(dt, rate, &signals)`, `live(index)`. The host fills one `Signals` a frame. |
| `assemble` | `assemble::fragment(&Request)` and `assemble::vertex(Dialect)` build shader text. `Dialect` is `Glsl330`, `Glsl410` or `Es300`; `PassIndex` is a constant or a uniform; `map_error_line` maps a driver's log line back to a line of `main.glsl`. |
| `audio::SCALARS` | The one list of `syn_*` scalar audio uniform names, shared by the assembler, the analyser and the script host. |
| `synthetic` | A deterministic 120 BPM stand-in for audio (`fill`, `bands`, `fill_textures`), a pure function of time. |
| `meta` | The meta controls (master, brightness, hue, mirrors, Limit Colors, Transition, Fit or Fill, and Strobe's own Palette Amount...) as a `ControlBank` built by `meta::bank()`, which a script's `meta/` writes reach (D160). Values are stored as Synesthesia stores them, `0..1` with 0.5 neutral, and `meta::curve` turns them into the stage's numbers; the old names are aliases and `from_format_1` converts an old preset's values (D578). `MetaValues::read(&bank)` snapshots it into a plain `Copy` struct with no allocation, and `post_is_neutral()` tells the renderer's output post stage (D180) it has nothing to do. |
| `palette` | Palettes (D1270): `Palette` (a name and up to five colours), `Library` (ten built in, then the operator's own), `Choice` (the one a session asks for, by name, looked up once), `Ramp` (what the post stage draws, `Copy`), and `extract`, which takes five colours out of a picture's pixels the same way every time (D1273). |
| `SceneDef::media` (`MediaDef`) | The optional `MEDIA` key (a Strobe extension, D186): a still file or a folder of pictures for `syn_Media`, with `FPS`, `LOOP`, `WRAP`, `FILTER`, `VFLIP`. A path that leaves the scene folder is a validation error. `scene::is_folder_relative` is the shared path rule. |
| `fixups` | GLSL ES rewrites for desktop-only SSF idioms: `PASSINDEX == 0.0` becomes `float(PASSINDEX) == 0.0` (D163), and `uniform T x = v;` becomes a global (D199). |
| `replace` | The rename that ends every atomic save, tried again while a virus scanner or OneDrive has the file open; and a copy without the read-only mark (D1290). |
| `promote`, `directives` | Run on every dialect (D199). `promote` is a typed pass with its own lexer and expression parser that writes implicit int-to-float out (`2` to `2.0`, `float(i)`), never moving a line. On ES it types function-like macro calls through their expansions, and on every dialect it moves a call inside a sampler `?:` (D261). `directives` reads `#if NAME` on a name that is not a macro as `0`. |
| `preset` | Presets (`presets/<name>.json` in the scene folder: capture, apply by name through `ControlBank`, a checked name that cannot escape the folder, `load_all`) and the eight global fav slots (D176). |
| `tags` | A scene's `TAGS` (D205): `read` leniently (any shape, never an error), `normalize` (`3D` is `3d`, `audio reactive` is `audio-reactive`), `parse_list` for a typed field, and `write`, which replaces the value in the text and keeps every other byte. `SceneDef::tags` holds them normalised. |
| `names` | Name matching used by the script API (case-insensitive, ignoring `_`, `-` and spaces) and the reserved-name list. |
| `include`, `synesthesia` | `#include` expansion when a scene loads (D198): relative to the including file, then the scene folder, then the libraries; `synesthesia` says where an installed Synesthesia is (`STROBE_SYNESTHESIA_DIR` first, D198, D271), which `include` searches and the app's library lists. |
| `camera`, `live` | Live media choices as path strings: `camera:<name>`, `spout:<name>`, `ndi:<name>` (D528, D575). No file is looked for at them; a scene's own `MEDIA` key cannot name one. |
| `date`, `pin`, `json_edit` | `strobe_Date` (`iDate`) from a caller-supplied Unix time, UTC unless the caller adds an offset (Q15); the final-pass pin for scenes that `texelFetch` a full-size buffer (D280); and edits to `scene.json` that keep every other byte (`TAGS`, `IMAGE_PATH`, D205, D222). |
| `SceneError` | Every way a scene can fail to load; messages name the control or pass at fault. |

## Usage

Load a scene from the repository's library, tick its controls and
assemble the fragment shader for desktop GL. This compiles against the
current API:

```rust
use std::path::Path;
use strobe_scene::SceneFolder;
use strobe_scene::assemble::{self, Dialect, PassIndex, Request};
use strobe_scene::control::ControlBank;

fn main() -> Result<(), strobe_scene::SceneError> {
    let folder = SceneFolder::load(Path::new("scenes/01-aurora-gradient.synScene"))?;
    let mut controls = ControlBank::new(folder.def.controls.clone())?;
    controls.tick(1.0 / 60.0);
    for (name, value) in controls.uniforms() {
        println!("{name} = {value:?}");
    }
    let glsl = assemble::fragment(&Request {
        scene: &folder.def,
        user_code: &folder.shader,
        dialect: Dialect::Glsl330,
        pass_index: PassIndex::Constant(0),
        extra: &[],
    });
    println!("{} bytes of GLSL", glsl.len());
    Ok(())
}
```

For the renderer side of the same flow, see `crates/strobe-gfx/tests/render.rs`.

## Testing

```bash
cargo test -p strobe-scene
```

The tests are unit tests inside the modules (control parsing, defaults and
clamping, smoothing and bang behaviour, scene validation, name collisions,
shader assembly, driver error-line mapping, the synthetic audio). They need
no GPU, window or audio device, plus `tests/properties.rs`, proptest runs
that feed generated `scene.json` text and GLSL to the parser and the
rewriters and check they never panic (D539). Whether the assembled text actually
compiles is checked in `strobe-gfx`'s render tests, which need headless EGL
(`libegl1 libegl-mesa0`); set `STROBE_REQUIRE_HEADLESS_GL=1` to make a
missing driver fail rather than skip.

## Design notes

- **`#version 330 core` on every desktop context** (D6): real SSF scenes
  compare `PASSINDEX == 0.0` and write `float x = 2;`, which desktop GLSL
  accepts and GLSL ES does not. `Dialect::Es300` exists for the ANGLE path.
- **The final pass is implicit** (D8): `PASSES` lists buffer passes, and
  `SceneDef::passes` always ends with one more, untargeted pass, so
  `PASSINDEX == passes.len() - 1` there.
- **Literal pass sizes are absolute pixels, as in Synesthesia** (D194).
  `$WIDTH`/`$HEIGHT` expressions are fractions of the design resolution
  (D11), so they follow the output and the render scale; `FIXED_SIZE`
  overrides either way (D191).
- **Frame-rate-independent smoothing** (D9): `alpha = 1 - (1 - PARAMS)^(dt*60)`,
  identical to SSF's per-frame step at 60 fps.
- **`PassIndex::Constant` versus `Uniform`** (D7): one specialised program
  per pass is the default; the shared-program mode is kept for comparison.
- **Original scenes only** (D10): `scenes/` is original work, and the
  unit tests here use inline JSON rather than any scene folder.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- Done and tested headless: parsing, validation, the controls runtime and
  shader assembly ([`ROADMAP.md`](../../docs/ROADMAP.md)).
- Cube maps and `syn_Media` stills and sequences are loaded by `strobe-gfx`
  (D185, D186); this crate only declares and validates them. The `MEDIA` key
  and `CUBEMAPS` shape are checked against SSF's documentation (TORNADO T21,
  Q22); `SceneDef::media_sampling` keeps the slot's `WRAP` and `FILTER`
  (D238).
- `HARD_TRANSITIONS` and `SMOOTH_TRANSITIONS` are declared here and their
  live values kept in `transition`, which the app changes on a song change
  or the `new_song` command (D489). As Synesthesia does (D703), a hard
  transition draws from all its values and may repeat, and a family fades
  exponentially (0.207 s without `DURATION`). Whether the time constant
  scales with `DURATION` is unchecked (Q33, backlog C-07).
- Reactions are one to a control, a pad's has no circle, and a script that
  reads a reacting control and adds to it climbs (backlog U-35).
- `bang smooth` peaks on the pressed frame (D702). A dropdown with more
  `LABELS` than `VALUES` sends the last value for the extras, and an untyped
  control with three or four `DEFAULT` numbers is a slider (D704).
- Strobe's own extensions are root keys (`PASS_SOURCES`, `SOURCE`, D90;
  `MEDIA` folders, D186; `TAGS`, D205). An `X_STROBE` block, PLAN.md's
  original idea, is ignored like any other unknown key.
- Implicit int-to-float is written out on every dialect, ANGLE included,
  function-like macros that mix int and float too (D199, D261, R8 in
  [`OPEN_QUESTIONS.md`](../../docs/OPEN_QUESTIONS.md)). The shipped scenes
  are written ES-clean.
- Unverified against real Synesthesia: the audio texture layout (Q10),
  the rest of
  `OPEN_QUESTIONS.md` (backlog C-07).

# strobe-shadertoy

Shadertoy import. This crate parses a Shadertoy URL or id, reads a shader's
JSON in either of its two shapes, and converts it into an ordinary Strobe
scene folder that the player runs like any other scene. The converter is
deterministic: the same JSON and options always give byte-identical files.
It never edits a statement of the original code; it renames, deletes lines
in place (so line numbers survive), and wraps the code in a generated shim.

Stage 1 is the converter. **Stage 2** adds the ways to get a shader's JSON:
`strobe-import --id` (the REST API, with a key), a loopback listener that
the "Send to Strobe" userscript posts to (`tools/userscript/`), and a
texture downloader with an on-disk cache. The app's Import panel and file
drop use the same pipeline (`import::import_json`). None of it has run
against the live site, only against fakes ([ROADMAP.md](../../docs/ROADMAP.md),
Q19; D110-D117).

## Role in the workspace

- **Depends on:** `strobe-scene` (to validate what it writes),
  `strobe-ssf-lib` (the library's global names, which an import's own
  helpers are aliased away from) and `strobe-diag` (the data directory, for `strobe-import`),
  plus serde, serde_json, thiserror, anyhow, clap, sha2, getrandom and log.
  The `net` feature (on by default; the workspace turns it off and the app
  turns it on) adds `ureq` for the REST client and the texture downloader,
  whose TLS (rustls on `aws-lc-rs`, as ureq 3.6 chose, D867) needs a C compiler (D110). It has no GL dependency.
- **Used by:** the `strobe-import` binary in this crate, and `strobe-app`
  (its import worker and the listener). `strobe-gfx` only uses it as a dev-dependency, for render
  tests.
- **Does not:**
  - touch the network without the `net` feature: the converter and the
    loopback listener are plain std;
  - render: the scene folder it writes is played by `strobe-gfx`;
  - generate controls from the shader's literals: that is
    [`strobe-autocontrol`](../strobe-autocontrol/README.md), which reads the
    converter's tab markers (`convert::TAB_MARKER_PREFIX`, `ENTRY_MARKER`) and
    this crate's tokenizer.

The scene format gained a few keys for imports, documented in
[DECISIONS.md](../../docs/DECISIONS.md) D90:
- `PASS_SOURCES`: one GLSL file per pass;
- `SOURCE`: attribution and licence;
- per-image `WRAP`, `FILTER` and `VFLIP`;
- per-pass `FULL_PRECISION`.

## Main types and entry points

| Item | What it does |
|---|---|
| `ShaderId::parse` | Accepts a bare id, a `/view/` or `/embed/` URL (with or without a scheme), or an API URL, with query and fragment tolerated |
| `Shader::from_json` | Reads the API's `{"Shader": …}` wrapper or a bare `{info, renderpass}` export. An API `{"Error": …}` reply is a typed error |
| `convert(&Shader, &Options) -> Converted` | Plans the passes, binds the channels, rewrites the dialect, and generates the shim and `scene.json` |
| `write(&Converted, library, replace)` | Writes the scene folder into a hidden staging folder, then renames it into place. Replacing a scene carries the person's own files over, sets the old folder aside, moves the new one in, and puts the old one back if that fails |
| `convert::Warning` | A lossy conversion, such as a video input bound to black, a missing texture or cube face, or a keyboard with no key feed |
| `convert::ConvertError` | Something that cannot be converted, naming the pass and channel |
| `dialect`, `glsl` | The token-level rewrites (D94), and the lossless tokenizer, re-exported from `strobe_scene::glsl`, where the browser build can reach it (D558) |

## Usage

```bash
# Convert an exported shader into a scene library (--out is required).
cargo run --release -p strobe-shadertoy --bin strobe-import -- shader.json --out <DIR>

# Options:
#   --out <DIR>      scene library to write into (required)
#   --name <TITLE>   scene title (default: the shader's own name)
#   --assets <DIR>   folder of already downloaded textures, found by file name
#   --strict         fail on a missing texture instead of binding black
#   --force          replace a scene imported before
#   --id <ID|URL>    fetch through the REST API instead (needs a key:
#                    STROBE_SHADERTOY_KEY, or `shadertoy.key` in the data dir)
```

Textures are downloaded and cached unless `--offline` is given; `--data-dir`
moves the key file and the cache.

The result is `<name>-<id>.synScene/`, containing:
- `scene.json`: passes, `PASS_SOURCES`, images, the five "Strobe" controls,
  and `SOURCE`;
- `main.glsl`: the Image pass;
- `passes/*.glsl`: buffers A to D, plus a one-pixel clock pass when
  anything reads time;
- `images/`: fetched textures and cube faces, a black placeholder, the
  keyboard picture when a pass reads the keyboard, and
  `pending-assets.json` listing the URLs still to fetch.

Open it in the app like any other scene, or render it with `strobe-bench`.

How Shadertoy maps onto the scene:
- **Uniforms:** `iResolution`, `iTime`, `iTimeDelta`, `iFrame`,
  `iFrameRate`, `iMouse`, `iDate`, `iChannelTime`, `iChannelResolution` and
  `iSampleRate` come from the shim. `iSampleRate` is the audio analyser's
  rate, through the built-in `strobe_SampleRate`, or 44100 when there is
  none or when a `const` reads it (backlog I-09). `iChannel0`–`3` are `#define`d to the
  real samplers, so passing a sampler as a function parameter works.
- **Buffers:** buffers run A to D whatever order the JSON lists them in.
  Each is a float pass. One read by itself or by an earlier buffer is also
  double-buffered, which gives its previous frame, as on Shadertoy, and
  32-bit unless `--half-precision` is given (D935).
- **Audio:** `music`, `musicstream` and `mic` inputs sample a live 512x2
  audio texture with Shadertoy's layout (`strobe_ShadertoyAudio`).
- **Cube maps (D553):** a `cubemap` input is a scene `CUBEMAPS` entry,
  `st_cube<n>`, behind `iChannelN`. Its six faces are named as Shadertoy
  names them (`x.jpg`, then `x_1.jpg` to `x_5.jpg`), fetched like
  textures, and used in GL's order +X, -X, +Y, -Y, +Z, -Z, as decoded. A
  sampler's `vflip` sets the entry's `VFLIP`, which turns each face over
  and swaps +Y and -Y, as Shadertoy's renderer does. With a face missing
  the channel reads a black cube.
- **Keyboard (D553):** a `keyboard` input reads Shadertoy's 256x3 layout
  (row 0 held, row 1 pressed this frame, row 2 toggled) with every key
  up, so `texelFetch` at a key code reads 0. No key reaches a scene.
- **Controls:** every import gets a "Strobe" group: `st_speed`,
  `st_audio_time`, `st_bass_flash`, `st_zoom` and `st_hue` (D92).

## Testing

```bash
cargo test -p strobe-shadertoy
STROBE_REQUIRE_HEADLESS_GL=1 cargo test -p strobe-shadertoy   # fail instead of skipping without EGL
```

- **Unit tests** beside each module cover id parsing, both JSON shapes,
  the tokenizer and the rewrites.
- **`tests/convert.rs`** covers:
  - golden output files under `tests/golden/`;
  - determinism;
  - error cases and warnings;
  - assets and the atomic writer.
- **`tests/render.rs`** converts, writes, loads and renders every fixture
  on a headless context, in both GL 3.3 core and GLES 3.0. It needs Mesa's
  EGL (`apt-get install -y libegl1 libegl-mesa0`) and skips without it,
  unless `STROBE_REQUIRE_HEADLESS_GL=1`. It also checks numbers:
  - feedback accumulates exactly;
  - a later buffer reads its previous frame;
  - the clock, Speed, zoom, hue and bass flash act as specified;
  - compile errors map back to `passes/<file>.glsl:N`.
- **Fixtures** (`tests/fixtures/`) are original work in exact export
  shape, MIT like the repo:
  - single image, Common plus image, buffer feedback, and a four-buffer
    chain listed out of order;
  - sampler-as-parameter and `const int` switch traps, and a legacy
    `texture2D`/`gl_FragColor` shader;
  - a music input, a missing texture, and helper-name collisions between
    buffers;
  - a cube-map input and a keyboard read (D553).
  
  Shadertoy itself is unreachable from CI (Cloudflare), and unlicensed
  third-party shaders must not be committed.

## Design notes

- **One GLSL file per pass (D90).** Shadertoy buffers often reuse helper
  names, so each pass compiles from its own file. A request for a shared
  program, the bench's `--shared`, is overridden with a warning.
- **The shim is generated around untouched code (D91).** Time comes from a
  one-pixel full-precision clock pass, so Speed needs no host-side state.
- **Control names (D92).** The "Strobe" controls are `st_`-prefixed to
  avoid clashing with common Shadertoy identifiers, and act on the Image
  pass only.
- **Existing player paths (D93).** The audio texture and `iDate` ride paths
  the player already has, so the frame loop learns nothing new.
- **Token-level dialect rewriting (D94).** It renames the `texture2D`
  family and strips `precision`, `#version`, `#extension` and uniform
  redeclarations. It aliases user-defined built-ins under `GL_ES`. It
  stops where types begin: implicit int-to-float is not rewritten here.
  `strobe-scene`'s typed pass writes it out when the scene is assembled,
  on every dialect (D199).
- **Output rules (D95).** The output is byte-identical for the same input,
  and a scene is never left half written.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- **Built (D110-D117):** fetching by id (path B, the REST API with a key),
  the userscript with its localhost listener (path A), the asset
  downloader, and the app's Import panel. None has touched shadertoy.com
  yet: the REST API answered the T480 with a Cloudflare 403, and the
  userscript's route to the page's JSON is unverified on the live site
  (Q19, backlog I-01). Generated controls are reviewed and saved in the app
  (D202, D219, D488; the engine is `strobe-autocontrol`).
- **No Needs-work bin** (by design, D553): a shader that cannot convert is
  refused before anything is written, and one that does not compile is in
  the library's Needs work filter and the Diagnostics pane's card (D483).
- **Refused passes and inputs** (by design, D553): `cubemap` passes and an
  input reading one, `volume` inputs, and `sound` passes are errors naming
  the pass and channel.
- **No key feed** (by design, D553): a `keyboard` input has every key up,
  with a warning.
- **Black inputs** (backlog M-04): `video` and `webcam` inputs read black,
  with a warning.
- **sRGB** (Q16): `srgb` textures are not decoded.
- **Cube maps on hardware** (backlog I-06): the cube-map and keyboard
  fixtures have rendered on llvmpipe, the T480 and LIGHTNING's RX 580, native and ANGLE-D3D11 (backlog I-06, done).
- **Audio:** the app supplies the browser-matched `AudioFrame::shadertoy`
  slice, and the player uploads it as given (D112). The bench and tests,
  with no slice, resample the 1024-texel spectrum (D269). A comparison against
  Shadertoy with the same track would still confirm the absolute level; the scale
  and shape now match the browser's analyser (D711; R26, was Q18).
- **`iDate`:** the app feeds local time (D112). The bench and tests use
  the player's UTC default, so frames stay a pure function of time (Q15).
- **Resize:** `iTime` runs on through a resize at any Speed: the clock
  pass is kept (`KEEP_ON_RESIZE`), while the `st_frame` pass beside it
  restarts with the buffers it feeds, so `iFrame` is back at 0 when they
  were wiped (D495).
- **Verified so far:** all eleven fixtures render on llvmpipe in both
  dialects, and the first nine on the T480 (Task 11) and TORNADO (T1),
  native and ANGLE.
  Strict desktop drivers accept a shader that defines a built-in such as
  `tanh`: the `legacy` fixture compiled on the T480 on both backends (R6,
  was Q17).

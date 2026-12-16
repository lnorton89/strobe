# strobe-ssf-lib

The Synesthesia Shader Format (SSF) GLSL function library: `_scale`,
`_noise`, `_fbm`, `_rotate`, `_hsv2rgb`, `_palette`, `_loadMedia`,
`_edgeDetect` and the rest of the documented helpers, re-implemented from
their documented signatures and behaviour. The crate is one `.glsl` file
and one constant that embeds it as text.

## Role in the workspace

- **Depends on:** nothing, not even another Strobe crate.
- **Depended on by:** `strobe-scene`, whose shader assembler
  (`strobe_scene::assemble`) places the library ahead of every scene's
  `main.glsl`. The renderer reaches it only through that assembled text.
- **Does not:** parse scenes, touch GL, or compile anything itself. It is
  text. It relies on declarations that the assembler emits before it
  (`RENDERSIZE`, `_xy`, `_uv`, `syn_Media`, `syn_MediaType`), so the file
  is not a standalone shader.

## Main types / entry points

| Item | What |
|---|---|
| `strobe_ssf_lib::LIBRARY` | `&str`, the whole of `src/ssf.glsl` via `include_str!`. The crate's only public item. |
| `src/ssf.glsl` | The functions, grouped as math, hashes, noise, coordinates, colour, media, edges and tilt shift. Private helpers are prefixed `strobe_` so they cannot collide with a scene's names. |

## Usage

The only consumer is the assembler, which appends the constant to the
shader text it builds (`crates/strobe-scene/src/assemble.rs`):

```rust
let glsl: &str = strobe_ssf_lib::LIBRARY;
```

To see the library in a finished shader, read the tests in
`crates/strobe-scene/src/assemble.rs`, or
`the_ssf_library_compiles_in_both_dialects` in
`crates/strobe-gfx/tests/render.rs`, which calls a function from every family.

## Testing

```bash
cargo test -p strobe-ssf-lib
```

The four unit tests in `src/lib.rs` are cheap guards, not compiler runs:

- `every_documented_function_is_defined` checks that each of the 63
  documented names listed in the test appears as a function definition in
  the source text.
- `no_float_literal_lacks_a_decimal_point_in_a_float_context` greps for a
  few integer-literal patterns (`* 2)`, `+ 1;`, ...) that would break the
  GLSL ES dialect.
- `no_ternary_arm_reads_a_texture_or_takes_a_derivative` fails on a `?:` arm
  that reads a texture or takes a derivative, which is undefined where a quad
  straddles the condition and which FXC (ANGLE's D3D11 path) may refuse;
  `a_ternary_arm_on_the_next_line_is_still_seen` pins the checker itself.

Compilation under a real GLSL compiler happens in `strobe-gfx`:

```bash
apt-get install -y libegl1 libegl-mesa0 mesa-utils      # headless Mesa llvmpipe
STROBE_REQUIRE_HEADLESS_GL=1 cargo test -p strobe-gfx --test render
```

Without a headless EGL device those tests print a skip and pass; the
variable turns a missing driver into a failure (CI's Linux job sets it).

## Design notes

- **One source, two dialects.** The same text compiles as desktop
  `#version 330 core` and as GLSL ES 3.00 (the ANGLE path), so every float
  literal has a decimal point, no built-in is redeclared, and loop bounds
  are constant. See D2 and D6 in
  [`DECISIONS.md`](../../docs/DECISIONS.md).
- **The engine's behaviour, not the documentation's.** The contract is
  units, ranges, shapes and argument order as Synesthesia 1.25.4's engine
  computes them (D492), which differ from its documentation in places:
  `_rotate` takes radians and turns clockwise, `_pulse`'s size is a
  half-width, `_toPolarTrue`'s angle is in turns, `_uv2uvc` has no aspect
  correction, `_fbm` is not normalised. The tilt-shift blur follows the
  engine too (D494), with its taps capped at 101 each side for GLSL ES's
  constant loop bounds: the engine's count at `blurAmt` 5, the default.
  The renderer's tests lock Strobe's output.
- **Re-implemented, not copied.** `src/lib.rs` says the functions are
  re-implemented from their documented signatures and behaviour.
- **Compiled into every program.** The assembler appends the library to
  each pass's program, and D7 makes that one program per pass by default,
  so the text is compiled once per pass.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- Every documented function name is defined and compiles on GL 3.3 core
  and GLES 3.0 (headless Mesa), per [`ROADMAP.md`](../../docs/ROADMAP.md).
- Real drivers have compiled it with the scene library: Intel UHD 620 (the
  T480), the GTX 1080 Ti (TORNADO), the RX 580 (the AMD desktop) and the
  Vega 3 (the venue mini-PC), native and ANGLE
  ([`hardware/`](../../docs/hardware/)). An HD 4000, the floor, has not been
  tried yet (backlog P-03).
- Open question Q10 in
  [`OPEN_QUESTIONS.md`](../../docs/OPEN_QUESTIONS.md) concerns the layout of
  `syn_Spectrum` / `syn_LevelTrail`, which the assembler declares, not this
  file.
- `_loadMedia` and friends read `syn_Media`, which shows a still or an
  image sequence (D186), sampled as the scene's `MEDIA` slot says (D238).
  With no media it is black and `syn_MediaType` is 0. A webcam reads
  through the same `syn_Media` on Windows (D528, `syn_MediaType` 3); video
  is not built (backlog M-04).
- R8 (was Q8): SSF code that relies on desktop-only implicit conversions is
  rewritten by `strobe-scene`'s typed pass on every dialect (D199). This
  library does not need it: it is written ES-clean.

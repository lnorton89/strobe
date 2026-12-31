# C-01, part two: the media group, Alpha Channel and the last ranges (proposal)

> **Proposal, not yet approved.** Written 2026-12-02 against master
> (da593a2), after D578 built the meta stage and R20/R21 measured it.

Backlog [C-01](../IMPLEMENTATION_BACKLOG.md#c-01-finish-meta-controls) is
built to Synesthesia's stage for the tone controls, the mirrors, Limit
Colors, Transition and Fit or Fill ([c01-meta-stage.md](../archive/c01-meta-stage.md),
[D578](../decisions/D578.md)). Four things are left:

1. Reactivity's and Audio Speed's ranges, which no panel the T480 session
   could reach showed (R20). *(2026-12-16: the signed-in probe run read
   them, 0.00 to 1.00 with 0.50 default, R35; their effect is still
   unmeasured.)*
2. The stage's cost on the T480 and an HD 4000.
3. The media group: Media Contrast, Gamma, Hue, Saturation, Invert Media,
   Vert Flip, Hor Flip, Media Scale, Paused, Playback Speed and Mode, Media
   Overlay and its Mode. Fit or Fill is already built.
4. Alpha Channel.

Item 3 is the large one, and it is also M-04's step 6
([m04-webcam.md](m04-webcam.md)): without the Media Overlay a camera, NDI or
Spout input shows only in scenes that sample `syn_Media`. This page is the
plan for all four.

## What is known

- **R16** gives the media group's names and the stage's order: the overlay
  runs after the clamp and before Master, and alpha comes last. It does not
  give the media controls' methods, the overlay's modes or what Alpha
  Channel computes.
- **R20** measured Media Scale: `0..2`, default 1, linear in the stored
  value. The other media controls' ranges were not read.
- **The media panel at its defaults** (seen on the T480, 2026-12-02):
  - Media Overlay Mode is a dropdown reading "add"; Media Overlay (a knob) 0.00.
  - Media Scale 1.00; Fit or Fill on; Vert Flip and Hor Flip off.
  - Playback Speed 1.00.
  - Invert Media off; Media Contrast 1.00; Media Gamma 1.00; Media Hue 0.00;
    Media Saturation 0.00.

  These are the meta controls' own neutral values, which supports the
  assumption below.
- **Strobe's SSF library** already names the media hooks Synesthesia's
  scenes call, as identity stubs (`crates/strobe-ssf-lib/src/ssf.glsl`):
  `_flipMediaCoords`, `_applyMediaScale`, `_applyInvertMedia`,
  `_invertImage`, `_applyMediaContrast`, and `_Media_Contrast` as a
  constant 1.0. `_loadMediaAsMask`'s threshold is already written as half
  the media contrast (D492).
- **Who calls them.** In the 88 scenes installed with Synesthesia 1.25.4
  (counted on the T480, 2026-12-02), 75 sample the media in their shaders
  (`syn_Media`, `_loadMedia` or `_loadUserImage`), but only four call a media
  hook by name: `SkaiWalkerOG` (`_Media_Contrast`, `_invertImage`),
  `fuzzy_signal`, `nova` and `videofx_1`. If Synesthesia's own `_loadMedia`
  applies the flips, scale and colour correction itself, the media group
  reaches all 75. If it doesn't, it reaches four scenes and the overlay.
  That is the main open question (M1 below).
- **Outputs are opaque.** NDI and Spout send opaque pictures (D573), and
  the window has no alpha, so Alpha Channel has nowhere to go yet (D248).

## Questions to settle first

From Synesthesia 1.25.4's engine, read the way TORNADO T25 read R16 (the
install's text, summarised in our own words, nothing copied into the
repository). Synesthesia is installed on the T480, so this needs neither
TORNADO nor a running copy.

| | Question | Where it decides |
|---|---|---|
| M1 | Does `_loadMedia` (and `_textureMedia`) apply flips, Media Scale, invert and the media colour correction, or are they applied only where a scene calls a hook, and in the overlay? | Whether step 2 changes 75 scenes or four |
| M2 | The media colour correction's order and methods. Are they the meta stage's own (contrast squared above 1, gamma stretched, HSV)? | Step 2's shader code |
| M3 | Media Overlay: its modes (R16 says "and its Mode"; M-04 guessed Add) with each mode's blend, and what the knob scales | Step 3 |
| M4 | Where the overlay samples the media: the whole frame through Fit or Fill and Media Scale, or something else | Step 3 |
| M5 | Playback Mode's options (loop, ping-pong, once?), what Playback Speed's range is, and whether Paused holds the frame or the clock | Step 4 |
| M6 | Alpha Channel: what alpha it writes (the scene's own, luminance, a key) and which outputs carry it | Step 5 |
| M7 | Reactivity's and Audio Speed's ranges, if the engine has them as text; otherwise S5's remainder with Synesthesia running | Step 1 |

**M1 is answered (2026-12-20, T480, from the installed engine, in our own
words).** Every scene that reads the media gets the controls. `syn_UserImage`
is the picture as it arrives; a built-in pass draws `syn_Media` from it with
the flips, black outside the picture, invert, contrast, gamma, then hue and
saturation. `_loadMedia` and `_textureMedia` read `syn_Media` after Media
Scale, which zooms about the centre by `2^((scale - 1) * 5)`. The mask forms
read the raw picture with the flips and the scale, and invert after the
threshold. The flips depend on the kind of media: a video is turned over in
y, type 3 in both axes, and Hor Flip and Vert Flip come on top. So step 2
reaches all 75 scenes, not four. M2's order is part of that answer; its
methods are still open. M4: the overlay reads `_loadMedia()`.

The ranges of Media Contrast, Gamma, Hue and Saturation are assumed to be
the meta controls' own (R20) unless M2 says otherwise. One look at
Synesthesia's media panel, in the next session that runs it, confirms them.

## Plan

Each step is its own pull request, with its decision where it makes one.

### 1. The last measurements (no code)

- **The T480's cost.** `strobe-bench --post` at 1080p, native and
  ANGLE-D3D11, neutral, invert alone and every control, into
  BENCHMARKS.md. This needs no Synesthesia and can run now. The HD 4000
  stays open until such a machine is available.
- **Reactivity and Audio Speed.** Measured on 2026-12-02 with a signed-in
  Synesthesia (the trial hides them): an "audio control" group on the meta
  panel, each showing 0.00 at the bottom, 0.50 at default and 1.00 at the
  top ([the probe run's notes](https://github.com/lnorton89/strobe/blob/test/syn-probes-t480-run2/tools/syn-probes/results/2026-12-02/notes.md)).
  What the shown value does to the audio is still M7. Only `meta::curve`
  changes.

### 2. The media controls in the meta bank, and the hooks made real

- The bank gains Media Contrast, Media Gamma, Media Hue, Media Saturation,
  Invert Media, Vert Flip, Hor Flip and Media Scale, stored `0..1` with 0.5
  neutral as D578 stores the tone controls, through new `meta::curve`
  arms. Names are Synesthesia's UI labels, as the rest of the bank's.
- They reach every pass as built-in uniforms under Synesthesia's names
  (`_Media_Contrast`, ...), as `_Fit_or_Fill` does. Locations are resolved
  at link (`player::build_program`) and the values set once a frame from
  `MetaValues`, with no allocation and no driver query. The `_Media_Contrast`
  constant goes, and the reserved-name list keeps the names.
- The SSF hooks stop being identities and do what M1 and M2 say. If M1
  says `_loadMedia` applies them, `_loadMedia` and `_textureMedia` call
  them too. At neutral each hook returns its input exactly, so no scene's
  frame changes until someone moves a media control. The corpus gate
  (`cargo xtask corpus`) proves that: no frame changes at defaults.
- **Presets.** The new controls are new keys. A preset without them takes
  the defaults, so `meta_format` stays 2 and nothing is converted.
- **Cost.** Per-pixel work only in passes that sample the media; a scene
  that never does is untouched. Checked with `strobe-bench` on a media
  scene, before and after.

### 3. The Media Overlay

- Two controls, **Media Overlay** (the knob) and **Media Overlay Mode**
  (a dropdown of M3's modes), in the meta bank.
- The post stage (`strobe_gfx::post`) samples the current media slot after
  the clamp and before Master, as R16 orders it, through the same Fit or
  Fill, flips, scale and colour correction as step 2 (M4). It is still one
  program compiled once. At knob 0 the overlay's branch is skipped, and
  with every other control neutral the whole pass is skipped, as
  `post_is_neutral` does today.
- The overlay shows **the one media slot** a scene already sees: the
  scene's own `MEDIA`, or what the Inspector, a cue, `--media` or a preset
  chose (D217's precedence), including `camera:<name>`, NDI and Spout input
  (D575). There is no second media source.
- This closes M-04's step 6. A camera then shows on every scene.
- **Cost.** One more texture sample a pixel when the overlay is on. Timed
  on the RX 580 and the T480 at 1080p.

### 4. Playback controls

- **Paused** and **Playback Speed** act on image sequences (D223) and on
  live inputs where they mean something: Paused holds the last frame of a
  camera; speed does not apply to a camera. **Playback Mode** gets M5's
  options for sequences.
- Video files wait for a decoder decision of their own (M-04), so the
  controls are built against sequences and checked against video later.

### 5. Alpha Channel, with an output that carries alpha

- Wait for M-06 to send RGBA (Spout can share an RGBA texture; NDI has
  UYVA). Until then Alpha Channel stays out of the bank: a control that
  changes nothing anyone can see is worse than none.
- When an output carries alpha, the post stage writes M6's alpha as its
  last step, and the outputs stop forcing it opaque (`strobe_output::pixel`).

## Acceptance

- At every media default, every frame of the scene library and the corpus
  is unchanged, in both dialects.
- Fixtures for each media control's method and for each overlay mode in
  `crates/strobe-gfx/tests/post.rs` and the SSF helper tests, on GL 3.3
  core and GLES 3.0.
- The overlay at knob 0 costs no pass; on, its cost on the RX 580 and the
  T480 is in BENCHMARKS.md.
- A camera (or the fake camera in tests) shows through the overlay on a
  scene that never samples `syn_Media`.
- Old presets load unchanged; the new keys round-trip.
- Side by side with Synesthesia (a new S-row, after step 3): `test_card`
  with a still picture as media, overlay on in each mode, Media Hue a half
  turn, Hor Flip on; compared within a few levels as R21 was.

## Decisions for the owner

1. **Read M1-M7 from the install on the T480, as T25 did on TORNADO?**
   *Recommended: yes.* Summarised in OPEN_QUESTIONS as R-rows, nothing
   copied. The alternative, measuring each by eye with Synesthesia running,
   is slower and cannot see methods.
2. **If M1 says `_loadMedia` applies the media group, apply it there in
   Strobe too, reaching 75 of Synesthesia's scenes?** *Recommended: yes*,
   with frames unchanged at defaults so nothing moves until a control does.
3. **One media slot shared by the scene and the overlay?**
   *Recommended: yes.* It is Synesthesia's model as far as R16 shows, and a
   second slot doubles the video memory on a 2012 laptop.
4. **Alpha Channel out of the bank until an output carries alpha?**
   *Recommended: yes.* The alternative shows a control that does nothing.
5. **Scope and order:** step 1 now; M1-M7 next; then steps 2 and 3
   (together if M1 says the hooks feed the overlay); step 4 after; step 5
   with M-06. *Recommended: yes.*

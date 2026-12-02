# C-01: the meta stage as Synesthesia draws it (migration proposal)

> **Approved 2026-12-01 (all five recommendations) and built (D578).**
> Steps 1-3 are in `strobe_scene::meta`, `strobe_gfx::post` and
> `strobe_scene::preset`. From step 4, Transition and Fit or Fill are built,
> and cue meta values turned out to be applied already. The scene-readable
> uniforms were dropped after a census: one of Synesthesia's 88 installed
> scenes reads any, and only the media group. Still open: the media group,
> Alpha Channel. S5 and S9 are done (R20, R21, 2026-12-02): the measured
> ranges corrected the gamma and hue curves, and `test_card` then matched
> Synesthesia's frame within one level.

Backlog [C-01](../IMPLEMENTATION_BACKLOG.md#c-01-finish-meta-controls)
was reopened when TORNADO T25 read Synesthesia 1.25.4's meta pass from its
engine (R16 in [OPEN_QUESTIONS.md](../OPEN_QUESTIONS.md)). Strobe's stage
(`strobe_gfx::post`, D180) differs in order, in method, in names and in
which half a mirror keeps. The fix was held back because following
Synesthesia changes what every saved meta value means. This page is the
plan for that change and its migration.

## What differs

| | Strobe today | Synesthesia 1.25.4 (R16) |
|---|---|---|
| Order | mirrors, brightness, contrast, gamma, hue/sat, Limit Colors, invert, master | mirrors, Limit Colors, invert, hue/sat, contrast, gamma, brightness, clamp, media overlay, master, alpha |
| Brightness | adds `b`, `-1..1`, neutral 0 | multiplies |
| Contrast | `(c - 0.5) k + 0.5`, `k` in `0..2` | the same, with `k` squared above 1 |
| Gamma | `c^(1/g)`, `g` in `0.2..3` | `c^(1/g)`, with `g` above 1 stretched to `1 + 2(g - 1)` |
| Hue | rotation about the grey axis, in turns `0..1` | HSV on the clamped colour, turns added to H |
| Saturation | mix towards Rec. 709 luma, `0..2`, neutral 1 | HSV, S scaled by `1 + 2.5 s abs(s)`, neutral 0 |
| Limit Colors | `mix(low, high, luma)` | the square root of luminance over black, Low, High, white, in three equal steps |
| Mirrors | `horizontal_mirror`: left half onto the right; `vertical_mirror`: bottom half onto the top | `Vert_Mirror`: left half onto the right; `Hor_Mirror`: top half onto the bottom |
| Names | `limit_low`, `limit_high`, `vertical_mirror`, `horizontal_mirror` | `Low_Color`, `High_Color`, `Vert_Mirror`, `Hor_Mirror` |
| Stored values | natural units, each with its own range | normalised `0..1`, 0.5 neutral for the tone controls |
| Missing in Strobe | | Transition (a button), Fit or Fill, Alpha Channel, the media group, the `_Brightness`... uniforms a scene can read |

One thing R16 could not settle is the **raw ranges**: what brightness 1.0
or gamma 0.0 actually do. They are not in the binary's text, so they need
Synesthesia running (S5).

## Where meta values live today

Found on master (a370be3):

- **The meta bank** (`strobe_scene::meta`): 14 controls, ranges in Strobe's
  units, read each frame into `MetaValues` by fixed slot.
- **Presets** (`strobe_scene::preset`): `presets/<name>.json` beside a
  scene, `"meta": { "brightness": 0.1 }`, **raw values in Strobe's units**.
  These are the files a migration has to handle. No preset in `scenes/`
  carries meta values, so the only saved ones are on users' machines.
- **Scripts**: `setControl("meta/brightness", -0.5)` writes raw values;
  `setControlNormalized` writes normalised ones. Strobe's own scenes write
  no `meta/` values (checked with grep). A Synesthesia scene's script that
  writes `meta/` expects Synesthesia's meaning.
- **OSC and MIDI** set meta controls **normalised** (`/strobe/meta/<name>`
  takes `0..1`; `/controls/meta/<name>` is the Synesthesia alias, P-08).
  They name controls, so only the renames touch them.
- **Mappings** (MIDI and OSC mapping files) name meta controls; they are
  resolved through `ControlBank::find`, which tries the exact name and then
  the normalised one.
- **Playlist cues** carry `meta` overrides in the `.toml`, but nothing
  applies them yet (`MetaOverrides` is a placeholder in
  `strobe_playlist::model`).
- **Across scenes and GL rebuilds**: carried in memory
  (`carry_unchanged_from`), not saved between launches.
- **The website** (`/play`): no meta controls at all (W-01).

## Plan

Four steps, each its own pull request with its own decision.

### 1. Store meta values normalised, as Synesthesia does

The meta bank's tone controls become `0..1` sliders with 0.5 neutral:
brightness, gamma, contrast, hue and saturation. Reactivity and audio speed
become `0..1` with 0.5 normal and 1 twice as active. That is R16's own
description, and today's `0..2` with 1 normal maps onto it exactly. Master
stays `0..1`, full at 1.

`MetaValues` stays the plain-numbers snapshot the renderer reads, but it
holds the **effective** numbers (a brightness multiplier, a gamma exponent).
`MetaValues::read` turns each normalised value into its effective number
through one function per control, `meta::curve`. Those functions are the
only place the raw ranges live. When S5 measures Synesthesia's ranges, only
the curves change. No stored value and no file format changes again.

Provisional curves, each monotonic, invertible and neutral at 0.5 (`n` is
the stored value, `d = n - 0.5`):

| Control | Effective value | At 0 / 0.5 / 1 |
|---|---|---|
| Brightness | multiplier `2n` | black / 1 / 2 |
| Contrast | `k = 2n`, squared above 1 | 0 / 1 / 4 |
| Gamma | `g = 2^(2d)`, stretched above 1 to `1 + 2(g - 1)` | 0.5 / 1 / 3 |
| Hue | `d` turns added to H | -half / 0 / +half turn |
| Saturation | `s = 2d`, S scaled by `1 + 2.5 s abs(s)` | grey / as drawn / 3.5 times |
| Reactivity, audio speed | gain `2n` | 0 / 1 / 2 |

### 2. Follow Synesthesia's stage

`strobe_gfx::post` takes R16's order and methods: HSV hue and saturation on
the clamped colour, multiplying brightness, contrast's square, gamma's
stretch, Limit Colors as a four-stop ramp over the square root of
luminance, and the clamp before master. It stays one program compiled once
(D180) and is still skipped entirely at neutral. The CPU-side
`color_matrix` goes, since HSV cannot be a matrix. That makes the per-pixel
work heavier, so the HD 4000 cost is measured before and after
(`strobe-bench`, a scene with every meta control off neutral).

**Names.** The canonical names become Synesthesia's: `vert_mirror`,
`hor_mirror`, `low_color`, `high_color`. The meta bank gets an alias table
for the old names, checked by `find` after the exact and normalised
lookups. That way scripts, OSC, MIDI mappings and presets that say
`vertical_mirror` or `limit_low` keep resolving, and the UI shows the new
names. Low Color and High Color take Synesthesia's likely defaults (0.37,
0.03, 0.03) and (0.87, 0.50, 0.05), from all 11 of the owner's presets.

**Mirrors.** `vert_mirror` is today's `horizontal_mirror` (left half onto
the right: the same picture, a new name). `hor_mirror` keeps the **top**
half, where today's `vertical_mirror` keeps the bottom.
[Decision 3](#decisions-for-the-owner) asks whether the old name keeps the
old half.

### 3. Migrate saved values

- **Presets.** A preset written by the new code says
  `"meta_format": 2` at its top level. On load, a preset without it is
  converted from Strobe's old units through each new curve's inverse,
  clamped to `0..1`, with the old names mapped through the aliases. The file
  is not rewritten on load. The new format is written only when the person
  saves that preset again, so opening a show changes nothing on disk.
  Synesthesia's own scenes are read-only (I-05) and never written.
- **The conversion** keeps the picture as close as the methods allow:
  - an additive brightness `b` becomes the multiplier `1 + b`;
  - contrast and gamma convert exactly through the inverse curves;
  - an old hue `h` turns becomes `d = h` wrapped to `-0.5..0.5`;
  - an old saturation mix `σ` becomes `s = sign(σ - 1) sqrt(abs(σ - 1) / 2.5)`;
  - reactivity and audio speed halve;
  - colours keep their values under the new names.

  HSV saturation and Limit Colors' new ramp change the look, so those two
  are close, not exact. A test pins each conversion, and one test renders an
  old preset through the old stage and the new stage and bounds the
  difference.
- **Scripts.** `setControl("meta/brightness", x)` now means the normalised
  value, as a Synesthesia script expects. No script in `scenes/` writes
  meta, so nothing of ours changes. The script conformance tests move to the
  new meaning.
- **Playlist cue overrides.** These are unapplied today, so nothing to
  migrate. Applying them is a separate item (step 4).

### 4. Then, each its own item

- **Transition**: a meta button that fires the scene's song transitions
  (D489's code path, like a detected song change).
- **Fit or Fill**: `_ratioFix` and `_correctImageCoords` choose contain or
  cover (R18). Fill stays the default, which is today's behaviour.
- **Scene-readable meta uniforms** (`_Master`, `_Brightness`... `_Fit_or_Fill`).
  The first step is a corpus census of how many real scenes read them. Built
  only if some do.
- **Playlist cue meta overrides applied**, merged as presets are.
- **The media group** (Media Contrast... Media Overlay) and **Alpha
  Channel**. These wait for M-04's overlay and an alpha output, as today.
- **S5 and S9 with Synesthesia running**: measure the ranges, update the
  curves, and compare `test_card` side by side. This needs a person and
  Synesthesia's machine (TORNADO), with the owner's yes each time.

## Acceptance

- Every meta control at neutral is bit-for-bit the input and costs no pass
  (`post_is_neutral`, as today).
- Fixtures for each control's method, order and clamp in both dialects
  (`crates/strobe-gfx/tests/post.rs`).
- Old names resolve from scripts, OSC, MIDI mappings and presets.
- An old-format preset loads with converted values, and its file is
  unchanged until it is saved.
- The meta stage's GPU time on the T480 and, ideally, an HD 4000, before and
  after, recorded in BENCHMARKS.md.

## Decisions for the owner

1. **Store normalised `0..1` with 0.5 neutral, as Synesthesia does?**
   *Recommended: yes.* Scripts and presets then mean what they mean in
   Synesthesia, and S5's ranges become a curve change rather than a second
   migration. The alternative is natural units with new methods: a smaller
   change now, but a second migration when S5 lands.
2. **Ship provisional curves before S5?** *Recommended: yes*, with the
   curves above, labelled provisional in COMPATIBILITY.md. Waiting for S5
   waits on a Synesthesia session.
3. **Mirrors: does the old name `vertical_mirror` keep its old half?**
   *Recommended: no.* It becomes an alias of `hor_mirror` and shows the top
   half, as Synesthesia does, and the changelog says so. Keeping the old half
   means one control that differs from Synesthesia forever.
4. **Old presets converted on load, never rewritten until saved?**
   *Recommended: yes.* The alternative, a one-shot migration that rewrites
   files with backups, touches the user's scene folders without being asked.
5. **Scope:** steps 1-3 as one release (they only make sense together), and
   step 4's items one by one afterwards? *Recommended: yes.*

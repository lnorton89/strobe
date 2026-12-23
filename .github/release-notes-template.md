<!--
Strobe's release notes (D997). `cargo xtask release-notes vX.Y.Z` copies this
file to docs/release-notes/vX.Y.Z.md and fills the `{{name}}` slots it can
from git. Every `{{WRITE}}` is for you (or an agent) to replace with prose;
`cargo xtask release-notes --check` fails while one is left, while the
"Every change" section differs from CHANGELOG.md, or while a required heading
is missing. The release workflow publishes the finished file as the release
body, so what is below is what people read.

HTML comments (this one and the guidance under each heading) do not show on
GitHub. Keep them or delete them.

Voice: write for a VJ or an operator at a show, not for a developer. Say what
they can now do, or no longer suffer, in plain words. Do not paste commit
subjects. One bullet is one thing a person would notice, in bold, then a
sentence. Put the references after it in `<sub>` (small and grey on GitHub):
backlog codes (U-32, R-07) first, then PR numbers (#282), then D numbers.
Skip a section that has nothing in it only by writing "Nothing this release."
under it; the headings stay, so every release reads the same.

The model is the summary of everything since v0.6.0 the owner liked: a short
cover, the headline changes first, themed sections, a numbers table that
names its machine, and an honest "still in flight" table.
-->

# Strobe {{tag}}

{{WRITE}}
<!-- One or two sentences under the title: the release's theme and who should
care, in plain words ("A second deck, a safer show, and a faster start on old
laptops."). Not a list. -->

| **{{pull_requests}}** | **{{commits}}** | **{{decisions_count}}** | **{{contributors_count}}** |
|---|---|---|---|
| pull requests merged | commits | new decisions ({{decisions_range}}) | {{contributors_word}} |

{{date}}, since {{previous}}: [every commit]({{compare_url}}).
Tested on: {{WRITE}}
<!-- The real machines this was run on, by name, with the GPU: "RX 580
(LIGHTNING), ThinkPad T480 (Intel UHD 620), the mini PC". A machine you did not
run it on is not listed. -->

## The headline changes

<!-- Three to six bullets, the things the owner would say first if asked "what
is new". Plain words, one thing each, most important first. Each ends with
its refs in <sub>. Example:
- **A second deck.** Stage a scene beside the live one, crossfade with a
  mappable fader, then Take or Eject. <sub>U-32 to U-34 · #282, #298</sub>
-->

{{WRITE}}

## Upgrading and compatibility

<!-- What an operator must know before replacing the old version. Always say
the standing facts, and change one only when it moved:
- Windows first. macOS and Linux builds are not in this release's assets.
- OpenGL 3.3 is the floor (an Intel HD 4000 of 2012). Say if that moved.
- ANGLE is pinned: name its version/commit (scripts/native-deps.json) and say
  whether it changed. `--gl angle-d3d11` and friends are the fallback for a
  broken WGL driver.
- How to move: the zip unpacks into a folder named for its version, so
  `user-scenes` (own scenes, Shadertoy imports) and each shipped scene's
  `presets` folder have to be copied from the old folder; the settings in
  `%LOCALAPPDATA%\strobe` are read where they are (USER_GUIDE, "Updating to a
  new version"). Say what does not survive going back to the version before.
- The settings, playlist or scene-format changes that need a step from the
  user, and anything removed or renamed (a breaking commit leads the changelog
  below; say here what to do about it). "Nothing to do" is a fine answer.
- SmartScreen will warn: the exe is not code-signed (the build is attested;
  see Download and verify). -->

{{WRITE}}

## Performing a show

<!-- Cues, playlists, decks, library, controls, undo, the command palette:
what happens on stage. -->

{{WRITE}}

## MIDI, audio and tempo

<!-- Controllers, audio devices and channels, tempo sources, beat tracking. -->

{{WRITE}}

## Staying up during a show

<!-- Watchdogs, crash reports and recovery, settings that survive damage,
outputs that reopen, the safer scene loader. What stops a bad night. -->

{{WRITE}}

## Remote control

<!-- The desktop remote and the phone remote, and the pairing, security and
reconnect behaviour. -->

{{WRITE}}

## Performance, with numbers

<!-- A before/after table, one row per claim, each naming its machine and
resolution. Numbers come from a run: a strobe-bench, perfrun or --diagnose
result in docs/BENCHMARKS.md or docs/hardware/. Nothing is rounded in our
favour. A change that is not measured goes in the bullets below, not the
table. Columns, keep them:

| What | Machine | Before | After |
|---|---|---:|---:|
| Scene 19 (orbital nebula), 720p | T480 | 27.0 ms | 15.6 ms |
-->

| What | Machine | Before | After |
|---|---|---:|---:|
{{WRITE}}

<!-- Then bullets for what is faster but not in the table (shader cache,
background compile, soak results). -->

## Scenes, imports and generated controls

<!-- The scene library, .synScene and Shadertoy import, strobe-forge,
generated controls, VR. -->

{{WRITE}}

## Look, feel and accessibility

<!-- The interface: themes, contrast, scaling, reduced motion, screen readers,
layout fixes people will see. -->

{{WRITE}}

## Website and /play

<!-- The site and the browser engine. "Nothing this release." if untouched. -->

{{WRITE}}

## Build, CI and process

<!-- ANGLE builds, dependency moves, CI and release machinery, templates.
Short: operators skim this one. -->

{{WRITE}}

## Still in flight and known issues

<!-- Honest, one row per item, so nobody finds it on stage. Include what is
fixed on master but not in this release, what is only tested on one machine,
and what waits on a decision. State: "Fixed in X, merging", "Cause narrowed",
"Being built", "Queued on the T480". If there is truly nothing, write "None
known." Columns, keep them:

| Item | State |
|---|---|
| GPU reset recovery on both backends (R-07, #301) | Fixed and tested on the RX 580; T480 run pending |
-->

| Item | State |
|---|---|
{{WRITE}}

## Download and verify

Windows (x86-64):

| File | What it is |
|---|---|
| `strobe-{{tag}}-x86_64-pc-windows-msvc.zip` | the program, ANGLE, the Vulkan loader, Spout, the scene library and the licences |
| `strobe-{{tag}}-x86_64-pc-windows-msvc-symbols.zip` | `strobe.pdb`, to symbolicate a crash dump from this exact build (keep it) |
| `strobe-{{tag}}-sbom.cdx.json` | CycloneDX SBOM of what is in `strobe.exe` |
| `*.sha256` | a SHA-256 beside each of the above |

The exe is not code-signed, so SmartScreen warns on a fresh download. The
archives and the SBOM carry build provenance:

```bash
gh attestation verify strobe-{{tag}}-x86_64-pc-windows-msvc.zip -R {{repo_slug}}
```

SHA-256 of each file, filled in by the release workflow when the build has
finished:

<!-- STROBE-CHECKSUMS -->

<!-- Not for a human to edit: the line above is replaced by the release
workflow (stage job) with the contents of the .sha256 files. `--check`
requires it to be present. -->

<details>
<summary>Every change</summary>

{{changelog}}

</details>

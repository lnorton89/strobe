# Decisions

[↑ Docs index](README.md)

This is an append-only log of choices that aren't obvious from the code.
Each entry has a date, the decision, why it was made, and what would
reopen it. To reverse a decision, add a new entry that says so; leave
the old one's text as it is and put one line under its title:
`**Superseded in part by D361:** what is different now`. Without it, someone who
lands on the old one follows it.

**Each decision is its own file** in [`decisions/`](decisions/), named
for its number: `decisions/D12.md` holds D12, with the heading
`# D12: <the decision> (<date>, <who chose>)`. That way two branches that
each add a decision never touch the same file (D531).

To add one, take the next number after the highest file in `decisions/`
on `origin/master` and on any open pull request you know of. If two
branches still pick the same number, the second to merge shows an add/add
conflict on that file name: renumber it there and fix its citations.

`strobe_conventions::docs` fails the build when a Markdown file cites a
`D<n>` that has no file, or when a file's name and heading disagree.

To find the decisions about one crate, run `cargo xtask decisions`. It
writes `docs/DECISIONS_BY_AREA.md`, every decision under each crate it
names (D539). The file is not committed: every pull request that added a
decision rewrote it, so any two of them conflicted (D851).

## Where to start, by topic

The few that shape each part of Strobe, for someone about to change it. This is
picked by hand and is not a full list: a new decision needs a row only when it
replaces one of these. For everything else use `cargo xtask decisions`, or search
`decisions/` for the word.

| Topic | Decisions |
|---|---|
| Graphics API and contexts | [D1](decisions/D1.md) native OpenGL, not wgpu, [D2](decisions/D2.md) ANGLE is the fallback, [D3](decisions/D3.md) the GL 3.3 floor, [D485](decisions/D485.md) choosing ANGLE's backend, [D972](decisions/D972.md) ANGLE is our own build, [D311](decisions/D311.md) every context is primed |
| Passes and shader text | [D7](decisions/D7.md) one program per pass, [D8](decisions/D8.md) the final pass is implicit, [D194](decisions/D194.md) literal pass sizes are pixels, [D1240](decisions/D1240.md) and shrink at full size, [D700](decisions/D700.md) `pow` on ES |
| Output and post stage | [D96](decisions/D96.md) the output starts hidden, [D154](decisions/D154.md) the compositor, [D578](decisions/D578.md) colour and mirrors follow Synesthesia, [D1176](decisions/D1176.md) a minimised output runs on |
| Compiling behind a show | [D555](decisions/D555.md) a scene loaded by hand, [D859](decisions/D859.md) playlist and launch, [D1125](decisions/D1125.md) settled before its first draw, [D1177](decisions/D1177.md) drawn in slices |
| Lost contexts and freezes | [D983](decisions/D983.md) a frozen loop is replaced, [D1061](decisions/D1061.md) defer, then quarantine, [D1115](decisions/D1115.md) several suspects, nobody blamed, [D1170](decisions/D1170.md) a GPU that stops silently |
| Scenes and scripts | [D271](decisions/D271.md) Synesthesia's folder is read only, [D492](decisions/D492.md) the SSF library matches the engine, [D538](decisions/D538.md) other scene folders, [D911](decisions/D911.md) a slow script pauses |
| Shadertoy import | [D91](decisions/D91.md) the generated shim, [D94](decisions/D94.md) dialect normalisation, [D712](decisions/D712.md) batches and the drop folder, [D1207](decisions/D1207.md) what a re-import may replace |
| Audio, tempo and reactions | [D20](decisions/D20.md) the analyser's two clocks, [D1227](decisions/D1227.md) no made-up beat, [D1230](decisions/D1230.md) how levels and hits answer, [D1364](decisions/D1364.md) where the tempo comes from, [D1219](decisions/D1219.md) a reaction never writes the value, [D1359](decisions/D1359.md) the reaction card |
| Playlists and the staged scene | [D150](decisions/D150.md) a playlist is a `Show`, [D1141](decisions/D1141.md) an edit keeps what is on, [D1165](decisions/D1165.md) a show that slept, [D974](decisions/D974.md) the staged scene, [D977](decisions/D977.md) held over a playlist |
| Controls, presets and media | [D197](decisions/D197.md) `traveler` and image controls, [D217](decisions/D217.md) who chooses the media, [D1222](decisions/D1222.md) a preset holds its reactions, [D1260](decisions/D1260.md) a flag is for one run |
| Control window | [D281](decisions/D281.md) three columns and the rail, [D710](decisions/D710.md) Material 3 widgets, [D510](decisions/D510.md) a control is one value bar, [D715](decisions/D715.md) focus, names and motion |
| Remote control | [D254](decisions/D254.md) off unless asked, [D468](decisions/D468.md) finding and approving a desktop, [D469](decisions/D469.md) approving a phone, [D870](decisions/D870.md) a desktop gets drawing data, [D288](decisions/D288.md) the trust file |
| Inputs and other outputs | [D528](decisions/D528.md) webcams, [D575](decisions/D575.md) Spout and NDI in, [D573](decisions/D573.md) Spout and NDI out, [D760](decisions/D760.md) VR, [D502](decisions/D502.md) projector power |
| Safety and errors | [D4](decisions/D4.md) the workspace rules, [D41](decisions/D41.md) where `unsafe` may be, [D43](decisions/D43.md) crashes caught out of process, [D1182](decisions/D1182.md) who is blamed for what |
| Build, CI and release | [D63](decisions/D63.md) the Windows cross-check, [D487](decisions/D487.md) `release-fast`, [D850](decisions/D850.md) what a pull request runs, [D1133](decisions/D1133.md) nextest, [D548](decisions/D548.md) publishing needs approval, [D1370](decisions/D1370.md) nightlies |
| Docs | [D531](decisions/D531.md) one file per decision, [D998](decisions/D998.md) grouped by audience, [D1375](decisions/D1375.md) the hub |

# Strobe implementation backlog

**Purpose:** one evidence-based register of every known unfinished or not-yet-verified project area. This is the implementation companion to ROADMAP.md, STATUS_AUDIT.md, PLAN.md, UI_IMPLEMENTATION_PLAN.md, GFX_API_RESEARCH.md, and REMOTE_CONTROL_PWA_RESEARCH.md. It consolidates their open work; it does not re-label untested work as complete.

**Last reconciled:** 2026-12-16 against master after D859-D868 (G-08, M-08, U-10, U-11, W-03 and I-07 as their entries say); 2026-12-11 after v0.6.0 (R-03 and D-07 for its release-candidate runs, L-04 for D856, I-02 for D857); 2026-12-05 against master after D700-D715 (P-06's remote half, C-07's wording, the execution queue's media line); 2026-12-01 against master after v0.5.1 (R-10 closed by D566, M-06 for D576, R-03 and D-07 for v0.5.0's release-candidate run); 2026-11-05 for R-09, D-06, G-01 and I-06; 2026-11-04 before v0.3.0, against the merged audit follow-ups (D533-D545), the website's deploy (D525) and D540 (R-03, R-05, R-09, W-01, W-03 and D-07 updated), with commit hashes moved to master's rewritten history; 2026-10-27 against the T480's Tasks 46-50 (R-03, R-04, C-02, I-05, G-05, D-06 updated; G-08 and R-09 added), for L-09 (D502) and for D-05 (D497); 2026-10-26 against every crate README's "Status and known gaps" (D490: C-07, I-06, D-05, D-06, R-07 and R-08 added, M-05 and R-03 updated), and C-01, C-08 and I-05 against Synesthesia 1.25.4 (TORNADO T25, D492), after G-05 and G-06 (D485) and scene transitions (D489); the UI items reflect D464-D484 in ROADMAP.md and UI_REVIEW.md.

## How to use this register

- Status means evidence, not optimism. **Open** means not implemented or not verified; **Blocked** means an external dependency, hardware, decision, or fixture is needed; **In progress** means code exists but the acceptance gate is not met; **Done** means code and stated evidence exist.
- A CI pass proves only what CI exercises. It does not prove Windows window-manager behaviour, a physical MIDI device, a mobile browser, an external service, or a long-running real-GPU show.
- Complete work in dependency order. Do not start a new backend, media decoder, or network surface before its compatibility, security, and performance gates are met.
- Each task must update ROADMAP.md and the relevant evidence file when completed. Record machine, OS, GPU/driver, backend, commit, command, logs, and failures for hardware results.
- **A crate README's "Status and known gaps" is a view of this register, not a second one (D490).** Every gap written there names its item here (`backlog X-NN`), an open question (`Q12`), or says it is by design with its decision; `strobe_conventions::known_gaps` fails the build otherwise, and for an ID that has no item here. A new gap gets its item here first.
- This backlog is intentionally comprehensive. It is not a promise that every feature should ship in one release or that all independent platform-dependent work can be verified by a cloud agent.

## Release gates and dependency order

1. **G0 — Reliability baseline:** resolve remaining T480 audio lifecycle and soak anomaly; run a clean packaged release; verify crash reports and release artifacts.
2. **G1 — Finish current desktop workflows:** complete Perform stage 2, generated-controls review, playlist authoring, import workflow, show-control editors and media selection.
3. **G2 — Compatibility:** close real-world SSF/Shadertoy gaps with fixtures and documented degraded behaviour; complete the remaining NVIDIA corpus re-run.
4. **G3 — Live control surfaces:** test physical MIDI, complete output feedback and blackout commands, then implement the LAN remote service and controller UI.
5. **G4 — Media and show quality:** playlist media, downbeat/audio-event advance, media resource limits, song-change transitions; evaluate video/webcam and NDI separately.
6. **G5 — Modern renderer research:** build a compatibility report first; only then add a narrow renderer seam and compare wgpu/Naga with direct GLSL-to-SPIR-V. GL/ANGLE remain supported.
7. **G6 — Release:** inspect and attest a real tagged release on supported Windows hardware; do not call the product release-ready before this gate.

## Epic R — Reliability, Windows, release

### R-01 Audio device removal and reconnection
- **Status:** Open; live capture works, device lifecycle does not have complete real-hardware evidence. The AMD desktop (Task A1) found a reopen loop: any stream error, a WASAPI buffer glitch included, reopened the device at once, 70 times a second. Fixed by D266: glitches are counted and the stream kept, and repeated quick failures back off from 100 ms to 2 s. Re-checked there (Task A2): 188 s with no reopen and no glitch. **Default-device changes, LIGHTNING, 2026-12-18:** Strobe on the default input, with the Windows default capture device switched from the HD Audio microphone to an NDI Webcam Audio input, then back 15 s later. Each switch gave one `stream configuration is no longer valid` error, then a reopen on the new default about 30 ms later, at its own rate (48 kHz, then back to 44.1 kHz), with no retry loop. A `--watch-perf` watcher on the same host saw 59.0 fps throughout, with 0 missed frames and a 17.9 ms worst gap across both switches. Left: a device that disappears and returns. That needs elevation to disable it, or a USB input to unplug; the T480 has only its built-in microphone.
- **Work:** unplug/replug the selected input during playback; exercise default-device changes, device disappearance during capture, retry timing, switching to synthetic fallback and returning to live input. Keep the UI status truthful and avoid blocking the render thread.
- **Acceptance:** record logs and observed UI transitions in hardware/T480.md; output keeps rendering throughout; no panic, deadlock, stale device handle or repeated unbounded retry; a device returning can be selected/reopened without restarting Strobe.
- **Dependencies:** physical Windows audio device and access to the T480.

### R-02 Investigate the minute-six performance/resource step
- **Status:** Done, retired (T480 Tasks 20, 34 and 36). Task 17's step was not reproduced in four runs:
  - two 10-minute runs (Task 20);
  - 20 minutes fullscreen plus 20 windowed of a single scene (Task 34);
  - 20 minutes fullscreen on the same transition-demo playlist (Task 36). There, GPU time was 3.21-3.27 ms from minute 2 on (3.22 ms at minutes 5, 6 and 7), private bytes were within 0.4 MB after a 45 MB start-up release, handles held at 417, and there were 0 late frames.

  The before/after values of Task 17 match fullscreen against windowed output exactly, so the output had left fullscreen. The output window now logs resizes, fullscreen state and occlusion, so if it ever happens again the log says which.
- **Work:** repeat the same scene-switching soak with process memory, handle counts, GPU time, scale, scene and backend sampled at a fixed interval; compare a no-switch control run and native versus ANGLE. Identify whether the step is a one-time allocation/cache or a leak/regression.
- **Acceptance:** explain the step with evidence or file a narrowly scoped follow-up bug; no unexplained monotonic growth over the full soak.

### R-03 Packaged release smoke test
- **Status:** Run on the T480 (Tasks 21 and 22). The one bug it found, the library path depending on the working directory, is fixed and verified on the packaged build. `release.yml` has since built, attested and published v0.2.0 from its tag (its checksum, attestation and contents checked, 2026-10-26). **The downloaded v0.2.0 archive ran on the T480 (Task 50, 2026-10-27):** both checksums match, both attestations verify (with negative controls), 60 files with all four ANGLE DLLs, and outside the checkout it opens, renders a scene (`--screenshot`) and exits 0 on native and on ANGLE-D3D11, its data all under `%LOCALAPPDATA%\strobe` with nothing pointing into the checkout. It found that `--diagnose` never exited in an optimised build, fixed in lnorton89/strobe#41. **`cargo xtask rc` passed on the T480 (2026-11-04, D544):** a fat-LTO candidate of 9f016fb built there, all 11 package checks (the import check found no `VCRUNTIME140.dll`), native and ANGLE-D3D11 600 frames each with their renderer recorded, in `evidence.json`. **v0.5.0's own archives passed `cargo xtask rc` on LIGHTNING (2026-11-27, `hardware/AMD.md`)**: 11 of 11 package checks, native and ANGLE-D3D11, the crash symbolicated, `lose-context@60`; v0.4.0 and v0.5.1 were published through the same gate (D548). **v0.6.0's own archives passed on LIGHTNING before the publish and on the mini PC from the public download after it (2026-12-11, `hardware/AMD.md`, `hardware/MINIPC.md`)**: 14 of 14 package checks, native and ANGLE-D3D11, the crash symbolicated, and `lose-context@60` recovered on both backends on both machines. Left: a person's eye on the picture, a real click on close, F11 and 150% DPI, and the audio, import-listener and script checks of the work list.
- **Work:** build the release archive from a clean checkout; install/run outside the development tree; test first-run data directories, audio, import listener, scripts, diagnostics, native GL and ANGLE; confirm clean shutdown and upgrade/relaunch behaviour.
- **Acceptance:** attach exact commands, archive hash, OS/GPU/driver, logs and screenshots to hardware/T480.md; test does not depend on Cargo or developer-only DLLs.

### R-04 Crash diagnostics and symbolication in packaged build
- **Status:** Done on the T480 (Task 22): `STROBE_FAULT=crash@120` on the packaged `strobe.exe` wrote a minidump and report, and `cargo xtask symbolicate` with no `--symbols` found the packaged PDB and named `strobe_app::fault::recurse() [fault.rs : 170]`. **From the downloaded v0.2.0 archive too (Task 50, 2026-10-27):** the crash drill exited `0xC00000FD`, and `cargo xtask symbolicate` with the release's own `strobe.pdb` (`--symbols` takes the file) named `strobe_app::fault::recurse()` at `fault.rs:170` and `:173`. The crash report and that run's log hold no secret. Left: the same secret audit on a machine with paired remote clients and a trust file, which the T480 does not have, so "none found" there is weak evidence. The release-candidate harness repeats the drill on every candidate (D537); its 2026-11-04 run symbolicated to `fault.rs:170` again (D544).
  **From the strobe-diag review (2026-12-02), all fixed:** the native crash handler asks for the dump first and then sends its notes on a second connection the monitor keeps reading until the notes end, the app dies or five seconds pass; the notes are formatted into a buffer reserved at start-up with no allocation and no lock waited for, the `ping` before the dump is gone and the log flush polls until its timeout (D812; `crash_path_notes_do_not_allocate` and `the_crash_flush_and_log_tail_do_not_allocate` measure zero allocations, the crash pipeline tests find the after-dump context in real reports). A report is written to `<stem>.txt.tmp`, which is also the stem's claim, and renamed into place, so no reader sees an empty or half-written `.txt` (D813). The player announces each pass to an observer the app sets to `context::note_pass`, so reports carry a `pass` line (D811). A second panicking thread waits for the first report (`wait_until_clear`) and stems are claimed with `create_new` (lnorton89/strobe#182). Fixed then: a dump file that cannot be made is reported, the monitor's own errors go to `crashes/monitor.log`, crash messages stay under the socket's limit, a stale panic report no longer claims a later crash, and a flush waits for room in a full queue. Left for a real Windows machine: CI's Windows job and the next `cargo xtask rc` exercise the Windows build of the new crash path.
- **Work:** reproduce the crash demo from the packaged release, check diagnostic directory permissions and dump retention, verify matching PDB archive and symbolicate using the shipped build ID.
- **Acceptance:** a packaged-build dump symbolicates to useful function and source locations; secrets and tokens are absent from diagnostic output.

### R-05 Tagged release, supply chain and provenance
- **Status:** Done (v0.1.0, 2026-10-14). `v0.1.0` was tagged on the release
  PR's merge commit (`a94ce33`) and published as the latest release by
  `release.yml` (run 38495718734). The workflow had first been run end to end
  on a throwaway public mirror (run 38494313118), whose release and tag were
  then deleted; Q12 is resolved by it. All six assets were downloaded from
  the release page and every `.sha256` verified; `gh attestation verify`
  returned 0 for build provenance and for the SBOM predicate; the zip
  contents, the matching `strobe.pdb` and the 279-component CycloneDX SBOM
  were inspected. The throwaway mirror repo
  `lnorton89/strobe-release-dryrun` could not be deleted from here (the
  token lacks `delete_repo`), and it served the D521 dry run below. Steps
  4-5 of [RELEASE_PLAN.md](RELEASE_PLAN.md) (the smoke test and
  symbolication from the downloaded archive) ran on the T480 with the
  v0.2.0 archive (Task 50; R-03, R-04). D521 (2026-10-28) gates
  publishing on all of `ci.yml` over the tagged commit, resolves the tag to
  one SHA, serialises runs per tag and refuses to rebuild a published
  release; that path ran end to end on the mirror on 2026-11-04 (v0.2.1, run
  41792295320, D544): the tag resolved to one commit, all of `ci.yml`
  passed on it, and the published archive's provenance names
  `refs/tags/v0.2.1` at the tagged commit. The dry-run release, tag and
  branches were deleted afterwards.
- **Work:** create a real release tag; inspect ZIP contents and layout; verify ANGLE DLL source and license/provenance; include matching PDBs, SBOM, checksums and build attestations; test the published artifact rather than only workflow outputs.
- **Acceptance:** reproducible release checklist completed, archive contents reviewed, checksums verified after download, attestations validate, and the release workflow is proven on an actual tag.

### R-06 Brand completion
- **Status:** In progress. The executable icon is embedded (D241): `strobe-app`'s build script compiles `assets/strobe.rc` with the brand `icon.ico` on Windows targets. On the T480 (Task 32) both exes carry the full six-size icon group, and Windows extracts the Strobe mark for the exe and for a shortcut to it. Each exe also carries a version block (D244): product Strobe, its own file name and description, and the workspace version as both file and product version. The T480 reads it back from both exes (Task 33). The wordmark, the horizontal and stacked lockups, a one-colour mark, the README banner and the social preview are made (D256). The type is Space Grotesk outlines set by `assets/brand/tools/typeset.py`, and `cargo xtask brand` renders and checks every raster. Left: a look at Explorer and the taskbar by a person.
- **Work:** finish wordmark and lockups; embed the executable resource icon; check title bar, taskbar, installer/archive and high-DPI rendering on Windows.
- **Acceptance:** the same approved mark is legible in the executable, title bar, taskbar, docs and release artifacts; CI validates generated assets and no icon is missing from the packaged binary.

### R-07 A real GPU reset
- **Status:** Open. Context recovery (D66) is built and verified on real WGL with injected losses on the T480 (Task 8: a native rebuild, the ANGLE fail-over and the give-up), but no real driver reset has been seen, and native WGL on the RX 580 refuses `WGL_ARB_create_context_robustness`, so a reset there is never reported (AMD.md). T480 bug 1's cause was never confirmed.
- **Work:** provoke a real reset (a TDR from a deliberately long shader, or Windows' `dxcap -forcetdr`) on native and ANGLE, on the T480 and the RX 580; record what the app sees and does.
- **Acceptance:** on a robust context the reset is noticed and recovered as with an injected loss; on a context without robustness the behaviour is recorded in COMPATIBILITY.md, and the show either recovers or says plainly that it cannot.

### R-08 Linux on a real GPU
- **Status:** Open (STATUS_AUDIT "P1: Linux"). Linux is documented and built (D295) and has run under Xvfb, Weston and WSL2 with Mesa, Mesa's D3D12 driver on an RX 580 included, never on a real Linux GPU driver.
- **Work:** run the app, the bench and the corpus on a real Linux machine with a desktop GPU (Mesa radeonsi or iris, and NVIDIA's driver), under X11 and GNOME Wayland; live capture through PipeWire/ALSA; the Nix flake.
- **Acceptance:** STATUS_AUDIT's P1 Linux checklist ticked with the machine's record in `hardware/`.

### R-09 Small findings from the packaged run
- **Status:** Done (2026-12-18): the packaged re-run on the T480 passed. A `release-fast` package of master b50a4a8, unzipped outside the checkout, ran two minutes on native GL and on ANGLE-D3D11. Neither log has the resume line out of order, an "Invalid PNG signature" or a refused crash-monitor connect (the connect line names its two tries), nor any WARN or ERROR. EnumWindows reads "Strobe" for the control window on both backends, and a second `--diagnose` kept `diagnose.previous.txt` (hardware/T480.md). Fixed or explained in code on 2026-11-05. Found by T480 Task 50 (2026-10-27; each in hardware/T480.md):
  - the resume message is logged only when the last session's scene was the one to reopen, not after a `--screenshot` or `--scene` chose another (62f7c6b);
  - the thumbnails are JPEGs named `.png`, now decoded by their bytes (D540);
  - the crash monitor's refusals in its first 500 ms are not logged, since the monitor is still starting; the connect line says how many tries it took, and a refusal that lasts past that is logged at once (`strobe_diag::crash`);
  - the title is not a bug: on this PC (LIGHTNING) both backends' control window is titled `Strobe` (EnumWindows, 2026-11-05). .NET's `MainWindowTitle`, which the T480's probe read, can pick winit's untitled "Winit Thread Event Target" window, which Windows reports as visible;
  - `--diagnose` keeps the run before as `diagnose.previous.txt`, one copy only (`a_second_report_keeps_the_first_as_the_previous_one`).

  The original findings:
  - The log says "the last session's scene `<name>` is not in the library" right after it logged loading that same scene, which then plays.
  - Two of Synesthesia's thumbnails fail to decode on every run ("Invalid PNG signature"): `SkaiWalkerOG.synScene\thumb.png` and `audio_indicators.synScene\audio_indicators.png`; each is logged every run.
  - The crash monitor logs a refused connection (os error 10061) and then connects about 31 ms later, every run, so the first line reads like a failure.
  - Under ANGLE the control window's title reads empty where native reads "Strobe".
  - `diagnose.txt` is one fixed path, so a second run overwrites the first.
  **From the xtask review (2026-12-02), all fixed:** `package-check` and `rc` take the scene list, DLL pins and licence files from the zip's own release tag, as the version check already did (D810), a dev package or an untagged candidate of the checkout's own version from the checkout, and any other untagged release is an error; the lint lane fails when `git ls-files` fails; a staging folder, old zip or `rc` output folder that cannot be removed fails the run; and `package-check`, `rc` and the package lane unpack into one unique folder per run, deleted by a drop guard even on error.
- **Work:** fix or explain each: the resume message's order, a bad thumbnail logged once and shown as missing, the monitor's first try retried before it is logged, the title set on both backends, and whether `diagnose.txt` keeps the previous one.
- **Acceptance:** a clean packaged run on the T480 logs none of the first three, and the title reads "Strobe" on both backends (read with EnumWindows or a screenshot, not `MainWindowTitle`).

### R-10 Move off `chrono`
- **Status:** Done (D566, 2026-11-21; the leftover ignore removed 2026-12-01). Both calls go through `jiff`: `strobe_app::localtime::system_offset_seconds` reads `TimeZone::system()`, and `strobe_projector::audit` formats the same `%Y-%m-%dT%H:%M:%S%z` line. `chrono` is gone from the lock file. D568's `deny.toml` ignore, written on a branch that crossed D566, outlived the move and is removed, so `cargo deny check advisories` passes with no `chrono` entry.
- **Work:** none left.
- **Acceptance:** `cargo deny check advisories` passes with no `chrono` entry (done). `localtime`'s tests and the projector's audit tests pass.

## Epic U — Performer UI and app workflows

### U-01 Command palette and command discovery
- **Status:** Built (D200). Scenes (Load, Preview) and the playing scene's presets (Apply) are entries too, ranked after exact command matches and built only when the library or presets change (D262). Left: MIDI/OSC and the remote converging is by construction (one command table), not yet exercised from a controller.
- **Work:** implement Ctrl+K over the existing command table; search by command name/category; show shortcut and enabled/disabled reason; preserve focus rules and avoid firing transport shortcuts while editing text.
- **Acceptance:** keyboard, buttons, MIDI/OSC and remote transport converge on the same command semantics; palette supports navigation, execution, escape and empty results; tests cover text focus, widget focus and modal focus.

### U-02 Editor workspace
- **Status:** Built (D204). Errors go to their column where the driver gives one (Mesa), put back on the user's line, and Save and reload checks `scene.json` with the loader's parser first, refusing with the error and its line and column in the Editor (D263). Left: a check on the T480, whose drivers give lines only.
- **Work:** add source tabs, dirty state, compile/validation feedback, line/column diagnostics, jump-to-error from the failure panel, safe save/backup/restore, and a clear distinction between editing a source file and changing the active runtime scene.
- **Acceptance:** a fixture can be edited, validated, saved, reloaded and restored; compile failure keeps the last good scene live; no shader compiles are triggered from UI paint or on an unintended live frame.

### U-03 Generated-controls review in Import and Inspector
- **Status:** In progress (D202, D219; the website's `/play` has the same review, D558): the Inspector and the palette start a worker, and the result is reviewed (controls, ranges, scores, fidelity, audio ideas), each control kept or dropped and a slider re-ranged, then applied and opened, or discarded. Built since (D246): a control can be renamed in the review, and the name is checked as the engine checks its own; the Import pane offers "Generate controls for it" once an imported scene is playing, and opens the Inspector, where the review appears. Since D488 a scene with no controls offers *Generate controls* on the Controls view and tab, where the review appears too, and the review can **save the kept controls into the scene itself** (with backups of what they replace, refused for a scene changed since it was measured, open with unsaved edits, or Synesthesia's), besides keeping a copy or discarding. Left: a person using it on a real import.
- **Work:** invoke generation using the app's renderer/context; display grouped proposed controls, effect scores, ranges and suggested audio bindings; allow accept/reject/edit; preserve original source and licence; do not silently rewrite the source of the user's only copy.
- **Acceptance:** imported and existing scenes can be analysed; accepted controls visibly change the scene; defaults reproduce the original image within the engine's documented fidelity threshold; rejected suggestions do not mutate the source.

### U-04 Performance Macro editor and pinning
- **Status:** Done (D713). Range (reach) and colour are edited in MAP, and the colour shows on the card. A control is pinned and unpinned from its name in the Inspector (D210). Each macro has a glide (D227) and a key (D228). A macro is reordered by its row's arrows, which the keyboard reaches, or by dragging its row in MAP, and the order is saved. Each row says what the macro reaches in the playing scene and through which name, or which names it tried. Two macros on one control are marked Conflict, with the other's name. A macro whose control is missing is kept, marked Unavailable, and resolves again when a scene that has the control plays. One this build cannot read is kept exactly as written and shown as Broken, and it no longer costs the rest of `show-control.json`. First use on the T480 (2026-12-18): pinning from the Inspector, dragging a row to reorder, and both surviving a restart all worked. But no button on a macro row answered a mouse click (the arrows, the pin, the disclosure): the row's drag area was laid over them after they were, and took their press. Fixed: the drag area stops where the buttons start, held by `a_mouse_click_on_a_macro_rows_buttons_reaches_them_past_the_drag`. Retested on the fix (2026-12-17, [T480.md](hardware/T480.md#u-06-and-u-09-by-hand-2026-12-17-commit-b50a4a8)): every row button answers the mouse; range, colour, glide and key are edited through the opened row and survive a restart; the keyboard reaches the buttons and Enter on Move later reorders. Delete, the Tab stop beside Move later, now takes two presses (Delete, then Delete for good, or Keep), so a stray Enter cannot lose a macro.
- **Work:** edit range and colour, per-macro shortcut and smoothing, pin/unpin from Controls, reorder macros, inspect target resolution, and retain unavailable/broken/conflict states across launches.
- **Acceptance:** macro configuration survives restart; targets resolve only through documented stable identity rules; no silent fuzzy matches; all states have UI and tests.

### U-05 Hotkey editor
- **Status:** Built (D208): capture in Settings > Keyboard, clashes named and moved only on a second click, clear to none, reset to default, applied live and saved. Left: a check on the T480 with real keys (the agent's posted keys carry no Ctrl).
- **Work:** capture a shortcut, detect conflicts, show defaults, reset a binding and save it. Use the same focus and command table as the palette.
- **Acceptance:** duplicate/conflicting shortcuts are surfaced and resolved explicitly; text entry cannot accidentally trigger a show command.

### U-06 Named layouts, density, favourites and scene thumbnails
- **Status:** Done, and used on the T480 (2026-12-17, [T480.md](hardware/T480.md#u-06-and-u-09-by-hand-2026-12-17-commit-b50a4a8)): favourites, layouts, density and a picture from the live frame persist across a restart, and the Library is usable at 1280 px wide. Layouts cannot be renamed, only saved again and deleted. Built: favourites (D211), thumbnails from a scene's own `IMAGE_PATH` (D212), named layouts in Settings and the palette (D215), density, Comfortable or Compact (D220), and a picture for any scene taken from its live frame (D222).
- **Work:** save/rename/delete named pane layouts; density options; scene favourites and tags; generate/cache thumbnails off the frame thread; show loading/failed states and invalidation when a scene changes.
- **Acceptance:** layout and favourites persist; thumbnails never compile/render during paint; cache is bounded; browser remains usable at 1280x720 without horizontal scrolling.

### U-07 Playlist workspace authoring
- **Status:** In progress: the selected cue's card edits length, transition and preset with their origins shown, moves, duplicates, deletes and adds the browser's scene after it, and a file changed on disk never overwrites unsaved edits (D213). Dragging a scene from the browser onto a cue inserts it after that cue, and a cue can be disabled from its card and enabled again from the Disabled cues list (D224). A Shadertoy URL or id typed on the card is imported and added after the cue without loading it by hand (D229). Ctrl-click selects several cues and the card's setting edits go to all of them (D230), and a save keeps the file's comments (D231). Since D714 the card is an inheritance inspector over the whole selection: every field says Overridden, Inherited (from where) or Mixed, has an Inherit reset when any selected cue overrides it, and a mixed field starts empty so Set never copies one cue's value onto the rest (`strobe_playlist::inspect`). A Shadertoy URL or id pasted (Ctrl+V) over the cue list is imported and added after the selected cue, and every surface that edits the playlist shows Unsaved. Left: authoring an 80-cue show by a person against the two-minute acceptance.
- **Work:** selected cue inheritance inspector; inherited versus overridden fields; multi-select editing; drag scenes from library; paste Shadertoy URLs; reorder and duplicate cues; per-cue duration/transition/preset/media; unsaved-change indication and safe reload when file watcher sees an external edit.
- **Acceptance:** author an 80-cue four-hour show in under two minutes using tags and multi-edit; inheritance is visible and deterministic; invalid edits preserve the last valid show.

### U-08 Real scene tags and generation
- **Status:** Built (D205): Synesthesia's `TAGS` is read leniently and normalised, written in place from the Inspector, searched by the browser, and used by Generate, whose preview names each scene's reason. Since D264: any library scene is tagged by name, from the Inspector, the Import pane (the scene just imported) or the browser's selected scene, and Generate has an Exclude field whose preview says which scenes it skipped and why. Left: a person using it on a real library.
- **Work:** define a backwards-compatible scene tag format; read/write tags; filter and generate playlists by tags rather than only filename words; define missing/unknown tag behaviour.
- **Acceptance:** tag fixtures round-trip; old scenes remain valid; generator selection is deterministic with a seed and reports why a scene was selected/skipped.

### U-09 Responsive desktop behaviour and UI performance
- **Status:** In progress. Narrow windows fixed (D260), and re-checked on the T480 (Task 38): BLACKOUT is visible at every size, no text overlaps, and the one leftover (the rail's SET entry half under the transport at 1024x640) is fixed. The T480's resize run (Task 35) had found the Controls pane over BLACKOUT, the toolbar and title bar overlapping, and the portrait transport drawn over itself. All of it reproduces and is fixed headless at the same logical sizes. Two tests now hold at every size in every state: `nothing_is_painted_over_blackout_at_any_size` and `no_text_is_drawn_over_other_text_at_any_size`. `STROBE_UI_SHOTS` paints every state as PNGs without a window. On the T480 (2026-12-17, [T480.md](hardware/T480.md#u-06-and-u-09-by-hand-2026-12-17-commit-b50a4a8)): snap, title-bar drag, maximise over the taskbar and DPI changes while running all pass, and the UI costs 1.02 ms of layout a pass. Left: a second monitor and its removal; GNOME Wayland.
- **Work:** test custom title-bar drag, Aero Snap, resize, DPI changes, maximised undecorated window/taskbar interactions, multi-monitor changes, output monitor removal, and GNOME Wayland. Measure UI frame cost and separate Preview GPU cost on T480.
- **Acceptance:** documented results on T480 and TORNADO; no focus theft or lost fullscreen state; output assignment changes do not destroy the active scene; UI work does not cause visible render-time regression.

### U-10 UI accessibility and polish
- **Status:** In progress, everything a test can check built (D715, 2026-12-04). Built:
  - reduced motion: the Settings switch follows the system's setting until the operator flips it (Windows' "Show animations in Windows"; macOS and Linux not read yet), or `STROBE_REDUCED_MOTION`; egui's own animation and scroll times follow it too;
  - density (D220);
  - a keyboard path to every performance command, through keys and the palette;
  - a visible keyboard-focus ring (D243) on every Tab stop: 2 px of the accent on the widgets Strobe paints (`widgets::accessible`), M3's ring on the library's, tested at 3:1 or more against every surface in every theme, for the accent and the lifted accent M3 uses;
  - every Tab stop named in egui's AccessKit tree, no Tab stop where Enter does nothing (drag surfaces, resize corners, the splitter, the preview), and a focused widget scrolled into view;
  - a high-contrast check: every M3 text role on its container, in every theme of both modes, at WCAG AA's 4.5:1 (`every_text_role_reads_on_its_container_in_every_theme`); Graphite's danger lifted to pass;
  - narrow-window behaviour (D260, U-09).

  Tested headless: `tab_walks_every_view_and_each_stop_is_named_and_ringed` walks seven views with Tab, and `focus_moves_in_reading_order_and_shift_tab_retraces_it` pins the order. Left:
  - a keyboard-only pass by a person on Windows, and the ring seen on a real display;
  - the AccessKit platform adapter: egui-winit's `accesskit` feature is off, so the names reach egui's tree but no screen reader; turning it on adds `accesskit_winit` and its platform crates (the owner's call), then a pass with Narrator or NVDA;
  - macOS's and Linux's reduced-motion settings (with R-08 and G-07).

  Selects take their row's title as their name (D861, 2026-12-11), tested in the Tab walk.
- **Work:** finish typography/spacing, reduced-motion support, keyboard-only paths, focus visibility, semantic names, high-contrast checks and narrow-window behaviour; test light and dark themes.
- **Acceptance:** all core performance actions can be used without hover; blackout and active state are unmistakable; keyboard focus remains visible; existing WCAG theme tests remain green.

### U-11 Value bars: the rest of the control rows
- **Status:** Done for the cards (D862, 2026-12-11). Float controls are one-row value bars, every other kind a property row in the same frame, and groups are ruled headers (D510-D512). Built since (D563, 2026-11-07): a dropdown of up to five options shows them side by side at the row's right end, with the combo box past five or when they do not fit; a mapped control's row shows its source (`CC 21`, `Note 36`, an OSC address) in an outlined mark, `+1` for a second mapping, every mapping in full in the tooltip, from the mappings the engine holds (`Engine::sources_by_control`). Captured on LIGHTNING at both densities on the Controls page and in the side panel. The macro cards now draw the same bar with the same gestures (D862); the rail is deleted. Captures of the cards and the rows at both densities: `docs/images/macro-bars/`. Left: a combo box is still the library's, not a bar (a dropdown past five options).
- **Work:** none open for the cards.
- **Acceptance:** captures of a scene with a short dropdown and a mapped control at both densities (D563); the macro cards' gestures match the rows' (D862, tested in `macros`), with the differences (height, no name inside the bar, a bar menu) logged there.

## Epic C — SSF, scripting and shader compatibility

### C-01 Finish meta controls
- **Status:** **Built to Synesthesia's stage (D578, 2026-12-01)**, approved from [research/c01-meta-stage.md](research/c01-meta-stage.md):
  - stored values `0..1` with 0.5 neutral, through provisional curves;
  - R16's order and methods;
  - Synesthesia's names, with the old ones as aliases;
  - old presets converted on load;
  - Transition and Fit or Fill added.

  Tested on Mesa in both dialects and timed on the RX 580: about 0.1 ms at 1080p with every control on. **The ranges are measured and the picture matches** (2026-12-02): Synesthesia's UI on the T480 gave each control's raw range (R20; gamma and hue curves corrected), and `test_card` at the same settings matches its frame within one level (R21). Left:
  - reactivity's and audio speed's ranges, which were on no panel the measuring session could reach;
  - the cost on the T480 and an HD 4000;
  - the media group and Alpha Channel.

  The plan for what is left is [research/c01-media-group.md](research/c01-media-group.md) (a proposal, not yet approved).

  The history below is kept as it was. Reopened (TORNADO T25, 2026-10-26). Built before (D180, D207): the post stage, Limit Colors, meta values carrying across scenes; Alpha Channel deferred to an output that carries alpha (D248, with M-06). Synesthesia 1.25.4's own meta stage has now been read from its engine (R16 in OPEN_QUESTIONS), and Strobe's differs on almost every point:
  - **Order:** Synesthesia samples through the mirrors, then Limit Colors, invert, hue and saturation, contrast, gamma, brightness, clamp, the media overlay, master. Strobe: mirrors, brightness, contrast, gamma, hue/saturation, Limit Colors, invert, master.
  - **Methods:** brightness multiplies (Strobe adds); contrast `k` is squared above 1; gamma above 1 becomes `1 + 2(g - 1)`; hue (turns, added) and saturation (S times `1 + 2.5 s abs(s)`, neutral 0) work in HSV on the clamped colour (Strobe: a grey-axis rotation and a luma mix); Limit Colors runs black, Low, High, white over the square root of luminance (Strobe: Low to High over luma).
  - **Names and mirrors:** Synesthesia's `Vert_Mirror` shows the left half mirrored on the right and `Hor_Mirror` the top half on the bottom; Strobe calls the first horizontal and its vertical reflects bottom onto top. Its colours are `Low_Color` / `High_Color` (Strobe: `limit_low` / `limit_high`), which matters to OSC (`/controls/meta/high_color` is the manual's own example) and to scripts' `meta/` names.
  - **Missing:** Transition (a button that fires the scene's transitions; with D489), Alpha Channel, and the media group (Media Contrast, Gamma, Hue, Saturation, Invert Media, Vert and Hor Flip, Fit or Fill, Media Scale, playback and overlay).
  - **Ranges:** stored normalised with 0.5 neutral; the raw ranges need Synesthesia running (S5).

  Not changed in this pass because it changes the meaning of every saved Strobe preset and cue that holds a meta value (a stored brightness of 0 would turn black under a multiplying brightness), so it needs a migration and a decision.
  That decision is made and the change is built (D578).
- **Work:** follow R16: reorder the post stage and change each method to Synesthesia's; rename the meta controls to Synesthesia's names (`vert_mirror`, `hor_mirror`, `low_color`, `high_color`) keeping Strobe's old names as aliases for scripts, OSC and saved presets; migrate stored values (an additive brightness `b` becomes a multiplier near `1 + b`); add Transition (with D489's transitions) and Fit or Fill (the `_ratioFix` choice, R18); then S5 and S9 in OPEN_QUESTIONS with Synesthesia running.
- **Acceptance:** fixtures test each value and neutral no-op behaviour on GL 3.3 and GLES/ANGLE; neutral settings incur no post pass where technically possible; T480 and TORNADO GPU cost is recorded.

### C-02 GLES/SSF translation gaps
- **Status:** Built (D199, D261); the ANGLE/D3D11 re-run passed (TORNADO T18: 63 of 65 real scenes in both dialects, the two failures the scenes' own bugs). The last two gaps are closed (D261), with original fixtures in `render.rs` that failed on ES before and pass in both dialects on llvmpipe:
  - function-like macros that mix int and float: on ES each call is typed through its expansion, and the conversion goes into the argument, or the one call is inlined on its own line (`function_like_macros_mixing_int_and_float_compile_in_both_dialects`);
  - a sampler in `?:`: `texture(c ? a : b, uv)` becomes `(c ? texture(a, uv) : texture(b, uv))` on every dialect (`a_sampler_chosen_with_a_ternary_compiles_in_both_dialects`). Any other sampler `?:` fails on ES with Strobe's message at the user's line (`a_sampler_choice_that_cannot_be_rewritten_fails_with_strobes_message_on_es`).
  - Run on the T480's ANGLE (2026-10-27, Tasks 47-48): the library 17/17 on ANGLE-D3D11 and ANGLE-Vulkan, and Synesthesia's 88 installed scenes 88/88 in the GLES dialect on ANGLE-D3D11. Not yet run: the owner's corpus on ANGLE since D261.
- **Work:** expand parser-backed rewrites for implicit int-to-float conversions and non-macro conditional compilation; do not add regex-only source rewriting that can change comments or identifiers.
- **Acceptance:** each discovered real-world failure has a minimized fixture, a stable diagnostic and native/GLES outcome; unsupported cases fail visibly rather than generating corrupt shader text.

### C-03 Synesthesia corpus compatibility
- **Status:** Done (TORNADO T22, T24): COMPATIBILITY.md section 3 lists all 65 owner scenes with their native and ANGLE status, failure category and the constructs each uses.
  - 63 of 65 in both dialects.
  - The two failures are source bugs in the scenes themselves.
  - Of the rest, 3 are driver differences from undefined behaviour, 1 needs a user image, 1 names a picture that is missing locally, and none is a Strobe gap.
  - Int-to-float (23 scenes) and non-macro `#if` (2) pass on ANGLE since D199.
- **Work:** rerun the 65 owner-supplied scenes after D193/D194; resolve or document remaining failures for user-media scenes, implicit int-to-float, and non-macro #if on ANGLE; distinguish source incompatibility from unavailable local assets.
- **Acceptance:** publish a matrix with native/ANGLE status and failure category for every scene; no compatibility claim based only on a small synthetic corpus.

### C-04 textureFinalPass validation
- **Status:** Done. `strobe-bench --readback` (D245) runs the latency, cost, busy-GPU, resize and lost-context checks on any context, the window one included. It passes on llvmpipe in both dialects and on the T480's window context on both backends (Task 33):
  - native and ANGLE both have exactly 2 frames of latency, and cost +0.24 and +0.23 ms a frame;
  - with the GPU busy, ANGLE's data averages 2.3 frames old and `render()` takes 8.4 ms, which is queueing, still with no stall.
- **Work:** run latency, resize, context-loss and busy-GPU tests using window-owned contexts on T480 native and ANGLE; compare GPU cost and freshness.
- **Acceptance:** latency remains bounded and asynchronous; no synchronous GPU stall; documented behaviour across context loss and resize.

### C-05 Benchmark scripting limitation
- **Status:** Decided (D239): the bench stays script-free, and `results.md` now says so above the table and marks each scene with a `script.js` (`*`), so its numbers cannot be read as script-complete. Script cost is measured by the corpus harness, which runs scripts with a fixed `dt` and synthetic audio and reports `frame_ms`.
- **Work:** keep benchmark reports explicit that scripts are not executed; decide whether script-aware benchmarking is needed and, if so, define deterministic script time/audio inputs before implementation.
- **Acceptance:** output cannot be mistaken for script-complete performance results; any future script mode has reproducibility tests.

### C-06 Meta/control/preset compatibility matrix
- **Status:** Done (D247): COMPATIBILITY.md's "Synesthesia's preset, meta and control behaviours" classifies 16 documented behaviours with a test each. Built for it: default and random on a control, a group or a bank, over OSC and as a mapping target. Left as Unsupported, with reasons: lock, bank undo, the `/preset` suffix, `/presets/new`, and recalling one part of a preset.
- **Work:** verify presets and meta controls across scene changes, reset, script writes, audio gains, fav slots and playlist cue changes; clarify whether scene/meta/media channels are independently recallable and persistent.
- **Acceptance:** each documented Synesthesia behaviour is classified supported, intentionally degraded or unsupported with a fixture.

### C-07 Synesthesia behaviour Strobe still assumes
- **Status:** In progress. **2026-12-02:** the probe kit's first run (`tools/syn-probes`, Synesthesia 1.25.4 on the T480, signed in) settled Q4 (D702) and Q32 (D704), and narrowed Q25 (D705), Q33 (D703) and Q6 (R30-R35). New: Q34 (a `FIXED_SIZE` pass under Multipass Scaling). TORNADO T25 (D492) read Synesthesia 1.25.4's install without running it and settled what its files can: the SSF library's real behaviour, the meta controls (Q21, now R16), `_hueSaturationContrastLEGACY` (Q26) and more (OPEN_QUESTIONS "Resolved"). Left are the questions only Synesthesia running can answer, side by side with Strobe: the audio texture layout (Q10), `textureFinalPass`'s size and staleness (Q14), what the two undocumented audio names follow (Q25), whether a family's fade scales with `DURATION` (Q33), and the rest of OPEN_QUESTIONS' "What Synesthesia itself can settle".
- **Work:** answer each from Synesthesia's own files where they can, and from Synesthesia running, side by side with Strobe, where they cannot; change Strobe where it differs, with a decision each.
- **Acceptance:** every question moved to Resolved with its evidence, or left open with the exact reason it cannot be answered; COMPATIBILITY.md's Unverified rows follow.

### C-08 The tilt-shift blur as Synesthesia's engine draws it
- **Status:** Done (D494). `_hBlurTiltShift` / `_vBlurTiltShift` follow the engine: `1 + 20 * blurAmt` taps each side, two output pixels apart (the vertical form's step measured in `RENDERSIZE.x`, as the engine does), coordinates mirrored, weights `exp(-d^2 / e)` with `e = 40 * taps * (0.01 + |uv.y - blurLoc|)^2.3`. The taps stop at 101 each side for GLSL ES's constant loop bounds, the engine's count at the default `blurAmt` 5. `render.rs` `the_tilt_shift_blur_is_the_engines` checks the engine's formula at a pixel in both dialects (Mesa, WSL2 on TORNADO).
- **Acceptance:** met: a fixture's pixel equals the engine's formula in both dialects; the cap is documented in `ssf.glsl` and the crate README.

## Epic I — Import and auto-controls

### I-01 Live Shadertoy browser import
- **Status:** Blocked on external-site/browser validation.
- **Work:** test the Send to Strobe userscript against the live site in a real browser; test route changes, JSON extraction, asset URLs, missing channels and attribution; test REST-by-ID separately where the API permits it.
- **Acceptance:** record one successful import through the browser userscript and one API-by-ID attempt on Windows; if the external API is blocked, record the exact response and preserve the browser route as supported.

### I-02 File drop and import UX
- **Status:** Partly done (D218; the watched drop folder is checked off the UI thread and a watched `.json` is imported only if it looks like a Shadertoy export, D857). Built: a drop on either window goes where it belongs (scene folder to the library and played, `.toml` to the playlist loader, a picture or folder of pictures to `syn_Media`, `.json` to the Shadertoy import), and a banner says what the hovering file would do. Batch import (D235): a dropped folder of scene folders adds them all to the library, one a frame, none played, with a summary banner and each refusal in the log and DIAG. The Needs-work bin exists as the LIB "Needs work" filter and DIAG's list of this run's failures with reasons. Imports already record author, source and licence in the scene. A watched drop folder (D240, D265) was built and then removed (D538): Settings now lists other scene folders in place, `user-scenes` by default, with Add and Remove. The rest is built (D712): several Shadertoy exports dropped together, or a folder of them, import as one batch with nothing played and one summary naming each refusal and its reason; a watched drop folder, off by default and set in Settings > Library, read every 2 s on a thread of its own (D781), imports each new export and lists each new scene folder where it is, once; the Import pane's Results list each shader with its rendered thumbnail and the converter's diagnostics (kind, pass, channel, sentence and advice). Left: a real OS drag on Windows and X11 by a person.
- **Work:** test actual OS drag/drop on Windows and X11; add thumbnails, a Needs-work bin, richer conversion diagnostics, batch import and an optional watched drop folder.
- **Acceptance:** file-drop and typed-path paths share the same import pipeline; broken imports remain visible with actionable reasons; original source, attribution and license metadata survive.

### I-03 Auto-control engine integration and heuristic tuning
- **Status:** In progress; connected to the app (D202). The `st_speed` check is done (D246): a generated speed control used to ignore `st_speed`, and now ticks at the import clock's rate, so it follows it as `iTime` does. Heuristic tuning on real community scenes: TORNADO T26 ran the engine over the owner's 65 scenes (266 controls kept in 49). It found six problems, all now addressed with original fixtures (D259):
  - scripted scenes refused for undeclared `setUniform` uniforms, now declared from a static scan of `script.js`; a scene whose own GLSL is broken is now an error, not "0 candidates";
  - fade-polynomial and hash constants offered as knobs, now traps;
  - 116 of 266 names were a stem and a number; names now come from the assigned variable or field, the function, the helper or the loop's body, with roles (`low`/`high`, `x`/`y`) before numbers, and `p_oNNNN_` prefixes are dropped;
  - position and direction `vec3`s taken for colours, now left alone;
  - 28 loop bounds and 6 `FAR`s kept, now one Quality control a scene, and tiny controls next to a strong one are cut; two scenes' rewrites changed the default picture (0.020, 0.0076), now a fidelity gate drops the offending controls;
  - misses: speeds in `#define` bodies, `TIME / k`, and colours in `#define`s and `const vec3`s, now found.

  A run on a real GPU (Radeon RX 580, native) over 90 private community scenes refused 8 as "the original scene does not compile" (script uniforms typed `float` that the GLSL reads as vectors, run-time bracket names, helpers that forward the name, and consts in a dropped `#ifdef`); now 0 of 90 (D872).

  Left: a re-run of T26 on TORNADO to confirm on the real scenes and a real GPU.
- **Work:** connect the engine to Import/Inspector; confirm the speed control does not incorrectly follow st_speed; tune candidate naming/grouping/ranges on real community scenes; preserve deterministic output; allow user review before audio bindings are enabled.
- **Acceptance:** all library scenes with controls stripped and every tunable fixture produce reviewable controls; structural fixtures can legitimately report no useful controls; accepted defaults preserve the original render; no generated loop control can hang the GPU.

### I-04 Import pipeline reliability
- **Status:** Audited (D242). Already covered, with tests:
  - imports run one at a time on a bounded queue, and a full queue refuses;
  - a re-import asks Replace or Cancel, and the listener answers 409;
  - a failed import loads nothing;
  - the listener token and the REST key print as `***`, and the key is redacted from every URL and error;
  - downloads land under a temporary name and are renamed into place, and HTML, empty and oversized bodies are refused;
  - one failed texture reads black without failing the import, and an unreachable host stops the rest.

  Decided not to build: cache eviction, since the cache only ever holds Shadertoy's finite texture set, and cancelling a running job, since each one is bounded by its timeouts.
- **Work:** verify texture cache eviction and corrupt downloads, duplicate imports, missing assets, cancellation, concurrent import attempts, listener token handling, and import destination collisions.
- **Acceptance:** import errors do not replace the currently playing scene unless explicitly confirmed; credentials are not logged; repeated imports have deterministic replace/cancel behaviour.

### I-05 Synesthesia's installed scenes in the library
- **Status:** In progress; built (D271). **TORNADO T25 (2026-10-26):** the real 1.25.4 install holds 87 scenes in `release\` and the welcome scene in `default\`, 88 in all, as expected; `cargo xtask corpus` read all 88 in place and every one loads, compiles and renders in both dialects (native NVIDIA and ANGLE/D3D11), so the engine side of "one plays" holds. **The T480 (Intel UHD 620, Task 48, 2026-10-27) agrees: 88/88 in both dialects**, the same seven black (media or input scenes), nothing written into the install. The app side (the 88 marked Synesthesia in the library, playing one from the browser, the read-only refusal, Copy to my library, Settings hiding them, nothing under `Program Files` changing) still needs a person at the keyboard (S13 in OPEN_QUESTIONS). Earlier on TORNADO the library listed 150 scenes from the installed Synesthesia beside its own (the shipped scenes and the scene folders in its settings). Where Synesthesia is installed (`Program Files (x86)` or `Program Files`, or `STROBE_SYNESTHESIA_DIR`), the library lists, after the library folder's own, the scenes it ships (`release`, `default`; read-only) and the scene folders in its own settings (`vs.json` `sceneFolders` and `primarySceneFolder`, `preferences.json` `PRIMARY_SCENE_FOLDER`, searched recursively as its preferences say; writable). One detection (`strobe_scene::synesthesia`) serves the library and `#include`. On by default; Settings > "Show Synesthesia's scenes" (ui.toml) and `--no-synesthesia` turn it off. Writes into the install (tags, a picture, Editor saves, presets) are refused with a notice offering "Copy to my library", which copies the scene in under a free name and moves a playing scene or an open Editor onto the copy. Search, the palette, playlists, presets, fav slots and `--scene` find these scenes, the library folder's own first on a name clash.
- **Work:** run it on a real install: the 88 scenes appear (87 `release` + the welcome scene), one plays, a tag on one is refused and Copy to my library works, and a Custom Scene Folder from Synesthesia's settings is listed and taggable. Decide with Q7 whether the default stays on.
- **Acceptance:** on a Windows machine with Synesthesia 1.25.4 installed, the library shows 88 scenes marked Synesthesia beside the library's, Settings hides them, and nothing under `Program Files` changes after tagging, saving and copying.

### I-06 Shadertoy inputs, passes and the Needs-work bin
- **Status:** Built (D553), on llvmpipe in both dialects, and on the T480's Intel GPU, native and ANGLE-D3D11 (2026-12-18, hardware/T480.md). There the six labelled faces read upright and unmirrored with +Y overhead, the walls in GL's cube order, nothing black, and the keyboard fixture warned and drew all keys up. Left: the same on TORNADO. A `cubemap` input is a scene `CUBEMAPS` entry behind `iChannelN`: its six faces are named as Shadertoy names them (the input's picture, then `_1` to `_5` before the extension), fetched, cached and pending like textures, uploaded +X, -X, +Y, -Y, +Z, -Z as decoded, and a sampler's `vflip` turns each face over and swaps +Y and -Y as Shadertoy's renderer does (the new `CUBEMAPS` `VFLIP`, done on the CPU); a cube with a face missing reads a black cube. Orientation was read from Shadertoy's own `effect.js` and `piLibs.js` (vendored copies on GitHub; the site itself answers 403) and checked by a render test against GL's cube-face rule. A `keyboard` input reads Shadertoy's 256x3 layout with every key up, and warns: Strobe gives a scene no key feed, by decision (the control window's keys are the operator's commands; interaction is controls, mapped over OSC and MIDI). Still refused, with reasons in D553: `cubemap` passes (and an input reading Cube A), `volume` inputs, `sound` passes (by design). `video` and `webcam` read black with a warning; `srgb` textures are not decoded (Q16). Since D495 `iTime` runs on through a resize at any Speed (`st_clock` is `KEEP_ON_RESIZE`; a new `st_frame` pass restarts `iFrame` with the wiped buffers). **The Needs-work bin is closed** (D553): a shader that cannot convert is refused before anything is written and says why (I-04), and one that converts but does not compile is already in the library's Needs work filter and the Diagnostics pane's Needs work card (D136, D483).
- **Work:** cube map inputs (the renderer has cube maps, D185); a keyboard texture; decide whether a Needs-work bin earns its place next to the Diagnostics pane's Needs work card (D483), or close it.
- **Acceptance:** each supported input has an original fixture rendering in both dialects (met: `cube_map.json` and `keyboard.json` beside the nine, D553); each refused one fails with Strobe's message naming it (met: `unsupported_things_are_errors_that_name_the_pass_and_channel`); a resize at Speed 2 shows no jump (met, D495).

### I-07 Scene forge: real model runs and more providers
- **Status:** Built (D562): `strobe-forge check` renders a scene at set times, writes a sheet beside the reference photo, times it at 1080p, runs the website's gates (black, flat, blown, frozen, flash) and moves every control to its extremes; `strobe-forge make` runs the scene-from-image skill as a loop against the Anthropic Messages API with repair and critique rounds. Unit tests drive the loop with a fake author and a fake checker; no test uses the network. All three providers stream their answers (D864, 2026-12-11): server-sent events assembled into the reply, an idle deadline plus an overall cap, refusals and mid-stream errors named, a truncated stream refused, progress on stderr; tested with canned streams and a loopback server only. The GLSL ES dialect on ANGLE was checked on the T480 (2026-12-17, `hardware/T480.md`): `check` on five library scenes (01, 11, 12, 14, 19) with `--gl angle` and with `--gl native` reported both dialects compiled every time, on ANGLE-D3D11 and native GL on the UHD 620, with the same gates and warnings on both. Left: the real-key runs, the same `check` on LIGHTNING, and the gates' thresholds.
- **Work:** run `make` with a real key on the reference photos and fix what differs from the fakes (answer format, image size, timeouts, refusals), for each of the three providers (OpenAI and Google were added behind the same `Author` trait in D600, tested with canned bodies only), including whether the streaming shapes (D864) and their five-minute idle limit hold against each real API; check the GLSL ES dialect on a machine with ANGLE beside the binary and record it; decide whether the gates' thresholds need tuning for hand-drawn scenes.
- **Acceptance:** `make` completes a passing scene from a photo with a real key on each provider; `check` reports both dialects compiled on LIGHTNING; a second run from the same photo reaches a comparable scene.

### I-09 The analyser's real rate as Shadertoy's `iSampleRate`
- **Status:** Built (2026-12-04). `AudioFrame::sample_rate` carries the analyser's rate, 0 on the synthetic track. The player uploads it as the built-in `strobe_SampleRate` (`ScenePlayer::set_sample_rate`). The converter's `iSampleRate` reads that uniform, or 44100 when it is 0, as Shadertoy's player gives without an AudioContext. A pass that reads `iSampleRate` in a `const` declaration, directly or through its own `#define`s, keeps the 44100 literal, because a uniform is not a constant expression there (macro following added 2026-12-10).
- **Work:** none left. Imports converted before this keep their literal until re-imported.
- **Acceptance:** met. `render.rs` `i_sample_rate_is_the_analysers_rate_and_44100_without_one` reads 48000 from the host and 44100 without one, in both dialects. `convert.rs` `i_sample_rate_reads_the_hosts_rate_except_in_a_const` checks the const case. The converter goldens are unchanged, since no fixture reads it.

## Epic P — Playlist, audio timing and show control

### I-08 A host-summed `iTime` for Shadertoy imports
- **Status:** Built (2026-12-02), decided by the owner (D701, R28). The app sums an import's clock in f64 (`strobe_shadertoy::convert::ImportClock`, with `clock_rate`) and passes it as `strobe_ImportClock`; an import converted since reads it for `iTime`, and falls back to its clock pass where no host sets it (the bench, the browser). `the_host_import_clock_keeps_a_slow_speed_hours_in` checks four hours then st_speed 0.02, 0.05, 0.5 and 0.1. Existing imports keep their baked clock until re-imported.
- **Work:** sum the import clock (`TIME`, `st_speed`, `st_audio_time`) in `f64` on the host and pass it as a uniform the converter's `iTime` reads, in place of the `f32` clock pass (D393); new imports use it, existing ones keep their baked clock until re-imported.
- **Acceptance:** a test reads `iTime` four hours in at `st_speed` 0.02, 0.05 and 0.5, and after 4 h at `st_speed` 3 then 0.1, and finds each advancing at its set rate within a frame's step; a default import's frames are unchanged.

### P-01 Audio-event advance
- **Status:** Built (D226), pending real music: `strobe_audio::events` hears breakdowns and drops in the analyser's raw energies and the show hands them to the clock; a cue that can end only on audio says so when the audio is synthetic. Left: tuning the thresholds on real sets (a person, or recorded tracks we may use).
- **Work:** connect Phase 7 audio hit/event detection to playlist clock advancement with hysteresis and minimum intervals; allow per-show selection of event types and safe fallback when audio is absent.
- **Acceptance:** synthetic fixtures deterministically exercise events; no double advance on one transient; no accidental advance during device reconnect; show continues with a clear status when audio is unavailable.

### P-02 Downbeat and bar detector
- **Status:** Built (D233), pending real music: `strobe_audio::downbeat` scores each beat by its bass energy and band-profile rise, folds the scores into four slots, and reports the leading slot with a confidence (its lead past a noise allowance), after eight beats of warm-up and four bars of evidence, with two bars of hysteresis; it resets when the grid loses its lock. The app moves the clock's bar lines to it at confidence 0.5 or more and counts from the grid's origin otherwise, so a low-confidence estimate falls back to the old behaviour. Synthetic fixtures: an accented "one" found at all four phases with confidence 1; even kicks at 97-174 BPM give 0; a one-bar fill does not move the bar; a new track's bars are followed. Left: recorded music we may use, and measuring the error there.
- **Work:** research and implement a confidence-aware downbeat/bar estimate; define behaviour when BPM confidence is low, tempo changes, or beat phase drifts. Do not pretend raw tap tempo is a downbeat detector.
- **Acceptance:** recorded/synthetic fixtures with known tempo and phase quantify error; bar-locked transitions remain bounded and fall back to time-based transitions when confidence is insufficient.

### P-03 Four-hour real show and HD 4000 constraints
- **Status:** Blocked on suitable hardware/time.
- **Work:** measure 80-scene precompile time, parked-scene VRAM/RAM, transition cost with two live scenes, long image sequences, and a four-hour show on the T480; use an HD 4000 system if available.
- **Acceptance:** no runtime shader compiles after preparation; bounded memory; frame-time and transition data published; skips and failed precompiles remain visible.

### P-04 MIDI hardware validation
- **Status:** Blocked on a physical controller.
- **Work:** test device enumeration/port naming, hot-plug timing, a device held open by another Windows application, message rate/flood handling, Learn, soft takeover and conflict resolution on T480.
- **Acceptance:** record exact controller, connection method, OS and results; unplug/replug does not require restart; UI reports unavailable devices without losing saved mappings.

### P-05 MIDI/OSC feedback outputs
- **Status:** OSC built (D209): changes only, 30 Hz cap, a sender thread with a bounded queue, off by default, the loop into the listener refused; tested over loopback and in the app. MIDI built (D257):
  - each MIDI mapping's control goes back to its named device as a CC, a 14-bit pitch bend or a pad light;
  - the mapping's range, curve and invert are undone, so the fader shows where moving it would put the control;
  - changes only, 30 Hz, a sender thread with a bounded queue;
  - off by default, with "Send feedback" in MAP's MIDI block.

  Left: a real controller (P-04) and a real TouchOSC layout.
- **Work:** add optional MIDI output and OSC output for state feedback to motorised faders/TouchOSC; define subscription and rate limiting; avoid echo loops when output returns to input.
- **Acceptance:** loopback and virtual-device tests verify values, rate limits and no feedback loops; outputs disabled by default and have explicit target/interface settings.

### P-06 Explicit blackout commands
- **Status:** Built (D201): `blackout_on` and `blackout_off` beside the toggle, in the command table, the palette, OSC, MIDI mappings and the remote protocol. The remote server (L-02) and its controller page send them too: the page's Blackout button sends `blackout_on` or `blackout_off` by the host's state (`controller.html`). Left: a real phone (L-06, L-08).
- **Work:** add set-blackout-on and set-blackout-off command targets alongside toggle, expose them to OSC/MIDI mappings and the command table, and preserve safe semantics for remote clients.
- **Acceptance:** repeated on is idempotent; repeated off is idempotent; mappings do not accidentally unblack an already blacked output; UI/remote state converges after reconnect.

### P-07 Macro and preset completion
- **Status:** In progress. Built: range and colour editing and pinning (D210), preset rename and confirmation before replace or delete (D214), the preset media channel (D223), a glide per macro (D227) and a key per macro (D228). A macro's missing-control resolution is shown and kept across launches, and an unreadable macro is never lost (D713). Left: a person using them with a real controller.
- **Work:** complete range/colour editing, macro shortcut/smoothing/pinning; add preset rename; add media preset channel after media-per-cue exists; validate save/recall/delete and missing-control resolution.
- **Acceptance:** no data loss on unresolved targets; presets remain backwards-compatible; user sees what will be changed before destructive replacement.

### P-08 Synesthesia OSC compatibility decision
- **Status:** `/presets <name>` is an alias too since 2026-12-02 (R23), rewritten to `/strobe/preset/<name>` as it is decoded; loading a scene by name (`/scenes`), `/presets/new`, `/playlist/select` and `/media/name` still have no Strobe target. Decided and built (D234), from Synesthesia's OSC manual as read on TORNADO (T20): its input addresses that mean the same in Strobe are aliases of the built-in space (`/controls/scene|meta/<name>[/x|y|r|g|b]`, `/controls/global/<type>/<n>`, `/favslots/<n>`, `/playlist/next|previous|toggleplay`), and two or three numbers to a whole pad or colour set its components. Ignored, with tests: the `/raw` `/default` `/random` `/preset` `/lock` suffixes, scene-specific addresses, string-argument messages. Feedback stays on `/strobe/...`. Left: a real TouchOSC or Synesthesia layout against Strobe, and whether control names keep underscores in Synesthesia's addresses (the manual contradicts itself; Strobe ignores them either way).
- **Work:** compare the built-in /strobe namespace to Synesthesia's documented OSC address layout and decide whether compatibility is a requirement; if not, document the intentional divergence.
- **Acceptance:** decision recorded before adding aliases; tests cover every supported address and invalid payloads.

### P-09 Audio clocks that carry on across a microphone drop
- **Status:** Built (2026-12-02), decided by the owner (D701, R29). `AudioInput` reads the synthetic track at its own run clock, advanced once a frame by the app's heard time, and `carry_clocks` keeps the six band clocks and the two beat clocks continuous across every switch of source, beat clocks by whole beats. `every_clock_carries_on_across_live_to_synthetic_to_live_an_hour_in` checks it. Not covered: the `syn_BPMSin`/`Tri` family follows the new source's beat phase, and the downbeat is the analyser's; a real device unplugged mid-show (R-01) is still to be seen.
- **Work:** move the synthetic track onto one run-wide clock instead of each scene's, then build D393's offsets in `AudioInput`: each clock continues from the value last shown, the beat clocks move by a whole number of beats (rounded up), and the downbeat offset by that number mod 4.
- **Acceptance:** a test switches live to synthetic to live an hour in and checks every clock moves less than a frame's step across each switch, the beat offset is whole, and the bars do not move.

## Epic M — Media and transitions

### M-01 SSF media/cubemap specification audit
- **Status:** Audited against SSF's documentation (TORNADO T21, Q22; D238). Matches: `IMAGES {NAME, PATH}`, `CUBEMAPS {NAME, PATHS}` in GL face order, `syn_MediaType` 0 none / 1 image, `MEDIA` as a slot with `WRAP`/`FILTER`. Fixed: media the operator chooses is now sampled with the slot's `WRAP`/`FILTER`, defaulting to repeat/linear as SSF documents (it was always clamp). Divergences kept: Strobe's own `MEDIA` path form (a scene's own picture or sequence); video (2) is not an input (M-04); a Spout sender or NDI source reads 3, as SSF gives a shared texture no value of its own (M-07, D575); a webcam (3) is, on Windows, chosen by the operator, a cue or a preset (D528). Left: cube-face orientation against a real Synesthesia render (undocumented); the undocumented user-media helpers (`_loadUserImage` and family) that eight real scenes use.
- **Work:** compare MEDIA, CUBEMAPS and syn_MediaType handling against authoritative SSF docs and representative scenes; verify cubemap orientation and image slot semantics.
- **Acceptance:** fixtures cover each documented shape; supported, degraded and unsupported forms are written down; malformed assets fail visibly without crashing the show.

### M-02 Media picker and playlist media
- **Status:** Done (D217, D223): the Inspector's Media row (what shows, where it comes from, Choose / Scene's own), a cue's `media` key edited from the LIST cue card, a preset's media channel, the precedence cue > operator > preset > scene, and choosing again for what already shows starts nothing. Verified on the T480 (Task 26).
- **Work:** add media selection to the UI; support scene media and cue overrides; include media in preset channel semantics; handle missing paths and replacement safely.
- **Acceptance:** media selection is asynchronous; the active scene remains live during decode; cue changes load the expected media without unbounded GPU memory; preset scene/meta/media channels behave independently.

### M-03 Image-sequence resource management
- **Status:** Done (D225, T480 Task 28): a sequence is bounded at 192 MiB of decoded frames and a long one is shrunk as a whole to fit (down to 256 px on its long side) instead of being cut; decoding stays off the frame thread with at most one upload a frame (D186). On the T480 a 475 MiB loop loads in about 4 s, costs about 280 MB, stays flat and plays at 60 fps.
- **Work:** measure sequence upload and resident memory on T480/shared memory; implement bounded frame cache or streaming if full sequence residency is unsafe; test resize, loop and decode errors.
- **Acceptance:** long sequence memory is bounded/documented; decoding stays off the frame thread; missed frames degrade gracefully.

### M-04 Video and webcam input
- **Status:** **Webcam built on Windows (D528, D529, D530), 2026-11-03; waiting on a camera.** The proposal ([research/m04-webcam.md](research/m04-webcam.md)) was approved on 2026-11-03 and its steps 1-5 and 7 are built: `strobe-capture` (listing, a capture thread per camera with a 5 s watchdog and reconnect by name, YUY2/NV12/MJPEG to RGBA, nokhwa on Media Foundation with default features off; no backend on Linux and macOS yet); a camera is the media choice `camera:<name>` in the Inspector's Media row (Camera), `--media`, a cue or a preset, with D217's precedence; one upload a frame into one reused texture with the slot's `WRAP`/`FILTER` and `syn_MediaType` 3; a failure reads black, is said once with an action naming the likely cause, and the camera comes back by itself; `strobe --list-cameras`. nokhwa's per-frame `IMFSample` leak (upstream #251) is patched in `vendor/` (D529) and cargo-deny's `paste` advisory is ignored with its reason (D530). Tested against a fake camera on every OS and on headless GL in both dialects; the AMD desktop it was built on has no camera. **Left:** the proposal's camera checklist (real latency, the formats real cameras offer, unplug and replug, in use and blocked error texts, sleep and resume, a 4-hour soak for the leak, OBS's virtual camera, the T480's cost); step 6, the Media Overlay, which makes a camera show in scenes that don't read `syn_Media` and waits on C-01's media group; Linux (V4L2) and macOS (AVFoundation) capture; video files (a decoder decision of their own). Spout and NDI input are their own item, M-07 (D575).
- **Work:** run the checklist on a machine with a camera (the T480's built-in one, and a USB camera on the AMD desktop for unplugging) and tick what it shows; then the overlay with C-01.
- **Acceptance:** each checklist item recorded with its machine and result; the 4-hour soak flat in private memory; unplug, replug, in use and blocked each said once with the right advice and recovered without a restart.
### M-05 Song-change transitions
- **Status:** Built (D237), pending real music: `strobe_audio::song` hears a new track as a gap (0.8-10 s of silence after 30 s of music, then 1.5 s of sound) or a new tempo held 8 s at confidence 0.6 (double and half time are the same tempo), at most one per 30 s. A cue ends on it with `advance = "audio-song"` (alone or in a list with the timer). Only live audio counts, and any change of audio source resets the detector, so a reconnect is never a song. Any audio event during a transition is ignored, so a crossfade is never cut short by a second. Manual next works as always. Tests: gap, breath, stop, octave flip, unsure tempo, too-short tempo, spacing, reset, nonsense input, the mid-transition guard and the file round trip. Since D489 the same song change drives the playing scene's `HARD_TRANSITIONS` and `SMOOTH_TRANSITIONS`, with or without a playlist, heard once a frame by the app's `song` module, and the `new_song` command (palette, MIDI, OSC) says a new song started when the detector cannot hear it. Left: real sets; a tempo-matched DJ mix with no gap is not heard (a cue's timer, `new_song` or a person covers it).
- **Work:** define song-change detection source and confidence, transition interaction with playlist anchors and audio-event advance, and manual override behaviour.
- **Acceptance:** deterministic tests for no audio, low confidence, track boundary and manual override; no double transition with a cue transition already in progress.

### M-06 NDI and Spout output
- **Status:** **Built to the surveyed tools' feature set, with a clean Spout feed, and verified publishing through Spout (D570 to D574), 2026-11-26. NDI and Spout verified end to end on LIGHTNING, in OBS Studio as well as by independent receivers.**
  - [research/m06-ndi-spout.md](research/m06-ndi-spout.md) covers the SDK and runtime story, licensing, pixel formats and costs. It also holds a survey of how Synesthesia, Resolume, TouchDesigner, MadMapper, OBS, vMix and Millumin expose sharing.
  - **Built:**
    - Settings > Output > Sharing, saved: Spout and NDI on or off, editable names, NDI groups and a frame-rate cap, and a shared size (the picture's own, or 720p to 4K). The same options exist as one-run flags: `--spout`, `--ndi`, `--ndi-groups`, `--ndi-fps` and `--share-size`.
    - The final picture is shared, and blackout blackens it. While no scene plays, black goes out on both senders, so a receiver that connects first shows black.
    - `strobe_gfx::share::ShareStage` scales the picture or blacks it out. For NDI it packs UYVY on the GPU and reads it back through a fenced ring. NDI sends asynchronously, and does nothing while it has no receiver.
    - Spout shares the picture's own texture when it can. It creates the sender on the first frame, uses `UpdateSender` on a resize, and calls `Release` on drop.
    - A status line shows names, size, NDI receivers and rate. Each sender's failure is said once on its own row.
    - NDI's licence lines and links are beside the choice and in About.
    - A clean feed: a second Spout sender with the picture before the post stage, never blacked out, under its own name (D574, `--spout-clean`).
    - Spout's library ships in the release zip (D576, v0.5.1): `SpoutLibrary.dll` 2.007.018 pinned in `scripts/native-deps.json` like ANGLE, packaged with its licence, and checked by the package lane through `--diagnose`, so Spout needs nothing installed.
    - `strobe-bench --share` times every path. On the RX 580 at 1080p the NDI path costs the frame 0.54 ms of CPU, against the first cut's 5.8 ms (45 ms worst), and is paced without a drop.
  - **Verified:**
    - The GPU packing matches the BT.709 reference byte for byte in both dialects on Mesa (`render.rs`).
    - `--spout StrobeCheck --share-size 1280x720` is listed at 1280x720 by an independent receiver-side probe on LIGHTNING, and is gone from the list after a clean exit. So are the main sender and the clean feed side by side.
    - `--ndi` without a runtime gives one line with the NDI Tools link, and the show runs on.
    - NDI end to end on LIGHTNING with NDI 6 Tools 6.4 installed: an independent receiver (grafton-ndi, `RgbxRgba`) found `LIGHTNING (Strobe NDI Test)`, took its first 1280x720 frame 0.43 s after connecting, and received 448 frames in 8 s (56 fps, the show's own rate). The frame it saved is the playing scene with the right colours, so the UYVY pack, the ring and the asynchronous send hold together on a real driver and runtime.
    - Spout end to end on LIGHTNING: a receiver built on the Spout 2.007 SDK's own `ReceiveImage` read 1280x720 pixels from `--spout StrobeMain --spout-clean StrobeRaw`, both feeds. `/strobe/cmd/blackout_on` over OSC turned the main feed black (mean RGB 0 0 0) while the clean feed kept the scene, and `blackout_off` brought it back.
    - Spout and NDI side by side carry the same upright picture (scene 09, floor at the bottom in both).
    - An NDI stream in the group `stage` is hidden from a receiver in the default group.
    - With no scene playing (an empty library), an NDI receiver gets black frames; before this it got none.
    - After a clean exit, neither the Spout senders nor the NDI source is listed.
    - OBS Studio 33.0.1 with the Spout plugin (win-spout 1.15.0) and DistroAV 6.2.2 shows all three feeds at once: Spout main, Spout clean and NDI, upright. On a still test card (75% colour bars over an eight-step grey ramp), OBS's NDI picture matches its Spout picture within one level on every patch, with exact values (191, 0 and 255), so the UYVY pack's BT.709 limited range decodes correctly in a third-party receiver. Blackout over OSC turns the main Spout and NDI feeds black in OBS and leaves the clean feed; `/strobe/meta/invert` inverts the main and NDI feeds and not the clean one.
    - The NDI frame-rate cap is tested on a synthetic clock (`output::tests`): 30 fps on 60 Hz takes 30, on 75 Hz 38, on 144 Hz 36.
  - **Still not verified:**
    - Resolume, TouchDesigner or MadMapper as receivers (OBS is checked).
    - NDI to a second machine over the network, and for 30 minutes.
    - The NDI frame-rate cap's delivered rate on a quiet machine. LIGHTNING was compiling other projects at 100% CPU during the checks, so the rates measured then (5 to 17 fps) say nothing about the cap.
    - The frame cost on the T480 (`strobe-bench --share` there).
  - **Left, in demand order:**
    - More than two senders, or a clean NDI stream: a list of senders, each with a source, a protocol and a name (D574).
    - Spout and NDI input as a media source: its own item, M-07 (D575).
    - NDI audio.
    - Alpha (D248).
    - 16-bit output.
    - NDI delay, failover and tally.
    - OSC control of sharing.
- **Work:** measure, then attach receivers. NDI Tools is now installed on LIGHTNING (2026-11-26), so NDI is checked there, and a Spout SDK receiver checks Spout; OBS (with win-spout and DistroAV) shows both on screen.
- **Acceptance:**
  - `strobe-bench` with the output off and on, at 1280x720 and 1920x1080, on the T480.
  - A 30-minute NDI stream to a second machine, and a Spout receiver on the same machine.
  - Each outage said once.
  - A flat-memory soak.

### M-07 Spout and NDI input
- **Status:** **Built (D575), 2026-11-26; Spout and NDI verified on LIGHTNING, Strobe to Strobe, and NDI from OBS.** The input half of [lnorton89/strobe#116](https://github.com/lnorton89/strobe/issues/116), placed in M-04's family by the M-06 research page.
  - **Built:**
    - A Spout sender is the media choice `spout:<name>`, an NDI source `ndi:<name>` (`strobe_scene::live`), everywhere a media choice is a path: the Inspector's Media row (Spout, NDI, beside Camera, each listing on its own thread), `--media`, a cue, a preset. `--list-spout` and `--list-ndi` print the names.
    - Both run on `strobe-capture`'s supervisor as two more backends (`strobe_app::share_input`, over `strobe-output`'s `SpoutReceiver` and `NdiReceiver`): watchdog, reconnect by name, a failure said once and black with type 0, retirement when unshown, one capture shared by every player.
    - One upload a frame into one reused texture, `syn_MediaType` 3 (Q22), no allocation or driver query unless the size changes.
    - Spout reads on the capture thread with Spout's own hidden GL context; NDI asks for RGBX/RGBA. An idle sender keeps its last picture; no first picture in 3 s, a closed sender or a disconnected source fails at once. Failure actions are worded for each kind.
  - **Verified (LIGHTNING, Windows 10, RX 580):** Strobe sending a known gradient through `--spout`, a second instance receiving it: listed; upright and exact with type 3; killing the sender said once and black; starting the receiver first said once, then the picture by itself when the sender starts. The same over NDI with NDI 6 Tools: `--list-ndi` lists `LIGHTNING (StrobeNdiCheck)`; the received picture is upright and exact within two levels after NDI's 4:2:2 round trip (marker 255,255,191; corners (2,2,191), (254,1,191), (254,252,191)), with no false "not found" while discovery answered; killing the sender says "closed" once and reads black, and the retries that follow, while NDI still lists the stale name, say nothing more.
  - **Verified, third party:** OBS Studio 33 with DistroAV 6.2.2 as a third-party NDI sender: Strobe sent the gradient as Spout `StrobeMain`, OBS's saved scene showed it in its top-left quarter, and DistroAV's main output re-sent the program as `LIGHTNING (OBS PGM)`; a second Strobe received that through `--media "ndi:LIGHTNING (OBS PGM)"` upright, with the quarter exact within two levels (marker 255,255,191; quarter corners (2,2,191), (254,2,191), (254,251,191)) and the rest of OBS's canvas black.
  - **Not verified:** a third-party Spout sender (Resolume, TouchDesigner, OBS) as the source; the Media row's buttons clicked on screen; the capture-thread copy's cost on the T480.
  - **Left:** zero-copy Spout input (`ReceiveTexture` into the player's texture on the render thread) if the T480 finds the copy costly; the Media Overlay, so a feed shows in scenes that do not read `syn_Media` (C-01); NDI audio.
- **Work:** receive a third-party Spout sender (OBS's Spout output filter, or Resolume); time the copy on the T480 (the supervisor logs the conversion cost every minute).
- **Acceptance:**
  - An NDI source and a third-party Spout sender each shown upright with type 3.
  - Each outage (the sender closed, the network pulled) said once, black, and back without a restart.
  - The T480's frame time with a 720p feed showing, against none.

### M-08 VR output (experimental)
- **Status:** **In progress: screen, dome and sphere (D760), immersive mode with five demo scenes (D761), and controllers that steer any scene without looking (D762), all behind the off-by-default `vr` feature, 2026-11-29; never seen in a headset.** Only in a build made with `--features vr`; no release carries it. Setup for a Vive Pro: [VR.md](VR.md).
  - **Built:**
    - `strobe_gfx::gl::xr`: OpenXR through the `openxr` crate. The loader is found at run time and the session runs on the current WGL context. Each eye has a swapchain wrapped in our framebuffers. Controller actions are bound for the Vive wand, Index and Touch, with haptics, and the view recentres on Strobe's own origin.
    - `strobe_gfx::vr`: one full-screen pass per eye that casts the eye's rays onto a cylindrical screen, a tilted fisheye dome or a mirrored sphere, or copies an eye that rendered itself. A floating label is overlaid in the same pass (`vr_label`: a built-in 5x7 font, uploaded only on change).
    - Immersive mode (D761): every scene's preamble has `strobe_VrOrigin()`, `strobe_VrDir()` and `strobe_VrActive()`, a forward camera on a screen. A scene that calls them is rendered by two more players, one per eye with its own targets and post stage, fed the live scene's inputs. A Shadertoy shader with `mainVR` imports with both entry points.
    - Controllers (D762, `strobe_app::vr_remote`):
      - The right hand steps through the scene's or the output's settings and changes them with trackpad swipes, clicks and a push-to-max trigger.
      - The left hand steps scenes, recentres and peeks at the selection.
      - Haptic ticks and knocks report each change, and a label names it.
    - Eye players compile beside the scene's own load and follow its media (D860): a hand load hands both eyes to the driver with its own shaders, any other scene's eyes are handed over as it goes live, the screen shows meanwhile, and `follow_media` copies the output's `syn_Media` choice to each eye.
    - Five original immersive scenes, each with a dozen or more settings: 18 Neon Horizon, 19 Orbital Nebula, 20 Gyroid Temple, 21 Laser Hall and 22 Aurora Fjord.
    - In the app: `--vr screen|dome|sphere|immersive` with `--vr-scale`, `--vr-distance`, `--vr-arc`, `--vr-tilt` and `--vr-lift`. While a session runs the headset paces the loop, the output's vsync is off, and a minimised output still gets headset frames. A failure is reported once per outage and retried every 10 s, but a session the runtime ends is not reopened.
  - **Verified:**
    - The build and clippy, with and without the feature.
    - The geometry, recentre, label and remote unit tests.
    - The surround shader, the label overlay and the per-eye uniforms on headless GL in both dialects (`tests/vr.rs`).
    - The `mainVR` import (`tests/convert.rs`).
    - The five scenes compile and render in both dialects on the RTX 4080 (`strobe-forge check`, 0.3 to 1.1 ms at 1080p) and pass the corpus.
    - The eyes begun together, polled and finished into working players, and the media following (the leader's choice, then back to the scene's own), on headless GL in both dialects (D860).
    - A run with `--vr` on a machine with no OpenXR runtime, which reports the missing loader once while the show plays on.
- **Work:**
  1. Run it on the Vive Pro under SteamVR, following [VR.md](VR.md): each mode and demo scene, head movement and the stereo depth, the controllers (bindings, swipe rate, haptic strengths, the label's place), recentring, taking the headset off and putting it back, closing SteamVR mid-show, scene changes in immersive mode, and the frame rate with the output window shown and hidden.
  2. ~~Compile an immersive scene's eyes beside its own asynchronous load (D555), and mirror `syn_Media` to the eye players~~ Done (D860); not seen in a headset.
  3. Then, if the experiment is kept: a Settings page in place of the flags, controller bindings the operator can change, and the loader pinned in `scripts/native-deps.json` if it ever ships.
- **Acceptance:** 90 Hz without reprojection on the Vive Pro at its recommended size, for a mid-weight library scene in screen mode and for Neon Horizon in immersive mode. Every setting of a VR scene reachable and changeable by feel from the controllers. Each failure said once. A 30-minute session with flat memory.
- **Dependencies:** the Vive Pro, SteamVR and Khronos's `openxr_loader.dll`.

## Epic L — LAN remote and PWA

### L-01 Finish the transport-independent protocol
- **Status:** Done (D232, D236): command semantics aligned with the app's command ids; `negotiate` and `decode_client` bound and validate every client message (4 KiB, request ids, 128-byte secrets) and tell a client of another version `version_mismatch` even when its `hello` has fields this version does not know; every version-1 message is a golden test, read and written byte for byte.
- **Work:** keep message types versioned, strict, documented and allowlisted; align command semantics with app command IDs; add compatibility tests for older/newer protocol versions.
- **Acceptance:** unknown fields/commands fail closed; request IDs and message sizes are bounded; protocol contract is documented and tests pass in CI.

### L-02 Listener lifecycle and HTTP/WebSocket transport
- **Status:** Built (D250, D252, D254); real devices still to test. `strobe_remote::server` is an opt-in listener on its own threads (one accept thread, one per connection, at most eight), bound to an address the operator gives or this computer's LAN address, never by default (`--remote`, `--remote-bind`, `--remote-port`, or Settings' Start, never saved). It serves the embedded page at `/` and a WebSocket at `/ws` carrying protocol v1, with our own small HTTP and RFC 6455 subset and `sha1` 0.10 the only new crate (cargo-deny clean). Inbound frames are bounded before they are read; there is no outbound queue (the latest snapshot, coalesced, and each reply, with a 2 s write timeout). Start and stop are idempotent; stop shuts every socket at once and frees the port; bind failures say what to do (port taken, not this computer's address, permission, public). Tests: `crates/strobe-remote/tests/server.rs` (`stopping_drops_every_client_at_once_and_frees_the_port`, `a_public_or_taken_address_is_refused_with_advice`, `the_page_is_served_same_origin_with_a_strict_policy`), `strobe_app::lan` (`nothing_listens_until_the_remote_is_started`, `the_remote_starts_publishes_and_stops`), `cli::tests::the_lan_remote_is_off_unless_asked_for`. **Not yet:** a phone over Wi-Fi, the Windows firewall prompt, the T480.
- **Work:** select and document the minimal maintained server stack; run it on a dedicated thread/runtime; opt-in bind to a chosen LAN interface; serve embedded same-origin assets; start/stop idempotently; clean shutdown; bounded inbound and outbound queues.
- **Acceptance:** no sockets open by default; the render loop never blocks on network; bind failure is actionable; disabled listener rejects old clients immediately.

### L-03 Pairing, tokens and revocation
- **Status:** Built (D251, D468, D469); real devices still to test. Pairing is now an approval at the host with no code: a phone sends `request_pair` with a name, a desktop `request_desktop` (`a_desktop_asks_without_a_code_and_the_host_approves_or_denies`), and either queues a request the operator approves or denies (90 s, at most four waiting, one per address, 30 s after a Deny). The D251 six-digit code is still parsed for the frozen version-1 `pair` message (120 s, one use, five wrong guesses in all burn it), but the app never opens it, so an old page is told pairing is not open. Each client gets a 256-bit token, stored only as its SHA-256 in `remote-clients.json` (owner-only on Unix, atomic write), rotated on every authentication (the old one dies when the new one is first used), revocable one by one or all at once with the listener on or off (an open connection is closed). Secrets print `***` and never reach logs or URLs. Tests: `strobe_remote::pairing` (expiry, replay, brute force, approval, denial), `strobe_remote::clients` (rotation, revocation, restart, damaged file, digests on disk), `strobe_remote::secret`, and `tests/server.rs` (`pairing_needs_the_code_and_the_desktop_and_then_commands_run`, `a_denied_request_pairs_nothing_and_a_replayed_code_fails`, `guessing_codes_burns_the_code_and_drops_the_guesser`, `tokens_rotate_and_a_revoked_client_is_dropped_and_refused`, `paired_clients_survive_a_restart_and_revoke_all_clears_them`, `no_secret_ever_reaches_the_log`). Since D469 also `a_phone_asks_with_a_name_and_the_host_approves_it_with_no_code` and the desktop request tests. **Not yet:** pairing a real phone.
- **Work:** cryptographic pairing code, short expiry, attempt limits, explicit desktop approval, high-entropy per-client token, secure persistence, individual/all-client revoke, token rotation and secret redaction.
- **Acceptance:** tests for expired/replayed pairing, brute-force rate limit, invalid/revoked token, restart semantics and logs; no long-lived token in QR URL or query string.

### L-04 Network security and abuse controls
- **Status:** Built (D252, D856); real devices still to test. Behind `--remote-proxy` every phone shares the proxy's address, so the per-IP limiter skips proxied connections and each is limited on its own, and pairing is keyed by address plus connection (D856). Host must be this listener's IP literal and port (names refused: DNS rebinding), the upgrade's Origin exactly the page's own (cross-site WebSocket hijacking), a public bind refused, every-interface and loopback binds warned, peers from public addresses closed unread; eight connections, 4 KiB messages, 10 messages/s with bursts of 20, 30 s idle, 120 s to pair or authenticate (the code's lifetime), 5 s for the request head, slow readers dropped after a 2 s write; no CORS; a hash-based CSP on the page. Residual risk of plain HTTP stated in D252 and the user guide. Adversarial tests in `tests/server.rs`: `an_unexpected_host_is_refused_to_stop_dns_rebinding`, `another_origin_cannot_open_the_socket`, `oversized_and_malformed_messages_are_refused_without_harm`, `a_flood_is_cut_off`, `a_full_command_queue_is_busy_not_a_backlog`, `a_client_that_stops_reading_is_dropped_not_buffered`, `connections_beyond_the_limit_are_turned_away`, `idle_unpaired_and_trickling_connections_time_out`; frame-level cases in `server::ws` and `server::http`. "Without frame stalls" rests on the design (the app only `try`s) until the T480 soak (L-08) measures it.
- **Work:** Host/Origin validation, same-origin WebSocket checks, message-size/client limits, rate limiting, idle timeout, public-network refusal/warning, firewall guidance, CSWSH/DNS-rebinding protection and clear residual risk for plaintext LAN transport.
- **Acceptance:** adversarial tests reject unexpected origins/hosts, oversized JSON, floods, malformed payloads and slow clients without panic, queue growth or frame stalls.

### L-05 App-thread command/state bridge
- **Status:** Bridge built (D232): `strobe_remote::bridge` gives a bounded queue (full → `Busy` at once, gone app → `Unavailable`, unanswered → `Busy` after the adapter's timeout), a reply per request, and a snapshot whose revision moves only on change. Remote command ids are tested to be mappable app `CommandId`s. The app now drains it (D254): step 1c of the frame takes up to eight commands with `try`, checks each against the app's state (`lan::refusal`, tested in `playlist_commands_need_a_ready_playlist`), runs it through the command's own `Action`, answers it, and publishes the state at 10 Hz. Left: the T480 soak showing no frame-time cost (L-08).
- **Work:** bounded channel drained by app event-loop; revalidate each command on the owning thread; use existing command path; return accepted/rejected result; publish revisioned snapshots and coalesce stale state updates.
- **Acceptance:** every command runs on app thread; playlist and no-playlist semantics are correct; full queue returns Busy; reconnect gets a complete fresh snapshot; tests show no frame-time blocking.

### L-06 Touch-first controller UI
- **Status:** Done (D253). First rendered and used in a real browser on the T480 (2026-12-17): Edge at 375x812 and 1600x1000 paired and drove Hold, blackout on and off, a preset, scene loads and a meta fader, each reaching Strobe within a second. Nothing was cut off at either size. The result toast covered BLACKOUT and the cue time, and now lays over the top bar instead (D873). One embedded file (`crates/strobe-remote/src/server/controller.html`) with current/next scene, cue time left, Hold, explicit Blackout on/off, Next/Previous, Restart, +30 s, Skip section, Tap tempo, output and audio status, a connection pill with reconnect and stale states, and the pairing flow; portrait and landscape layouts, safe areas, keyboard focus, `aria-live`/`aria-pressed`, high contrast, forced colours and reduced motion; no CDN, telemetry or live preview, served under a CSP that allows only its own hashed script and style. Tests in `server::page` check each property statically; the script passes `node --check`, and Node 22's WebSocket client interoperated with the listener. Since rebuilt as a tabbed app that never scrolls (D763): the playlist's cues, the library with search, presets, favourites, held macros and four meta faders, all through `act` messages checked by index or name; a picker of the Strobes on the LAN (D764); a 320-pixel output preview at about 6 fps, only while the Show tab is visible (D765); the performance feed on a Stats tab (D766); and scene pictures, asked for as rows come into view and made on a worker thread (D767). An older host gets version 1's transport alone. **Not built:** a QR code. **Not yet:** Android Chrome and iOS Safari on real devices, and the preview's cost measured on the T480.
- **Work:** responsive local HTML/CSS/JS for current/next scene, cue/time, hold, output/blackout, audio status, macros, connection state and reconnect; QR/pairing flow; no external CDN or telemetry.
- **Acceptance:** portrait/landscape, safe areas, keyboard accessibility, high contrast, reduced motion and stale/disconnected states tested; no live preview streaming in v1.

### L-07 PWA HTTPS and real-device validation
- **Status:** The TLS decision is made (D258): HTTPS is the operator's own reverse proxy with a real certificate for a domain they own, and `--remote-proxy NAME` lets that proxy in, from this computer only, with an `https://NAME` origin and a `wss:` policy (tested). No self-signed certificate, no warning to click past. On the owner's request the manifest, icons and a network-first service worker landed ahead of the device tests (D517), for the remote and the projector page, both restyled in the website's design; the worker runs only in a secure context, so over plain HTTP the pages install as home-screen shortcuts without it. Left: Android Chrome and iOS Safari through such a proxy over Wi-Fi, including the install prompt, an offline launch and an update.
- **Work:** compare user-managed local HTTPS/reverse proxy and future certificate-enrolment options; do not tell users to bypass warnings; test the installed app on both phone platforms.
- **Acceptance:** Android Chrome and iOS Safari tested on real devices over Wi-Fi; sleep/resume, rotation, roam, browser restart, updates and revocation tested; only then advertise installable PWA support.

### L-08 Remote soak and operational docs
- **Status:** Docs written, soak open. `docs/USER_GUIDE.md` has "Remote control from a phone": enabling it, pairing, the trusted-network-only limit of plain HTTP, the Windows firewall prompt (allow private networks only), and turning it off; it claims no HTTPS or PWA. The listener is always visible while on (title bar "Remote on" with the connection count) and has a one-click Stop beside it (D254). **Not done:** the T480 soak (multiple phones, stop/start, Wi-Fi loss, command floods, idle CPU and memory, frame time) and seeing the Windows firewall prompt on a real machine.
- **Work:** test multiple clients, stop/start, Wi-Fi loss, Windows firewall, idle CPU/memory, command floods and pairing lifecycle on T480; document trusted-network-only limits if TLS is absent.
- **Acceptance:** no render regression or unbounded resource growth; listener always visibly enabled and has a one-action desktop kill switch.

### L-09 Projector power on the real projectors
- **Status:** In progress. The service now runs as the show's user (S4U) from a folder they own and is updated by the show launcher at logon (D518); the mini PC still needs one elevated `install.ps1` run and the launcher lines (MINIPC.md, "Still to do"). `strobe-projector` (D502) replaces the Python tool of PR #45, which had been verified on the venue's PT-DZ6700 and VPL-PHZ10 (on, off through a 172 s cool-down, wake from standby, API auth, the service after a reboot). On 2026-10-27 (Task M30, [MINIPC.md](hardware/MINIPC.md)) `install.ps1` replaced the Python install on JAJA-MINI-PC, and the Rust build passed on both units: discovery, status, the SYSTEM task, API auth, on with `--wait` (20 s Panasonic, 16 s Sony), off through the cool-down (171 s, 3.5 s) and wake from standby, twice, within a second of the Python tool. Left on the real units: the reboot check, Settings > Projectors and the phone page. The NTCONTROL fallback has never switched a real unit in either language. One command at a time per unit holds within a process only: Strobe and the headless service can each command a unit at once.
- **Work:** on JAJA-MINI-PC, run `install.ps1` over the Python install (it migrates the config and replaces the task); repeat the README's checks with `pj` and with Settings > Projectors: status in standby, on with `--wait` through the lamp strike, off through the cool-down, the page from a phone on the Wi-Fi with the token link, the service after a reboot with nobody logged in, and Strobe's "Web page" switch saying the port is held while the service runs. Force the fallback once (a wrong PJLink password on the Panasonic) and switch it over NTCONTROL. Decide whether two processes need a shared lock (a lock file beside the config) or one host only.
- **Acceptance:** results with timings in the tool's README; no command sent mid-transition (the unit's own log or a `--wait` trace); the fallback switches the PT-DZ6700; the reboot check passes.

### L-10 Live performance feed for a watching controller
- **Status:** Built (D567). A desktop controller sends `perf_open` and gets a `perf` sample once a second: frame rate, late and missed frames, worst gap, GPU and CPU time, scale, the control window's redraw cost by part, and the slowed and not-foreground states. The counting is the minute `perf:` line's (`stats::PerfWindow::take_after`). No lease and no picture stream are needed. The desktop viewer draws it as a strip with a one-minute trend. `strobe --watch-perf HOST:PORT --remote-trust FILE [--perf-csv FILE] [--perf-seconds N]` prints it with no window. Tests in `strobe-remote` (protocol, bridge, `tests/server.rs`) and `strobe-app` (`stats`, `perf_feed`, `perf_watch`, `desktop`, `cli`). Phones may watch it too, on the phone page's Stats tab (D766). **Not done:** measuring what watching costs the host.
- **Work:** on the T480 (or the mini PC), run a 30-minute show soak with `--watch-perf` connected from LIGHTNING and `--perf-csv` on, then 30 minutes without a watcher, and compare the host's `perf:` lines. Check the viewer's strip by eye in a real two-machine session.
- **Acceptance:** the host's `perf:` lines show no more late frames or missed refreshes with a watcher than without one, within run-to-run noise. The CSV is whole to the last second after a Ctrl+C. The strip's numbers match the host's log for the same minute.

### L-11 The desktop remote as drawing data
- **Status:** Built (D870), 2026-12-17, on the owner's report that full desktop control was laggy and unusable. The host sends its UI pass as data (shapes, text layouts sent once and then named, textures when a shape first uses them, nothing for an unchanged frame) as binary WebSocket messages. The controller draws it natively and 1:1, its own line small in the bottom status bar; the host's window is not resized or laid out again. The JPEG path stays for older peers. Tests: `desktop::paint` (round trip, unchanged and changed frames, generations, refused textures, thumbnails sent once), `desktop` (`the_hosts_ui_arrives_as_drawing_data_at_its_own_size_with_no_pictures`), `strobe-remote` (binary frames, the paint queue, the request frozen). First two-machine run, 2026-12-17: the T480 hosting on Wi-Fi, LIGHTNING controlling from another subnet. Sharp, 1:1; the host window never changed size or layout and did not flicker; clicks, a slider drag and a reset showed within a 0.4 s screenshot; the host held 60.0 fps with 0 missed refreshes and a 22-82 ms worst gap a minute, its control window 3.13 ms a redraw. Three wheel faults it found are fixed (D870, "The wheel"). **Measured, 2026-12-18 (D871):** the controller now meters its link (bytes a second, and input to frame as a median and 90th percentile, every 10 s in the status tooltip and the log). It found an idle host sending 285 KB a second: every shape resent on any change, icon layouts made fresh each frame, and the rows sent with every frame. Now shapes go as a delta, layouts are named by content, and rows go only when they change. On LIGHTNING, host and controller over its LAN address: idle 2.0 KB/s (a progress bar that moves, and the clock), 3.4-7 KB/s while the pointer moves, input to frame 22-33 ms median. **Live preview (D878, 2026-12-17):** the controller shows the host's scene preview again (D514 had it off while controlled): `desktop_preview` asks for it, the host sends a 384 px q70 JPEG at about 10 fps as a binary `SPV1` message drawn at the preview's slot in the paint stream (paint format 3), so the host's badges stay over it, only when it changed (kept alive each second), in one newest-wins slot that never waits behind paint frames; an older host or controller keeps D514's behaviour. Tests: `strobe_remote::desktop` (message, refusals, newest wins, nothing unasked), `lan_preview`, `desktop` (placement, stall dim, old host, end to end). **Between two machines, 2026-12-18 (D871 build, b01a9c9):** the T480 hosting on Wi-Fi, LIGHTNING controlling from another routed network, paired by approval. The first full frame came at 24.6-24.8 KB/s, then idle held at 3.4-4.0 KB/s, a pointer wiggle at 3.8-3.9 KB/s, and a slider drag at up to 17.6 KB/s. Input to frame was 7 ms median, with 90% within 21-28 ms. The host held 60.0 fps with no WARN or ERROR. Two faults were found. First, the session dropped twice, once about 112 s in during a drag and once about 142 s in while idle. Both ends saw the other close and neither logged why. D879 now logs the cause on both ends, and an approved controller reconnects by itself; the cause is still to be named on a third run. Second, after one drag on a control row drawn on the controller (D515), the next press on that row did not drag until a click landed elsewhere. Headless tests (#246) do not reproduce it, so the controller now logs at debug when a bank's copy is rebuilt and when the rows stop or start being drawn; the third run should take it with `STROBE_LOG=info,strobe_app::desktop=debug,strobe_app::remote_controls=debug`. **Not done:** the preview's cost on the T480 and over Wi-Fi, and its bandwidth between two machines. **Not done:** the same readings between the T480 and LIGHTNING, and an idle host whose UI is truly still under 1 KB/s confirmed there.
- **Work:** between the T480 and LIGHTNING, in both directions: measure the lag from a click to the controller's screen, and bytes a second idle and while dragging a slider or scrolling the library; watch the host's `perf:` lines while it is controlled and covered by the output.
- **Acceptance:** a click shows on the controller within about 80 ms on wired or good Wi-Fi; an idle host sends under 1 KB a second; the host's show keeps its frames while controlled, as with no controller.

## Epic W — The website's shader sandbox

### W-01 Sandbox parity with the app
- **Status:** Done in code, 2026-12-10: both Work lines (D554; D840-D842). What stays app-only is below, each part by design.
  - **Pictures.** `IMAGES` pictures are files the visitor adds (Add image), uploaded by `ScenePlayer::replace_image` through the same decode and upload as a file from a scene folder. The zip keeps them all; a share link and the browser's storage keep them while they come to 48 KB in all, and Share names the ones it left out. A picture the scene names but the page lacks reads black and is named under the editor.
  - **Includes.** `#include` resolves against the scene's own files (`include::expand_files`).
  - **`textureFinalPass`.** It gets the app's asynchronous 64x36 readback (D162). On WebGL2 the read is `getBufferSubData` after the fence. The page sends it to the worker with each frame.
  - **Presets.** They are `presets/<name>.json` files, saved and applied by `strobe_scene::preset`, with `default` applied when a scene opens. They travel in the zip and the link.
  - **Evidence.** strobe-web's native tests check that the corpus gate's `media-image` and `include-file` fixtures draw byte for byte what the app's `SceneFolder::load` and `ScenePlayer` draw. Playwright (`tests/e2e/play-parity.spec.ts`) runs an include, an added picture, a textureFinalPass script and a preset in Chromium.
  - **Generate controls (D558).** The button in `/play`, with progress, Cancel, the app's review (keep or drop, rename, re-range, effect, audio ideas) and Undo. `strobe_autocontrol::Job` runs the pipeline one step per animation frame, and the scene keeps playing. Accepted controls are an edit in the editor, so they autosave, share and export. Native tests compare it with the app's `generate`; Playwright (`tests/e2e/play-generate.spec.ts`) runs it in Chromium.
  - **Cube maps and a still `MEDIA` picture (D564, 2026-11-07).** Their pictures are files the visitor adds, as `IMAGES` are (Add image takes several at once, for six faces), cut and checked by the app's own `cubemap_from_bytes` and uploaded by `ScenePlayer::replace_cubemap`, or decoded and uploaded at once with no thread by `ScenePlayer::replace_media_still`. strobe-web's `cube-faces` and `media-still` fixtures draw byte for byte what the app draws from the folder (headless GLES); Playwright adds them in Chromium.
  - **The Shadertoy audio texture (D577, 2026-12-01).** Live audio uploads the analyser's browser-matched bytes, as the app's capture does. Synthetic and silent leave the texture to the player's resample of the spectrum, and silence reads 0 and 128 as on Shadertoy. A strobe-web test requires the app's picture byte for byte for the same tone (headless GLES). The same change fixed the app: with no device or after a fallback from capture, Shadertoy imports saw a silent or frozen texture while every other input moved.
  - **Pointer, canvas limit, review (2026-12-02).** A scene that pins its size gets the pointer through its letterbox, as the app maps the window's (`sandbox::canvas_mouse`); a canvas larger than the driver's texture limit renders at the largest size of the same shape and is letterboxed (`sandbox::fit_size`); silence no longer allocates each frame; a script uniform of a size the player cannot declare is refused rather than dropped (strobe-web's native tests).
  - **Generate controls with cube maps and a still `MEDIA` picture (D840, 2026-12-10).** `strobe_autocontrol::Job::with_pictures` takes the page's `IMAGES`, cube faces and `MEDIA` still (`pictures_from`), uploaded through the player's own paths. A rig now waits for the scene's own `MEDIA` before its first probe, which also fixes the app: its measurement of a `MEDIA` scene depended on the disk's speed. strobe-web's `generate_measures_cube_faces_and_a_media_still_as_the_app_does` requires the app's candidates, scores, names, fidelity and audio ideas on the `cube-faces` and `media-zoom` fixtures (headless GLES).
  - **Meta controls (D841, 2026-12-10).**
    - The sandbox runs the app's meta stage in the app's order: reactivity and audio speed on the live analyser, Transition, Fit or Fill, then the app's post stage.
    - A Meta section under the controls draws it. Presets save and apply the meta channel, and their media channel shows an added picture behind `syn_Media` (`ScenePlayer::choose_media_still`).
    - A script reaches the bank by `meta/` or `bank: "meta"`.
    - Evidence: strobe-web's native tests compare byte for byte with a mirror of the app's session and post stage (headless GLES). Playwright (`tests/e2e/play-meta.spec.ts`) runs the panel, a preset, a script and a media preset in Chromium.
  - **A restore that presses no bang (D842, 2026-12-10).** On a lost context the engine drops only what was on the GPU (`Sandbox::lose`) and draws on the context that comes back (`rebind`). Compiling the scene again carries its control bank whole: values, smoothing, speed positions and bang counts, with nothing pressed. A native test requires the frames of an uninterrupted sandbox, and shows the old replay does not give them. `play-context.spec.ts` keeps a bang counter's count through `WEBGL_lose_context` in Chromium.
  - **App-only by design:**
    - A `MEDIA` folder (an image sequence) is named as app-only in the page (D564).
    - lygia and hg_sdf resolve only when the scene holds those files, since the browser has no library path (D554).
- **Work:** done. Seeing it in browsers other than Chromium is W-02's.
- **Acceptance:**
  - A scene with an image input and one with an include play the same in the sandbox and the app: met on llvmpipe's GLES (D554).
  - `C-04`'s textureFinalPass scene answers in the browser: met in Chromium (D554).
  - A cube-map scene and a `MEDIA` scene play in the browser: met for a still on llvmpipe's GLES and in Chromium (D564).
  - The meta stage, Generate controls with every picture, and a context restore match the app: met on llvmpipe's GLES and in Chromium (D840-D842).

### W-02 Browsers, devices and context loss
- **Status:** Context loss is done (D559): the page builds a new engine on the context that comes back and plays the scene again, with the controls as they were. `tests/e2e/play-context.spec.ts` forces it with `WEBGL_lose_context` in Chromium on SwiftShader, and it was run once on an RX 580 through ANGLE-D3D11; a real driver reset and a phone putting the tab away are not yet seen. Browsers are still open: verified only in Chromium (D524).
- **Work:** run the sandbox in Chrome, Edge, Firefox and Safari on desktop and on a phone, a real context loss included; check the microphone permission flow and the AudioWorklet on Safari; check a long share link in each browser's address bar.
- **Acceptance:** a table of browser × feature results; a forced context loss (`WEBGL_lose_context`) recovers without a reload (met in Chromium, D559).

### W-03 Engine and site in CI, and deploys
- **Status:** Code done (D552, D863); the owner's token and a first real deploy open. CI's `site` job runs the `site` lane of `cargo xtask ci` on every pull request that touches `site/`, `scenes/`, strobe-web, strobe-gfx, strobe-scene, strobe-audio, Cargo's manifests or the workflow: `npm ci`, lint, typecheck, unit tests, the static build (which compiles strobe-web to wasm `--locked` and runs `wasm-bindgen` 0.2.129, installed at Cargo.lock's version, which a conventions test holds), then the whole Playwright suite in Chromium's headless shell (D863): axe in both themes, 390 px overflow, navigation, focus traps, the stubbed new release, no console errors, in parallel, and the `/play` specs on one worker on SwiftShader. The job is part of `ci-ok`. The Linux `check` lane clippies `strobe-web` and `strobe-gfx` for `wasm32-unknown-unknown` without `native` (D544, D552). `.github/workflows/deploy-site.yml` (D863) builds the site as the lane does and runs `npm run deploy:cf` on a published release and on manual dispatch, from the GitHub environment `site`; with its two secrets absent it skips with a notice. Left: the owner creates the environment `site` with `CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_API_TOKEN` (Workers Scripts: Edit, Workers R2 Storage: Edit), and a first run proves it (see D863).
- **Work:** add the environment and secrets, run the workflow once by hand, and tick it here with the run's URL.
- **Acceptance:** a pull request that breaks the browser build or the sandbox fails CI (met, D552); a deploy needs no developer machine (met once the first CI deploy succeeds).

### W-04 From image, proved on people and real services
- **Status:** Built (D560): measures, thirteen templates, gates, the gallery, CLIP in the browser, the free service, and a visitor's own LLM with OpenRouter sign-in and API keys. Tested on Chromium with SwiftShader and on LIGHTNING's RX 580, and all templates compile on desktop GL with the eight reference photos. Unit tests fake the providers and Workers AI.
- **Work:** run each provider and the OpenRouter sign-in with real accounts, and fix what differs from the fakes; a blind rating by the owner of 50-100 mixed pictures, including photographs and light-background art, comparing templates alone, CLIP and an LLM; measure a template on floor hardware; add templates where the rating shows gaps; decide whether evolution-strategy fitting earns its place; screen the templates with EA IRIS in CI as well as the browser's own gate; decide the licence generated scenes carry.
- **Acceptance:** a person who has not seen the code picks a scene they would play from most mixed pictures; each provider completes a scene with a real key; the free service answers on the deployed site.

## Epic G — Graphics backend research

### G-01 Machine-readable shader compatibility report
- **Status:** Met by the corpus harness (D195): `cargo xtask corpus` writes `report.json` with the driver each dialect ran on, one record per scene and dialect (status, categorised cause, first error line, compile, first-frame and per-frame times, black/white flags, an FNV-1a checksum of the final frame) and a derived `report.md`. `tests/corpus.rs` runs a working, a broken, a scripted, a bad-JSON, a throwing and a blank scene through it on CI's headless context in both dialects, so a deliberately broken shader is caught and categorised in CI. Run on TORNADO over the real corpus (T6, T18) and on the T480 over the library (Task 30: 12 of 12 in both dialects). The Shadertoy fixtures go through it too (2026-11-05): `tests/corpus.rs` `shadertoy_fixtures_convert_and_pass_the_harness_in_both_dialects` converts every converter fixture as an import does and requires an `ok` record with a frame in both dialects. Nothing left in code; the owner's own shaders on NVIDIA are STATUS_AUDIT's.
- **Work:** compile/render the current scene library, Shadertoy fixtures, Synesthesia corpus and owner-supplied shaders; record backend/compiler, compile result, image checksum, frame time and categorized failure; run on llvmpipe CI, T480 and TORNADO.
- **Acceptance:** deterministic report format, a deliberately broken shader is detected in CI, and unsupported shaders are categorized rather than omitted silently.

### G-02 Renderer seam design
- **Status:** Done as a contract (D255): [RENDERER_SEAM.md](RENDERER_SEAM.md) lists what a backend must provide at each stage and where GL leaks into the app today. No trait or code moved: the GL path and its benchmarks are unchanged, and the trait waits for a second implementation (G-04).
- **Work:** define only the scene/pass-boundary contract required for device/context creation, scene preparation, frame render, resize, diagnostics, timing and device-loss recovery; keep GL implementation and GL 3.3 floor intact.
- **Acceptance:** current GL path remains behaviourally unchanged and benchmark baselines are comparable; no per-frame allocation or synchronous readback introduced.

### G-03 wgpu/Naga versus direct GLSL-to-SPIR-V spike
- **Status:** Done, with a written go/no-go (D255, `docs/research/g03-frontends/README.md`), on 26 scenes and 51 pass sources:
  - **naga: no-go.** Its GLSL front end has no combined samplers, and its SPIR-V front end fails on loading them, so 0 of 51 pass the GLSL route and only the 11 passes that sample no texture pass the SPIR-V one.
  - **glslang -> SPIR-V -> SPIRV-Cross: viable as a front end.** 51 of 51 to GL SPIR-V, 50 of 51 to Vulkan SPIR-V, and HLSL and MSL from all 50.

  Not measured, because no second renderer exists: image fidelity and frame time on another API.
  - **Full corpus done (D292, 2026-10-15):** 120 scenes and 288 passes, the owner's 90 Synesthesia scenes included. naga's GLSL input takes 0 of 288. glslang takes all 227 corpus passes, and SPIRV-Cross writes HLSL and MSL for every one. naga 30.0.1 is still the newest. Splitting samplers in SPIR-V first lets naga take 60 of 60 library passes but only 56 of 227 corpus passes.
- **Work:** run both candidates over the exact same corpus; report GLSL construct failures, image fidelity, load/compile time, frame time, binary size, dependency and maintenance cost; include Vulkan and platform path considerations for DX12/Metal/MoltenVK.
- **Acceptance:** written go/no-go based on corpus results; no production backend enabled by default until the full compatibility and hardware matrix passes.

### G-04 Backend vertical slice and device-loss handling
- **Status:** Deferred, and narrowed by D292. Vulkan and Metal come
  through ANGLE (G-05 to G-07) with no new renderer. This slice is for a
  platform or feature ANGLE cannot serve, such as D3D12-only features,
  compute, or a target with no GLES.
  - If it is ever built, its front end is glslang -> SPIR-V -> SPIRV-Cross
    (227 of 227 corpus passes, `docs/research/g03-frontends/README.md`'s
    follow-up). It is not naga.
- **Work:** behind a feature flag, implement one representative multipass feedback scene, audio texture, resize, async timing/readback and loss/recreate path; keep GL as fallback.
- **Acceptance:** matching visual tests and load-time shader preparation on T480 and TORNADO; no regressions to GL/ANGLE; release claims distinguish Vulkan, DX12, Metal and MoltenVK support.

### G-05 ANGLE's Vulkan backend on real GPUs
- **Status:** Run on a GPU (D485): on TORNADO (GTX 1080 Ti, driver 582.78) `strobe-bench --context window --gl angle-vulkan` rendered the 17 library scenes with images matching ANGLE-D3D11 and frame times within run-to-run noise of it (BENCHMARKS.md, 2026-10-26). It starts only with Electron's `vulkan-1.dll` beside ANGLE, which the release now ships. Before that: CPU Vulkan in a container (D292, [research/angle-backends.md](research/angle-backends.md)). **The T480 (2026-10-27, Task 47):** `ANGLE (Intel, Vulkan 1.2.196 (Intel(R) UHD Graphics 620 ...))`, OpenGL ES 3.1, started first time with the fetched loader; the library 17/17 with the same pass list as ANGLE-D3D11 and no blank frames; frame times beside D3D11's except `12-silicon-atlas` (51.8 ms against 41.4). Vulkan defers pipeline work from link to the first draw: `12-silicon-atlas` links in 28 ms and draws its first frame in 413 ms, against 5453 ms and 5.5 ms on D3D11, so its compile-plus-first-frame is about a twelfth of D3D11's there (see G-08). Left: the corpus over the owner's scenes, a 30-minute soak and the verdict on Vulkan as a fallback.
- **Work:** on the T480 and TORNADO, with the DLLs the release ships plus Electron's `vulkan-1.dll` (or the driver's own in `System32`), set `ANGLE_DEFAULT_PLATFORM=vulkan` and run `strobe-bench --context window --gl angle` and `strobe-corpus --context window --dialect gles`. Compare each with ANGLE-D3D11 and native GL: images, frame times, compile times, and a 30-minute soak.
- **Acceptance:** the renderer string names Vulkan, and the corpus matches ANGLE-D3D11's pass list. The frame times are recorded in BENCHMARKS.md, and a written verdict says whether Vulkan should ever be the fallback before D3D11.

### G-06 Choose ANGLE's backend from `--gl`
- **Status:** Done (D485): `--gl angle-d3d11 | angle-vulkan | angle-gl | angle-metal` in the app, bench, autocontrol and corpus, through `ANGLE_DEFAULT_PLATFORM` set before any thread, with the renderer string checked afterwards so a backend ANGLE lacks fails with a message instead of a quiet fall-back. Checked on TORNADO: D3D11, Vulkan and GL start, Metal is refused. The extension-string check of the work list is replaced by that renderer check, which also catches a backend that is advertised but does not start.
- **Work:**
  - `--gl angle-d3d11 | angle-vulkan | angle-gl | angle-metal` (with `angle` keeping today's default), shown in the diagnostics line.
  - Each choice is offered only when ANGLE's client-extension string advertises it (`EGL_ANGLE_platform_angle_vulkan`, `_metal`, `_d3d`).
  - The type is passed as `EGL_PLATFORM_ANGLE_TYPE_ANGLE`, either through a glutin patch (preferred, upstreamable: display attributes for the ANGLE platform) or through the environment variable, set by a leaf wrapper in `gl/` before any thread starts.
  - D66's fail-over order stays native, then ANGLE's default.
- **Acceptance:** each choice starts or fails with a message naming what is missing. The bench and corpus accept the same flag. Nothing changes when the flag is absent.

### G-07 macOS through ANGLE-Metal
- **Status:** Not started (D292). Waits for a Mac to test on.
- **Work:**
  - An EGL provider in `strobe-gfx/src/gl/` for Apple targets, since glutin compiles EGL out there. It dlopens `libEGL.dylib` and calls `eglGetPlatformDisplayEXT(EGL_PLATFORM_ANGLE_ANGLE, …, TYPE_METAL_ANGLE)`; the type must be explicit, because ANGLE's own default on macOS is its GL backend.
  - It creates a GLES 3.0 context, with a window surface from the winit `NSView`'s `CALayer`.
  - It provides vsync, `get_proc_address` and robustness, under the unsafe-boundary rules.
  - A headless variant for the bench and tests, which ends D55's two-tier macOS CI.
  - Fetch `libEGL.dylib` and `libGLESv2.dylib` from the pinned Electron `darwin-arm64` and `darwin-x64` zips with hashes, as `fetch-angle.ps1` does (minimum macOS 12), and re-sign them inside the `.app`.
- **Acceptance:** the library and the corpus in the GLES dialect on Apple silicon, with images compared against ANGLE-D3D11 and native GL, and frame times recorded. CGL stays available as `--gl native` for comparison.

### G-08 ANGLE-D3D11's compile time on Intel
- **Status:** Done for the code (D555, D859, 2026-12-11), and measured on both machines. A hand load, a playlist's precompile and the launch prerender now compile in the background where the driver offers parallel shader compile (native AMD and ANGLE-D3D11 do). On LIGHTNING's RX 580 with ANGLE-D3D11 a 22-scene playlist's precompile took 10.9 s and 5.7 s (cold, warm cache) before and 4.0 s and 3.5 s after, and the first minute's worst gap fell from 2,875 ms and 1,671 ms to 48 ms and 43 ms; ANGLE-Vulkan and native AMD were unchanged within noise (`BENCHMARKS.md`, `hardware/AMD.md`). A hand load's worst gap was 1,744 ms on v0.3.0 and 36 ms with D555 (452 ms cold); on the T480's UHD 620 it went from 3,557.5 ms to 89.0 ms (`hardware/T480.md`). On the T480 (2026-12-17) the same 22-scene playlist on ANGLE-D3D11 took 8.9-9.8 s before and 6.3-7.1 s after, and the first minute's worst gap fell from 2,569-2,670 ms (`12-silicon-atlas`'s compile on the frame) to 93-101 ms warm and 468 ms on the new build's cold first run. Native Intel offers no parallel compile and still compiles one scene a frame: 5.3-5.5 s, with a worst gap of 0.5-0.64 s before and after (`hardware/T480.md`, `BENCHMARKS.md`). Left: the playlist on the T480's ANGLE-Vulkan, and a decision on the fallback order, which D485's order keeps for now.
- **Found:** T480 Task 47, 2026-10-27. On the UHD 620, ANGLE-D3D11 links the library's heaviest scenes far slower than native GL: `12-silicon-atlas` 5.45 s against 0.42 s, `14-electric-bloom` 2.61 s against 0.55 s, `17-blacklight-carpet` 1.72 s against 0.48 s; Synesthesia's `logo_grid_pulses` and `overload` take over 3 s (Task 48). ANGLE is the fallback for a broken WGL driver, so these are the machines that pay it. A playlist precompiles before it plays (D161), so a show pays it at load (longer for 80 scenes), but a scene loaded by hand pays it when it is chosen. ANGLE-Vulkan links the same scene in 28 ms and draws its first frame in 413 ms (G-05).
- **Work:** measure what a hand-loaded scene costs on ANGLE-D3D11 on the T480 (the frame the load lands in, and whether output stalls); measure a full playlist's precompile on ANGLE-D3D11 against Vulkan; decide whether Vulkan, where it starts and matches, should come before D3D11 in the fallback, or whether loading should move off the frame (a shader cache, D3D's program binary, or a parallel compile).
- **Acceptance:** the cost of a hand load and of a playlist's precompile on ANGLE is measured on the T480; the fallback order or loading path is decided with a decision, and a hand-loaded scene on ANGLE does not freeze the output for seconds.

## Epic D — Documentation, evidence and maintainability

### D-01 Reconcile status documents
- **Status:** Ongoing, reconciled 2026-10-13. This round:
  - STATUS_AUDIT gained the 30-minute soak (TORNADO T19), the Synesthesia OSC addresses (T480 Task 31), the audio-structure inputs and the bench's script note, each with its evidence;
  - L-01, L-05, M-01, M-05, P-02, P-08, C-05 and I-02 here match their decisions (D232-D239);
  - stale "no downbeat detector" claims were removed from the crate READMEs and ROADMAP.
- **Work:** keep ROADMAP.md the short priority view, STATUS_AUDIT.md the evidence log, and this file the cross-epic task register; remove contradictory stale claims as tasks change.
- **Acceptance:** no task is simultaneously described as both unimplemented and verified; every checked item names its evidence location.

### D-02 User-facing install and troubleshooting guide
- **Status:** Written (`docs/USER_GUIDE.md`): install from the release zip, first run, keys, scenes, audio and Windows microphone privacy, output, media, playlists, controllers, Shadertoy licences, graphics backends, and where logs and crash reports are. Left: a person without a toolchain following it on a clean machine (the acceptance).
- **Work:** document clean Windows installation, ANGLE DLL provenance, audio permissions/devices, shader imports and license responsibility, diagnostics location, recovery and common GPU-driver issues.
- **Acceptance:** a person without a Rust toolchain can install, launch, import a scene, choose audio, fullscreen output and collect diagnostics using only the guide.

### D-03 Feature/compatibility matrix
- **Status:** Written: [COMPATIBILITY.md](COMPATIBILITY.md), eleven sections, every row Supported, Degraded, Unsupported or Unverified with its evidence (127 rows on 2026-10-13, ten sections then; the website's `/play` sandbox is section 11). Keep it in step with STATUS_AUDIT.md, which wins on conflict.
- **Work:** publish supported/degraded/unsupported matrix for SSF, Shadertoy, scripts, media, GL/ANGLE, Windows release, MIDI/OSC and remote; include evidence and platform limitations.
- **Acceptance:** no feature is described as supported solely because a type or UI control exists; evidence links to fixtures or hardware logs.

### D-04 CI coverage and non-flaky hardware gates
- **Status:** Skips are counted (D249): every GPU test that skips records it through `strobe_gfx::skip`, `cargo xtask ci` prints how many passed by skipping and why, and CI's Windows job writes the same to its summary. Coverage of the listed areas:
  - protocol: `strobe-remote` golden messages;
  - command semantics: `strobe-io` and `commands.rs`;
  - parser rewrites: `promote` and the converter;
  - importer security: path, size and host limits;
  - generated controls;
  - asset errors;
  - no runtime compiles: the show and playlist tests.

  The hardware gates stay manual, with their artifacts in `hardware/T480.md` and `TORNADO.md`. Left: nothing in code; a GPU runner would let the Windows job require a context.
- **Work:** ensure deterministic unit/integration tests cover protocol, command semantics, parser rewrites, importer security, generated controls, asset errors and no-runtime-compiles; keep hardware tests as explicit manual gates with artifacts.
- **Acceptance:** CI is reproducible; platform-only tests clearly report skip reasons; skipped Windows/GPU tests are not counted as passed.

### D-05 Conventions not yet enforced
- **Status:** Done (D497). The walk takes each crate's `build.rs` (`scripts/` holds no Rust). `gl_objects`: every raw glow object in `gl/` has an owner with a `Drop`, every create call makes an owned kind, and nothing outside `gl/` stores a raw handle. `driver_queries`: every state-query leaf counts itself into `Gl::state_queries`, and no glow query is made outside `gl/`; `render.rs`'s `a_playing_scene_asks_the_driver_nothing` and the compositor's custom-transition test assert the count stops moving once a scene plays. `docs`: relative links resolve and cited decisions exist, over `docs/`, the root's Markdown and the crate READMEs. Each rule fails on a planted violation. Left: the counter's GPU tests run only on CI's Linux job (headless EGL); a whole show is not asserted, because a playlist resizes scenes at cue boundaries by design.
- **Work:** extend the walk to `build.rs`; a test that every `gl::*` object type implements `Drop`; a test that the frame-path modules call no `get_*` query; a link and decision-number check over `docs/`.
- **Acceptance:** each rule fails the build on a planted violation and passes on the tree.

### D-06 Benchmark coverage
- **Status:** Done (D496). The bench feeds `syn_Spectrum` (1024 texels) and `syn_LevelTrail` (256) from the synthetic track, `strobe_scene::synthetic::fill_textures`, as the app does without a device, and uploads them inside each timed frame; `results.md` says so. `--scales 1,0.75,0.5` renders every scene again at each scale and adds a table of mean frame time per scale and what the smallest saves; the GTX 1080 Ti run is in BENCHMARKS.md. Scripts still do not run, by design (D239).
- **The T480 sweep is done (2026-10-27, Task 46, BENCHMARKS.md):** every library scene pays for its pixels there, unlike on the 1080 Ti; 0.5 scale saves at least 22% and about 35% at the median, native and ANGLE-D3D11. `10-volume-clouds` is 210 ms a frame at 720p and still 57.6 ms at half scale, too heavy for Intel at any scale; `07-reaction-diffusion` does not move, because its simulation passes are `FIXED_SIZE` by design (D191).
- **The llvmpipe sweep is in CI (2026-11-05):** the `render` lane's desktop bench runs `--scales 1,0.5`, so each run's `bench-desktop` artifact carries the table. Nothing left.

### D-07 Engineering audit follow-ups
- **Status:** The 2026-10-28 engineering audit's checks are built, D521 and D533-D539:
  - the release gate;
  - `--locked` and timeouts;
  - xtask lanes with `--strict` and one `ci-ok` check;
  - the script-aware corpus gate with baseline frames;
  - the audio test profile, a nextest pilot and timings;
  - the native-dependency manifest, an SBOM that covers it, and scheduled checks;
  - Nix on the pinned toolchain;
  - a package lane and the release-candidate harness;
  - crate-graph rules, `unsafe_code`, feature builds, rustdoc and script lint;
  - property tests, machete, coverage and the decisions index.

  D544 (2026-11-03 and 04) did the items those had narrowed or skipped. Its results:
  - the MSVC runtime is now linked statically, after the new import check found `strobe.exe` needed `VCRUNTIME140.dll`, which a clean machine may not have;
  - `--diagnose` names the ANGLE that actually loads;
  - CI builds the browser engine for wasm32;
  - the property generators now reach the code they test;
  - there are `IMAGES` and `#include` fixtures;
  - `CHANGELOG.corrections` exists;
  - the T480's build timings are recorded (BENCHMARKS.md);
  - a release dry run on the mirror (v0.2.1) published end to end, and `gh attestation verify` confirmed that its provenance names the tagged commit;
  - the first T480 run of `cargo xtask rc` passed native, ANGLE-D3D11 and the symbolicated crash (`hardware/T480.md`), and found two harness bugs, now fixed.
  - the second T480 run (2026-11-04) passed with no problems on a fat-LTO candidate built there: all 11 package checks (the import check too), both backends with their renderer in `evidence.json`, the loaded ANGLE named, the crash symbolicated (`hardware/T480.md`);
  - thin LTO costs no frame time on the T480: every scene within about 1% of fat over two runs each (BENCHMARKS.md, 2026-11-04).

  What is left needs hardware, data or a person:
  - the manual items the harness lists, by a person at a show machine: fullscreen and back, and audio unplug and replug (with R-03). A playlist and `lose-context@60` passed on the mini PC (2026-11-04 and 05, `hardware/MINIPC.md`), and v0.3.0's own zip passed `cargo xtask rc` on LIGHTNING behind the approval gate (2026-11-05, D548, `hardware/AMD.md`);
  - nextest everywhere or nowhere, decided from a few weeks of the Windows job's JUnit times against the other jobs' `cargo test` (D535); master's JUnit history starts on 2026-11-04, and the samples so far overlap `cargo test`'s (D545);
  - coverage of the capture worker's reopen loop, the capture device and the MIDI ports, which need a device (R-01, P-04); the protocol gaps the coverage read found are tests now (D544);
  - the decisions index stays lexical (D539): a decision is listed under a crate only if it writes that crate's name.
  - v0.5.0's own archives passed `cargo xtask rc` on LIGHTNING behind the approval gate (2026-11-27, `hardware/AMD.md`), as v0.3.0's had (D548); fullscreen, audio replug and a playlist play-through were not part of that run.
  - v0.6.0's own archives passed the same way on LIGHTNING and on the mini PC (2026-12-11), `lose-context@60` included by hand on both; fullscreen, audio replug and a playlist play-through are still a person's checks.
- **Work:** fullscreen and audio replug by hand at a show machine; decide nextest from its JUnit times; cover the device paths when R-01 and P-04 bring hardware tests.
- **Acceptance:** the T480's record cites an `evidence.json` whose verdict is `pass` (done, 2026-11-04). A decision records the LTO, nextest and sccache outcomes with their numbers (LTO and sccache done, D545: fat LTO kept, sccache dropped). The ruleset requires `ci-ok` and nothing else (done, 2026-11-04: after the stack merged, `ci-ok` passed on master at #87's merge (b3c1398) and the master ruleset's eight named checks were replaced by it).

## Cross-cutting engineering rules

- Preserve the existing GL 3.3 and ANGLE paths as the reference while evaluating new APIs.
- Keep shader compilation, filesystem scanning, thumbnail generation, asset decode, device enumeration and network I/O off the frame/paint path.
- Bound every queue, cache, log and externally controlled input. Treat a slow consumer as a normal condition.
- Never silently discard attribution or license metadata during import, conversion, auto-control generation, preset save or export.
- Keep current scene/output alive on failed load, import, edit, media replacement or backend switch wherever possible.
- Use typed commands and stable IDs. Avoid raw key strings, fuzzy control resolution and a second source of truth for playlist or control state.
- Every user-facing feature needs empty, loading, success, failure, unavailable and reconnect/recovery states where applicable.
- Separate implementation completion from external validation. If a hardware or third-party service cannot be accessed, record it as blocked with the exact reason.

## Suggested execution queue

1. R-01 audio reconnection, R-02 soak anomaly, R-03/R-04 packaged smoke and crash verification.
2. U-01 command palette, U-02 editor foundation, U-03 generated-controls review, U-07/U-08 playlist authoring/tags.
3. C-01/C-02/C-03 compatibility and media specification fixtures.
4. I-01/I-02 live import and OS file drop; I-03 auto-controls integration.
5. P-04 physical MIDI, P-05 feedback outputs, P-06 explicit blackout and P-07 macro/preset completion.
6. L-02 through L-06 LAN remote MVP; L-07 remains gated on a defensible HTTPS solution.
7. M-01 through M-03 media selection and resource management; P-01/P-02 audio-event and downbeat work.
8. G-01 compatibility harness; only then G-02/G-03 and a justified G-04 spike.
9. R-05/R-06 final release and brand checks; video only after its research gate (webcam, NDI and Spout passed theirs and are built: M-04, M-06, M-07).

## Definition of project completion

Strobe is not finished merely because it compiles or because the current demo works. Completion means:

- core supported workflows have explicit acceptance criteria and passing tests;
- Windows packaged builds have been exercised on real hardware;
- the supported SSF/Shadertoy compatibility surface is measured and documented;
- live performance paths have no shader compilation or blocking I/O after preparation;
- playlist and show-control paths have bounded resource use and real-device evidence;
- import preserves attribution and handles missing/corrupt assets safely;
- the LAN remote, if shipped, is opt-in, authenticated, bounded, revocable and tested on real mobile devices;
- release artifacts, symbols, provenance, checksums and attestations are verified;
- deferred features are explicitly labeled deferred rather than implied complete.

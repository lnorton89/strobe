# Strobe implementation backlog

[↑ Docs index](README.md)

**Purpose:** one evidence-based register of every known unfinished or not-yet-verified project area. This is the implementation companion to ROADMAP.md, STATUS_AUDIT.md, PLAN.md, UI_IMPLEMENTATION_PLAN.md, GFX_API_RESEARCH.md, and REMOTE_CONTROL_PWA_RESEARCH.md. It consolidates their open work; it does not re-label untested work as complete.

**Last reconciled:** 2026-12-21, after #354 to #362 (G-15's D1123 and its T480 run, #354 and #358, checked against the code: the pauses behind a show are under 40 ms cold or warm and the item stays In progress for the binary reads in `ScenePlayer::begin` and `prerender_one`; P-01 and P-02 as #356 and D1124 left them, with its three findings as items; R-07 and R-22 as #357, #361, D1125 and D1127 left them; scene 29, #359 and #360, D854 and D1126, needs no item; #362 is a dependency bump). Before that, 2026-12-20 (second pass), after #348 to #353 (G-15's D1117 to D1122, R-22's D1115, D1116 and D1120, the T480 runs of #352; U-17 and W-10 corrected against the code; #354 was open and is not counted). Before that, 2026-12-20, a status sweep against master d513a7b9 (merged PRs #283 to #308 and the T480 and LIGHTNING runs of 2026-12-19 and 2026-12-20; #307, #310 to #312 were open and are not counted; #309 merged): every item that was not Done was compared with its Acceptance and now says Done, Built (with a Left naming the machine, device or person) or Open (with the code still to write). Newly Done: R-14, R-16, R-19, G-10, U-32, U-33, U-34, I-03, I-04, I-06, I-08, I-09, P-08, P-09, C-05, G-01, G-12, G-13, D-03, D-04. R-07 records the RX 580 and the T480 separately. Before that, 2026-12-18, after the review's batches through #282 (#251 to #282, D881 to D974, checked against the code by grep and by the tests the entries name): 79 of the 97 review items are Done (code and tests, any hardware check an item still owes said in its entry) and 18 are In progress with what is left written in their Work line (R-14, R-16, R-19, U-13, U-17, U-32, C-13, I-10, M-11, L-19, L-20, L-22, W-10, G-10, G-12, G-13, G-15, G-16); none is untouched, and U-32 split into the Open U-33 and U-34 (D974). Most of the 19 wait on a real machine (the T480, a projector, two machines, a real window) rather than on code; 2026-12-18 earlier: the full app and UI review ([plan](reviews/REVIEW_2026-12-18.md)) appended 97 items, each marked "review 2026-12-18" (R-11 to R-21, U-12 to U-32, C-09 to C-16, I-10 to I-16, P-10 to P-23, M-09 to M-12, L-12 to L-25, W-05 to W-10, G-09 to G-16, D-08 to D-11); the older entries, the gates and the queue were not re-read for it (D-09); 2026-12-16 against master after D859-D868 (G-08, M-08, U-10, U-11, W-03 and I-07 as their entries say); 2026-12-11 after v0.6.0 (R-03 and D-07 for its release-candidate runs, L-04 for D856, I-02 for D857); 2026-12-05 against master after D700-D715 (P-06's remote half, C-07's wording, the execution queue's media line); 2026-12-01 against master after v0.5.1 (R-10 closed by D566, M-06 for D576, R-03 and D-07 for v0.5.0's release-candidate run); 2026-11-05 for R-09, D-06, G-01 and I-06; 2026-11-04 before v0.3.0, against the merged audit follow-ups (D533-D545), the website's deploy (D525) and D540 (R-03, R-05, R-09, W-01, W-03 and D-07 updated), with commit hashes moved to master's rewritten history; 2026-10-27 against the T480's Tasks 46-50 (R-03, R-04, C-02, I-05, G-05, D-06 updated; G-08 and R-09 added), for L-09 (D502) and for D-05 (D497); 2026-10-26 against every crate README's "Status and known gaps" (D490: C-07, I-06, D-05, D-06, R-07 and R-08 added, M-05 and R-03 updated), and C-01, C-08 and I-05 against Synesthesia 1.25.4 (TORNADO T25, D492), after G-05 and G-06 (D485) and scene transitions (D489); the UI items reflect D464-D484 in ROADMAP.md and UI_REVIEW.md.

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
- **Status:** Built; live capture works and the default-device switch ran on real hardware, but a device that disappears and returns has not been seen on one. The AMD desktop (Task A1) found a reopen loop: any stream error, a WASAPI buffer glitch included, reopened the device at once, 70 times a second. Fixed by D266: glitches are counted and the stream kept, and repeated quick failures back off from 100 ms to 2 s. Re-checked there (Task A2): 188 s with no reopen and no glitch. **Default-device changes, LIGHTNING, 2026-12-18:** Strobe on the default input, with the Windows default capture device switched from the HD Audio microphone to an NDI Webcam Audio input, then back 15 s later. Each switch gave one `stream configuration is no longer valid` error, then a reopen on the new default about 30 ms later, at its own rate (48 kHz, then back to 44.1 kHz), with no retry loop. A `--watch-perf` watcher on the same host saw 59.0 fps throughout, with 0 missed frames and a 17.9 ms worst gap across both switches. Left: a device that disappears and returns. That needs elevation to disable it, or a USB input to unplug; the T480 has only its built-in microphone. **Sweep 2026-12-20:** #309 (merged) added `capture::loss`, five tests that plug and unplug an injected device into the real worker, backoff and stall watchdog; it covers the code path, not a real USB pull. Left: only a real USB pull or an elevated disable, which needs a USB input (a person at a machine with one).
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
- **Status:** Built; run on the T480 (Tasks 21 and 22). The one bug it found, the library path depending on the working directory, is fixed and verified on the packaged build. `release.yml` has since built, attested and published v0.2.0 from its tag (its checksum, attestation and contents checked, 2026-10-26). **The downloaded v0.2.0 archive ran on the T480 (Task 50, 2026-10-27):** both checksums match, both attestations verify (with negative controls), 60 files with all four ANGLE DLLs, and outside the checkout it opens, renders a scene (`--screenshot`) and exits 0 on native and on ANGLE-D3D11, its data all under `%LOCALAPPDATA%\strobe` with nothing pointing into the checkout. It found that `--diagnose` never exited in an optimised build, fixed in lnorton89/strobe#41. **`cargo xtask rc` passed on the T480 (2026-11-04, D544):** a fat-LTO candidate of 9f016fb built there, all 11 package checks (the import check found no `VCRUNTIME140.dll`), native and ANGLE-D3D11 600 frames each with their renderer recorded, in `evidence.json`. **v0.5.0's own archives passed `cargo xtask rc` on LIGHTNING (2026-11-27, `hardware/AMD.md`)**: 11 of 11 package checks, native and ANGLE-D3D11, the crash symbolicated, `lose-context@60`; v0.4.0 and v0.5.1 were published through the same gate (D548). **v0.6.0's own archives passed on LIGHTNING before the publish and on the mini PC from the public download after it (2026-12-11, `hardware/AMD.md`, `hardware/MINIPC.md`)**: 14 of 14 package checks, native and ANGLE-D3D11, the crash symbolicated, and `lose-context@60` recovered on both backends on both machines. Left: a person's eye on the picture, a real click on close, F11 and 150% DPI, and the audio, import-listener and script checks of the work list. Left needs a person at a show machine: the eye on the picture, close, F11, 150% DPI, audio replug.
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
- **Status:** Built. The executable icon is embedded (D241): `strobe-app`'s build script compiles `assets/strobe.rc` with the brand `icon.ico` on Windows targets. On the T480 (Task 32) both exes carry the full six-size icon group, and Windows extracts the Strobe mark for the exe and for a shortcut to it. Each exe also carries a version block (D244): product Strobe, its own file name and description, and the workspace version as both file and product version. The T480 reads it back from both exes (Task 33). The wordmark, the horizontal and stacked lockups, a one-colour mark, the README banner and the social preview are made (D256). The type is Space Grotesk outlines set by `assets/brand/tools/typeset.py`, and `cargo xtask brand` renders and checks every raster. Left: a look at Explorer and the taskbar by a person. Since #295 `cargo xtask package` fails if `strobe.exe` has no six-size icon group (tested on hand-built bytes and the real exe), so "no icon is missing from the packaged binary" is checked by CI. Left (a person): Explorer, the taskbar and a high-DPI look.
- **Work:** finish wordmark and lockups; embed the executable resource icon; check title bar, taskbar, installer/archive and high-DPI rendering on Windows.
- **Acceptance:** the same approved mark is legible in the executable, title bar, taskbar, docs and release artifacts; CI validates generated assets and no icon is missing from the packaged binary.

### R-07 A real GPU reset
- **Status:** Built; the RX 580 is verified end to end on both backends, the T480 behaved differently and is recorded, and one T480 case was not observed (#301, D983, D984, 2026-12-19 to 2026-12-20). **RX 580 (LIGHTNING, `docs/hardware/AMD.md`):** a real TDR (System event 4101, `amdwddmg`) from `tdr_long`. Native WGL has no robustness there: the main thread blocked in `atio6axx` for good before #301; now after 15 s frozen the watchdog confirms the event, starts a replacement Strobe that skips the scene that froze (`STROBE_QUARANTINE`), and a playlist hands on to the next cue (observed: replacement started cue 2 within 0.4 s; a second logged reset restarted again, limit 3). ANGLE D3D11 (robust) failed its rebuild four times in 1 ms before #301; now it terminates the dead display, backs off, rebuilds in about 400 ms and reloads, and a scene that resets twice is quarantined (shows black). **T480 (UHD 620, driver 30.0.101.1122, master ff24c30e, 2026-12-20):** event 4101 is never logged on Intel; each run logged LiveKernelEvent 141 (an engine timeout, an engine-level reset, not an adapter reset). Native `--scene tdr_long`: the frame loop stalled 10.1 s and recovered by itself on the same scene, no context loss reported, no restart (D983 needs a logged reset, so it correctly did not fire). ANGLE D3D11: context lost, rebuilt in 551 ms, the scene hung again and was rebuilt in 520 ms, then not reloaded; worst gap 4.1 s. Native playlist (`tdr_long`, aurora, 60 s cues): stalled 5.0 s and recovered in place on cue 1. **Left:** the playlist hand-on to cue 2 was not observed on the T480 (the run stopped at 60 s), and a native Intel hang that is not a TDR was not tried (a person or agent at the T480). `docs/COMPATIBILITY.md` records the native-on-AMD restart; the Intel in-place recovery is written in `docs/hardware/T480.md`.
- **Work:** **T480 playlist hang (2026-12-20, de75b5af, #357, D1125):** a real hang of a scene whose 1x1 prime never finished recovered and carried on: one loss, the stuck scene (04, "first in the GPU's queue and never finished") quarantined at that first loss, no second loss, cue 1 skipped on both loops, a 1.95 s freeze, recovery 1057 ms (0 ms before the drop, 132 ms dropping the old context, 922 ms opening the new one, 1 ms putting the show back). Left: the 500 ms inside that opening (R-22).
- **Acceptance:** on a robust context the reset is noticed and recovered as with an injected loss; on a context without robustness the behaviour is recorded in COMPATIBILITY.md, and the show either recovers or says plainly that it cannot.

### R-08 Linux on a real GPU
- **Status:** Built, not run on a real Linux GPU driver (STATUS_AUDIT "P1: Linux"). Left: a Linux desktop with a real GPU, a person with that machine. Nothing in code is known to be missing. Linux is documented and built (D295) and has run under Xvfb, Weston and WSL2 with Mesa, Mesa's D3D12 driver on an RX 580 included, never on a real Linux GPU driver.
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

### R-11 A scene that kills the process or the GPU is not reopened
- **Status:** Done (#253, #279, D881, D954, 2026-12-18; review 2026-12-18). `launch_scene` reads a run marker (`run-marker.txt`, in `STROBE_DIAG_DIR` or the data folder) naming the scene being loaded, removed at a clean exit: a stale one skips that scene with a notice, and two unclean exits in a row start with no scene. `recovery::Culprits` quarantines a scene after a `Guilty` reset or a second lost context, marks it `Health::Failed` and leaves the output blank with a notice. `prune_crashes` keeps the first crash of the newest crash loop (three or more, each within 30 minutes) beyond the 20 limit, and `STROBE_FAULT=lose-context-guilty@N` fakes a guilty reset. The `crash@120` drill run twice under one `STROBE_DIAG_DIR` on LIGHTNING skipped the crashing scene the second time. No real driver reset has been seen (R-07).
- **Priority and effort:** P1, M.
- **Evidence:** `strobe-app/src/app.rs` reopens `ui_state.last_scene` at launch, and `launch_scene` takes no "the last run died" fact; `show/resume.rs` resumes the same cue. `recover` reloads the playing scene after a context loss whatever `ResetStatus` says (`Guilty` is only logged), and `recovery.rs` gives up after `MAX_REBUILDS = 4` in 60 s, which ends the app. D450's launcher restarts Strobe after a stop. `KEEP_CRASHES` is 20, so a loop prunes the first, causal dump.
- **Work:** none left (the marker naming the cue, so a playlist's death is not blamed on a scene, stays as D881 decided).
- **Acceptance:** a unit test on `launch_scene` (previous run died while playing X gives not-X); a `recovery.rs` policy test (two guilty losses for one scene quarantine it); the `STROBE_FAULT=crash@N` drill run twice under `STROBE_DIAG_DIR` does not reload the crashing scene the second time.

### R-12 An exit with no crash report is told from a clean one
- **Status:** Done (#256, D898, 2026-12-18; review 2026-12-18). The app says hello (session facts and log path) and, at a clean exit, goodbye on the monitor link; a link that closes with neither a goodbye nor a dump leaves `crash-<stamp>-unexplained.txt` with the start-up facts, the log tail and the last `perf:` line. `crash_pipeline.rs` runs real processes on Windows, `crash_demo` has `vanish` and `hang` modes, and an `abort` now leaves a `.txt`.
- **Priority and effort:** P1, M.
- **Evidence:** `strobe-diag/src/crash.rs` treats a monitor disconnect as "normal shutdown or death" and the app sends no goodbye. `abort()`, an allocation failure, End Task and a power cut leave nothing in `crashes/`; the session log just stops.
- **Work:** none left in code. The new `crash_pipeline.rs` tests have run on Windows only.
- **Acceptance:** in `strobe-diag/tests/crash_pipeline.rs`, an app that connects and exits without a goodbye leaves an `unexplained` report and one that says goodbye leaves none; the `crash_demo` example gains an `abort` mode that now yields a `.txt` on Windows.

### R-13 A watchdog for a frozen frame loop
- **Status:** Done (#256, #263, D898, 2026-12-18; review 2026-12-18). `strobe_diag::stall`: the loop beats once per event-loop turn; a thread logs at ERROR after 3 s, asks the monitor for a minidump (a third monitor connection, so a real crash keeps its links) and writes `stall-*.txt` after 10 s without stopping the app, and logs the recovery; the state machine is a pure tested type; `STROBE_FAULT=hang@N` is the drill. #263 fixed a slow dump being timed as a sleeping machine, which had lost the recovery line.
- **Priority and effort:** P1, M.
- **Evidence:** the only watchdogs are the capture ones (`live.rs`, `share_input.rs`, audio) and the monitor's own connect check; nothing watches the event loop. A driver call, a compile or a deadlock that freezes the projector leaves a log whose last line is an ordinary `perf:` line.
- **Work:** Left: the stall minidump is Windows only (elsewhere the app writes the `.txt`); a Linux or macOS dump is not built.
- **Acceptance:** a `STROBE_FAULT=hang@120` drill writes the stall line and a `stall-*.dmp` within about 12 s; a unit test of the stall state machine in the style of `recovery.rs`.

### R-14 `--diagnose` sees native GL, audio, displays and MIDI, and survives a bad driver
- **Status:** Done (#256, #279, #285, D900, D955, 2026-12-18; T480 2026-12-19; review 2026-12-18): `--diagnose` is saved before the first probe and after each; headless GL, the display list, MIDI ports and the ANGLE window run in child processes (`--diagnose-probe <name>`, hidden) killed at 8 s with a `timed out` row; there are `gl.native`, `display` and `midi.input/output` rows and the audio inputs, and a real run on LIGHTNING takes 2 s. A test ends a hanging child at its deadline and saves the report whole. The Windows package step that twice reported `strobe --diagnose` still running after 60 s was fixed in #285 (a probe's leftover process held the output pipe); master's `windows` job has been green since (run 50579786573, ff24c30e). **T480 (UHD 620, build dbfaa4b1, 2026-12-19):** `--diagnose` names the native desktop GL 3.3 core context on Intel UHD 620, and ANGLE m159-a7c66904 with all four files matching, loaded on D3D11.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-app/src/diagnose.rs` `gl_rows` probes headless EGL only, and its own note says a WGL-only driver is invisible to it; `report()` has no audio, display or MIDI rows though the module docs promise the audio device; `run()` saves once at the end, and `main.rs` runs it before the crash monitor starts, so a hang or crash in a probe leaves no file.
- **Work:** none left.
- **Acceptance:** a unit test on the row builder; a test that a probe child killed at its deadline yields a "timed out" row and the file is still written; on the T480 the report names the native GL 3.3 context.

### R-15 Helper runs do not rotate the show's logs
- **Status:** Done (#256, D899, 2026-12-18; review 2026-12-18). `init_as(Role)`: helper runs (`--screenshot`, `--diagnose`, list flags, the generate worker, `--watch-perf`, `--make-remote-trust`) log to `logs/helper-<role>-*.log` with their own rotation of five, never prune show logs or crash files and start no system probe.
- **Priority and effort:** P2, S.
- **Evidence:** `main.rs` calls `strobe_diag::init()` before the command line is parsed, so each Generate controls worker (`generate.rs` spawns the app's own exe), `--screenshot`, `--diagnose`, `--watch-perf` and the list flags opens a session log, prunes to `KEEP_LOGS = 10`, prunes crash files and starts the PowerShell system probe. Ten helper runs during a show evict the show's own log (D397 counts on ten being enough).
- **Work:** none left.
- **Acceptance:** a `strobe-diag` test that fifteen helper inits leave ten show logs untouched and start no system probe.

### R-16 The session log says what the machine was and when it hitched
- **Status:** Done (#256, #279, D956, 2026-12-18; T480 2026-12-19; review 2026-12-18): a `system:` line when the probe finishes; a rate-limited `hitch:` line; working set, private bytes and handle count on the `perf:` line; a `displays:` line at start and on change (`strobe_diag::displays`) and an `audio:` line naming the capturable devices and the defaults. **T480 logs (build dbfaa4b1, 2026-12-19):** the 22-scene `g08` playlist run (125 s) logged the system line, the GL backend, the displays and the audio devices, with 15 `hitch:` lines (worst 628 ms) all in the first 8 s during the precompile (G-08); the 30-minute soak log `strobe-20261219-231317-7292.log` carries the memory fields on every minute (working set 216 MiB, private 120 MiB flat, handles 682 to 672).
- **Priority and effort:** P2, M (three small parts).
- **Evidence:** `system::info()` reaches only `--diagnose` and crash reports; the session log has the build line alone, never the OS, CPU, RAM, the display list with sizes, rates and scale, or a scale-factor change. The minute `perf:` line (`stats.rs`) has a worst gap and late counts with no time and no cause. Nothing samples process memory or handles, which R-02's work had to do from outside.
- **Work:** none left.
- **Acceptance:** unit tests for the display description and its change detection, the hitch limiter (a burst of 100 gaps gives one line and a count) and the memory sample's formatting; a T480 log showing all three.

### R-17 A support bundle, and the logs one click away
- **Status:** Done (#256, #279, D900, D956, 2026-12-18; review 2026-12-18). `strobe_diag::bundle` (a pure plan and redaction, size caps, a dependency-free stored zip), a Support card in Diagnostics, palette entries Open logs folder, Open crash reports folder and Export support bundle (never with a minidump), and an unclean-start notice that names the newest report file. Limit: a fast restart can start before the crash monitor has renamed its report into place, so the name is best effort.
- **Priority and effort:** P2, L.
- **Evidence:** `ui/diagnostics.rs` has status cards, the Needs-work list and a console, with no action that opens the logs or crash folder, shows the latest report or exports anything. `docs/DEBUGGING.md` says reports hold the user name in paths and paired phones' LAN addresses.
- **Work:** none left.
- **Acceptance:** unit tests for the redaction (user paths, addresses, `key=`), that no `.dmp` is included unless asked, and that no file passes the size cap.

### R-18 An older build keeps a newer settings file's version
- **Status:** Done (#256, 2026-12-18; review 2026-12-18). A newer settings file keeps its version and a warning says so.
- **Priority and effort:** P3, S.
- **Evidence:** `prefs.rs` `migrate` ends with `self.version = VERSION` whatever the file said; the test that loads `version = 9` checks only that unknown keys survive (D780). After a rollback saves the file, the newer build runs its migrations again over migrated data.
- **Work:** none left.
- **Acceptance:** a `prefs.rs` round trip: version 9 in, version 9 out.

### R-19 Release hygiene: protected tags, an ageing ANGLE pin, an update notice
- **Status:** Done (#270, #283, #284, #309, D934, D972, D973, D1001, 2026-12-18 to 2026-12-20; review 2026-12-18): the `v*` tag ruleset is applied (`gh api repos/lnorton89/strobe/rulesets` lists `release tags`, id 29959192, active, beside `master`); `scripts/check-angle-pin.sh 159 170` exits 1 with the ANGLE-is-behind error and `159 160.0.1` exits 0 (run on LIGHTNING, 2026-12-20); the pin is ANGLE built from Google's source at M159 (#283, #284; `--diagnose` on the T480 names `m159-a7c66904`), compared by Chromium milestone in the weekly job; `strobe --check-for-updates` is the one opt-in update notice (#309, D1001, run live on LIGHTNING).
- **Priority and effort:** P3, S each.
- **Evidence:** the repository has one ruleset, for the default branch; `v*` tags can be moved or deleted, and `release.yml` relies on policy plus its SHA check. `scheduled.yml`'s native-pin job only writes a notice when a newer release of the same Electron major exists, and nothing fires when the pinned major leaves support, though imported shaders go through that ANGLE. No update check or version notice exists, and no decision says why not.
- **Work:** none left.
- **Acceptance:** `gh api repos/<owner>/<repo>/rulesets` lists the tag ruleset; the workflow fails on a fake old pin; the decision exists.

### R-20 Quitting mid-show asks first
- **Status:** Done (#253, D881, 2026-12-18; review 2026-12-18). Close asks once (`ui::guard`) when the output is shown, a playlist runs or anything is unsaved (Ctrl+Q and `--venue` stay immediate); while another Strobe controls this one the title bar has no window buttons and `host::window_commands_allowed` drops viewport commands; Esc in the output does nothing and Shift+Esc or F11 leaves fullscreen. Shell tests and `output_escape_leaves_fullscreen` cover it.
- **Priority and effort:** P1, S.
- **Evidence:** the title bar's close button pushes `Action::Quit` (`ui/chrome.rs`), `app.rs` sets `self.quit` with no check, and `CloseRequested` on the control window exits; nothing looks at a running show, a visible output, `playlist_ui.dirty` or an unsaved Editor document. A desktop controller sees the same drawn button (D870), and D275 accepts that it can quit the host; a controller's Minimise also leaves it on a paused picture with no way back. In the output window Esc leaves fullscreen before command dispatch, so a stray Esc drops the projector to a window.
- **Work:** none left.
- **Acceptance:** tests that `Action::Quit` with a dirty playlist or a running show raises the confirmation, that a remote pass yields no viewport command, and an `output_key` test for Esc.

### R-21 The output is paced even when the driver ignores vsync
- **Status:** Done (#253, D881, 2026-12-18; review 2026-12-18). `pacing::SwapPacer` takes the median of 120 swap intervals; under 0.6 of the display period the shown window is paced like a hidden one, logged once and re-checked each minute. Unit tests cover the 6.9 ms against 16.7 ms decision and the re-check.
- **Priority and effort:** P2, S.
- **Evidence:** `app.rs` sets `vsync = true` whenever `set_swap_interval` returns `Ok`, then re-requests a shown output's redraw every `OUTPUT_PERIOD` (6.9 ms) and relies on the swap to block. A control-panel "vertical sync off", or a compositor that does not block, returns `Ok` and renders at up to 144 fps on a 60 Hz projector: more than twice the GPU work and heat on an old laptop, with zero missed refreshes reported.
- **Work:** none left in code. The acceptance's run with the driver's vsync forced off, whose `perf:` lines show the display's rate, has not been done.
- **Acceptance:** a unit test of the pacing decision with 6.9 ms intervals against a 16.7 ms budget; a run with the driver's vsync forced off whose `perf:` lines show the display's rate.

### R-22 A reset while a scene is being prepared
- **Status:** Done (D1060 to D1064, #327; D1113, #343; T480 2026-12-20). A lost context is blamed on the scene being prepared before the one playing; one unexplained loss only keeps the scene out of background preparation, a guilty or second one quarantines it, an innocent one blames nobody, and three losses (or two innocent resets) during preparation stop it for the run. Each path was driven on the RX 580 with the fault injector.
- **Priority and effort:** P1, S.
- **Evidence:** the playing scene used to take the blame and be dropped, and the library's preparation started over and met the same scene again. A T480 development build showed a reset about every 22 s.
- **T480 (2026-12-20, master fa9c0a08, `hardware/T480.md`):** the library prerender with `STROBE_FAULT=lose-context-preparing:03-kaleido-tunnel` behaves as built: `=guilty` gives one `phase=blame` line, quarantines the scene and the other five are ready in 2.9 s; no status gives one `phase=blame` line without quarantine and the rest are ready in 2.7 s; `=innocent` blames nobody and the second innocent reset stops background preparation for the run. The driver reports a real hang (six on the T480, a link worker's warm-up draw, G-15) as `unknown context reset`, never guilty or innocent.
- **T480 with a scene playing, the thumbnail pass and a playlist (2026-12-20, the link helper's branch at 508ac18e, `hardware/T480.md`):** with a scene playing and with the thumbnail pass the three statuses behave as built and the playing scene comes back after every reset (265 to 342 ms). A playlist's precompile with `=guilty` or no status ends with the scene quarantined and its cue skipped while the rest play. **With `=innocent` it does not end:** the second innocent reset stops background preparation, but a playlist's precompile is not background, so every recovery loads the playlist again, compiles the scene again and is reset again, until four rebuilds within 60 s stop Strobe ("The graphics context was lost and could not be recovered") before any cue has played.
- **T480 with the playlist fix (#343 at e052bc17, D1113, `hardware/T480.md`):** a playlist's precompile with `=innocent` now ends after two losses ("the precompile ends here"), the show starts at cue 1, the other cues play, and the scene's cue is passed over with words that blame another program, not the scene, which is not quarantined; `=guilty` and no status quarantine it as before. `--scene` on that scene at start-up leaves Strobe usable (black, then the next scene loads); asked for by hand behind a playing scene the output comes back after every loss; a run without the fault on the same data folder plays the scene again, so nothing is saved. Note: a scene left out for the run still loads when asked for by hand, which costs another reset each time.
- **Work:** Done in D1113 (2026-12-20): the same scene in preparation at two losses in a run is left out for the run, whatever the status, on every path (a playlist's precompile, a cue's turn, a scene asked for by hand, a staged cue, the start-up scene, the thumbnail pass); a playlist's precompile ends with the background work; the scene's cue says the driver blamed another program, not the scene. Not blamed, not quarantined, nothing saved. Driven on the RX 580 (`hardware/AMD.md`). T480 checked, closed.
- **Back to the last scene (2026-12-20, D1114):** when a recovery does not load the playing scene again (left out, quarantined or blamed), the scene on the output before it comes back, with its controls, one step; black when there is none (start-up scene, restored session), a playlist decides for itself. Driven on the RX 580 (`hardware/AMD.md`); the T480 is left.
- **Which scene was it (2026-12-20, D1115, D1116, reopened and closed again):** the T480 showed 06 blamed for 03's loss (05 and 06 were compiled before the loss was seen), leaving out the wrong scene and costing the whole rebuild budget. Now the suspects are every scene prepared since the status was last read healthy; several suspects blame nobody and preparation goes one scene at a time; a scene alone at the next loss counts the earlier loss too. A scene stays a suspect until a fence says the GPU finished its work and a healthy status read followed (a late hang, review of #349). The status is read after each preparation; `STROBE_FAULT` has `late<N>`, `after<ms>` and `unknown`. The playlist's recovery says it is loading again. Driven on the RX 580 for the three statuses, at once and late (`hardware/AMD.md`). Left: the same on the T480.
- **Words (2026-12-20, D1120):** a scene quarantined or left out after a lost context is no longer called a compile failure or a hang: the cue, the row, the notices and the summary say it was set aside after the graphics context was lost while it was prepared, counted apart from the scenes that failed to compile; "hung the GPU" is kept for a real hang of an earlier run. A debug line names the suspects a healthy status read clears, with their fence times.
- **A hang while playing (2026-12-20, D1125):** the T480 showed a real hang of cue 1 right after a precompile blamed on nobody (the three prepared scenes were still suspects, a hung loop never polls) and the scene loaded again to hang again, then left out as "lost while being prepared". Now what was prepared is settled (fences polled, status read, at most 4 ms) before a show's first cue and a hand load draw at full size; a loss with nothing left in flight is the playing scene's in a playlist too, and a scene set aside says it was playing. The T480 ran the fix (de75b5af): the stuck prime is the one blamed and quarantined at the first loss, one loss, no second, a 1.95 s freeze. Open: showing the control window took 487 to 500 ms on three T480 recoveries (3 to 8 ms at start-up and on the RX 580); nothing of ours waits there, so it is logged by name when it passes 100 ms (D1127) and the cause is Windows'.
- **Acceptance:** on the T480 the log has one `phase=blame` line per faulty scene, the playing scene stays loaded, and preparing stops after three losses, or after two innocent resets, a playlist's precompile ending with it.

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
- **Status:** In progress. Narrow windows fixed (D260), and re-checked on the T480 (Task 38): BLACKOUT is visible at every size, no text overlaps, and the one leftover (the rail's SET entry half under the transport at 1024x640) is fixed. The T480's resize run (Task 35) had found the Controls pane over BLACKOUT, the toolbar and title bar overlapping, and the portrait transport drawn over itself. All of it reproduces and is fixed headless at the same logical sizes. Two tests now hold at every size in every state: `the_layout_holds_at_size_NN` (a test for each size, D1136) and `the_layout_holds_at_size_NN`. `STROBE_UI_SHOTS` paints every state as PNGs without a window. On the T480 (2026-12-17, [T480.md](hardware/T480.md#u-06-and-u-09-by-hand-2026-12-17-commit-b50a4a8)): snap, title-bar drag, maximise over the taskbar and DPI changes while running all pass, and the UI costs 1.02 ms of layout a pass. Left: a second monitor and its removal; GNOME Wayland.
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

### U-12 Show keys work after a library search, and chords work while typing
- **Status:** Done (#255, D885, 2026-12-18; review 2026-12-18). Enter that loads a scene no longer takes the focus back and the query stays; `commands::dispatch_while_typing` lets chords with the command modifier through a text field except Ctrl+A, C, V, X, Z and Y; blackout has Ctrl+Shift+B (`CommandId::typing_chord`), shown on its row in Settings > Keyboard. Shell tests cover B, Space, the arrows and Ctrl+K after a search, and the chords from inside a text field.
- **Priority and effort:** P1, S.
- **Evidence:** `ui/browser.rs` `search_keys` loads the scene on Enter and then calls `response.request_focus()`, so the search field keeps the keyboard; `commands.rs` `dispatch_with` returns `None` for every command while a text field or a modal has focus, Ctrl chords included. After Ctrl+F, a name and Enter, B types a "b" into the search (and re-filters the library) instead of blacking out, and Space, T, the arrows and Ctrl+K do nothing, with nothing on screen saying why. D134's test stops at the Enter.
- **Work:** none left.
- **Acceptance:** shell tests: focus the search, Enter, press B, expect `SetBlackout(true)`; Ctrl+K opens the palette while the search has focus; the blackout chord fires from inside a text field.

### U-13 The cue keys work after a click on a slider or a card
- **Status:** Done (#255, #280, #295, D885, D971, D1090, D1091, 2026-12-20). A real window on LIGHTNING (Windows 10, RX 580) shows a click on a button, a drag or tap on a value bar and a click on a library card all leave Right, Left and Space with the cue commands, with `keys::surrender_pointer_focus` compiled out as well, so it is a guard and no failure was reproduced; a tap on a bar opens its number entry, which keeps the keys as a text field should. Tab onto a widget keeps the key and the notice appears (picture: `docs/images/key-hint/key-hint.png`); the hint's rules are in D1090: once per focused widget, never while typing or in a modal, gone as soon as the focus is. The Esc it names now only gives the keys back (before, it also closed the view).
- **Priority and effort:** P1, M.
- **Evidence:** `commands.rs` `yields_to_focused_widget` is true for Next, Previous, Hold and Skip section, and `ui/keys.rs` sets `focus.widget` from `egui_wants_keyboard_input()`. D134 recorded this for sliders and the one remedy is that a click on the preview surrenders the focus (`ui/perform.rs`). No test clicks a slider or a card and then presses Right.
- **Work:** none left. The deck fader (the one `egui::Slider`) was staged too: a click on it left Right with the cue commands. One Esc now does one thing, the innermost: out of a number entry, a text field or a select list it no longer also closes the view (D1090). A GL window cannot be captured with `PrintWindow`, so the real-window runs were read from the session log and the window's accessibility tree.
- **Acceptance:** a shell test: click a slider, press Right, expect `NextScene`; the Tab walk tests (`tab_walks_every_view_and_each_stop_is_named_and_ringed`) still pass.

### U-14 Blackout is unmistakable in every view
- **Status:** Done (#261, D902, 2026-12-18; review 2026-12-18). A danger-coloured Blackout chip in the title bar (`ui/chrome.rs` `health()`), and the preview dimmed under its border with an OUTPUT DARK label (`ui/perform.rs`).
- **Priority and effort:** P1, S.
- **Evidence:** with `--blackout` at 1366x768 the only signs are the transport button turning solid red ("BLACKOUT ON", about 130x36 px) and a thin red frame with a small pill on the preview, which still shows the full bright picture; the title bar still reads "Output hidden" and has no blackout chip. From two metres the control window looks live.
- **Work:** none left.
- **Acceptance:** a shell test that with blackout on the title bar paints the chip and the preview is drawn dimmed, at every size `the_layout_holds_at_size_NN` (a test for each size, D1136) covers.

### U-15 Hint text and Daylight's chips reach 4.5:1
- **Status:** Done (#261, D902, 2026-12-18; review 2026-12-18). `text_faint` is derived to read at 4.5:1 on app, panel, raised, hover and selection in every theme, Daylight's accent and warning are darkened so chip text passes, and new theme tests assert both.
- **Priority and effort:** P1, S.
- **Evidence:** `palette.rs` derives `text_faint` as `text_muted` mixed 42% into the panel, and the theme tests check only `text` and `text_muted`. Measured: the status-bar hint 3.65:1, the library card's source tag 3.02:1, the empty macro strip's hint 3.33:1, the command palette's category tags and footer about 1.8:1, and the same status bar on Daylight 2.39:1. On Daylight the "Show output" chip's text is 3.72:1 and the title bar's fps meter nearly vanishes. High contrast passes (4.9 to 5.3:1).
- **Work:** none left.
- **Acceptance:** the theme tests assert `text_faint` and chip text at 4.5:1 or more on each surface in each theme (the loop `every_text_role_reads_on_its_container_in_every_theme` uses).

### U-16 A stray click or a browser import does not end a running playlist
- **Status:** Done (#253, #280, D881, D969, 2026-12-18; review 2026-12-18). A card click, a preview "Load this scene" and a palette load ask once while a show is loaded, with Preview as the cancel button; MIDI, OSC, LAN and cues stay immediate. A setting (`hand_load_asks`) brings back the old hand-load behaviour, and a fav slot of another scene asks. An import that finishes while a show is loaded or a scene is live only adds the scene and posts a notice with Play. Shell tests cover the card click, `import_loads_scene` and the fav slot.
- **Priority and effort:** P1, S.
- **Evidence:** `app.rs` `load_from` calls `unload_show("a scene was loaded by hand")` with no question. One click on a library card (the default main view, D291), a fav slot, a palette "Load", and any single finished import, "Send to Strobe" from a browser tab included (`drain_imports` calls `show_imported`), all go through it. The only sign is a 12-second notice, and getting back means reopening the playlist and its whole precompile.
- **Work:** none left.
- **Acceptance:** shell tests that a card click with a show loaded raises the confirmation and no `Action::Load`; an app test that a listener import with a show loaded leaves `stack.show` and the live session unchanged and the library one longer.

### U-17 Opening or unloading a playlist asks before it discards edits
- **Status:** Built (#253, #280, D881, D969, 2026-12-18; review 2026-12-18; checked against the code 2026-12-20): Unload, Open (a typed path), the Browse dialog and the Recent list ask over a running or edited playlist; the playlist being opened compiles behind the one playing (`Incoming`, `compile_incoming_step`) and takes over when ready. A unit test (`opening_a_playlist_asks_only_when_something_would_be_lost`) covers the asking.
- **Priority and effort:** P2, M.
- **Evidence:** `load_playlist` runs `drop_show()` and then clears `dirty`; Unload in `ui/playlist.rs` is one click beside Save. The Unsaved chip is the only warning (D213 protects only against an external file change), and the old show is dropped before the new one has compiled.
- **Work:** Nothing left in code (checked 2026-12-20: `ui/guard.rs`, `App::compile_incoming_step` and `App::commit_incoming` exist, as do both tests named here). Left: a look at the changeover in a real window on the T480 (a machine and a person); `App::commit_incoming` has no test of its own. The second acceptance test is written: `show.rs`'s `a_staged_playlist_compiles_behind_the_old_show_whose_picture_stays_up_until_it_starts` drives a held incoming `Show` (`hold_start`, `compiled`, `start_now`) beside a playing old one on the headless rig, reads the picture every step and requires the old red until `start_now`, then only old or new, never black, with no compile at the swap, in both dialects. It runs first on CI's Linux job (it skips on LIGHTNING). What no test covers is `App::commit_incoming` itself (the `App` cannot be built headless): its `drop_show` and `start_now` calls are the code under the test's two steps.
- **Acceptance:** tests that `LoadPlaylist` and Unload with `dirty` raise the confirmation, and that the old show's picture is presented until the new show is ready.

### U-18 A fade for hand loads and for blackout
- **Status:** Done (#275, D948, 2026-12-18; review 2026-12-18). Settings > Output > Changes: Manual change (cut, crossfade, fade through black) and a Blackout fade length (default 0, so nothing changes); `blackout_fade_on` and `blackout_fade_off` commands. A hand load keeps the old scene rendering and mixes it through the compositor; the blackout dims the output window through a second post stage, so the preview is not dimmed. Render tests: `post.rs` `a_mid_fade_frame_lies_between_the_scene_and_black`, `share.rs` for the shared frame, and the compositor tests. A hand load was not driven live in a real window.
- **Priority and effort:** P2, L.
- **Evidence:** `load_from` and `install` cut; blackout is a hard clear after the post stage (D181). `strobe-playlist`'s `TransitionKind` (cut, crossfade, fade through black, shader) and the compositor exist but only the show clock drives them. The only fades by hand are the `master` meta fader and a cue's transition.
- **Work:** none left (a look at a live hand-load fade on a real window is an owner check).
- **Acceptance:** a render test of a mid-transition frame for a hand load (the style of `strobe-gfx/tests/compositor.rs`); a unit test of the blackout ramp and a render test that a mid-fade frame lies between the scene and black.

### U-19 Learn from the control itself, visibly, and no one-click mapping delete
- **Status:** Done (#266, #269, D922, D928, 2026-12-18; review 2026-12-18). "Map to MIDI or OSC" in a control's menu arms learn for that control; a LEARNING chip in the title bar in every view; learn ends after 20 s, on Esc, on a scene change or when MAP is left (`shell::show` runs `map::guard_learn` every frame); a mapping's delete asks twice, as a macro's does.
- **Priority and effort:** P1, M.
- **Evidence:** a control row's menu (`ui/controls.rs` `row_menu`) offers only Reset and Pin as a macro; mapping a slider means the Mappings view, Add, a kind, the control's name, Learn, the knob, and back. An armed Learn shows only inside `ui/map.rs`, never times out, and is not cancelled by leaving the pane, Esc or a scene change, so the next controller touch binds silently, and mappings are not driven meanwhile. A mapping's X (`ui/map.rs`) removes it at once, beside Learn, with its range, curve, invert and takeover; macros got two presses in #236.
- **Work:** none left.
- **Acceptance:** tests that the menu item arms the control's name, that `armed()` is `None` after the pane closes or the time passes, a shell test for the chip, and a delete test in the style of the macro delete tests.

### U-20 A safety net for a look: undo, a modified mark, a backup on Replace
- **Status:** Done (#269, #280, D931, D968, 2026-12-18; review 2026-12-18). A ring of five control states with a Controls row (changed count, Reset all, Randomise all, Undo); Ctrl+Z undoes the controls, a preset or fav recall and, with none left, the scene a hand load replaced; the active preset shows a dot and a Revert button (`ui/side.rs`) while the controls are off its look; Replace keeps the old file as `<name>.json.bak` (`strobe-scene/src/preset.rs`).
- **Priority and effort:** P2, M.
- **Evidence:** a group's Default and Random (`ui/inspector.rs`) change the bank at once from 20 pt buttons with no undo; a preset's Replace overwrites the file with no copy kept; `active_preset` stays set after the controls move, so nothing says "modified"; a fav slot stores the scene and a preset's name, not the tweaks; there is no Reset all or Randomise all in the UI or the palette.
- **Work:** none left.
- **Acceptance:** a session test that Random then Undo restores the bank bit for bit; a preset test that Replace leaves the previous file's contents recoverable.

### U-21 A filter for the Controls view
- **Status:** Done (#266, #275, D923, D949, 2026-12-18; review 2026-12-18). A name filter for scenes with eight or more controls, a Changed toggle in the Controls row, and Ctrl+F focuses the filter from the Controls view.
- **Priority and effort:** P2, M.
- **Evidence:** `ui/inspector.rs`, `ui/controls.rs` and `control_layout.rs` have no search; a scene with forty controls in eight groups is found by scrolling and collapsing.
- **Work:** none left.
- **Acceptance:** a `control_layout` unit test that a query keeps only matching items and their sections; a shell test that Ctrl+F in Controls focuses it.

### U-22 Next and Previous follow what the browser shows
- **Status:** Done (#269, D928, 2026-12-18; review 2026-12-18). Next and Previous follow the browser's order, search and filter when no playlist runs, and the strip says "as listed". The "Step through" choice the Work line imagined was not built: the browser's own view is the choice.
- **Priority and effort:** P3, M.
- **Evidence:** with no playlist, `step_scene` walks `library.entries` in library order whatever the browser's sort, search or favourites-only says (D135); the transport says "NEXT (library order)".
- **Work:** none left.
- **Acceptance:** an app test that with favourites only, Next lands on the next favourite.

### U-23 Cues from the keyboard and the palette, and the palette's missing targets
- **Status:** Done (#267, #269, #280, D925, D929, D970, 2026-12-18; review 2026-12-18). The palette lists Jump to cue N, Recall fav N, Reset and Randomise, Save preset, "Play next" (a clock command: queues a cue without cutting; also on the cue row menu) and the macros (they open MAP on them), and finds scenes by author and tag; Enter on a focused cue row jumps; +30 s is on the transport while a show is loaded; New playlist from favourites or from the search is in the palette.
- **Priority and effort:** P2, M.
- **Evidence:** only a double click on a cue row pushes `JumpToCue` (`ui/playlist.rs`); Enter on a focused row selects. +30 s, Restart and Skip section are buttons on the Playlist pane alone; the transport has Previous, Hold and Next. The palette's `Target` has commands, panes, layouts, scenes and presets, but no cue, fav slot, macro, Reset, Randomise or Save preset (UI_DESIGN section 25 lists them), and matches scenes on the title only while the library search also reads author and tags.
- **Work:** none left.
- **Acceptance:** a Tab walk plus Enter that yields `JumpToCue`; palette rank tests for a cue and a tagged scene.

### U-24 Warnings stay until seen
- **Status:** Done (#253, #280, D881, D971, 2026-12-18; review 2026-12-18). `warnings::Warnings` records every `say` and the context-rebuilt notice, the title bar shows "N warnings" until clicked, and a history of 30 is kept; the playlist's own notices (a resume, a refused resume, a skipped cue, and "Nothing in ... can play") are wired and stay until seen.
- **Priority and effort:** P1, M.
- **Evidence:** `app.rs` keeps one notice for 12 seconds (`NOTICE_SECONDS`) and `say` overwrites it, so "Saved" replaces a warning. In `show/run.rs` a skipped cue only logs, a resumed or refused resume only logs (the show silently starts at cue 1 when the playlist's cue order, scenes or enabled flags changed since the last run), and a playlist whose every scene failed says it "has ended". The per-scene failures do reach the failure store and the library row.
- **Work:** none left.
- **Acceptance:** tests that a failed cue raises an indicator that outlives 12 s and a second notice; `tests/show.rs` cases for the notice after a good and a refused resume and for a playlist with every scene missing.

### U-25 An interface size setting
- **Status:** Done (#275, D947, 2026-12-18; review 2026-12-18). Settings > Appearance "Interface size" (80 to 150%), one setting with egui's Ctrl+= and Ctrl+-, saved; the transport captions come from the theme; the at-any-size shell tests also run at 125% and 150%.
- **Priority and effort:** P2, M.
- **Evidence:** `ui/theme.rs` fixes the text sizes per density, `ui/transport.rs` draws the NOW and NEXT captions at a literal 10 pt, and no setting drives the zoom factor. On a 13-inch laptop in a dark booth the readouts cannot be enlarged.
- **Work:** none left.
- **Acceptance:** the at-any-size shell tests (`the_layout_holds_at_size_NN` (a test for each size, D1136), `the_layout_holds_at_size_NN`) pass at 125% and 150%.

### U-26 The side panel keeps six controls in view at 1366x768
- **Status:** Done (#266, D924, 2026-12-18; review 2026-12-18). A short side panel gives the preview less room and folds the FAV row into Presets; the FAV-in-reach shell test now expects the fold below 1080p.
- **Priority and effort:** P2, M.
- **Evidence:** at 1366x768 with the Library open, the side panel's preview (366x206), transport and FAV row take about 400 px, leaving the Controls tab about 230 px: two rows and a cut third, with a scrollbar. UI_DESIGN says the essentials never scroll.
- **Work:** none left.
- **Acceptance:** a shell test at 1366x768 with the Library open asserting at least six control rows fit the side Controls body.

### U-27 Settings rows speak one grammar
- **Status:** Done (#261, #275, D902, D950, 2026-12-18; review 2026-12-18). Settings > Remote's fields share the 220 px width; settings sliders are value bars; a pill that only repeats On/Off/Shown/Hidden is dropped; Appearance has its own icon; the Reduce motion hint no longer names an environment variable.
- **Priority and effort:** P3, S.
- **Evidence:** Settings > Audio's Reactivity and Audio speed sliders are the library's pill, gap and marker with a small dim value, where the Controls pane uses value bars. Settings > Remote's text fields are three widths (about 200, 200 and 100 px against Output's 220) and the Address placeholder is cut off. On Remote, Projectors, Mappings and Output a status pill with an info icon repeats what the switch beside it already says. Appearance uses the Presets tab's star icon, and its Reduce motion hint names an environment variable.
- **Work:** none left.
- **Acceptance:** the layout test that a field's right edge equals a dropdown's, extended to Remote; a shell test that a plain on/off row paints no pill; a painted-pixel test that a settings slider's fill reaches its marker.

### U-28 Empty states offer the next step, and show no phantom scrollbar
- **Status:** Done (#266, D924, 2026-12-18; review 2026-12-18). An Open library button on the empty Controls page, and the no-controls block no longer pushes the output controls under a blank viewport.
- **Priority and effort:** P3, S.
- **Evidence:** with no scene, the Controls page is an 840x560 card holding one 12 px sentence and no button, and the same "No scene playing" appears in four places. With a scene that has no controls, the pane shows a scrollbar thumb over the top 45% of its track beside empty content (`ui/inspector.rs`'s empty state).
- **Work:** none left.
- **Acceptance:** shell tests that the empty Controls page paints a button whose click opens the Library, and that a scene without controls gives content no taller than its viewport.

### U-29 The cue list and the time readout can be read from a metre away
- **Status:** Done (#267, #275, D926, D949, 2026-12-18; review 2026-12-18). A caption (SCENE TIME, REMAINING, ELAPSED, STARTS IN) over the transport time; cue rows are two lines with 12 pt meta and right-aligned length and clock columns; a NEXT chip on the library card the transport's NEXT slot names.
- **Priority and effort:** P3, M.
- **Evidence:** a cue row is one line of about 11 px text with three time formats and no headers ("at 9:38 · 1:30 · fade-through-black 0:02 · Afternoon · 09:09:37"), the same size at 1920x1080; the list scrolls to NOW so the first cues sit above the fold behind "Disabled cues". The transport's time has no caption and its sign switches meaning (`-` remaining, `+` elapsed). A library card is marked PLAYING, but the card the NEXT slot names is not marked.
- **Work:** none left.
- **Acceptance:** shell tests that cue meta text is at least 12 pt at 1920x1080, a unit test of the caption per cue kind, and a card painting test for NEXT.

### U-30 The renderer line can be read whole and copied
- **Status:** Done (#275, D947, 2026-12-18; review 2026-12-18). Diagnostics' fact rows wrap instead of cutting the renderer string, and "Copy system info" in Support copies it.
- **Priority and effort:** P3, S.
- **Evidence:** Diagnostics' Backend row is cut at the card's edge at 1366x768 and in Compact, losing the driver version a bug report needs.
- **Work:** none left.
- **Acceptance:** a test that the full renderer string is reachable from the row and that Copy puts it on the clipboard.

### U-31 Several scenes at once into a playlist, and fav slots that ask before overwriting
- **Status:** Done (#267, #269, #280, D927, D930, D970, 2026-12-18; review 2026-12-18). A filled fav slot asks (a second press of the same slot stores) before Store replaces it, and the Stored notice has Undo; Ctrl/Shift multi-select in the browser with "Add N scenes to playlist" and "New playlist from these"; New playlist from the favourites or from the search.
- **Priority and effort:** P3, M.
- **Evidence:** `ui/browser.rs` holds one `selected` scene and a drag carries one; Generate's pool is typed text. A click on an empty fav slot stores at once, and "Store the playing scene here" overwrites a filled slot with no question (`ui/presets.rs`).
- **Work:** none left.
- **Acceptance:** shell tests that a multi-select plus Add yields N insert edits, and that overwriting a filled slot needs a second press.

### U-32 A second live slot: stage the next look, then mix it in
- **Status:** Done (D974, #282, #298, 2026-12-18 to 2026-12-19; a feature). A scene staged in the preview shows as a STAGED strip under Perform's live picture, with a LIVE-to-STAGED fader that mixes it into the output through the compositor, Take (over the manual change length, installing the already-compiled session), Eject, the commands `stage_next`, `take_staged` and `eject_staged`, and the fader as a MIDI-learnable mapping target and the OSC address `/strobe/deck/mix`. Staging never unloads a playlist; U-33 and U-34 (#298) are built. Acceptance: the compositor mix at 0.5 and the staged-over-a-playing-show tests ran in CI's Linux lane (master is green) and locally on #298; the deck's cost is measured: RX 580 1080p `09` over `05` +0.75 ms native and +1.32 ms ANGLE (#298), T480 720p mix 0.5 `09`+`05` 18.59 to 21.07 ms native (+2.48) and 18.74 to 21.81 ANGLE (+3.07, p95 26.2), the cheap pair `02`+`03` +0.82 and +0.87 (T480, 141c8812; BENCHMARKS.md). The deck costs about the staged scene's own frame plus the mix. Not measured: an HD 4000 (no such machine here), and not an acceptance point.
- **Priority and effort:** P3, L.
- **Evidence:** the only way to try a scene on the output is to take it live; the browser's preview is a small separate player that cannot be tweaked or sent. The compositor already mixes two scenes during a playlist transition.
- **Work:** none left; U-33 and U-34 are Done.
- **Acceptance:** a compositor render test with a staged session at fader 0.5; an app test that staging does not unload the show.

### U-33 The staged scene mixed in over a running playlist
- **Status:** Done (#298, D975, D977, 2026-12-19): a second compositor target, built when a scene is staged over a show so the first fader move compiles nothing and kept shrunk at 0, mixes whatever the output shows (the show's scene or its mid-transition mix) with the staged scene; Take holds the staged scene over the show, which stays loaded, on its cue and running, and Eject or the fader returns to it. Tests: the mix over a mid-transition show, hold at 1 with the show still ready, engaging the deck compiles nothing (render and show tests; CI's Linux lane is green on master).
- **Priority and effort:** P3, M.
- **Evidence:** the fader is off while a playlist is loaded, because the live picture is then the show's, mid-transition at times, and the compositor is the show's. Take over a playlist is a hand load that stops it (D150).
- **Work:** a second compositor target for the deck's mix, fed by whatever the output shows (the show's frame or its own mix), so the fader works over a running show and Take hands the output to the staged scene without ending the playlist, or pauses it by choice.
- **Acceptance:** a render test of the mix over a show mid-transition; an app test that the playlist is still loaded and on its cue after a Take, if that is the chosen rule.

### U-34 The staged scene has its own controls
- **Status:** Done (#298, D976, 2026-12-19): a Controls toggle on the deck strip points the Controls pane at the staged session's bank; mappings, macros, meta controls, pins, learn, reload and generate stay on the live scene, and Take installs the same session, so values set while staged persist. Tests: a shell test that the staged pane writes its own bank, and an app test that a staged value is kept after Take. The toggle itself was checked by tests only (no CLI to flip it for a screenshot).
- **Priority and effort:** P3, M.
- **Evidence:** the Controls view, the macros and the mappings act on the live session only, so a staged scene cannot be tweaked before it is taken; it plays with its defaults.
- **Work:** a way to point the controls pane at the staged session (a toggle on the strip), with mappings and macros staying on the live scene until it is taken.
- **Acceptance:** a shell test that the pane shows the staged scene's controls and writes to its bank, and an app test that a value set on the staged scene is still set after Take.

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
  - Run on the T480's ANGLE (2026-10-27, Tasks 47-48): the library 17/17 on ANGLE-D3D11 and ANGLE-Vulkan, and Synesthesia's 88 installed scenes 88/88 in the GLES dialect on ANGLE-D3D11. **LIGHTNING, 2026-12-20 (`hardware/AMD.md`, build `dae97385`, ANGLE m159 on D3D11):** the owner's 90 scenes 90/90 in the GLES dialect on ANGLE-D3D11 (and 90/90 native, 90/90 on ANGLE-Vulkan), no parse, script, compile, GL or timeout failure and no note; the same six scenes are all-black on all three. The repo's 26 scenes 26/26 on all three. No new real-world failure turned up, so no new fixture is owed. Left: nothing known; kept at Built because the work line is open-ended and the next real scene that fails reopens it.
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
- **Status:** Done (decided, D239): the bench stays script-free, and `results.md` now says so above the table and marks each scene with a `script.js` (`*`), so its numbers cannot be read as script-complete. Script cost is measured by the corpus harness, which runs scripts with a fixed `dt` and synthetic audio and reports `frame_ms`.
- **Work:** keep benchmark reports explicit that scripts are not executed; decide whether script-aware benchmarking is needed and, if so, define deterministic script time/audio inputs before implementation.
- **Acceptance:** output cannot be mistaken for script-complete performance results; any future script mode has reproducibility tests.

### C-06 Meta/control/preset compatibility matrix
- **Status:** Done (D247): COMPATIBILITY.md's "Synesthesia's preset, meta and control behaviours" classifies 16 documented behaviours with a test each. Built for it: default and random on a control, a group or a bank, over OSC and as a mapping target. Left as Unsupported, with reasons: lock, bank undo, the `/preset` suffix, `/presets/new`, and recalling one part of a preset.
- **Work:** verify presets and meta controls across scene changes, reset, script writes, audio gains, fav slots and playlist cue changes; clarify whether scene/meta/media channels are independently recallable and persistent.
- **Acceptance:** each documented Synesthesia behaviour is classified supported, intentionally degraded or unsupported with a fixture.

### C-07 Synesthesia behaviour Strobe still assumes
- **Status:** Open (nothing to write in code until an answer differs). **2026-12-02:** the probe kit's first run (`tools/syn-probes`, Synesthesia 1.25.4 on the T480, signed in) settled Q4 (D702) and Q32 (D704), and narrowed Q25 (D705), Q33 (D703) and Q6 (R30-R35). New: Q34 (a `FIXED_SIZE` pass under Multipass Scaling). TORNADO T25 (D492) read Synesthesia 1.25.4's install without running it and settled what its files can: the SSF library's real behaviour, the meta controls (Q21, now R16), `_hueSaturationContrastLEGACY` (Q26) and more (OPEN_QUESTIONS "Resolved"). Left are the questions only Synesthesia running can answer, side by side with Strobe: the audio texture layout (Q10), `textureFinalPass`'s size and staleness (Q14), what the two undocumented audio names follow (Q25), whether a family's fade scales with `DURATION` (Q33), and the rest of OPEN_QUESTIONS' "What Synesthesia itself can settle". Every remaining question needs Synesthesia 1.25.4 running side by side (a person at the T480, which has it installed and signed in).
- **Work:** answer each from Synesthesia's own files where they can, and from Synesthesia running, side by side with Strobe, where they cannot; change Strobe where it differs, with a decision each.
- **Acceptance:** every question moved to Resolved with its evidence, or left open with the exact reason it cannot be answered; COMPATIBILITY.md's Unverified rows follow.

### C-08 The tilt-shift blur as Synesthesia's engine draws it
- **Status:** Done (D494). `_hBlurTiltShift` / `_vBlurTiltShift` follow the engine: `1 + 20 * blurAmt` taps each side, two output pixels apart (the vertical form's step measured in `RENDERSIZE.x`, as the engine does), coordinates mirrored, weights `exp(-d^2 / e)` with `e = 40 * taps * (0.01 + |uv.y - blurLoc|)^2.3`. The taps stop at 101 each side for GLSL ES's constant loop bounds, the engine's count at the default `blurAmt` 5. `render.rs` `the_tilt_shift_blur_is_the_engines` checks the engine's formula at a pixel in both dialects (Mesa, WSL2 on TORNADO).
- **Acceptance:** met: a fixture's pixel equals the engine's formula in both dialects; the cap is documented in `ssf.glsl` and the crate README.

### C-09 A scene's pictures, includes and startup preset stay inside what the operator chose
- **Status:** Done (#259, D910, 2026-12-18; review 2026-12-18). `IMAGES` paths must be folder-relative; `#include` refuses rooted names and anything resolving outside the scene or search folders (symlinks and `..` followed), with a 1 MiB cap; a startup preset's media applies at load only when folder-relative.
- **Priority and effort:** P1, S.
- **Evidence:** `strobe-scene/src/scene.rs` `image_def` stores an `IMAGES` path unchecked, where pass sources and `MEDIA` go through `is_folder_relative`; `strobe-gfx/src/player.rs` then joins it to the scene's folder, and a join with an absolute or UNC path replaces the base. `include.rs` `resolve` joins any quoted name the same way. A downloaded scene can make a load read any local file or touch an SMB path, which on Windows can send the user's credentials hash to another host. A scene folder's own `presets/default.json` can name `camera:`, a live source or a UNC path as its media, and `startup_media` applies it at load with no question (D223 stores a chosen path as chosen, which is right for the operator's own choice).
- **Work:** none left.
- **Acceptance:** `SceneDef::parse` tests that `../x.png`, a drive path and a UNC path are refused; `include.rs` tests (its scratch-folder helper) that an absolute include and an escaping `..` are left unexpanded while lygia's own `../` still works; a session test that a non-library scene's startup preset with `camera:` does not reach `startup_media`.

### C-10 A script slowed by the machine is not switched off for good
- **Status:** Done (#259, D911, 2026-12-18; review 2026-12-18). Over-budget frames are told from throws; three in a row pause the script (2 s, then 10 s) and retry; the banners get a Restart script button. A thrown error still disables (D911).
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-script/src/host.rs` counts a wall-clock budget interrupt (4 ms) like a thrown error; three in a row (`MAX_CONSECUTIVE_FAULTS`) set `disabled` for the life of the scene. The Inspector's banner says "Reload the scene to run it again" and passes a no-op action, though `Session::restart_script` exists. A power-saving state, a window drag or a virus scan on an old laptop can cost three slow frames.
- **Work:** none left in code. The 4 ms budget measured against real scripts on the T480 has not been done.
- **Acceptance:** a `conformance.rs` test that three over-budget frames then a quiet one leave the script running, or bring it back after the back-off; a shell test that the banner's button restarts it. Measure the 4 ms budget against real scripts on the T480.

### C-11 Preset files: flushed before the rename, and no device names
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). Preset writes are synced before the rename, device names are refused and stale `.tmp` files are cleared.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-scene/src/preset.rs` `save` and `rename` write a temporary file and rename it with no `sync_all`, where the Editor's and the settings' writers sync first; a power cut seconds after a save can leave a short file over the old preset. `valid_name` accepts `CON`, `NUL`, `COM1` and the like, which Windows treats as devices even with an extension (`strobe-shadertoy`'s `names.rs` already guards them).
- **Work:** none left.
- **Acceptance:** `preset.rs` tests that no `.tmp` is left after a save and a rename, and that `CON`, `nul.x`, `COM3` and `LPT9` are refused.

### C-12 A control named like a script global does not stop the script
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). A control named like an API, builtin or script function is not written as a global, with one warning.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-script/src/host.rs` `Globals::write` sets every scalar control as a global each frame, and `names.rs` `is_reserved` does not hold the script API's names. A slider called `update` replaces the script's `function update` with a number; `run` finds no function and the script stops with no fault. `print`, `inputs` and `uniforms` break in their own ways.
- **Work:** none left.
- **Acceptance:** a `conformance.rs` test that a slider named `update` beside `function update(){ setUniform('u', 1) }` still publishes `u` and warns once.

### C-13 `scene.json` values of the wrong JSON type do not refuse the whole scene
- **Status:** Done (#321, D1021, 2026-12-20): the Synesthesia probe ran on the T480 (S15) and `scene.json` now reads the wrong-typed values 1.25.4 accepts, one warning each. Before that (#259, D912, 2026-12-18): errors named the control and the key; no lenient readers were added. **2026-12-19, LIGHTNING:** Synesthesia 1.25.4's 89 installed `scene.json` files use no wrong-type control values (DEFAULT/MIN/MAX numbers or number lists, LABELS strings, pass flags booleans), so no real scene needs leniency, and its scene parser is JavaScript (duktape), so what it accepts cannot be read from files. 
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-scene/src/json.rs` types `DEFAULT`, `MIN`, `MAX` as numbers or number lists, `LABELS` as strings and pass flags as booleans, so `"DEFAULT": true`, `"LABELS": [1, 2, 4]`, `"MIN": "0"` or `"FLOAT": 1` fail the scene with serde's untagged-enum message. Elsewhere the loader is lenient (D196, D412, D704, D721).
- **Work:** none left.
- **Acceptance:** the probe's result recorded in OPEN_QUESTIONS; `json.rs` tests that the accepted forms load with a warning and that `"DEFAULT": "x"` still fails, naming its control.

### C-14 Seeded `Math.random` for the harnesses
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). A seeded `Math.random` and a `TIME`-derived `Date.now` for `--screenshot` or `STROBE_DETERMINISTIC`.
- **Priority and effort:** P3, S.
- **Evidence:** `Budget::seed` seeds only `randomizeControl` and `randomizeGroup`; the QuickJS context's own `Math.random` and `Date.now` are untouched, so a scene that randomises in its own script gives different frames on each corpus, forge or screenshot run (the library's script scene avoids `Math.random` for this reason).
- **Work:** none left.
- **Acceptance:** a `conformance.rs` test that two hosts with one seed give the same stream and another seed a different one.

### C-15 A library scan says when it stopped early and skips staging folders
- **Status:** Done (#259, D912, 2026-12-18; review 2026-12-18). Dot-prefixed folders are skipped in the scans and a truncation is reported for scene folders.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-scene/src/load.rs` `walk` returns at 20,000 entries and `scan_deep` reports nothing, so a scene folder pointed at a big tree lists part of it with no reason given. `scan` and `walk` accept dot-prefixed folders, so an import's `.name.importing`, `.name.replaced` (kept when its delete fails, D600) and a copy's `.copying` list as duplicate scenes; only `watch.rs` skips them.
- **Work:** none left.
- **Acceptance:** `load.rs` tests that a tree over the limit reports truncation and that a `.x.replaced` folder holding `main.glsl` is not listed.

### C-16 A budget for a scene's render targets
- **Status:** Done (#262, #276, D908, D962, 2026-12-18; review 2026-12-18). Load refuses more than 64 passes, or over 1 GiB of fixed-size pass targets at their worst storage format, naming the pass; `restart` and `reallocate` free the old targets before allocating and rebuild the old size if the new one fails. The render test `restarting_frees_the_old_targets_and_keeps_none_of_them` skips on Windows and ran in CI's Linux lane.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-gfx/src/player.rs` `pass_size` and `check_absolute_sizes` clamp each side to the texture limit and nothing sums the bytes or counts the passes; two 16384-square float double-buffered passes, or hundreds of passes (a program each), are accepted and fail late in the driver, or page a 2 GB laptop. `resize` and `restart` allocate the new targets while the old are alive, by design ("on failure the player is unchanged"), so a 4K float feedback scene peaks at twice its size on each adaptive step.
- **Work:** none left.
- **Acceptance:** a render test in the style of `a_literal_pass_larger_than_the_texture_limit_is_a_load_error_naming_it` for two huge float passes and for 100 passes.

## Epic I — Import and auto-controls

### I-01 Live Shadertoy browser import
- **Status:** Built (the userscript, D115, and the REST client, D111); not yet recorded end to end. **2026-12-02, LIGHTNING (OPEN_QUESTIONS Q19):** in a real Chrome the `/view/` page passes Cloudflare's check after a few seconds; the REST path is 403 for plain clients, so the userscript is the route. Left: one successful userscript import and one API-by-ID attempt recorded on Windows (a person with a browser).
- **Work:** test the Send to Strobe userscript against the live site in a real browser; test route changes, JSON extraction, asset URLs, missing channels and attribution; test REST-by-ID separately where the API permits it.
- **Acceptance:** record one successful import through the browser userscript and one API-by-ID attempt on Windows; if the external API is blocked, record the exact response and preserve the browser route as supported.

### I-02 File drop and import UX
- **Status:** Partly done (D218; the watched drop folder is checked off the UI thread and a watched `.json` is imported only if it looks like a Shadertoy export, D857). Built: a drop on either window goes where it belongs (scene folder to the library and played, `.toml` to the playlist loader, a picture or folder of pictures to `syn_Media`, `.json` to the Shadertoy import), and a banner says what the hovering file would do. Batch import (D235): a dropped folder of scene folders adds them all to the library, one a frame, none played, with a summary banner and each refusal in the log and DIAG. The Needs-work bin exists as the LIB "Needs work" filter and DIAG's list of this run's failures with reasons. Imports already record author, source and licence in the scene. A watched drop folder (D240, D265) was built and then removed (D538): Settings now lists other scene folders in place, `user-scenes` by default, with Add and Remove. The rest is built (D712): several Shadertoy exports dropped together, or a folder of them, import as one batch with nothing played and one summary naming each refusal and its reason; a watched drop folder, off by default and set in Settings > Library, read every 2 s on a thread of its own (D781), imports each new export and lists each new scene folder where it is, once; the Import pane's Results list each shader with its rendered thumbnail and the converter's diagnostics (kind, pass, channel, sentence and advice). **Real OLE drag on Windows, 2026-12-20 (LIGHTNING, a helper outside the repo that runs `DoDragDrop` with a file-drop list and moves the real cursor over the window):** onto the control window each of a scene folder, a `.toml` playlist, a picture, one Shadertoy `.json`, three `.json` together and a folder of three scene folders showed its hover banner ("Drop to play this scene (one from outside the library is copied in first).", "Drop to load this playlist.", "Drop to show this behind syn_Media.", "Drop to import this Shadertoy export.", "Drop to add the 3 scenes in this folder to the library.") and did its job (scene copied in and played, playlist loaded, picture behind `syn_Media`, export imported, three exports as one batch summary, "Added 3 scenes to the library"); the same six onto the output window did the same (its hover banner is on the control window, which was behind, so it was not seen; no picture of it is kept). Picture of the control window's banners: `docs/images/desktop-remote-checks/i02-hover-banners.png`. **Left:** X11 by a person; the output window's hover banner.
- **Work:** test actual OS drag/drop on Windows and X11; add thumbnails, a Needs-work bin, richer conversion diagnostics, batch import and an optional watched drop folder.
- **Acceptance:** file-drop and typed-path paths share the same import pipeline; broken imports remain visible with actionable reasons; original source, attribution and license metadata survive.

### I-03 Auto-control engine integration and heuristic tuning
- **Status:** Done (D202, D246, D259, D872, D995, #297, #302, 2026-12-19). Connected to the app (D202); the `st_speed` check is done (D246); T26's six findings are fixed with original fixtures (D259, D872). **Real-GPU re-run (LIGHTNING, Radeon RX 580, native):** `strobe-autocontrol` over all 133 scenes (`scenes/` 22, the owner's `user-scenes/` 23, Synesthesia 1.25.4's 88 read in place): 133 of 133 with no refusal and no hang, 495 controls in 113 scenes (`docs/hardware/AMD.md`). #302 (D995) then ran the scene's script while scoring and gave feedback scenes 30 frames: 519 controls in 119 scenes, slowest scene 23 s. The 14 scenes still without controls are each accounted for in `docs/hardware/AMD.md` (media or video inputs, structural literals, one not a pure function of time, `pxl_sort_1` black without media), which the acceptance allows as structural. The earlier "re-run on TORNADO" is superseded by this run on a real desktop GPU.
  - scripted scenes refused for undeclared `setUniform` uniforms, now declared from a static scan of `script.js`; a scene whose own GLSL is broken is now an error, not "0 candidates";
  - fade-polynomial and hash constants offered as knobs, now traps;
  - 116 of 266 names were a stem and a number; names now come from the assigned variable or field, the function, the helper or the loop's body, with roles (`low`/`high`, `x`/`y`) before numbers, and `p_oNNNN_` prefixes are dropped;
  - position and direction `vec3`s taken for colours, now left alone;
  - 28 loop bounds and 6 `FAR`s kept, now one Quality control a scene, and tiny controls next to a strong one are cut; two scenes' rewrites changed the default picture (0.020, 0.0076), now a fidelity gate drops the offending controls;
  - misses: speeds in `#define` bodies, `TIME / k`, and colours in `#define`s and `const vec3`s, now found.

  A run on a real GPU (Radeon RX 580, native) over 90 private community scenes refused 8 as "the original scene does not compile" (script uniforms typed `float` that the GLSL reads as vectors, run-time bracket names, helpers that forward the name, and consts in a dropped `#ifdef`); now 0 of 90 (D872).

  Left: a re-run of T26 on TORNADO to confirm on the real scenes and a real GPU.
- **Work:** none left.
- **Acceptance:** all library scenes with controls stripped and every tunable fixture produce reviewable controls; structural fixtures can legitimately report no useful controls; accepted defaults preserve the original render; no generated loop control can hang the GPU.

### I-04 Import pipeline reliability
- **Status:** Done (audited, D242; every acceptance point is covered by the tests below). Already covered, with tests:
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
- **Status:** Built (D271). **LIGHTNING, 2026-12-19 (#295, `docs/hardware/AMD.md`):** Synesthesia 1.25.4 is detected as a standard install, the library lists 88 scenes (87 `release` plus the welcome scene) read-only, and nothing was written into the install. **TORNADO T25 (2026-10-26):** the real 1.25.4 install holds 87 scenes in `release\` and the welcome scene in `default\`, 88 in all, as expected; `cargo xtask corpus` read all 88 in place and every one loads, compiles and renders in both dialects (native NVIDIA and ANGLE/D3D11), so the engine side of "one plays" holds. **The T480 (Intel UHD 620, Task 48, 2026-10-27) agrees: 88/88 in both dialects**, the same seven black (media or input scenes), nothing written into the install. The app side (the 88 marked Synesthesia in the library, playing one from the browser, the read-only refusal, Copy to my library, Settings hiding them, nothing under `Program Files` changing) still needs a person at the keyboard (S13 in OPEN_QUESTIONS). Earlier on TORNADO the library listed 150 scenes from the installed Synesthesia beside its own (the shipped scenes and the scene folders in its settings). Where Synesthesia is installed (`Program Files (x86)` or `Program Files`, or `STROBE_SYNESTHESIA_DIR`), the library lists, after the library folder's own, the scenes it ships (`release`, `default`; read-only) and the scene folders in its own settings (`vs.json` `sceneFolders` and `primarySceneFolder`, `preferences.json` `PRIMARY_SCENE_FOLDER`, searched recursively as its preferences say; writable). One detection (`strobe_scene::synesthesia`) serves the library and `#include`. On by default; Settings > "Show Synesthesia's scenes" (ui.toml) and `--no-synesthesia` turn it off. Writes into the install (tags, a picture, Editor saves, presets) are refused with a notice offering "Copy to my library", which copies the scene in under a free name and moves a playing scene or an open Editor onto the copy. Search, the palette, playlists, presets, fav slots and `--scene` find these scenes, the library folder's own first on a name clash. **Left (a person at the keyboard on a machine with Synesthesia installed):** the window half: playing one from the browser, the tag refusal and Copy to my library, the Settings switch, and nothing under `Program Files` changing (OPEN_QUESTIONS S13).
- **Work:** run it on a real install: the 88 scenes appear (87 `release` + the welcome scene), one plays, a tag on one is refused and Copy to my library works, and a Custom Scene Folder from Synesthesia's settings is listed and taggable. Decide with Q7 whether the default stays on.
- **Acceptance:** on a Windows machine with Synesthesia 1.25.4 installed, the library shows 88 scenes marked Synesthesia beside the library's, Settings hides them, and nothing under `Program Files` changes after tagging, saving and copying.

### I-06 Shadertoy inputs, passes and the Needs-work bin
- **Status:** Done (D553, #297): on llvmpipe in both dialects, on the T480's Intel GPU, native and ANGLE-D3D11 (2026-12-18, hardware/T480.md), and on LIGHTNING's RX 580, native and ANGLE-D3D11 (2026-12-19, `docs/hardware/AMD.md`): the six labelled faces read upright and unmirrored with +Y overhead, the walls in GL's cube order, nothing black, and the keyboard fixture warned and drew all keys up. Every acceptance point is met (fixtures in both dialects, refusals name the pass and channel, no jump on a resize at Speed 2). A `cubemap` input is a scene `CUBEMAPS` entry behind `iChannelN`: its six faces are named as Shadertoy names them (the input's picture, then `_1` to `_5` before the extension), fetched, cached and pending like textures, uploaded +X, -X, +Y, -Y, +Z, -Z as decoded, and a sampler's `vflip` turns each face over and swaps +Y and -Y as Shadertoy's renderer does (the new `CUBEMAPS` `VFLIP`, done on the CPU); a cube with a face missing reads a black cube. Orientation was read from Shadertoy's own `effect.js` and `piLibs.js` (vendored copies on GitHub; the site itself answers 403) and checked by a render test against GL's cube-face rule. A `keyboard` input reads Shadertoy's 256x3 layout with every key up, and warns: Strobe gives a scene no key feed, by decision (the control window's keys are the operator's commands; interaction is controls, mapped over OSC and MIDI). Still refused, with reasons in D553: `cubemap` passes (and an input reading Cube A), `volume` inputs, `sound` passes (by design). `video` and `webcam` read black with a warning; `srgb` textures are not decoded (Q16). Since D495 `iTime` runs on through a resize at any Speed (`st_clock` is `KEEP_ON_RESIZE`; a new `st_frame` pass restarts `iFrame` with the wiped buffers). **The Needs-work bin is closed** (D553): a shader that cannot convert is refused before anything is written and says why (I-04), and one that converts but does not compile is already in the library's Needs work filter and the Diagnostics pane's Needs work card (D136, D483).
- **Work:** cube map inputs (the renderer has cube maps, D185); a keyboard texture; decide whether a Needs-work bin earns its place next to the Diagnostics pane's Needs work card (D483), or close it.
- **Acceptance:** each supported input has an original fixture rendering in both dialects (met: `cube_map.json` and `keyboard.json` beside the nine, D553); each refused one fails with Strobe's message naming it (met: `unsupported_things_are_errors_that_name_the_pass_and_channel`); a resize at Speed 2 shows no jump (met, D495).

### I-07 Scene forge: real model runs and more providers
- **Status:** Built (D562; machine and key work left, see Left): `strobe-forge check` renders a scene at set times, writes a sheet beside the reference photo, times it at 1080p, runs the website's gates (black, flat, blown, frozen, flash) and moves every control to its extremes; `strobe-forge make` runs the scene-from-image skill as a loop against the Anthropic Messages API with repair and critique rounds. Unit tests drive the loop with a fake author and a fake checker; no test uses the network. All three providers stream their answers (D864, 2026-12-11): server-sent events assembled into the reply, an idle deadline plus an overall cap, refusals and mid-stream errors named, a truncated stream refused, progress on stderr; tested with canned streams and a loopback server only. The GLSL ES dialect on ANGLE was checked on the T480 (2026-12-17, `hardware/T480.md`): `check` on five library scenes (01, 11, 12, 14, 19) with `--gl angle` and with `--gl native` reported both dialects compiled every time, on ANGLE-D3D11 and native GL on the UHD 620, with the same gates and warnings on both. The same `check` on LIGHTNING (2026-12-20, `hardware/AMD.md`, build `dae97385`, no API key and no network): `--gl angle` (ANGLE-D3D11) and `--gl native` on the same five scenes, every run `pass` with GLSL ES 3.00 and desktop GLSL 330 both compiling, the same gates and warnings on both backends. Left: the real-key runs and the gates' thresholds.
- **Work:** run `make` with a real key on the reference photos and fix what differs from the fakes (answer format, image size, timeouts, refusals), for each of the three providers (OpenAI and Google were added behind the same `Author` trait in D600, tested with canned bodies only), including whether the streaming shapes (D864) and their five-minute idle limit hold against each real API; check the GLSL ES dialect on a machine with ANGLE beside the binary and record it; decide whether the gates' thresholds need tuning for hand-drawn scenes.
- **Acceptance:** `make` completes a passing scene from a photo with a real key on each provider; `check` reports both dialects compiled on LIGHTNING (met 2026-12-20); a second run from the same photo reaches a comparable scene.

### I-09 The analyser's real rate as Shadertoy's `iSampleRate`
- **Status:** Done (2026-12-04). `AudioFrame::sample_rate` carries the analyser's rate, 0 on the synthetic track. The player uploads it as the built-in `strobe_SampleRate` (`ScenePlayer::set_sample_rate`). The converter's `iSampleRate` reads that uniform, or 44100 when it is 0, as Shadertoy's player gives without an AudioContext. A pass that reads `iSampleRate` in a `const` declaration, directly or through its own `#define`s, keeps the 44100 literal, because a uniform is not a constant expression there (macro following added 2026-12-10).
- **Work:** none left. Imports converted before this keep their literal until re-imported.
- **Acceptance:** met. `render.rs` `i_sample_rate_is_the_analysers_rate_and_44100_without_one` reads 48000 from the host and 44100 without one, in both dialects. `convert.rs` `i_sample_rate_reads_the_hosts_rate_except_in_a_const` checks the const case. The converter goldens are unchanged, since no fixture reads it.

### I-10 Imported buffers: the precision Shadertoy gives, and one target where one is enough
- **Status:** Done (#273, D935, 2026-12-18; the T480 cost recorded 2026-12-20, sha 4e5a745d): a buffer that a pass at or before it reads (itself included) gets `DOUBLE_BUFFER` and `FULL_PRECISION`, every other buffer neither; a "Half-float buffers" switch in the import pane (`[import] half_precision`, `strobe-import --half-precision`). On LIGHTNING's GPU a buffer adding 1/4096 a frame shows 156/255 as imported and 64/255 with the switch on; the goldens moved.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-shadertoy/src/convert/scene_json.rs` writes buffer passes with no `FULL_PRECISION` (only the clock and frame passes have it) and the app builds players with the default `FloatPrecision::Half`, so an imported buffer is RGBA16F where Shadertoy's is RGBA32F; `tests/render.rs` forces full precision, so the tests do not run the app's path. Accumulators such as `mix(prev, c, 1.0/float(iFrame+1))` stop moving near frame 2048, and counters kept in a channel lose integers above 2048. The same file sets `DOUBLE_BUFFER` on every buffer, though the player doubles a self-reading pass by itself (D203); a buffer only later passes read pays for two targets.
- **Work:** none left. **T480 (UHD 620, native), 2026-12-20:** imported fixtures, default against `--half-precision`, `strobe-bench --context window --gl native --frames 600 --warmup 120`, 4 alternating runs an arm on mains, median frame mean with glFinish: `buffer_feedback` 1.59 vs 1.20 ms at 720p (+0.39, +33%) and 2.82 vs 2.05 at 1080p (+0.77, +37%); `chain_four_buffers` 2.91 vs 2.26 (+0.65, +29%) and 5.52 vs 4.50 (+1.02, +23%). Each scene has one fed-back buffer, so about 0.4 to 1.0 ms a buffer. Flags match D935. Memory is calculated, not measured: 1080p feedback 63.3 against 31.6 MiB, chain 110.7 against 79.1.
- **Acceptance:** a render test with the app's default options: a buffer adding 1/4096 a frame still advances after 5000 frames; the goldens show `FULL_PRECISION` and `DOUBLE_BUFFER` only on feedback buffers and the four-buffer chain test's pixels are unchanged; the cost on the T480 recorded.

### I-11 Replace keeps what the user added, and never trades textures for black
- **Status:** Done (#264, D919, 2026-12-18; review 2026-12-18). A Replace import keeps what the user added (presets, `TAGS`, the `IMAGE_PATH` picture and other files) and keeps the old textures when the re-import is offline or gets a 403.
- **Priority and effort:** P1, M.
- **Evidence:** `convert/write.rs` `swap_in` renames the old folder aside and deletes it whole: `presets/`, `TAGS`, the scene's picture and controls saved by Generate (D488) go with it, and the dialog says only that it "swaps its folder for a fresh import". I-08 and I-09 tell users to re-import to upgrade. `import_json` writes a Replace even when texture downloads failed, and never looks at the old folder's `images/`, so a re-import offline, or while the site answers 403, replaces working textures with black.
- **Work:** none left.
- **Acceptance:** a `tests/convert.rs` test: import, add a preset and tags, re-import with replace, both survive; a test that an offline Replace keeps its textures and adds no warning; an app test of the dialog's text.

### I-12 The converter's name aliases end with the pass
- **Status:** Done (#264, D920, 2026-12-18; review 2026-12-18). The converter's name aliases are `#undef`ed after the generated `renderMain`, so a shader with a local `vec2 _uv` compiles; one golden changes by a single `#undef PI` line.
- **Priority and effort:** P2, S.
- **Evidence:** `convert/shim.rs` emits `#define _uv strobe_user__uv` (and for `_xy`, `_uvc`, `RENDERSIZE` and the other assembler names) whenever the pass mentions the word, a local or a parameter included, and never undefines it; `strobe-scene/src/assemble.rs` then appends its epilogue, which assigns `_xy`, `_uv` and `_uvc`. A shader whose `mainImage` only has a local `vec2 _uv` fails to compile on the undeclared `strobe_user__uv`, though it runs on Shadertoy. The `name_collisions` fixture covers `PI` and `tanh` only.
- **Work:** none left.
- **Acceptance:** a fixture with `vec2 _uv`, `vec2 _xy` and `float RENDERSIZE` locals compiles and renders in both dialects.

### I-13 Import housekeeping: bad cache entries, renamed shaders, the CLI's default folder
- **Status:** Done (#264, #276, D921, D962, 2026-12-18; review 2026-12-18). A texture signature check on download and on a cache hit, an earlier import keeps its folder under a new title, `strobe-import --out` is required, `reads_in_const` uses a worklist, and the host import clock steps by the frame's `dt`.
- **Priority and effort:** P3, S each.
- **Evidence:** `acquire/assets.rs` `check` refuses only an empty body or one starting with `<`, and a cache hit is not checked, so a captive portal's 200 answer is cached under the texture's URL for good and every shader using that texture reads black. The folder is `slug(title)-id` and Exists is keyed on the folder, so a shader its author retitled imports as a duplicate. `strobe-import --out` defaults to the tracked `scenes/` folder, against D547. `reads_in_const` re-scans every `#define` to a fixpoint, super-linear in their count on a pass that mentions `iSampleRate`. The host import clock steps by differences of the f32 scene time, so its steps jitter by one ulp many hours in (no drift; I-08's test checks the average only).
- **Work:** none left.
- **Acceptance:** tests that a JSON body is refused and a poisoned cache file refetched; that the same id under a new title raises Exists for the old folder; that the CLI's default is not `scenes`; that 20,000 chained defines convert in under a second.

### I-14 `iMouse` as Shadertoy gives it, with a control behind it
- **Status:** Done (#273, D936, 2026-12-18; review 2026-12-18). `mouse::ShadertoyMouse`: `xy` moves only while a button is held and keeps the last drag, `z` positive while held, `w` positive on the press frame only; an import that reads `iMouse` gets `st_mouse_pad` and `st_mouse_click` in its Strobe group; COMPATIBILITY rows added. The render test `session.rs` mouse controls skips on Windows and ran in CI's Linux lane.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-app/src/mouse.rs`: `xy` follows the hovering pointer where Shadertoy updates it only while a button is down and keeps the last drag position, and `w` stays positive for the whole hold where Shadertoy's is positive on the click frame alone, so "on click" shaders fire every frame. The pointer works only over the output window, which on a projector is out of reach, and COMPATIBILITY's Shadertoy rows do not list the differences.
- **Work:** none left.
- **Acceptance:** `mouse.rs` unit tests for the `w` pulse and the held `xy`; a render test that the control drives `iMouse`.

### I-15 Per-channel sampler settings on one buffer
- **Status:** Done (#274, D940, 2026-12-18; review 2026-12-18). `ALIASES` on a pass: extra sampler names with their own wrap and filter, bound through sampler objects (`gl::Sampler`, set at load, no queries per draw); the Shadertoy importer emits them instead of `SamplerConflict`. Checked on the RX 580 in both dialects (clamp, repeat, mirror).
- **Priority and effort:** P3, L.
- **Evidence:** `convert/plan.rs` keeps one `target_sampling` per buffer, the first reader's, and a later channel with another filter or wrap only raises `SamplerConflict` ("usually harmless"); Shadertoy applies filter, wrap and mipmap per input channel.
- **Work:** none left.
- **Acceptance:** a render test of two channels reading one buffer with different wrap, each as Shadertoy reads it, in both dialects.

### I-16 `strobe-forge make`: retries, a bill, and no overwriting by surprise
- **Status:** Done (#273, D937, 2026-12-18; review 2026-12-18). Three retries on 429, 500, 502, 503, 529 and connect errors; tokens summed per provider, printed and logged; `--rounds` at most 8; a `--max-tokens` stop; a non-empty `--out` refused before anything is sent unless `--overwrite`; `forge-log.md` written on every way out.
- **Priority and effort:** P3, M.
- **Evidence:** no provider client retries: a 429, 5xx or 529 on any round ends the run (`forge.rs` stops on the first send error) after the picture has been paid for. Token usage is parsed only in tests and never shown, and `--rounds` is an unbounded number. `write_candidate` writes `main.glsl` and `scene.json` straight into `--out` with no check for an existing scene, old `rounds/N` folders stay beside new ones, and an I/O error returns before `forge-log.md` is written.
- **Work:** none left.
- **Acceptance:** a loopback test where the first answer is 529 and the second succeeds; a test that usage is summed into the log; a fake-author test that an existing `main.glsl` refuses the run without the flag.

## Epic P — Playlist, audio timing and show control

### I-08 A host-summed `iTime` for Shadertoy imports
- **Status:** Done (2026-12-02), decided by the owner (D701, R28). The app sums an import's clock in f64 (`strobe_shadertoy::convert::ImportClock`, with `clock_rate`) and passes it as `strobe_ImportClock`; an import converted since reads it for `iTime`, and falls back to its clock pass where no host sets it (the bench, the browser). `the_host_import_clock_keeps_a_slow_speed_hours_in` checks four hours then st_speed 0.02, 0.05, 0.5 and 0.1. Existing imports keep their baked clock until re-imported.
- **Work:** sum the import clock (`TIME`, `st_speed`, `st_audio_time`) in `f64` on the host and pass it as a uniform the converter's `iTime` reads, in place of the `f32` clock pass (D393); new imports use it, existing ones keep their baked clock until re-imported.
- **Acceptance:** a test reads `iTime` four hours in at `st_speed` 0.02, 0.05 and 0.5, and after 4 h at `st_speed` 3 then 0.1, and finds each advancing at its set rate within a frame's step; a default import's frames are unchanged.

### P-01 Audio-event advance
- **Status:** Built (D226), pending real music: `strobe_audio::events` hears breakdowns and drops in the analyser's raw energies and the show hands them to the clock; a cue that can end only on audio says so when the audio is synthetic. Measured on a generated ground-truth corpus (D1124, `crates/strobe-audio/tests/ground_truth.rs`, 2026-12-20): a 16-bar break with a drop, the same with noise at 10 dB and with reverb, and a 4-bar break are each heard once, the breakdown 2.3 to 2.4 s after it starts (the hold is 2.0 s) and the drop 0.1 to 0.2 s after it lands; a 1-bar dropout and every other track gives no event. Thresholds unchanged: nothing in those numbers argues for another. Generated audio only: real music is still unmeasured (the beat grid of P-24 and the tempo reading of P-25 were also tuned on generated audio). Left: tuning the thresholds on real sets (a person, or recorded tracks we may use).
- **Work:** connect Phase 7 audio hit/event detection to playlist clock advancement with hysteresis and minimum intervals; allow per-show selection of event types and safe fallback when audio is absent.
- **Acceptance:** synthetic fixtures deterministically exercise events; no double advance on one transient; no accidental advance during device reconnect; show continues with a clear status when audio is unavailable.

### P-02 Downbeat and bar detector
- **Status:** Built (D233), pending real music: `strobe_audio::downbeat` scores each beat by its bass energy and band-profile rise, folds the scores into four slots, and reports the leading slot with a confidence (its lead past a noise allowance), after eight beats of warm-up and four bars of evidence, with two bars of hysteresis; it resets when the grid loses its lock. The app moves the clock's bar lines to it at confidence 0.5 or more and counts from the grid's origin otherwise, so a low-confidence estimate falls back to the old behaviour. Synthetic fixtures: an accented "one" found at all four phases with confidence 1; even kicks at 97-174 BPM give 0; a one-bar fill does not move the bar; a new track's bars are followed. Measured and retuned on a generated ground-truth corpus (D1124, `crates/strobe-audio/tests/ground_truth.rs`, 2026-12-20): 24 tracks (house, techno, drum and bass, hip hop with swing, a tempo ramp, a start mid-bar, a sidechained pad, noise and reverb, breakdowns) with known beats and bars. Before, no house case had a confident bar estimate and hip hop was confidently wrong on a quarter of its beats; the accent is now its rise (not its level), counts 3 times the change cue, the noise lead is 0.2 (was 0.12), and the estimate is given up when the grid lost the music and its tempo wandered 3 %: every house, ramp, mid-bar, noise and sidechain case is confident and right (time to right bars 15 to 17 s, the warm-up), cases nothing marks stay unsure, none is confidently wrong, no beat or tempo number moved. The bounds are in the test. Generated audio only: real music is still unmeasured, and P-24 to P-26 (D1128 to D1130) tuned the clock's grid and the change cue on it too. Left: recorded music we may use, and measuring the error there.
- **Work:** research and implement a confidence-aware downbeat/bar estimate; define behaviour when BPM confidence is low, tempo changes, or beat phase drifts. Do not pretend raw tap tempo is a downbeat detector.
- **Acceptance:** recorded/synthetic fixtures with known tempo and phase quantify error; bar-locked transitions remain bounded and fall back to time-based transitions when confidence is insufficient.

### P-03 Four-hour real show and HD 4000 constraints
- **Status:** Open: measurement only, no code known to be missing. Partial T480 evidence (build dbfaa4b1, 2026-12-19): a 111-scene launch prerender took 135.6 s on native with no parallel compile (G-15, G-08), a 30-minute `g08` playlist soak showed 0 runtime compiles and flat memory but, with 30-minute cues, played only two scenes (BENCHMARKS.md), and the deck costs about the staged scene's own frame (U-32). Left: a four-hour show on the T480 across many scene changes, long image sequences, and an HD 4000 machine (a machine and time, no one has an HD 4000 here).
- **Work:** measure 80-scene precompile time, parked-scene VRAM/RAM, transition cost with two live scenes, long image sequences, and a four-hour show on the T480; use an HD 4000 system if available.
- **Acceptance:** no runtime shader compiles after preparation; bounded memory; frame-time and transition data published; skips and failed precompiles remain visible.

### P-04 MIDI hardware validation
- **Status:** Built (input, Learn, soft takeover, feedback D257, encoders, 14-bit, velocity and pressure P-19, MIDI clock P-20), never run with a physical controller. Left: a person with a MIDI controller on the T480, unplugging and replugging it.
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
- **Status:** Done (D234, D989; the acceptance is a recorded decision before aliases and tests for every supported address and invalid payloads, both met). `/presets <name>` is an alias too since 2026-12-02 (R23), rewritten to `/strobe/preset/<name>` as it is decoded; loading a scene by name (`/scenes`), `/presets/new`, `/playlist/select` and `/media/name` still have no Strobe target. Decided and built (D234), from Synesthesia's OSC manual as read on TORNADO (T20): its input addresses that mean the same in Strobe are aliases of the built-in space (`/controls/scene|meta/<name>[/x|y|r|g|b]`, `/controls/global/<type>/<n>`, `/favslots/<n>`, `/playlist/next|previous|toggleplay`), and two or three numbers to a whole pad or colour set its components. Ignored, with tests: the `/raw` `/default` `/random` `/preset` `/lock` suffixes, scene-specific addresses, string-argument messages. Feedback stays on `/strobe/...`. Left: a real TouchOSC or Synesthesia layout against Strobe, and whether control names keep underscores in Synesthesia's addresses (the manual contradicts itself; Strobe ignores them either way). Optional later check, not an acceptance point: a real TouchOSC or Synesthesia layout (a person with one).
- **Work:** compare the built-in /strobe namespace to Synesthesia's documented OSC address layout and decide whether compatibility is a requirement; if not, document the intentional divergence.
- **Acceptance:** decision recorded before adding aliases; tests cover every supported address and invalid payloads.

### P-09 Audio clocks that carry on across a microphone drop
- **Status:** Done (2026-12-02), decided by the owner (D701, R29). `AudioInput` reads the synthetic track at its own run clock, advanced once a frame by the app's heard time, and `carry_clocks` keeps the six band clocks and the two beat clocks continuous across every switch of source, beat clocks by whole beats. `every_clock_carries_on_across_live_to_synthetic_to_live_an_hour_in` checks it. Not covered: the `syn_BPMSin`/`Tri` family follows the new source's beat phase, and the downbeat is the analyser's; a real device unplugged mid-show (R-01) is still to be seen.
- **Work:** move the synthetic track onto one run-wide clock instead of each scene's, then build D393's offsets in `AudioInput`: each clock continues from the value last shown, the beat clocks move by a whole number of beats (rounded up), and the downbeat offset by that number mod 4.
- **Acceptance:** a test switches live to synthetic to live an hour in and checks every clock moves less than a frame's step across each switch, the beat offset is whole, and the bars do not move.

### P-10 A cue's +30 s survives a playlist edit and a restart
- **Status:** Done (#254, D887, 2026-12-18; review 2026-12-18). `ResumePoint` has an optional `extend`; `restore_lenient` hands it to `begin_cue`, which counts it before clamping the offset, and it applies only when the point lands on the same cue. A clock test and `an_extended_cue_is_not_ended_by_an_edit_to_the_playlist` cover it.
- **Priority and effort:** P1, M.
- **Evidence:** `show/run.rs` `replace_playlist` builds a new `PlaylistClock` from `resume_point()`, which has no extension; `strobe-playlist/src/clock.rs` `begin_cue` zeroes the extension and clamps the offset to the cue's base length. A 2:00 cue extended twice and 2:30 in ends on the first tick after any edit in the Playlist pane or an external save, mid-song, and the same after a crash and resume.
- **Work:** none left.
- **Acceptance:** a clock test: extend twice, save the point, restore into a new clock, still playing 10 s later; a `tests/show.rs` test that `replace_playlist` on an extended cue does not end it.

### P-11 Next during a crossfade does not pop
- **Status:** Done (#272, D943, 2026-12-18; review 2026-12-18). `Compositor::keep_mix` keeps the mix when a transition is cut short and the next fade leaves it. Its tests (`tests/compositor.rs` kept-mix, the `show.rs` fade test) skip without headless GL: they ran in CI's Linux lane, not on the Windows machine that wrote them.
- **Priority and effort:** P2, M.
- **Evidence:** `begin_cue` aborts the running transition; `show/run.rs` parks the old outgoing scene at once and the half-faded incoming becomes the new outgoing at full strength. Forty per cent through a four-second A to B fade, Next jumps the picture to 100% B and then fades to C.
- **Work:** none left.
- **Acceptance:** a headless test that presses Next at progress 0.4 and bounds the mean pixel difference between the frames before and after.

### P-12 A restart returns to the show as it was: lenient resume, blackout and hold
- **Status:** Done (#254, #278, D889, D890, D957, 2026-12-18; review 2026-12-18). The resume point also saves `scene`, `blackout` and `held` as optional keys; `restore_following` finds the cue by scene on an identity mismatch and `restore_lenient` re-applies blackout and hold; `resume-controls.toml` beside the resume point holds the active scene's control and meta targets (written every 5 s, only on change) and puts them back once into the first resumed cue if it is the scene they were saved for.
- **Priority and effort:** P1, M.
- **Evidence:** the resume point holds the playlist's identity, section, cue, pass and offset. The identity hashes the name, the sections and each cue's scene and enabled flag, so swapping one scene at the venue refuses the resume and the show starts at cue 1 (told only to the log, U-24). Blackout and hold are not saved: a machine that crashes while blacked out between sets comes back showing the scene to a dark room.
- **Work:** none left.
- **Acceptance:** a `resume.rs` round trip with the new keys; a headless test that a show resumed from a blacked-out point presents a black first frame; a test that a one-cue edit still resumes at the same cue.

### P-13 Unsaved playlist edits survive a crash, and Save keeps the previous file
- **Status:** Done (#272, D943, 2026-12-18; review 2026-12-18). Save keeps one `.bak` of the previous file; a dirty playlist is written to `<file>.autosave.toml` 30 s after an edit (`show/autosave.rs`) and a newer autosave is offered back on load.
- **Priority and effort:** P2, M.
- **Evidence:** `edit_cue` marks the playlist dirty and nothing reaches the disk until Save; no autosave, backup or recovery file exists, and Save replaces the file. Twenty minutes of re-timing are lost to a crash, and the resume is refused too when the order changed.
- **Work:** none left.
- **Acceptance:** a file test that two saves leave the first in `.bak`; a show test that 30 s after an edit the autosave parses to the edited playlist and a restart offers the recovery.

### P-14 Previous and Restart work after the last cue
- **Status:** Done (#254, #278, D888, D957, 2026-12-18; review 2026-12-18). The clock remembers the last cue and pass at `end()`; Previous and Restart replay it; the resume file is kept 10 s after the end (`EndGrace`) and a cue starting again cancels the deletion.
- **Priority and effort:** P3, S.
- **Evidence:** `previous_cue` and `restart_cue` return false unless the clock is playing, and the resume point is cleared when the playlist ends, so a stray Next on the last cue of a set cannot be taken back from a MIDI pad or the keyboard.
- **Work:** none left.
- **Acceptance:** clock tests: Next on the last cue then Previous plays it again; Next then Restart replays it.

### P-15 A note on a cue
- **Status:** Done (#254, #278, D958, 2026-12-18; review 2026-12-18). `Cue.note`, uninherited, parsed and written; drawn on the cue card (Note row), after the next cue's name beside NEXT, and on the phone page (`ServerMessage::State` gains `next_note`, skipped when absent so v1 bytes are unchanged); a shell test covers the card and NEXT.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-playlist`'s `Cue` has no note, and `RawCue` refuses unknown keys, so `note = "..."` is a parse error; a TOML comment is kept by a save but never shown.
- **Work:** none left.
- **Acceptance:** a parse and write round trip, and a shell test that the note is drawn.

### P-16 A feedback host's name is looked up off the UI thread
- **Status:** Done (#260, D915, 2026-12-18; review 2026-12-18). Host names are resolved off the caller's thread, the note updates when the lookup ends and an unchanged host is skipped.
- **Priority and effort:** P2, S.
- **Evidence:** `strobe-io/src/feedback.rs` `target()` calls `to_socket_addrs()`, a blocking lookup, from `FeedbackOut::configure`, which `Action::SetOsc` runs on the UI and frame thread for any change to an OSC row, and again at start. A tablet's name that does not answer stalls the window and the output for seconds. An address literal does no lookup.
- **Work:** none left.
- **Acceptance:** a test with a resolver that sleeps 3 s: `set_osc` returns within 50 ms and the note updates when the lookup ends.

### P-17 A controller that connects late gets its lights, and a busy port is retried
- **Status:** Done (#260, D913, 2026-12-18; review 2026-12-18). The sender resends on `DeviceFound`, retries a failed output port every 10 s, and a scripted-backend test covers it.
- **Priority and effort:** P1, S.
- **Evidence:** `MidiDiffer` marks a value sent when it queues it, `midi_out` quietly drops a message for a device with no open port, and `Status::DeviceFound` only logs (`resend_all` runs only when the sender starts). A controller powered on after Strobe, or replugged mid-show, stays dark until each control happens to change. A port that failed to open because another program held it is skipped until a replug or Rescan.
- **Work:** none left.
- **Acceptance:** a `remote.rs` test that `DeviceFound` after a settled differ re-emits every mapped value; a scripted-port test that a second open succeeds without a replug.

### P-18 Audio device changes: levels within a second, no frozen frame, more formats, a fresh list
- **Status:** Done (#260, #278, D913, D960, 2026-12-18; review 2026-12-18). `Analyzer::rebase_gain` on a new device; a decayed frame is published before a blocking open; fallback through `supported_input_configs`; I24, I8 and U8 are read; Settings > Audio lists the devices again each time the page opens (shell test: once), and a failing capture refreshes the list too (`AudioInput::refresh_on_failure` with `FailWatch`, unit-tested in `audio.rs`).
- **Priority and effort:** P2, M.
- **Evidence:** the analyser's `rms_peak` and `flux_peak` (10 s decay) are not rebased when the device changes, so a source 20 dB quieter reads near a tenth for about 25 s (D328 keeps the clocks and the tempo on purpose and says nothing of the gain). `device::open` runs inline in the capture worker before `analyze` and `publish`, so a slow or failing open (retried every 2 s) freezes the last published frame, a bass level included, instead of letting it decay. Only `default_input_config()` is tried, and a sample format outside F32, F64, I16, I32 and U16 fails without looking at the device's other configurations. The device list is read at start and on Refresh only.
- **Work:** none left.
- **Acceptance:** an analyser test: loud kicks, rebase, a tone at -30 dB reads above 0.5 within a second with the beat clocks continuous; a worker test that frames published during a one-second open decay; a unit test of the format choice; a shell test that opening the page refreshes once.

### P-19 Encoders, 14-bit faders, velocity and pressure
- **Status:** Done (#272, D942, 2026-12-18; review 2026-12-18). Mapping `encoder` (+ `step`), `wide` (14-bit) and `velocity`, and channel and key pressure sources; the hub sums encoder clicks per frame; mapping editor rows. MIDI feedback for encoder, velocity and pressure mappings is not built, for the reasons in D959.
- **Priority and effort:** P2, M.
- **Evidence:** in `strobe-io` every CC becomes an absolute 0 to 127 value and the hub keeps only the newest per source (D421), so a relative encoder (endless knobs, jog wheels) cannot be mapped and would lose its increments; CC pairs 0-31 with 32-63 are two 7-bit sources; a note-on's velocity is dropped and channel and key pressure (0xD0, 0xA0) are not parsed.
- **Work:** none left (feedback for those sources is declined in D959).
- **Acceptance:** engine tests: ten `+1` messages in one frame move a slider ten steps; `CC1=64, CC33=127` reads 0.5039; a note at velocity 64 drives a slider to 0.504 in velocity mode.

### P-20 Tempo from MIDI clock
- **Status:** Done (#260, #278, D915, D959, 2026-12-18; review 2026-12-18). `strobe_io::clock::ClockTracker` fed by `MidiClock` from the MIDI callbacks (midir opened with `Ignore::SysexAndActiveSense`), `Capture::set_external_bpm`, and Settings > Audio > Tempo source (audio or MIDI clock), saved. Start on the downbeat. No MIDI hardware has sent it a clock yet (P-04).
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-io/src/message.rs` drops the real-time bytes (clock, start, stop) on purpose, to protect the queue; tempo comes from audio analysis or tap only, so a DJ mixer or a sequencer that sends clock cannot lock the beat.
- **Work:** none left.
- **Acceptance:** a unit test feeding 24 ticks a beat at 128 BPM reads 128 within 0.3, and stop clears it.

### P-21 Moving two controls at once does not flood the log
- **Status:** Done (#260, D914, 2026-12-18; review 2026-12-18). The activity log folds per source over the last eight lines, builds the description only for a new line and logs at trace.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-app/src/remote.rs` `Activity::note` folds a message only into the previous line; two faders moved together alternate, so each event builds two strings and writes an info line, about 120 a second.
- **Work:** none left.
- **Acceptance:** beside `the_activity_log_folds_a_sweep_into_one_line_and_is_bounded`: 100 alternating messages on two CCs give two lines.

### P-22 Choosing input channels, and an audio delay
- **Status:** Done (#260, #278, D914, D960, 2026-12-18; review 2026-12-18). `ChannelPick` downmix and `Capture::set_channels`; a Channels picker (all, input 1-8, pairs) and Audio sync (0-500 ms) in Settings > Audio, saved per device; the delay is a preallocated ring in `AudioInput` with a test that the frame is the one from `now - delay`.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-audio/src/capture/device.rs` averages every channel to mono, so the programme on inputs 1-2 of an 8-channel interface is diluted fourfold and an inverted pair cancels; Settings > Audio has no channel or trim. Nothing can delay or advance the audio's effect against the picture for a delayed PA or a capture chain (the beat grid's latency is a fixed 30 ms).
- **Work:** none left.
- **Acceptance:** a downmix test with a six-channel buffer and a chosen pair; a test that `frame_at` returns the frame from `now - delay` without allocating.

### P-23 `hold_on` and `hold_off`
- **Status:** Done (#272, D941, 2026-12-18; review 2026-12-18). `hold_on` and `hold_off` in the command table, OSC and MIDI targets and `RemoteCommand`; the phone page sends by its displayed state. Test: hold twice stays held.
- **Priority and effort:** P3, S.
- **Evidence:** hold has only `toggle_hold` in the command table and the remote protocol; two phones, or a tap delivered late (L-12), leave the cue held when the operator meant to release it.
- **Work:** none left.
- **Acceptance:** `every_remote_command_is_decided` updated; a test that `hold_on` twice leaves the show held.

### P-24 Bars are counted on detected bass hits, not on beats
- **Status:** Done (D1128, 2026-12-21). The playlist clock counts bars on `strobe_audio::clockgrid`, a beat grid whose phase is learned from where the onsets gather (24 beat-phase bins, a 16-beat memory) and which never runs backwards: it switches phase only at a 20 % lead, slews at most 0.4 of the beats gone by, and holds its phase while a tap or an outside clock sets it. `syn_BeatTime` stays the hit counter for scenes (every `syn_*` value is bit-for-bit what master gave on the corpus). Evidence, on the generated corpus (`crates/strobe-audio/tests/ground_truth.rs`) and on the real analyser, `BeatReader` and `PlaylistClock` (`show/bar_cue_tests.rs`: an octave change, a relearn, a break and a drop, a source switch, a tap, a hand seek): bar F at the clock's input is 0.96 on hip hop and 1.00 on drum and bass (counted in its 8-beat bars; 0.65 against 4-beat bars); no case's grid runs backwards.
- **By design:** drum and bass bars are the half-time reading's eight true beats (see P-25); the corpus bounds say so.
- **Left:** real music (P-01, P-02): the grid's phase memory and slew limits are tuned on generated audio only.
- **Corrected (D1155, 2026-12-21):** the figures above are the corpus's at 60 calls of the analyser a second, and the app makes about 95. The reset on an octave change never fired there, and the bar line was not carried across a change of source; both are fixed. Hip hop and the half-time feel hold at 95. Drum and bass at 174 does not: 1.00 is the case at 60 calls and one start time, and it is right in 8 of 40 combinations of call rate and start (P-27).
- **Acceptance:** met on that corpus only, but for drum and bass at the app's call rate. "Every other case's bars unchanged" is not so either: a breakdown with reverb is unsure after the drop where it was confident and 29 % wrong before (D1128).

### P-25 Drum and bass reads at half tempo
- **Status:** Done (D1130, 2026-12-21). **Settings > Audio > Tempo reading** (Automatic, default; Prefer faster; Prefer slower) moves the centre of the tempo prior three quarters of an octave; the scores are untouched, so it is a preference, not an override. It is saved, reaches a capture that opens after launch (`poll_threads`, tested on the capture's own control) and restarts adoption when changed; tap tempo, nudge and a MIDI clock still win. Evidence, median BPM from 20 s on drum and bass at 174: Automatic 87, Faster 174.2, Slower 87, and the same with a half-time feel. Automatic is unchanged on every other case.
- **By design:** the choice is global, so it moves other music too: 124 BPM house reads 124 / 124 / 62, 90 BPM hip hop 90 / 179.8 / 90, 135 BPM techno 135 / 135 / 67.5 under Automatic / Faster / Slower. These are reported, not bounded, and the Settings row says so. A per-show or per-playlist reading is not built.
- **Left:** whether Automatic's prior should change on real drum and bass (P-01, P-02: real music is unmeasured).
- **Acceptance:** met: `the_chosen_tempo_octave_holds_on_drum_and_bass`.

### P-26 Bar cues the four band levels cannot see
- **Status:** Done (D1129, 2026-12-21). The change cue reads the log rise over 16 log-spaced FFT bin groups from 45 Hz to 3 kHz, and the clock reads the grid 10 ms ahead (`clockgrid` lead; the latency stays 0.03 s, as 0.035 and 0.04 flipped drum and bass phase). Evidence: the weak-cue techno case is confident and right; six held-out tracks written and committed before tuning hold their bounds; no case is confidently wrong; the grid's median lag is within 19 ms, under the 25 ms acceptance, and never negative.
- **By design:** `syn_BeatTime` still runs 33 to 57 ms behind the kick (an analysis window and a frame). It is what scenes have always seen, inside the 70 ms bar window, and moving it would change every scene's look, so it is left alone; the clock reads the grid, not the counter.
- **Left:** real music (P-01, P-02); six held-out tracks are a small sample, and the techno cue is one synthetic stab-and-bass voicing.
- **Corrected (D1155, 2026-12-21):** "no case is confidently wrong" holds for that corpus only. A rock beat, a one-drop and a swung walking bass were confident and wrong for whole tracks (P-27). A breakdown with reverb is confident for 0.45 of the 30 s after the drop at 60 calls a second, and all of it at 95.
- **Acceptance:** met on that corpus only: its techno case is confident and right, and the median grid lag is under 25 ms.

### P-27 Bars that are wrong or late on patterns the corpus did not have
- **Status:** Open (D1155, 2026-12-21). It needs real recordings: the patterns below are generated, and tuning on them is how P-02 and P-26 came to report more than they should.
- **Priority and effort:** P2, M, and recordings with known bars.
- **Evidence:** confident and wrong bar starts, in 200 beats at 95 calls a second: a rock beat with a bass line 40 to 42 and a swung walking bass 11 to 36, both 0 since the confidence asks the two cues to agree, so they are unsure and still not right; a rock beat with no bass line 42 and a one-drop 25 to 28 (in 140 beats), unchanged, since both cues say three. Drum and bass at 174 is right in 8 of 40 combinations of call rate and start time and confident and wrong in the rest: two phases of the half-time grid hold about the same energy (0.91 to 1.02 of each other, against 0.63 at most elsewhere). After a ramp of 10 BPM in 10 s the bar is wrong for about 15 s, and after another track at the same tempo for 6 to 8 s.
- **Work:** score recorded rock, reggae, swing and drum and bass with the bars marked by a person, then tune the accent and the change cue on part of them and report the rest. Decide whether a tie between two grid phases makes the bar unsure: it separates drum and bass at 174 cleanly and takes back a result the corpus pins as right. Look for a sign of a new track at an unchanged tempo.
- **Acceptance:** on recordings not used for tuning, the share of confident bar starts that are right is published for each kind of music, and no kind is confident and wrong for a whole track.

## Epic M — Media and transitions

### M-01 SSF media/cubemap specification audit
- **Status:** Built; audited against SSF's documentation (TORNADO T21, Q22; D238). Matches: `IMAGES {NAME, PATH}`, `CUBEMAPS {NAME, PATHS}` in GL face order, `syn_MediaType` 0 none / 1 image, `MEDIA` as a slot with `WRAP`/`FILTER`. Fixed: media the operator chooses is now sampled with the slot's `WRAP`/`FILTER`, defaulting to repeat/linear as SSF documents (it was always clamp). Divergences kept: Strobe's own `MEDIA` path form (a scene's own picture or sequence); video (2) is not an input (M-04); a Spout sender or NDI source reads 3, as SSF gives a shared texture no value of its own (M-07, D575); a webcam (3) is, on Windows, chosen by the operator, a cue or a preset (D528). The undocumented user-image names are settled (2026-12-20, T480, our own probe scene in Synesthesia, D1080): all of them still compile and run there as older names for the media functions; Strobe lacked three, now added, and `_invertYAxisVideo` no longer turns a still upside down. Left (a person with Synesthesia running): cube-face orientation against a real Synesthesia render, and one look at the probe with a picture chosen in the media panel.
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
- **Status:** **Built: webcam on Windows (D528, D529, D530), 2026-11-03; waiting on a camera.** The proposal ([research/m04-webcam.md](research/m04-webcam.md)) was approved on 2026-11-03 and its steps 1-5 and 7 are built: `strobe-capture` (listing, a capture thread per camera with a 5 s watchdog and reconnect by name, YUY2/NV12/MJPEG to RGBA, nokhwa on Media Foundation with default features off; no backend on Linux and macOS yet); a camera is the media choice `camera:<name>` in the Inspector's Media row (Camera), `--media`, a cue or a preset, with D217's precedence; one upload a frame into one reused texture with the slot's `WRAP`/`FILTER` and `syn_MediaType` 3; a failure reads black, is said once with an action naming the likely cause, and the camera comes back by itself; `strobe --list-cameras`. nokhwa's per-frame `IMFSample` leak (upstream #251) is patched in `vendor/` (D529) and cargo-deny's `paste` advisory is ignored with its reason (D530). Tested against a fake camera on every OS and on headless GL in both dialects; the AMD desktop it was built on has no camera. **Left:** the proposal's camera checklist (real latency, the formats real cameras offer, unplug and replug, in use and blocked error texts, sleep and resume, a 4-hour soak for the leak, OBS's virtual camera, the T480's cost); step 6, the Media Overlay, which makes a camera show in scenes that don't read `syn_Media` and waits on C-01's media group; Linux (V4L2) and macOS (AVFoundation) capture; video files (a decoder decision of their own). Spout and NDI input are their own item, M-07 (D575).
- **Work:** run the checklist on a machine with a camera (the T480's built-in one, and a USB camera on the AMD desktop for unplugging) and tick what it shows; then the overlay with C-01.
- **Acceptance:** each checklist item recorded with its machine and result; the 4-hour soak flat in private memory; unplug, replug, in use and blocked each said once with the right advice and recovered without a restart.
### M-05 Song-change transitions
- **Status:** Built (D237), pending real music: `strobe_audio::song` hears a new track as a gap (0.8-10 s of silence after 30 s of music, then 1.5 s of sound) or a new tempo held 8 s at confidence 0.6 (double and half time are the same tempo), at most one per 30 s. A cue ends on it with `advance = "audio-song"` (alone or in a list with the timer). Only live audio counts, and any change of audio source resets the detector, so a reconnect is never a song. Any audio event during a transition is ignored, so a crossfade is never cut short by a second. Manual next works as always. Tests: gap, breath, stop, octave flip, unsure tempo, too-short tempo, spacing, reset, nonsense input, the mid-transition guard and the file round trip. Since D489 the same song change drives the playing scene's `HARD_TRANSITIONS` and `SMOOTH_TRANSITIONS`, with or without a playlist, heard once a frame by the app's `song` module, and the `new_song` command (palette, MIDI, OSC) says a new song started when the detector cannot hear it. Left: real sets; a tempo-matched DJ mix with no gap is not heard (a cue's timer, `new_song` or a person covers it).
- **Work:** define song-change detection source and confidence, transition interaction with playlist anchors and audio-event advance, and manual override behaviour.
- **Acceptance:** deterministic tests for no audio, low confidence, track boundary and manual override; no double transition with a cue transition already in progress.

### M-06 NDI and Spout output
- **Status:** **Built to the surveyed tools' feature set, with a list of senders, and verified publishing through Spout (D570 to D574, D1075 to D1079), 2026-12-20. NDI and Spout verified end to end on LIGHTNING, in OBS Studio as well as by independent receivers; the list of senders verified with five at once.**
  - [research/m06-ndi-spout.md](research/m06-ndi-spout.md) covers the SDK and runtime story, licensing, pixel formats and costs. It also holds a survey of how Synesthesia, Resolume, TouchDesigner, MadMapper, OBS, vMix and Millumin expose sharing.
  - **Built:**
    - Settings > Output > Sharing, saved: Spout and NDI on or off, editable names, NDI groups and a frame-rate cap, and a shared size (the picture's own, or 720p to 4K). The same options exist as one-run flags: `--spout`, `--ndi`, `--ndi-groups`, `--ndi-fps` and `--share-size`.
    - The final picture is shared, and blackout blackens it. While no scene plays, black goes out on both senders, so a receiver that connects first shows black.
    - `strobe_gfx::share::ShareStage` scales the picture or blacks it out. For NDI it packs UYVY on the GPU and reads it back through a fenced ring. NDI sends asynchronously, and does nothing while it has no receiver.
    - Spout shares the picture's own texture when it can. It creates the sender on the first frame, uses `UpdateSender` on a resize, and calls `Release` on drop.
    - A status line shows names, size, NDI receivers and rate. Each sender's failure is said once on its own row.
    - NDI's licence lines and links are beside the choice and in About.
    - A clean feed: a second Spout sender with the picture before the post stage, never blacked out, under its own name (D574, `--spout-clean`).
    - **A list of senders** (D1075 to D1079, 2026-12-20), replacing the three fixed ones: up to eight, each Spout or NDI with its own name, picture (the full output or the clean picture, so an NDI stream can be clean), and for NDI its groups and frame-rate cap, added, renamed, switched and removed while the show runs and saved. Names are unique per protocol; old settings load as the same senders; `--spout`, `--spout-clean`, `--ndi`, `--ndi-groups` and `--ndi-fps` keep their meaning for the run (D1077). One stage per source, so senders of one picture share one scaled draw and one readback, whatever their number (D1076); each fails alone and says so by name (D1078). Not built, by decision: alpha (D1103), per-sender size (NDI audio is built: D1100 to D1102, below).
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
    - The cap's delivered rate on a quiet LIGHTNING (2026-12-20, `release-fast` of `dae97385`, NDI Tools 6.4, a `grafton-ndi` receiver on the same machine, 20 s a run, 3 runs a setting, order rotated, load 1 to 5%): `--ndi-fps 30` delivered 30.00, 30.00 and 30.00 fps; `--ndi-fps 60` 58.99, 59.00 and 58.99 and no cap 58.99, 59.00 and 59.02 (the show runs at the display's 59 fps); 1280x720. Detail in BENCHMARKS.md (2026-12-20).
  - **Verified for the list of senders (LIGHTNING, 2026-12-20, `release-fast`, a shared machine, NDI Tools 6.4):** five senders at once from a saved list at 1280x720 (Spout full output, Spout clean, NDI full output capped at 30, NDI clean, NDI full output), each read by its own receiver process (a Spout 2.007 receiver, `strobe-output`'s NDI receiver). With the show blacked out the three full-output senders delivered black and the two clean ones the scene, upright; delivered rates 58.6, 58.6, 30.0, 59.0 and 59.0 fps (the show runs at 59). Cost against `dae97385`'s build with the old flags, and the numbers, in D1079 and BENCHMARKS.md.
  - **Verified for the list of senders, second pass (LIGHTNING, 2026-12-20, a shared machine; other sessions were building during the run, which the cost figures do not hide):**
    - A receiver watching an NDI sender through live changes (2026-12-20, NDI Tools 6.4, a probe with `strobe-output`'s real `Output`, `NdiSender` and `NdiReceiver` in one process, 1280x720, eight phases of 6 s, two runs): the rate went 60, 30, 24, 60, 60, 15, 60, 0 (the default of 60) through `set_rate`, and the picture's content changed twice. Every frame sent was received in every phase (360, 180, 144, 360, 360, 90, 360, 360), the longest gap was one frame of the slower rate (67.5 ms at 15 fps), and the receiver never disconnected or reported an error. It covers the sender and the sink, not the Settings page or a third-party receiver.
    - Eight senders at once, four Spout and four NDI, both pictures, each read by its own receiver process, 300 s at 1280x720: every receiver delivered 58.9 fps (17,671 to 17,676 frames), the show's own rate. Strobe's process used 135% of one core (machine load 21 to 32%), its working set was 317 MB at the start and 318 MB at the end, its private bytes 857 and 858 MB.
    - The list edited in a real window, input sent as messages to Strobe's own window (add, rename, a refused duplicate name, change the picture, turn off, remove, quit, start again): the saved file after each step, and the list that came back after the restart, matched what the window showed. A refused rename leaves the name unchanged and says why on the row.
    - A refused sender opens once its twin is turned off, renamed or removed; a new picture or frame-rate cap is applied to the running sender and only a new kind, name or group reopens it (`output::tests`).
  - **NDI audio (D1100 to D1102, 2026-12-20):** each NDI sender has a Sound switch, off by default and off for older settings (`--ndi-audio` for a run). It sends the audio input Strobe analyses, every channel (up to 16) at the device's own rate as float planar, through three pre-allocated lock-free stages that drop and count when full (the audio callback does one atomic load while no sender wants it; no receiver, no capture); a changed or lost input never stops the video. Picture and sound are stamped from one clock by Strobe (D1101), not by the SDK. Synthetic audio makes no sound and the row says so (D1102). Our own NDI receiver still ignores audio (M-07).
    - **Verified (LIGHTNING, NDI Tools 6.4, a probe with `strobe-output`'s real `NdiSender` and a `grafton-ndi` receiver in one process, 1280x720 at 60 fps):** flash timecode minus click timecode +0.0 ms with Strobe's stamps against +30.0 ms (+16 to +40) with the SDK's; a mid-stream change from 48 kHz stereo to 44.1 kHz six channels left the picture's longest gap at 17.6 ms; a sound send costs 40 us at the median (p99 62 us); unit tests for the queues (full, empty, a device changing format), the plan and the saved list, and the headless-GL test that the stamp comes back with the frame (Mesa, both dialects).
    - **Not verified:** a real input device through the whole path (a microphone, the loopback of the speakers) into a receiver by ear; the input device's own latency, which is not added to the stamp; OBS, vMix or Resolume playing the sound with the picture; the cost on the T480.
  - **Still not verified:**
    - Resolume, TouchDesigner or MadMapper as receivers (OBS is checked).
    - NDI to a second machine over the network, and for 30 minutes; the cap on a display faster than 60 Hz (LIGHTNING's is 60 Hz).
    - The list's cost on the T480; a Settings run with eight senders on a real second machine; the list on Linux or macOS (Spout is Windows only, NDI is untested there).
    - The frame cost on the T480 (`strobe-bench --share` there).
  - **Left, in demand order:**
    - Spout and NDI input as a media source: its own item, M-07 (D575).
    - Alpha (D248, D1103): not built. The picture never holds a scene's alpha: the final pass is forced to 1 (D192) and the compositor, the share draw and the UYVY pack write 1 or pass it on, so a Transparency switch could only carry rubbish or a key Strobe has not defined. It waits for C-01's Alpha Channel meta control (what alpha it writes: M6 in research/c01-media-group.md), built in the post stage as a straight alpha written last; then the sender side is a per-sender choice (Spout shares RGBA already; NDI UYVA or BGRA, cost to be measured against UYVY at 1080p60, with the first cut's synchronous RGBA path at 4.0 ms against 0.38 ms for the UYVY pack on the RX 580).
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
- **Status:** **Built: screen, dome and sphere (D760), immersive mode with five demo scenes (D761), and controllers that steer any scene without looking (D762), all behind the off-by-default `vr` feature, 2026-11-29; run on the owner's Vive Pro under SteamVR (owner report, 2026-12-19), measurements not yet taken.** Only in a build made with `--features vr`; no release carries it. Setup for a Vive Pro: [VR.md](VR.md). **Sweep 2026-12-20:** Left (a person with the Vive Pro and SteamVR, nothing else): the measurements in Work 1 and the 90 Hz and 30-minute acceptance. **Settings page built (D1070 to D1074, 2026-12-20):** Settings > VR, saved under `[vr]`, applies at once, says the loader's and the headset's state in words. Code left only if the experiment is kept: rebindable controls, the loader pinned (Work 3).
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
  1. It has been run on the Vive Pro under SteamVR (owner report, 2026-12-19). Not yet measured or recorded: following [VR.md](VR.md), each mode and demo scene, head movement and the stereo depth, the controllers (bindings, swipe rate, haptic strengths, the label's place), recentring, taking the headset off and putting it back, closing SteamVR mid-show, scene changes in immersive mode, and the frame rate with the output window shown and hidden.
  2. ~~Compile an immersive scene's eyes beside its own asynchronous load (D555), and mirror `syn_Media` to the eye players~~ Done (D860); runs on the Vive Pro with the rest (owner report, 2026-12-19), its own check not recorded.
  3. ~~A Settings page in place of the flags~~ Built (D1070 to D1074): the mode, eye resolution, distance, screen width and height and dome tilt, saved and applied live; the loader and the headset's state, each failure's reason, what is being sent, and Try again. Tested with no runtime and no headset, and on the state text; **what it shows with a headset on is not yet checked** (the state going to "In use", the eyes' size, a live change and turning off with the headset on). Then, if the experiment is kept: controller bindings the operator can change (D1074: not code-only), and the loader pinned in `scripts/native-deps.json` if it ever ships.
- **Acceptance:** 90 Hz without reprojection on the Vive Pro at its recommended size, for a mid-weight library scene in screen mode and for Neon Horizon in immersive mode. Every setting of a VR scene reachable and changeable by feel from the controllers. Each failure said once. A 30-minute session with flat memory.
- **Dependencies:** the Vive Pro, SteamVR and Khronos's `openxr_loader.dll`.

### M-09 A Spout or NDI sender that failed comes back by itself
- **Status:** Done (#252, D891, 2026-12-18; review 2026-12-18). A Spout, clean-feed or NDI sender that is down is opened again on a 1 s doubling to 30 s backoff (`strobe_output::Backoff`) from `Sharing::frame` on the render thread; only the change of state is said, and receivers are recounted on recovery. Tests: the schedule, and a fake sink that fails three opens then recovers (retries at 1, 3, 7 and 15 s).
- **Priority and effort:** P1, M.
- **Evidence:** `strobe_output::Output::reopen` has no caller outside its tests; `strobe-app/src/output.rs` `Sharing::apply` opens a sender only when the asked name or options change, and a failed open is not retried either. One failed send after a resize or a driver blip, or a start before the network is up, leaves the feed to the mixer or OBS dead for the night with one line in Settings, while the show plays on.
- **Work:** none left in code. The real check on LIGHTNING (killing and restoring the NDI runtime's reach) has not been done.
- **Acceptance:** an `output::tests` case with a sink that fails N times: reopened on the schedule, said once, receivers counted again; then a real check on LIGHTNING by killing and restoring the NDI runtime's reach.

### M-10 The pointer is hidden on the output
- **Status:** Done (#252, D891, 2026-12-18; review 2026-12-18). `pointer::Pointer` hides the pointer over the output while fullscreen and after 2 s idle when windowed; moves still reach the scene's mouse. Tested on a fake window.
- **Priority and effort:** P1, S.
- **Evidence:** nothing in the app calls `set_cursor_visible`; a pointer resting where the fullscreen output opens, or dragged across to the projector, is drawn on the audience's picture.
- **Work:** none left in code. The check on a second display has not been done.
- **Acceptance:** a test of the hide rule on a fake window; a check on a second display.

### M-11 A test card for setting up a projector
- **Status:** In progress (#252, #276, D892, D964, 2026-12-18; review 2026-12-18): `strobe_gfx::TestCard` (grid, corner marks, 16:9 and 4:3 frames, a 16-step ramp, a moving bar) with render tests at known pixels in both dialects; `toggle_test_card` (Ctrl+T) draws it over the final picture, the window, Spout and NDI, the clean feed keeps the scene, blackout wins.
- **Priority and effort:** P2, M.
- **Evidence:** no test pattern, grid or bars exists outside test fixtures; focus, corners, aspect and overscan are set up today on whatever scene is playing.
- **Work:** Left: a look on a real projector (hardware), then the decision on a four-corner warp.
- **Acceptance:** a render test of known pixels (corners, ramp steps) in both dialects, with the clean feed untouched.

### M-12 Sharing keeps the machine awake, and NDI's rate matches what it says
- **Status:** Done (#252, D891, 2026-12-18; review 2026-12-18). `KeepAwake::follow(fullscreen, sharing)` holds one request for either reason and logs which; NDI with no cap paces at the advertised 60 fps with fixed deadlines, so 144 Hz at 60 packs about 60.
- **Priority and effort:** P3, S.
- **Evidence:** `KeepAwake::follow` holds the display request only while the output is fullscreen, so a windowed or hidden output that feeds Spout or NDI can idle to sleep mid-set. `NdiSender::open` advertises 60 fps when the cap is 0 while the app sends at the display's rate, 75 or 144 on such outputs.
- **Work:** none left.
- **Acceptance:** an `awake` test that sharing with a windowed output holds one request; the synthetic-clock test extended: no cap on 144 Hz gives about 60 packs a second.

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
- **Status:** Built; the TLS decision is made (D258): HTTPS is the operator's own reverse proxy with a real certificate for a domain they own, and `--remote-proxy NAME` lets that proxy in, from this computer only, with an `https://NAME` origin and a `wss:` policy (tested). No self-signed certificate, no warning to click past. On the owner's request the manifest, icons and a network-first service worker landed ahead of the device tests (D517), for the remote and the projector page, both restyled in the website's design; the worker runs only in a secure context, so over plain HTTP the pages install as home-screen shortcuts without it. Left: Android Chrome and iOS Safari through such a proxy over Wi-Fi, including the install prompt, an offline launch and an update.
- **Work:** compare user-managed local HTTPS/reverse proxy and future certificate-enrolment options; do not tell users to bypass warnings; test the installed app on both phone platforms.
- **Acceptance:** Android Chrome and iOS Safari tested on real devices over Wi-Fi; sleep/resume, rotation, roam, browser restart, updates and revocation tested; only then advertise installable PWA support.

### L-08 Remote soak and operational docs
- **Status:** Built (docs); the soak is open. `docs/USER_GUIDE.md` has "Remote control from a phone": enabling it, pairing, the trusted-network-only limit of plain HTTP, the Windows firewall prompt (allow private networks only), and turning it off; it claims no HTTPS or PWA. The listener is always visible while on (title bar "Remote on" with the connection count) and has a one-click Stop beside it (D254). **Not done:** the T480 soak (multiple phones, stop/start, Wi-Fi loss, command floods, idle CPU and memory, frame time) and seeing the Windows firewall prompt on a real machine. Left: needs two or more phones and the T480 as host (devices and a person).
- **Work:** test multiple clients, stop/start, Wi-Fi loss, Windows firewall, idle CPU/memory, command floods and pairing lifecycle on T480; document trusted-network-only limits if TLS is absent.
- **Acceptance:** no render regression or unbounded resource growth; listener always visibly enabled and has a one-action desktop kill switch.

### L-09 Projector power on the real projectors
- **Status:** Built; verified on real units in part. The service now runs as the show's user (S4U) from a folder they own and is updated by the show launcher at logon (D518); the mini PC still needs one elevated `install.ps1` run and the launcher lines (MINIPC.md, "Still to do"). `strobe-projector` (D502) replaces the Python tool of PR #45, which had been verified on the venue's PT-DZ6700 and VPL-PHZ10 (on, off through a 172 s cool-down, wake from standby, API auth, the service after a reboot). On 2026-10-27 (Task M30, [MINIPC.md](hardware/MINIPC.md)) `install.ps1` replaced the Python install on JAJA-MINI-PC, and the Rust build passed on both units: discovery, status, the SYSTEM task, API auth, on with `--wait` (20 s Panasonic, 16 s Sony), off through the cool-down (171 s, 3.5 s) and wake from standby, twice, within a second of the Python tool. Left on the real units: the reboot check, Settings > Projectors and the phone page. The NTCONTROL fallback has never switched a real unit in either language. One command at a time per unit holds within a process only: Strobe and the headless service can each command a unit at once. **Sweep 2026-12-20:** left needs the venue (JAJA-MINI-PC and the PT-DZ6700 and VPL-PHZ10 units, a person on site): the reboot check, Settings > Projectors, the phone page, the NTCONTROL fallback on a real unit; whether Strobe and the service need a shared lock is a code decision that waits on those runs.
- **Work:** on JAJA-MINI-PC, run `install.ps1` over the Python install (it migrates the config and replaces the task); repeat the README's checks with `pj` and with Settings > Projectors: status in standby, on with `--wait` through the lamp strike, off through the cool-down, the page from a phone on the Wi-Fi with the token link, the service after a reboot with nobody logged in, and Strobe's "Web page" switch saying the port is held while the service runs. Force the fallback once (a wrong PJLink password on the Panasonic) and switch it over NTCONTROL. Decide whether two processes need a shared lock (a lock file beside the config) or one host only.
- **Acceptance:** results with timings in the tool's README; no command sent mid-transition (the unit's own log or a `--wait` trace); the fallback switches the PT-DZ6700; the reboot check passes.

### L-10 Live performance feed for a watching controller
- **Status:** Built (D567). A desktop controller sends `perf_open` and gets a `perf` sample once a second: frame rate, late and missed frames, worst gap, GPU and CPU time, scale, the control window's redraw cost by part, and the slowed and not-foreground states. The counting is the minute `perf:` line's (`stats::PerfWindow::take_after`). No lease and no picture stream are needed. The desktop viewer draws it as a strip with a one-minute trend. `strobe --watch-perf HOST:PORT --remote-trust FILE [--perf-csv FILE] [--perf-seconds N]` prints it with no window. Tests in `strobe-remote` (protocol, bridge, `tests/server.rs`) and `strobe-app` (`stats`, `perf_feed`, `perf_watch`, `desktop`, `cli`). Phones may watch it too, on the phone page's Stats tab (D766). **Run 1 done (T480, build dbfaa4b1, native, `g08` playlist, 30.25 min, log `strobe-20261219-231317-7292.log`, no watcher):** 60.0 fps in every window after the first, 36 missed refreshes (33 in minute 1, the launch prerender), worst gap after the start 49.4 ms, working set and private bytes flat, 0 runtime compiles. It is the baseline: the playlist ran 30-minute cues, so only two scenes played. **Runs 2 and 3, 2026-12-19 (T480, build ff24c30e, `g08-60s.toml`: 22 scenes cycling at 60 s cues, one run per arm):** watched with `--watch-perf --perf-csv` and unwatched, but the watcher ran on the T480 itself, not from another computer. Minutes 2 to 30: watched 618 late and 651 missed of 103,764 frames, unwatched 458 and 473 of 103,942. Light scenes were 0 and 0 in both arms; the whole difference fell in the heavy-scene minutes (9 to 13, 19 to 23), where adaptive resolution was already at its lowest steps. Working set up about 11 MiB over the half hour in both arms (213 to 224 MiB), 199 to 246 in between with the scene, no steady climb. The CSV matched the minute's `perf:` line exactly (1784 rows, no gaps). Ctrl+C did not stop the watcher: a release build has no console, so it was sent no control event; fixed in D1055 (`strobe_diag::console`). **Acceptance not met and not shown:** a local watcher cost about 35% more late frames when the GPU was saturated, one run per arm, noise unmeasured. **Left:** only the runs: the same pair with the watcher on LIGHTNING (the desktop-control host is approved and has run), a repeat of each arm to size the noise, and the strip checked by eye.
- **Work:** on the T480 (or the mini PC), run a 30-minute show soak with `--watch-perf` connected from LIGHTNING and `--perf-csv` on, then 30 minutes without a watcher, and compare the host's `perf:` lines. Check the viewer's strip by eye in a real two-machine session.
- **Acceptance:** the host's `perf:` lines show no more late frames or missed refreshes with a watcher than without one, within run-to-run noise. The CSV is whole to the last second after a Ctrl+C (D1055: met in a real console, see the decision). The strip's numbers match the host's log for the same minute.

### L-11 The desktop remote as drawing data
- **Status:** Built (D870), 2026-12-17, on the owner's report that full desktop control was laggy and unusable. The host sends its UI pass as data (shapes, text layouts sent once and then named, textures when a shape first uses them, nothing for an unchanged frame) as binary WebSocket messages. The controller draws it natively and 1:1, its own line small in the bottom status bar; the host's window is not resized or laid out again. The JPEG path stays for older peers. Tests: `desktop::paint` (round trip, unchanged and changed frames, generations, refused textures, thumbnails sent once), `desktop` (`the_hosts_ui_arrives_as_drawing_data_at_its_own_size_with_no_pictures`), `strobe-remote` (binary frames, the paint queue, the request frozen). First two-machine run, 2026-12-17: the T480 hosting on Wi-Fi, LIGHTNING controlling from another subnet. Sharp, 1:1; the host window never changed size or layout and did not flicker; clicks, a slider drag and a reset showed within a 0.4 s screenshot; the host held 60.0 fps with 0 missed refreshes and a 22-82 ms worst gap a minute, its control window 3.13 ms a redraw. Three wheel faults it found are fixed (D870, "The wheel"). **Measured, 2026-12-18 (D871):** the controller now meters its link (bytes a second, and input to frame as a median and 90th percentile, every 10 s in the status tooltip and the log). It found an idle host sending 285 KB a second: every shape resent on any change, icon layouts made fresh each frame, and the rows sent with every frame. Now shapes go as a delta, layouts are named by content, and rows go only when they change. On LIGHTNING, host and controller over its LAN address: idle 2.0 KB/s (a progress bar that moves, and the clock), 3.4-7 KB/s while the pointer moves, input to frame 22-33 ms median. **Live preview (D878, 2026-12-17):** the controller shows the host's scene preview again (D514 had it off while controlled): `desktop_preview` asks for it, the host sends a 384 px q70 JPEG at about 10 fps as a binary `SPV1` message drawn at the preview's slot in the paint stream (paint format 3), so the host's badges stay over it, only when it changed (kept alive each second), in one newest-wins slot that never waits behind paint frames; an older host or controller keeps D514's behaviour. Tests: `strobe_remote::desktop` (message, refusals, newest wins, nothing unasked), `lan_preview`, `desktop` (placement, stall dim, old host, end to end). **Between two machines, 2026-12-18 (D871 build, b01a9c9):** the T480 hosting on Wi-Fi, LIGHTNING controlling from another routed network, paired by approval. The first full frame came at 24.6-24.8 KB/s, then idle held at 3.4-4.0 KB/s, a pointer wiggle at 3.8-3.9 KB/s, and a slider drag at up to 17.6 KB/s. Input to frame was 7 ms median, with 90% within 21-28 ms. The host held 60.0 fps with no WARN or ERROR. Two faults were found. First, the session dropped twice, once about 112 s in during a drag and once about 142 s in while idle. Both ends saw the other close and neither logged why. D879 now logs the cause on both ends, and an approved controller reconnects by itself; the cause is still to be named on a third run. Second, after one drag on a control row drawn on the controller (D515), the next press on that row did not drag until a click landed elsewhere. Headless tests (#246) do not reproduce it, so the controller now logs at debug when a bank's copy is rebuilt and when the rows stop or start being drawn; the third run should take it with `STROBE_LOG=info,strobe_app::desktop=debug,strobe_app::remote_controls=debug`. **Not done:** the preview's cost on the T480 and over Wi-Fi, and its bandwidth between two machines. **Not done:** the same readings between the T480 and LIGHTNING, and an idle host whose UI is truly still under 1 KB/s confirmed there. **Sweep 2026-12-20:** Left (two machines, T480 and LIGHTNING, one session): a third run with `STROBE_LOG=info,strobe_app::desktop=debug,strobe_app::remote_controls=debug` to name the cause of the two dropped sessions and the swallowed second drag, the lag in both directions, the preview's cost on Wi-Fi, and an idle host under 1 KB/s. That run needs a build with #377 on both machines: the builds that dropped read their sockets with a 4 ms timeout at both ends, where the Windows race of D1143 (L-26) is likeliest, so without the fix it may only show that fault again.
- **Work:** between the T480 and LIGHTNING, in both directions: measure the lag from a click to the controller's screen, and bytes a second idle and while dragging a slider or scrolling the library; watch the host's `perf:` lines while it is controlled and covered by the output.
- **Acceptance:** a click shows on the controller within about 80 ms on wired or good Wi-Fi; an idle host sends under 1 KB a second; the host's show keeps its frames while controlled, as with no controller.

### L-12 The phone page never sends into a dead link or calls it "Sent"
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). The page refuses taps into a stalled link, shows no optimistic "Sent", toasts "no answer", pings every 2 s with a 5 s stale limit, dims when stale, and arms then confirms Skip section and Forget.
- **Priority and effort:** P1, M.
- **Evidence:** `controller.html` `send()` checks only that the socket is open and the click handler shows "Sent" at once; the stale mark comes after 12 s of silence with a ping every 5 s, and on becoming visible again the page reconnects only when it has no socket. Taps during a six-second Wi-Fi stall are buffered and can all arrive together: three Nexts at once, or a Skip section. Once disconnected, only buttons with `data-command` or `data-act` are disabled: preset and macro buttons stay live and do nothing silently, and the scene, time and BLACKOUT state keep their last values undimmed. Skip section is one tap, and Forget this device (36 px, beside Install) drops the token with no question.
- **Work:** none left in code. The acceptance's real phone walked out of Wi-Fi range has not been done.
- **Acceptance:** a Node WebSocket harness with a black-holed server: no frame is written after the stale mark and the toast says no answer; page tests that a tap while closed toasts and that Skip section needs a second tap. Then a real phone walked out of Wi-Fi range.

### L-13 Two faders at once do not disconnect the phone
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). A paired client over its rate gets Busy and keeps its connection (an unpaired one is still closed with 1008); the page sends all faders from one queue at 8 a second.
- **Priority and effort:** P1, S.
- **Evidence:** each fader on the phone page sends every 125 ms, eight a second; an authenticated phone's bucket refills at 10 a second with a burst of 20, and `session.rs` `spend()` closes the socket with 1008 when it is empty. Two thumbs on Master and Brightness send 16 a second, and with pings and picture requests the page drops to "Disconnected" after about three seconds, mid-gesture.
- **Work:** none left.
- **Acceptance:** a `tests/server.rs` case: an authenticated client sending 16 `act` messages a second for 6 s stays connected; `a_flood_is_cut_off` still holds for an unpaired client.

### L-14 One device cannot hold every connection slot
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). A per-address cap on unpaired connections, with eviction of the oldest.
- **Priority and effort:** P2, M.
- **Evidence:** `server/mod.rs` `accept_loop` counts eight connections in all with no per-address cap; a silent socket holds a slot for 5 s and one that says hello and pings for 120 s without ever pairing. A guest laptop on the venue's Wi-Fi looping connects keeps the operator's phone at 503.
- **Work:** none left.
- **Acceptance:** `tests/server.rs`: one address opens eight silent sockets and a paired client from another is still served; one address cannot hold more than its limit.

### L-15 Token rotation tolerates two pages of one phone
- **Status:** Done (#251, D894, 2026-12-18; review 2026-12-18). Two unused rotation tokens are kept.
- **Priority and effort:** P3, S.
- **Evidence:** `clients.rs` `authenticate_at` replaces the pending next token on every authentication, and the existing test asserts that an unused one is replaced. A home-screen app and a browser tab share one stored token; reconnecting together after a wake, the page that stores last can hold a token that is neither current nor pending, is refused, clears its tokens and needs approval again mid-show.
- **Work:** none left.
- **Acceptance:** a `clients.rs` test: authenticate twice with one token, then with the first rotated token, and succeed.

### L-16 The phone's lists hold still, and a jump names the list it was read from
- **Status:** Done (#271, #281, D944, D946, D967, 2026-12-18; review 2026-12-18). Cue and fav acts carry the lists revision they saw; the page redraws only the changed sections, keeps the armed row and never scrolls on a redraw. The split of presets and favourites from the library message is declined (D967: the section redraw made it not worth the protocol change). The page tests are string checks, not a browser.
- **Priority and effort:** P3, M.
- **Evidence:** `controller.html` `renderLists` clears the armed row, rebuilds the cue list, the scene grid and the pads, and scrolls the grid to the playing scene, on any change to the lists message, which carries presets and favourites beside the whole library; a cue advance that changes the presets disarms the row the operator had tapped and moves the grid under their thumb. On the host, `lan_show.rs` `still_named` guards a cue action by scene name only (D852 preferred names to revisions), so a playlist that repeats a scene passes a stale index after a cue was removed; a fav slot has an existence check alone.
- **Work:** none left (the split is declined in D967).
- **Acceptance:** a page test: arm a scene, send lists differing only in presets, the row stays armed and the scroll position holds; a `lan_show.rs` test with a repeated scene and a removed cue that refuses.

### L-17 A pairing request is seen wherever the operator is looking
- **Status:** Done (#271, D944, 2026-12-18; review 2026-12-18). A request banner in the banner strip of every view (Open, Deny), worded as new, already paired or same name at another address.
- **Priority and effort:** P2, S.
- **Evidence:** a waiting request changes the title bar's chip text and shows Approve and Deny on Settings > Remote only; in Perform nobody notices, the request expires after 90 s and the guest asks again. The request's label is the name the client chose, a browser word and its address, with no sign of whether that name is already paired.
- **Work:** none left.
- **Acceptance:** a shell test with one waiting request in Perform; a banner text test for a duplicate name.

### L-18 Remote housekeeping: revoke and stop off the frame, one write per frame, fair discovery, timed taps
- **Status:** Done (#251, #281, D894, D965, 2026-12-18; review 2026-12-18). A per-source discovery limit, a small WebSocket frame in one write; revoke, revoke all, desktop-off and stop run on a thread (`Revoker`, `Lan::stop` with `stop_and_wait`); a phone's tap carries `at_ms` and `TapClock` places taps on the phone's clock down to `Capture::tap_at`. The unix-only revoke test was not run on Windows.
- **Priority and effort:** P3, M in all.
- **Evidence:** `Lan::revoke`, `revoke_all` and turning desktop access off save the client store on the calling thread (a sync, with up to ten 20 ms retries on Windows), and `Lan::stop` joins the accept thread and the discovery responder inline, where `follow_address` already hands the same teardown to a thread: a click mid-show can cost the output 100 to 300 ms. `server/ws.rs` `write_frame` writes the header and the payload separately with Nagle off, two segments a message on a 60-a-second paint stream. `discovery.rs` answers from one budget of 20 replies a second for every asker, so one flooding device empties everyone's host list. A phone's tap tempo is timed by when the host's frame reads it, so Wi-Fi jitter of tens of milliseconds bends the tempo.
- **Work:** none left.
- **Acceptance:** a `lan.rs` test that revoke returns while the save lock is held (the style of `the_control_window_does_not_wait_for_the_client_list_to_reach_the_disk`); a `ws.rs` test that a small frame is one write; a discovery test that a second source is answered during a flood; a test that taps 500 ms apart on the phone's clock read 120 BPM whatever their arrival times.

### L-19 The swallowed second drag: three experiments, and the keyboard after a row
- **Status:** In progress (#265, D916-D918, 2026-12-18; review 2026-12-18): reproduced headlessly. A tap on a value bar opens its number entry after 0.3 s, and while open the bar ignored every drag until focus left the field; a press on the bar outside the field now closes it. The other two experiments (rows replaced between drags, a whole gesture in one pass) and the keyboard after a row press did not reproduce, so nothing was changed for them and tests pin them.
- **Priority and effort:** P1, S for the experiments.
- **Evidence:** traced, a press on a drawn row is decided per press and egui clears a stuck drag at the next release, so a state that lasts "until a click elsewhere" must live in a widget or in focus. Candidates, most testable first: (a) the row stops being drawn or its bank copy is rebuilt around the first edit (`rows_for` wants an exact revision when not carried; `draw_row` returns false when the bank or target is missing), so the press goes to the host instead: #249's debug lines log exactly this; (b) the value bar's number entry (`ui/controls.rs`): a press and release within 6 px and 0.8 s opens a text field 0.3 s later and drags are ignored while it is open, ending only when it loses focus; a true drag cannot open it, so this fits only if a tap landed on the row, but no test taps a row and waits; (c) a press, a long move and a release inside one of the viewer's 33 ms or 500 ms passes gives egui no drag; (d) the focus rule below. Separately, a press on a row does not ask for focus on the picture (`desktop.rs` `interact`), egui drops the picture's focus, `Input::Reset` goes to the host, and keys typed afterwards are not forwarded until a click on the picture: nudge a slider, then type in the host's library search, and the keys vanish.
- **Work:** 2026-12-20, two real Strobes on loopback (debug log on the controller): a tap on a Glow bar (number entry opened), then a drag from the same spot moved it from 1.00 to 2.00, and a second drag moved it back, so the second drag is not swallowed; a drag on a row, then Ctrl+F and typing, reached the host's library search ("aur" filtered 124 scenes to 2). The controller logged `control rows drawn at revision 54 (1 layouts held)` and no `not drawn`. Neither case reproduced, which agrees with D916-D918. **Left:** the same on two machines over Wi-Fi (L-11), where the operator saw it.
- **Acceptance:** the cause named in L-11 from a log or a failing test, then a test that holds it fixed; a test in the style of `a_second_drag_on_a_row_moves_it_as_the_first_did`: a row press, then a key, and the key reaches the host.

### L-20 A desktop session survives a scroll burst, a slow link and a flapping host
- **Status:** In progress (#265, #271, #281, D916-D918, D966, 2026-12-18; review 2026-12-18): the host sums a run of scroll events; the scene preview times each write and a write that times out with no byte out drops the picture, and part-way the rest is finished first, so the session survives (`write_resumable`; a server test with a reader stalled five times the write timeout); the controller's retry count restarts only after a session that lived 30 s.
- **Priority and effort:** P1, M.
- **Evidence:** `strobe-remote/src/desktop.rs` `submit` merges only consecutive pointer moves (D726); every wheel event takes one of 128 slots, the host drains once per control-window frame, and the 129th event ends the lease, so scrolling the library through a one-second host hitch (a scene compile) drops the session. `push_paint` and `push_desktop_preview` write blocking with a 2 s timeout that ends the session, and the preview (a 384 px JPEG every 100 ms while the picture changes) has no feedback from the link; it has never been run across routed Wi-Fi, where L-11's runs predate it. In the controller's `work()`, the retry count returns to 1 whenever a session showed a picture, so a host that drops each session after its first frame is redialled every second without end, a whole frame each time.
- **Work:** the slow-link run was done over a throttled loopback with two real Strobes on LIGHTNING (#321, D1020; about 50 KB/s, 40 ms added, an 8 s stall): it found and fixed the first-frames timeout. 2026-12-20: a stall under 2 s in the middle of a frame kept the session (a proxy stopped reading the host's side for 1.5 s and then 1.9 s while the preview was moving 70 KB/s; the proxy's counters show the held bytes released as bursts of 132 KB and 190 KB afterwards, the controller never logged a lost connection and went on logging its link line). **Left:** a real network and reading both logs on the next two-machine run (L-11).
- **Acceptance:** a `strobe-remote` test that 500 scrolls are accepted with the queue under 128; a `tests/server.rs` case with a slow reader that keeps its session and loses preview frames; a schedule test that five two-second sessions give growing waits and an approved controller stops after ten. L-11's "idle under 1 KB a second" stated as measured with the preview off.

### L-21 The controller bounds what a host sends it
- **Status:** Done (#265, D916, 2026-12-18; review 2026-12-18). The controller drops an invalid layout, caps banks and controls, caps path points and mesh sizes, and opens the clipboard window only after Copy, Cut or a command chord.
- **Priority and effort:** P2, S.
- **Evidence:** on the controller, a `DesktopLayout` message's rows go into the view without `ControlLayout::valid()` or the row cap, which only the host applies to itself; the bank count of `DesktopControls` is unbounded; a path piece's point count is bounded only by the whole message's size. The controller draws a widget per row each frame, so whatever answers at the address typed in (plain HTTP, the host is not authenticated to the controller) can stall the controller's own show. The host may set the controller's clipboard for 3 s after any input batch, pointer moves included, so in practice whenever the pointer is over the picture.
- **Work:** none left.
- **Acceptance:** a test that a layout of 100,000 rows with NaN rectangles draws nothing within a time bound; a worker test that a clipboard message after moves alone is ignored.

### L-22 Desktop remote polish: the host's cursor, mixed DPI, fewer wake-ups
- **Status:** In progress (#271, #281, D945, D967, 2026-12-18; review 2026-12-18): the host's cursor travels in the paint frame; a drawn session's thread sleeps on a `Wake` (10 wake-ups a second over ten idle minutes, in BENCHMARKS.md); IME preedit and commit and the host's caret rectangle (paint FORMAT 5); the font atlas is mipmapped on a coarser controller; mixed DPI is in the user guide.
- **Priority and effort:** P3, M.
- **Evidence:** the paint frame carries no cursor icon, text caret or IME state, so a host text field, splitter or link shows an arrow on the controller and CJK input has no candidate window. The controller tessellates at the host's pixels per point with the host's glyph atlas and scales the vertices, so text is sharp only when both machines have the same DPI scale (D870's runs did). The host's session thread and the controller's worker each poll every 4 ms for the life of a session, 250 wake-ups a second a side.
- **Work:** The screenshot pair was taken 2026-12-20 on two real Strobes, host 1.0 with controller 1.5 and host 1.5 with controller 1.0 (`docs/images/desktop-remote-checks/a-*`, `b-*`): text is sharp at 1.0 on 1.5 and legible, a little soft from the mipmapped atlas, at 1.5 on 1.0; nothing is clipped by the remote path. It found that no text caret was drawn in the host's fields on the controller (egui blinks a caret only in a focused viewport), fixed in D1022 and seen blinking in both directions. The same pair showed three layout faults in the host's own UI at 1.5 in a 1100x700 window, now fixed (D1023): the library toolbar overlapped its camera button with the S/M/L control (it is laid out from the width left now), the rail cut its last icon (its entries shrink to the pill's height, then scroll in whole entries), and a pairing banner's Approve was half cut at the bottom of Settings > Remote (the page scrolls it into view); the icon buttons' tooltips no longer read a sentence twice. Layout tests run 1.0, 1.25, 1.5 and 2.0 in 1100x700 and 1366x768 windows (`docs/images/layout-fixes/`). **Left:** a real IME on a second machine (a person).
- **Acceptance:** a paint round-trip test that the cursor survives; a screenshot pair at 1.0 and 1.5 scale; host CPU and wake-ups over ten controlled idle minutes against the baseline in BENCHMARKS.md.

### L-23 Projector power: On waits out the whole cool-down, on PJLink and on the fallback
- **Status:** Done (#257, D904, 2026-12-18; review 2026-12-18). `set_power` waits out a transition for `wait_timeout` (not the 90 s retry budget), NTCONTROL busy and ER401 answers are retried, and the budgets start once the unit lock is held. Tests with scaled fakes: one power command after a cool-down longer than the retry budget, an NTCONTROL unit that answers ER401 for a while, and a transition that never ends.
- **Priority and effort:** P1, S.
- **Evidence:** `strobe-projector/src/unit.rs` `set_power` waits while the unit is in transition against `retry_budget` (90 s) and then fails with "still cooling after 90s; not sending power command", though the PT-DZ6700 cools for about 172 s and a 300 s `wait_timeout` exists for after the command. Off, then On half a minute later, shows "working" for 90 s and fails; the operator must press again. It is a safe refusal: no command is sent. Over NTCONTROL, `power_code` reads only on or off, so cooling reads as off, and `with_retry` does not retry the fallback's busy or warming errors, so the wait is skipped there.
- **Work:** none left in code. No real unit has been switched (L-09).
- **Acceptance:** `unit` tests with a fake that cools longer than the retry budget (scaled timings): `set_power(true)` succeeds after the cool-down with exactly one power command; a fake NTCONTROL unit that answers "transition" for N seconds is waited out.

### L-24 The projector page: a session that cannot be cracked offline, a throttle, a safe audit log
- **Status:** Done (#257, D904, 2026-12-18; review 2026-12-18). An HMAC cookie with an expiry from a random per-process secret (so a restart signs phones out), five misses lock an address for 60 s (429), denied requests go to `denied.log` with a per-source and a global cap, `MIN_PASSWORD` is 8 (a password of 6 or 7 characters stops serving the page until changed), the config is saved 0600 and synced, a projector's address must be a literal, and name lookups have a deadline.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-projector/src/server/mod.rs`: the session cookie is one unsalted SHA-256 of a fixed label and the password, valid for a year, the password may be six characters, and wrong passwords are neither counted nor delayed, so one sniffed cookie can be attacked offline at hash speed or replayed. Every denied request writes an audit line with its path, up to 8 KB; the log keeps 10 files of 1 MB, so about 1,300 unauthenticated requests rotate the real record of who switched the projectors away. `config.rs` `save` writes the passwords without a restricted mode on Unix and without a sync, and a host name in a projector's address field is resolved with no time limit before the connect timeout applies.
- **Work:** none left.
- **Acceptance:** `server` tests: ten wrong tries get 429 even for the right password after; the cookie cannot be derived from the password; 5,000 denied requests leave earlier OK lines in the log; a Unix permission test and a `problems()` test for a host name.

### L-25 The projector page service does not block or spawn PowerShell every 30 s
- **Status:** Done (#257, D904, 2026-12-18; review 2026-12-18). A cheap local-address check each 30 s with the full lookup only when it fails or every 5 minutes; `Service::stop` returns at once and `Service::shutdown(limit)` joins with a limit.
- **Priority and effort:** P3, S.
- **Evidence:** `strobe-projector/src/service.rs` re-resolves its bind address every 30 s, which in automatic mode runs `tailscale` and then PowerShell's `Get-NetIPAddress` with no timeout; `Service::stop` joins that thread, and the app calls it on the main thread when the operator toggles the page, changes the port or turns control off, so the window and the output can freeze for the length of a PowerShell start.
- **Work:** none left.
- **Acceptance:** `service` tests: a stable address gives at most one resolve in five minutes; with a resolver that sleeps 3 s, `stop()` returns within 100 ms.

### L-26 A paired phone's socket aborted once in a test
- **Status:** Done (#377, D1143, D1159, 2026-12-21). **Cause:** on Windows, bytes that arrive at the moment a socket's read timeout runs out are taken off the socket and `recv` fails with os error 997; the server took that for a dead socket and ended the session, and the phone's next send failed with 10053. **Proven:** outside our code (12 of 12 connections lost within 22 s) and against the server itself with a 1 ms tick (2 of 8 sessions, 997 in the server's log and 10053 at the client; none of 8 with the fix). UDP has the same race with no error, so OSC lost messages. **Not proven:** that it is what happened in the CI run below, whose server log was never captured; the error, the platform and the timing match. Seen once: run 50890636777, attempt 1, Windows job, `strobe-remote` `a_paired_client_over_its_rate_is_told_busy_and_stays_connected` failed 0.62 s in with a bare `os error 10053`; the rerun of the same commit passed. Which call failed is not known.
- **Priority and effort:** P3, S.
- **Evidence:** every way the server ends a paired session was read and none was found that fits (a paired client over its rate gets `busy`, never a close; a stalled sender's burst is pinned by `a_paired_client_that_catches_up_after_a_stall_is_busy_not_dropped`); about 1,200 runs of the test and 48 of the whole binary under CPU load on Windows did not reproduce it. It may be the runner's TCP stack, or a path not yet seen.
- **Work:** none left. Every timed read goes through `strobe-net`, and `strobe_conventions::timed_reads` fails the build for one that does not. The `Ws` helper in `tests/server.rs` still names who closed the socket, should it recur.
- **Acceptance:** met by `strobe-net`'s two race tests, which fail on Windows without the fix.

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
- **Status:** Built. Context loss is done (D559): the page builds a new engine on the context that comes back and plays the scene again, with the controls as they were. `tests/e2e/play-context.spec.ts` forces it with `WEBGL_lose_context` in Chromium on SwiftShader, and it was run once on an RX 580 through ANGLE-D3D11; a real driver reset and a phone putting the tab away are not yet seen. Browsers are still open: verified only in Chromium (D524). Left: Firefox, Safari and Edge on desktop and a phone, a real driver reset and a tab put away (devices and a person).
- **Work:** run the sandbox in Chrome, Edge, Firefox and Safari on desktop and on a phone, a real context loss included; check the microphone permission flow and the AudioWorklet on Safari; check a long share link in each browser's address bar.
- **Acceptance:** a table of browser × feature results; a forced context loss (`WEBGL_lose_context`) recovers without a reload (met in Chromium, D559).

### W-03 Engine and site in CI, and deploys
- **Status:** Built (D552, D863); the owner's token and a first real deploy open. CI's `site` job runs the `site` lane of `cargo xtask ci` on every pull request that touches `site/`, `scenes/`, strobe-web, strobe-gfx, strobe-scene, strobe-audio, Cargo's manifests or the workflow: `npm ci`, lint, typecheck, unit tests, the static build (which compiles strobe-web to wasm `--locked` and runs `wasm-bindgen` 0.2.129, installed at Cargo.lock's version, which a conventions test holds), then the whole Playwright suite in Chromium's headless shell (D863): axe in both themes, 390 px overflow, navigation, focus traps, the stubbed new release, no console errors, in parallel, and the `/play` specs on one worker on SwiftShader. The job is part of `ci-ok`. The Linux `check` lane clippies `strobe-web` and `strobe-gfx` for `wasm32-unknown-unknown` without `native` (D544, D552). `.github/workflows/deploy-site.yml` (D863) builds the site as the lane does and runs `npm run deploy:cf` on a published release and on manual dispatch, from the GitHub environment `site`; with its two secrets absent it skips with a notice. Left: the owner creates the environment `site` with `CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_API_TOKEN` (Workers Scripts: Edit, Workers R2 Storage: Edit), and a first run proves it (see D863).
- **Work:** add the environment and secrets, run the workflow once by hand, and tick it here with the run's URL.
- **Acceptance:** a pull request that breaks the browser build or the sandbox fails CI (met, D552); a deploy needs no developer machine (met once the first CI deploy succeeds).

### W-04 From image, proved on people and real services
- **Status:** Built (D560): measures, thirteen templates, gates, the gallery, CLIP in the browser, the free service, and a visitor's own LLM with OpenRouter sign-in and API keys. Tested on Chromium with SwiftShader and on LIGHTNING's RX 580, and all templates compile on desktop GL with the eight reference photos. Unit tests fake the providers and Workers AI. Left needs a person: real provider accounts and keys, the owner's blind rating of 50 to 100 pictures, the deployed free service (W-03).
- **Work:** run each provider and the OpenRouter sign-in with real accounts, and fix what differs from the fakes; a blind rating by the owner of 50-100 mixed pictures, including photographs and light-background art, comparing templates alone, CLIP and an LLM; measure a template on floor hardware; add templates where the rating shows gaps; decide whether evolution-strategy fitting earns its place; screen the templates with EA IRIS in CI as well as the browser's own gate; decide the licence generated scenes carry.
- **Acceptance:** a person who has not seen the code picks a scene they would play from most mixed pictures; each provider completes a scene with a real key; the free service answers on the deployed site.

### W-05 A share link is bounded like an upload
- **Status:** Done (#277, D951, 2026-12-18; review 2026-12-18). Fragments inflate with a bound; `parseScene` refuses a scene over the Worker's budget (256 KB, 16 files, 48 KB of pictures); the visitor's own storage keeps the zip's limits.
- **Priority and effort:** P2, S.
- **Evidence:** `site/src/lib/play/files.ts` `decodeShare` inflates a `#s=` fragment with the unbounded `inflate`, while the bounded `inflateWithin` serves only the zip import, and `parseScene` has no limits on files or bytes; the Worker's limits (256 KB, 16 files, 48 KB of pictures) do not apply to a fragment or to stored scenes. A small link that inflates to gigabytes takes the tab down on open.
- **Work:** none left.
- **Acceptance:** a vitest that a fragment of 100 MB of zeros is refused quickly and an oversize scene is refused by `parseScene`.

### W-06 Opening a shared link does not overwrite the visitor's own scene
- **Status:** Done (#277, D951, 2026-12-18; review 2026-12-18). A scene from an address is not stored until the visitor edits or opens something, so a friend's `/s/<id>` no longer replaces autosaved work.
- **Priority and effort:** P1, S.
- **Evidence:** `PlayApp.tsx` loads a shared scene (`/s/<id>`, `#s=` or `?scene=`) in place of the stored one, and its autosave effect stores the scene on the first render, before any edit: an hour of autosaved work is replaced by a friend's link, with no way back.
- **Work:** none left.
- **Acceptance:** a Playwright test: seed the stored scene A, open a mocked `/s/<id>`, reload `/play/`, and A is back.

### W-07 The sandbox says when the engine stopped, and does not loop on a scene that kills the GPU
- **Status:** Done (#277, D952, 2026-12-18; review 2026-12-18). A throwing frame stops the loop and shows "The engine stopped"; `error.tsx` and `global-error.tsx`; a second context loss in ten seconds, or a compile that never came back, holds the scene with Run again and Open blank.
- **Priority and effort:** P2, M.
- **Evidence:** `PlayApp.tsx`'s frame callback queues the next frame first and calls into the engine with no try: after a wasm trap (the engine is built to abort on panic) every frame throws, the canvas is frozen and only the console says so; the site has no error boundary. The scene is stored before it compiles, and the context-loss handler recompiles the current scene on every restore with no count, so a scene that makes the browser kill the context is retried on each restore and again on each reload.
- **Work:** none left.
- **Acceptance:** Playwright: a patched `frame` that throws shows the panel; three forced context losses in a row end on the blank scene with a notice, and a reload after a crash flag does not auto-run.

### W-08 A shared scene's script cannot use the network, and the site sends a content policy
- **Status:** Done (#277, D952, 2026-12-18; review 2026-12-18). The script host loses fetch, XHR, WebSocket, importScripts, indexedDB and the rest before any script runs and is a file (`/generated/script-worker.js`) with its own policy; pages carry a per-page CSP meta with script hashes (`scripts/csp.mjs`); HSTS, Permissions-Policy and `nosniff` on the Worker's answers.
- **Priority and effort:** P2, M.
- **Evidence:** `site/src/lib/play/script-worker.ts` evaluates a scene's `script.js` in a Blob worker that still has `fetch`, `XMLHttpRequest`, `WebSocket`, `importScripts` and `indexedDB`, and the page starts it on load for a shared link. Opening a link can therefore call any host (the visitor's address and browser) and post to the site's own share and read-image routes from the visitor's address. The visitor's stored API keys are out of a worker's reach. `site/public/_headers` sets no Content-Security-Policy, Permissions-Policy or HSTS, and the Worker's own JSON and card answers lack `nosniff`.
- **Work:** none left.
- **Acceptance:** a vitest that `typeof fetch` inside the worker is `undefined`; a Playwright test that a link whose script calls `fetch("/api/share")` makes no request; an e2e check of the headers on `/play/` and on a scene's API answer.

### W-09 Worker and audio loose ends
- **Status:** Done (#277, D953, 2026-12-18; review 2026-12-18). `read-image` uses `readBounded` and checks the JPEG signature; a failing audio tap stops the tracks and closes the context; the shared page's title is the scene's; the deploy workflow skips pre-releases; preview URLs off.
- **Priority and effort:** P3, S each.
- **Evidence:** `site/worker/read-image.ts` checks `Content-Length` and then reads the whole body, so a chunked upload is unbounded where the share route uses `readBounded`. `site/src/lib/play/audio.ts` `openMicrophone` and `openFile` do not stop the stream, the context or the object URL when the audio tap fails after permission was given, leaving the browser's recording mark on. The shared page's `<title>` stays generic (only the card tags are rewritten). `deploy-site.yml` runs on any published release, pre-releases included, and a preview upload shares the production bucket and AI binding.
- **Work:** none left.
- **Acceptance:** unit tests: a streamed 1 MB body without a length gets 413; a failing tap calls `track.stop`; the shared page's title is the scene's; `actionlint` passes and a pre-release is skipped.

### W-10 The sandbox on weak GPUs, a smaller engine, and hostile-input tests
- **Status:** In progress (#277, D953, #311, D1030, 2026-12-18 to 2026-12-19; review 2026-12-18): a hardware-context probe and warning; a resolution governor (halve the pixels after 2 s over 28 ms; `play-governor.test.ts`); `powerPreference`; `wasm-opt -Oz` through the pinned `binaryen` devDependency with a size budget in `build-engine.mjs` (so the `site` lane runs it); `play-hostile.spec.ts`. The Playwright test with a slowed clock (`play-stopped.spec.ts`, "slow frames make the picture smaller") checks that the pixels halve once (each side by the square root of a half) and that frames that recover do not bring them back, 5 of 5 repeats locally. The governor only goes down by design (`governor.ts`: a flapping picture shows each change as a jump), so there is no restore to test.
- **Priority and effort:** P3, M.
- **Evidence:** `strobe-web/src/web.rs` asks for the context without `failIfMajorPerformanceCaveat` or a power preference and with `preserveDrawingBuffer`, so a software renderer is accepted silently; the page caps the device pixel ratio at 2 and nothing lowers the resolution when frames are slow, so a 4K canvas with feedback passes crawls on integrated graphics. `site/scripts/build-engine.mjs` runs cargo and `wasm-bindgen` only, with no `wasm-opt` and no size budget. No e2e test opens a fragment bomb, a script that never returns, a corrupt stored scene, a refused microphone or a browser without WebGL2, and the Worker's routes are tested with fakes only.
- **Work:** The miniflare-backed round trip of the Worker's routes was added in #311 (D1030, 2026-12-19: `site/tests/unit/worker-miniflare.test.ts` runs the bundled Worker in workerd with real in-memory R2 buckets and the share limiter; the AI binding is not covered). Left: a real-hardware check of the governor on a weak GPU (a machine; the governor only goes down by design, so there is no restore to test).
- **Acceptance:** a governor unit test and a Playwright test with a slowed clock that sees the canvas shrink; the lane fails over the wasm budget; the hostile specs fail when a guard is removed.

## Epic G — Graphics backend research

### G-01 Machine-readable shader compatibility report
- **Status:** Done (D195): `cargo xtask corpus` writes `report.json` with the driver each dialect ran on, one record per scene and dialect (status, categorised cause, first error line, compile, first-frame and per-frame times, black/white flags, an FNV-1a checksum of the final frame) and a derived `report.md`. `tests/corpus.rs` runs a working, a broken, a scripted, a bad-JSON, a throwing and a blank scene through it on CI's headless context in both dialects, so a deliberately broken shader is caught and categorised in CI. Run on TORNADO over the real corpus (T6, T18) and on the T480 over the library (Task 30: 12 of 12 in both dialects). The Shadertoy fixtures go through it too (2026-11-05): `tests/corpus.rs` `shadertoy_fixtures_convert_and_pass_the_harness_in_both_dialects` converts every converter fixture as an import does and requires an `ok` record with a frame in both dialects. Nothing left in code; the owner's own shaders on NVIDIA are STATUS_AUDIT's.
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
- **Status:** Open, deferred by design (D292): code to write only if a platform or feature ANGLE cannot serve appears. Vulkan and Metal come
  through ANGLE (G-05 to G-07) with no new renderer. This slice is for a
  platform or feature ANGLE cannot serve, such as D3D12-only features,
  compute, or a target with no GLES.
  - If it is ever built, its front end is glslang -> SPIR-V -> SPIRV-Cross
    (227 of 227 corpus passes, `docs/research/g03-frontends/README.md`'s
    follow-up). It is not naga.
- **Work:** behind a feature flag, implement one representative multipass feedback scene, audio texture, resize, async timing/readback and loss/recreate path; keep GL as fallback.
- **Acceptance:** matching visual tests and load-time shader preparation on T480 and TORNADO; no regressions to GL/ANGLE; release claims distinguish Vulkan, DX12, Metal and MoltenVK support.

### G-05 ANGLE's Vulkan backend on real GPUs
- **Status:** **Done (2026-12-20, LIGHTNING, RX 580; every acceptance line met).** Built; run on a GPU (D485): on TORNADO (GTX 1080 Ti, driver 582.78) `strobe-bench --context window --gl angle-vulkan` rendered the 17 library scenes with images matching ANGLE-D3D11 and frame times within run-to-run noise of it (BENCHMARKS.md, 2026-10-26). It starts only with Electron's `vulkan-1.dll` beside ANGLE, which the release now ships. Before that: CPU Vulkan in a container (D292, [research/angle-backends.md](research/angle-backends.md)). **The T480 (2026-10-27, Task 47):** `ANGLE (Intel, Vulkan 1.2.196 (Intel(R) UHD Graphics 620 ...))`, OpenGL ES 3.1, started first time with the fetched loader; the library 17/17 with the same pass list as ANGLE-D3D11 and no blank frames; frame times beside D3D11's except `12-silicon-atlas` (51.8 ms against 41.4). Vulkan defers pipeline work from link to the first draw: `12-silicon-atlas` links in 28 ms and draws its first frame in 413 ms, against 5453 ms and 5.5 ms on D3D11, so its compile-plus-first-frame is about a twelfth of D3D11's there (see G-08). **LIGHTNING (2026-12-20, build `dae97385`, ANGLE m159 with the shipped Vulkan loader, `ANGLE (AMD, Vulkan 1.3.260 (Radeon RX 580 Series ...), AMD proprietary driver-2.0.279)`, ES 3.1):** the owner's corpus on Vulkan 90/90 with the same pass list as ANGLE-D3D11 (and native), the library 26/26; `strobe-bench` at 1280x720, three runs, order rotated: sum of the 26 mean frame times 22.2 ms native, 22.3 D3D11, 22.4 Vulkan, compile 0.30 s on Vulkan against 6.79 s on D3D11 (`12-silicon-atlas` 7 ms against 1,777 ms) and first frames no slower; a 30-minute soak with 120 scene changes: 59.0 fps in all 30 windows, 1 missed refresh at launch, memory flat, no WARN (output hidden). The written verdict (BENCHMARKS.md, 2026-12-20): not before D3D11; offer it as an explicit choice and at most a third step; the evidence is thin on one GPU, a hidden output, warm driver caches and no GPU-reset run. **The finding of that run is fixed (D1065, #324):** two library scenes with feedback drew a different last frame on Vulkan, because a pass could read the pass before it too early. Strobe now flushes between passes there, and `13-chromatic-rise` went from 15.5% to 0.029% from ANGLE-D3D11, `25-ink-bloom` from 2.7% to 0.002%. Where the fault lies, and other machines, is G-17.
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
- **Status:** Open: code to write (the EGL provider and fetch in Work, D292) and a Mac to test on.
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

### G-09 Float targets are filtered only where the driver can, and a missing float pass is said
- **Status:** Done (#262, D908, 2026-12-18; review 2026-12-18). `Caps::full_float_filter` (from `OES_texture_float_linear` on ES): a filtered full-precision pass falls back to RGBA16F without it, and a `FLOAT` pass on a driver without float rendering adds a scene problem.
- **Priority and effort:** P2, M.
- **Evidence:** `strobe-gfx/src/caps.rs` enables RGBA32F on GLES when `EXT_color_buffer_float` is present and never looks for `OES_texture_float_linear`; `gl/mod.rs` gives every 2D target linear filtering. GLES 3.0 makes RGBA16F filterable but not RGBA32F, so a `FULL_PRECISION` pass on such a driver samples black with no error. On a context that cannot render floats at all (`color_buffer_half_float` alone), a `FLOAT` pass falls to 8-bit silently and a feedback simulation saturates, though `SceneReport.passes[].format` has the fact.
- **Work:** none left in code. The final GPU run under WSL did not happen (it could not start, HCS out of resources).
- **Acceptance:** a `FakeDriver` test in `caps.rs` for a GLES driver with float rendering and no float-linear extension, asserting the fallback; a test that a `FLOAT` pass on a driver without float rendering yields a warning.

### G-10 Scene pictures are decoded off the frame thread
- **Status:** Done (#262, #276, #294, #299, #303, #305, D907, D961, 2026-12-18 to 2026-12-20; review 2026-12-18): scene images and cube maps are read and decoded on a worker started by `ScenePlayer::begin` and now below normal priority in the app (`strobe_diag::threads`); a picture's mips are cut on the decoder thread and `PendingPlayer::stage_pictures` sends them in 1 MiB bands from `poll_loading` and `poll_prerendering`, never joining the decoder (`next_band` is a pure function tested against every ordering); `finishing_a_scene_decodes_no_picture_on_the_render_thread` counts decodes per thread (CI's Linux lane, green on master). **Figure the acceptance asks for** (`strobe-bench --picture-load`, a 4096-square picture behind a playing scene, longest frame): RX 580 1080p native 40 ms (8 MiB bands) and about 250 ms uploaded whole, to 13.1 to 13.7 ms banded after #299; ANGLE 31.5 ms to 7.3 to 9.0 ms. T480 (UHD 620): banded longest 8.3 to 9.5 ms with 0 frames over budget in 5 of 6 runs after #299, whole upload 33 to 45 ms native and 19 ms ANGLE. **Open finding (T480, native only, never ANGLE, never the RX 580):** the other run had one 505.7 ms frame, the Intel driver's first-use deferred work (about 500 ms in `glFinish`); plain 3 of 10 runs, low-priority decoder 5 of 10, decode delayed 30 frames 6 of 10 (so it is not the decoder), `--present` (real swaps) 0 of 10, and `--warm-up` moves the stall into a hidden 1x1 draw with the visible frames clean. **Real app on the T480 (native, master ff24c30e, 2026-12-20, 1275 s):** `--playlist` over 12 picture scenes, 20 s cues, looping, 64 cues and 63 cue changes with 0 runtime compiles: one hitch line only (398 ms at 1.0 s uptime, the launch), none at any cue change, worst gap 33.7 to 37.1 ms in every later window, 57.9 to 59.7 fps, and the first loop with cold pictures worst 33.9 to 34.3 ms. So the bench stall is the Intel native first-use work seen only with `glFinish`, and the real present path does not show it; no warm-up draw is needed in the app.
- **Priority and effort:** P1, M.
- **Evidence:** `strobe-gfx/src/player.rs`: `PendingScene::finish` runs `assemble`, which decodes every `IMAGES` file and all six faces of a cubemap with `image::open` on the render thread, then uploads them; the app calls `finish()` from `pump_loads` on the frame thread, and `launch_scene` and the playlist's `ready_now` block on it. The shaders compile in the background and the pictures do not. One 4K JPEG costs about 100 to 300 ms on the T480, a visible freeze of the playing scene on each load and at a cue's precompile.
- **Work:** none left.
- **Acceptance:** a render test with a counting decoder that `finish()` decodes nothing after `begin` plus a join; a bench or log figure for the frame gap while a scene with a 4096-square picture loads behind a playing one.

### G-11 A bad media frame is reported once
- **Status:** Done (#262, D907, 2026-12-18; review 2026-12-18). `Mailbox::put` rejects a frame whose byte length does not match its size, so it is never the newest; the source reads as failed (black) and is reported once per good-to-bad change, and a GL upload error reports on that change only. A unit test with 100 bad frames gives one report and one more after a recovery and a second break.
- **Priority and effort:** P2, S.
- **Evidence:** `strobe-app/src/media.rs` `upload` returns an error when a live frame's dimensions do not match its bytes, `apply` raises a failure, and the frame loop asks the source again next frame, so a camera or share source stuck on a malformed frame writes an error line and bumps the store's count every frame for hours, and the scene keeps its last texture with no fallback.
- **Work:** none left.
- **Acceptance:** a unit test with a source that yields 100 malformed frames: one report; one more after it recovers and breaks again.

### G-12 Small per-frame and reload waste in the renderer
- **Status:** Done (#262, #276, #287, D908, D963, 2026-12-18 to 2026-12-19): `ScenePlayer::reallocate` replaces `resize` followed by `restart`, and the app's `revive()` calls it; the 1D audio textures update in place with `glTexSubImage1D`. `a_recovery_creates_each_target_once_not_twice` (render.rs, on `Gl::framebuffers_created`) shows `reallocate` makes as many framebuffers as a fresh player and fewer than `resize` plus `restart`, in both dialects; it runs in CI's Linux lane and master is green. `reallocate` is the recovery path, not the frame loop, so no frame time moves and no before-and-after figure is claimed; the ANGLE-against-native frame figures on the RX 580 are in BENCHMARKS.md's 2026-12-18 G-16 entry.
- **Priority and effort:** P3, S.
- **Evidence:** the app's `revive()` calls `resize`, which allocates and clears every target, then `restart`, which allocates them all again (twice the allocation after a recovery, at the moment the GPU is least healthy). The 1D audio textures are respecified with `glTexImage2D` each frame where the 2D path uses `glTexSubImage2D`.
- **Work:** none left.
- **Acceptance:** a test that counts framebuffer creations across a revive (the style of the state-query counter); bench figures before and after on ANGLE in BENCHMARKS.md.

### G-13 The four heaviest library scenes skip work they throw away
- **Status:** Done (#258, #276, #294, 2026-12-18 to 2026-12-19; review 2026-12-18): early-outs in `10-volume-clouds`, `12-silicon-atlas` and `22-vr-aurora-fjord` (1280x720, RX 580, native before to after: 12.77 to 6.12 ms, 2.56 to 1.30 ms and 2.41 to 1.70 ms; scenes 10 and 12 byte-identical in both dialects, 22 differs in one pixel by 1/255). **Scene 19** (#294): the nebula in a half-resolution float pass and a `mote_quality` control; at defaults the frame differs by at most 25/255 on 0.02% of pixels (a deliberate visual change to a VR scene, as the item said), RX 580 1080p native 4.42 to 2.72 ms; **T480** (d482184f): 720p 27.02 to 15.58 ms, 1080p 59.94 to 34.39 ms (29.1 fps). Scene 10 also has `light_taps` and 07 `sim_steps` (#294); `cargo xtask corpus` 22 of 22 ok in both dialects. Scenes 09, 20 and 21 are tagged heavy; no win was found in them. The scenes are still slow on the T480 (10 at 70.18 ms at 720p, below 30 fps even at its cheapest settings: that is G-16, not this item).
- **Priority and effort:** P1, M in all (S each).
- **Evidence:** `10-volume-clouds` evaluates five octaves of noise at every march step before testing the slab it multiplies by; returning when the slab is zero took it from 12.6 to 5.6 ms at 720p (28.0 to 12.6 ms at 1080p), pixel-identical. BENCHMARKS.md has it at about 210 ms a frame at 720p on the T480. `12-silicon-atlas` shades about 76 instances a pixel with only a bounding-circle test; culling on position took it from 2.52 to 0.47 ms at 720p with at most 1/255 difference, and its long `main` compiles in about 1.7 s on ANGLE. `22-vr-aurora-fjord`'s ribbon loop went from 2.37 to 1.59 ms with an early-out. `19-vr-orbital-nebula` (62 ms at 1080p on the T480) wants its nebula in a half-resolution pass and a quality control for its mote cells. No comparable win was found in 09, 20 or 21.
- **Work:** none left.
- **Acceptance:** `strobe-bench` at 720p and 1080p before and after in BENCHMARKS.md; `cargo xtask corpus` clean in both dialects; scene 10's frame hash unchanged and the others within 2/255 of the committed frames.

### G-14 Compiled programs are kept on disk between runs
- **Status:** Done (#274, D938, 2026-12-18; review 2026-12-18). `strobe_gfx::progcache`, `Gl::cached_program` and `store_program`: program binaries kept under `<data dir>/shader-cache`, keyed by vendor, renderer, version, dialect and sources, a 256 MiB cap, every failure falls back to source (`STROBE_NO_PROGRAM_CACHE` turns it off). `strobe-bench --cache`: native GL 1000 ms cold, 50 ms warm (5.0%); ANGLE D3D11 8596 ms to 382 ms (4.4%), on the RX 580. A corrupted file in the real app fell back and gave a byte-identical screenshot. The T480's warm total is not recorded.
- **Priority and effort:** P2, L.
- **Evidence:** `gl/mod.rs` compiles and links from source on every launch; there is no `glGetProgramBinary` path. BENCHMARKS.md has the T480 at 5.3 to 5.5 s for the library's 22 scenes on native GL per launch, and its ANGLE's own cache is in memory only. A playlist precompile repeats it for every cue.
- **Work:** none left (the T480 figure is listed in STATUS_AUDIT.md).
- **Acceptance:** `strobe-bench --cache` cold and warm compile totals in BENCHMARKS.md (a target of under 15% of cold); a render test that a corrupt cache file falls back to source with identical frames; the driver-query counter still at rest while a scene plays.

### G-15 Launch and the thumbnail pass do not stall the output
- **Status:** In progress (#274, D939, 2026-12-18; D1117 to D1123, 2026-12-20; review 2026-12-18): thumbnail steps are bounded by time (4 ms live, 30 ms idle), scenes load through `Session::begin` and are polled, a driver that links on the frame thread loads only while the output is hidden or idle, and a scene with no history (`ScenePlayer::reads_history`) renders 2 frames at t=3 s instead of 90; unit tests for the step rule, the load rule and the run-up.
- **Priority and effort:** P2, M.
- **Evidence:** at launch the app renders up to 3 s of simulated frames, a sixth of them drawn, on the render thread before the first presented frame; the thumbnail pass builds and renders library scenes on the same thread in steps, and on a driver without `KHR_parallel_shader_compile` each step's link blocks the playing scene.
- **Work:** Built in #310 (D996, D1056 to D1059): on a driver without `KHR_parallel_shader_compile` a link helper process links scene programs and writes their binaries to the cache, the frame thread loading them as hits (a thread cannot, D996: the T480's driver locks the process through a link); D994's gate stays and `STROBE_BACKGROUND_LINKS=1` lifts it; `STROBE_NO_LINK_HELPER=1` turns the helper off. Tests: protocol, crash, replacement limit, identity, order and cancel, exit; the gfx tests (a stored binary loads as a hit with equal pixels, a failed job builds here, a custom transition) run in CI's Linux job. Lifecycle (quit, kill, helper kill) checked on the RX 580. T480 (UHD 620, build b6f65d33): 22 cold hand loads gave 8, 8 and 9 hitches over 100 ms against 49, 52 and 51 with the helper off, worst gap 217 to 250 ms against 1256 to 1415 ms; a second run is all hits at 4 to 22 ms; `STROBE_BACKGROUND_LINKS=1` prepared 115 scenes in 45 to 48 s against not finished by 152 s. The cost: a load arrives 80 to 1000 ms later, though the show does not wait. A job that kills two helpers is refused, not built here (D1056). The library is prepared behind a playing scene by default with a working helper (D1095), and a thumbnail step asks the clock after every frame (D1096). The prerender's prime shades one pixel per pass (D1097): on the T480 the primes of scenes with big literal-size passes had cost 50 to 390 ms of GPU time each behind the playing scene. **T480 (c78c5ec8, `hardware/T480.md`):** behind 27-leviathan with the whole library cold, no gap over 100 ms (worst 75 and 92 ms, 15 to 24 over 33 ms, 59.9 fps); the costliest prime is now 27 ms (two 3840x2160 passes, presumed to be their allocation and clears), the three-1080p one under 5 ms; a prepared scene's first full draw is no worse than at 508ac18e; 12 of our scenes with fixed or persistent passes give 30 of 30 identical frames prepared and not; a scene asked for while it or another is being prepared comes up in 145 to 180 ms or 734 to 841 ms, with no failure. The priming gap is closed on this machine.
- **Behind a show, in steps (2026-12-20, D1117 to D1122, #348, #351, #353; T480 in `hardware/T480.md`, #352):** `PendingPlayer::advance` finishes a scene a unit at a time and the debug log times each program and target (D1117); a new mip-mapped target is allocated with zero levels, not generated (D1118: the 1080p five-pass scene's 46 to 57 ms finish is gone, every `player finish` behind the show reads 0.0 ms); a scene prepared behind a visible playing scene is built with one-texel pass targets, whose real ones are made when it is shown (D1119), and its pinned-size finals are one texel too (D1121); the prime, the release and the link helper's jobs are timed in the log (D1121, `STROBE_PRIME_FINISH=1` adds the GPU's wait). Worst gap behind 27-leviathan with the whole library cold: 229.9 ms (bad10cc8, one-texel targets) to 81.0 ms (D1121) to 63.3 ms (D1122); warm 59.5 and 44.8 ms. The 230 ms gap did not reproduce once the prime was timed (the helper's 186 ms link runs in its own process).
- **Read off the frame (D1122):** a prerendered scene's files, folder stamp and presets are read on a worker, and the session begins in the frame that finds them in (the T480's 51 ms cold `begin: read`).
- **Text once, lookups spread, the binary handed back (2026-12-20, D1123, #354; T480 in `hardware/T480.md`, #358):** a scene's source text is built once for all its passes (`assemble::fragments_per_pass`; a test requires each pass's bytes to equal one built alone, in both dialects) and, when the script adds no uniforms, on the read worker; a prerendered scene's programs are looked up in the cache a few a frame (`Handover::deferred`, `PendingPlayer::resolve`, under the same budget as the build's steps: 4 ms behind a show, 30 ms idle); the link-helper host reads the binary it stored on a thread of its own and sends it with its answer (`Answer::Stored`, `Ticket::wait_with_binary`), so the frame thread no longer opens the file it was just told about. T480 (#354 at 3c90bef1, 27-leviathan with the library cold): the worst gap went 63.3 to 37.4 ms (21 late of about 3600), warm 44.8 to 33.1 ms, with no gap over 100 ms in either run; the library takes about 6 s longer to prepare cold (51.5 s against 45.5 s), warm unchanged (11.6 s). The two cold gaps of about 50 ms are closed (an eleven-pass fluid scene's handover, and a 23.0 ms read of a binary the helper had just written); the worst gaps left, 30 to 37 ms, each fall at a scene's finish and one-texel prime or at a link-helper job, with no single cause.
- **Left:** the program cache's binary reads in `ScenePlayer::begin` for a scene somebody asks for by hand (0.3 to 1.4 ms each; a prepared scene's programs are looked up a few a frame since D1123) and the blocking `prerender_one` path stay on the frame thread. The finish's 58 to 65 ms is closed (D1117 to D1119).
- **Acceptance:** a `perf:` log on the T480 through a thumbnail pass over the library with no gap over two budgets; a unit test of the step budget.

### G-16 Knowing where a slow machine's time goes
- **Status:** Built (#270, #294, D933, 2026-12-18 to 2026-12-19; review 2026-12-18): `strobe-bench --floor` splits the frame's fixed cost; `--readback`'s Busy GPU row is paced at 60 Hz and passes on native and ANGLE; `cargo xtask perfrun` plays `playlists/perfrun.toml` in the app and judges the `perf:` lines (exits non-zero past a stated missed-refresh share); BENCHMARKS.md's ANGLE claim is corrected with RX 580 figures (ANGLE 14 to 40% slower on 04, 14 and 17). **T480 sweep (2026-12-19, build dbfaa4b1):** the seven heaviest scenes at 720p and 1080p are in BENCHMARKS.md (the session's summary: only `10-volume-clouds` below 30 fps at 720p, 14.2; 10, 19 before #294, 09, 12 and 22 below 30 at 1080p); scene 07 is 2.3 ms there (the 8.85 ms figure was stale), and #294 gave it `sim_steps`. **Left:** the five scenes the 2026-10-27 sweep lacks, if the 2026-12-19 session did not run them (BENCHMARKS.md records seven); `strobe-bench --floor` on the T480 (the floor of 3 to 4 ms is still unsplit there), and `cargo xtask perfrun` at the desk (an unattended session saw 30 fps with the output window not in front); both need the T480 with a person at it.
- **Priority and effort:** P2, M.
- **Evidence:** the T480 has a floor of 3 to 4 ms a frame even on the cheapest scene and nothing splits it (clear, uniforms, audio textures, blit, swap). The T480 sweep in BENCHMARKS.md covers 17 of the 22 library scenes. `07-reaction-diffusion` costs 8.85 ms there at a fixed size the render scale cannot reduce. On this RX 580, ANGLE on D3D11 is 20 to 40% slower than native GL on three scenes (04, 14, 17), where BENCHMARKS.md says the two are level. `strobe-bench --readback`'s "Busy GPU" row fails on the RX 580 while its other rows pass. The bench measures scenes, not the app: no repeatable run covers the control window, sharing and a playlist together.
- **Work:** Left: `--floor`, the missing five scenes and a desk `perfrun` on the T480 (a machine and a person). No code.
- **Acceptance:** each figure in BENCHMARKS.md with its machine and date; `perfrun` exits non-zero when the missed-refresh share passes a stated limit.

### G-17 ANGLE on Vulkan reads a pass before it is written
- **Status:** Worked around (D1065, #324, 2026-12-20). Open upstream.
- **Priority and effort:** P3, S.
- **Evidence:** on the RX 580 (AMD Vulkan driver 2.0.279, ANGLE 2.1.1 a7c669049dfa) a pass that reads the `w` of a one-texel RGBA32F buffer sees it before the previous pass has written it. A flush after the first pass, or ANGLE's `preferSubmitAtFBOBoundary`, cures it. No validation layer was installed, so ANGLE and the driver could not be told apart. The test in `render.rs` cannot show the fault on Mesa, which orders its passes.
- **T480 (2026-12-20, `hardware/T480.md`):** the UHD 620's Vulkan driver (1.2.196, 101.1122) under the same ANGLE does not show it: 13 and 25 render bit-identically with the flush on and off after 1, 10, 30 and 90 frames. 25 is within 0.007% of ANGLE-D3D11 either way. 13 differs from D3D11 by 23 to 28% on Vulkan and by 17 to 18% on native GL too, from frame 0, flush or not, so on this GPU 13 is not a test of the race. Two causes, both in the 2D `_noise` and `_fbm`, which hash with Synesthesia's `_rand`, `fract(sin(x) * 43758.5453)` (D492). First, the values: `sin`'s last bits differ by driver, so a cell gets another value (a probe of the hash agreed native/D3D11 on 78 to 87% of pixels, Vulkan with either on about 2%; on the RX 580 all three agree, with values that match neither). That gives a different cloud, as Synesthesia's would. Second, seams: on Intel's GL and Vulkan drivers a cell's shared corner is rounded differently from its neighbour's, which gives straight-edged patches (24519 of 65536 vertical cell edges jumped on native, 24540 on Vulkan, none on D3D11). Fixed by D1088: the corner offsets are added with a 1.0 the compiler cannot see, and the test `value_noise_is_continuous_across_every_cell_edge` guards it. Of our scenes, 16 and 05, the other users of 2D `_noise`/`_fbm`, differ the same way.
- **Work:** run the minimal scene from D1065 under the Vulkan validation layer; run 13 and 25 with the flush off on a newer ANGLE; report it upstream (a public post, so the owner approves the text first); drop `Caps::flush_between_passes` once it is not needed.
- **Acceptance:** 13 and 25 within 0.1% mean of ANGLE-D3D11 on ANGLE-Vulkan with the flush off, on the RX 580 and the T480.

## Epic D — Documentation, evidence and maintainability

### D-01 Reconcile status documents
- **Status:** Built (ongoing by nature); reconciled 2026-12-20 by the status sweep (backlog, STATUS_AUDIT, ROADMAP, OPEN_QUESTIONS and the crate READMEs against master through #309's open state). Earlier round, 2026-10-13. This round:
  - STATUS_AUDIT gained the 30-minute soak (TORNADO T19), the Synesthesia OSC addresses (T480 Task 31), the audio-structure inputs and the bench's script note, each with its evidence;
  - L-01, L-05, M-01, M-05, P-02, P-08, C-05 and I-02 here match their decisions (D232-D239);
  - stale "no downbeat detector" claims were removed from the crate READMEs and ROADMAP.
- **Work:** keep ROADMAP.md the short priority view, STATUS_AUDIT.md the evidence log, and this file the cross-epic task register; remove contradictory stale claims as tasks change.
- **Acceptance:** no task is simultaneously described as both unimplemented and verified; every checked item names its evidence location.

### D-02 User-facing install and troubleshooting guide
- **Status:** Built; written (`docs/USER_GUIDE.md`): install from the release zip, first run, keys, scenes, audio and Windows microphone privacy, output, media, playlists, controllers, Shadertoy licences, graphics backends, and where logs and crash reports are. Left: a person without a toolchain following it on a clean machine (the acceptance).
- **Work:** document clean Windows installation, ANGLE DLL provenance, audio permissions/devices, shader imports and license responsibility, diagnostics location, recovery and common GPU-driver issues.
- **Acceptance:** a person without a Rust toolchain can install, launch, import a scene, choose audio, fullscreen output and collect diagnostics using only the guide.

### D-03 Feature/compatibility matrix
- **Status:** Done: written, [COMPATIBILITY.md](COMPATIBILITY.md), eleven sections, every row Supported, Degraded, Unsupported or Unverified with its evidence (127 rows on 2026-10-13, ten sections then; the website's `/play` sandbox is section 11). Keep it in step with STATUS_AUDIT.md, which wins on conflict.
- **Work:** publish supported/degraded/unsupported matrix for SSF, Shadertoy, scripts, media, GL/ANGLE, Windows release, MIDI/OSC and remote; include evidence and platform limitations.
- **Acceptance:** no feature is described as supported solely because a type or UI control exists; evidence links to fixtures or hardware logs.

### D-04 CI coverage and non-flaky hardware gates
- **Status:** Done. Skips are counted (D249): every GPU test that skips records it through `strobe_gfx::skip`, `cargo xtask ci` prints how many passed by skipping and why, and CI's Windows job writes the same to its summary. Coverage of the listed areas:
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
- **Status:** Built: the 2026-10-28 engineering audit's checks are built, D521 and D533-D539:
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
  - nextest, decided in D1133 (2026-12-21) from 28 Windows runs of `cargo test` and 130 of nextest, 14 Linux runs of `cargo test` against 16 of nextest, and 18 Windows JUnit files: it stays what CI tests with on Windows (test phase 116.5 to 63.5 s, -46 %, p < 0.001) and Linux (216.2 to 176.5 s, -18 %, not significant), macOS stays on `cargo test`, and the Linux job now uploads its JUnit (`linux-timings`); no per-test Linux times exist before that, and no same-commit Windows pair of `cargo test` and nextest;
  - coverage of the capture worker's reopen loop, the capture device and the MIDI ports, which need a device (R-01, P-04); the protocol gaps the coverage read found are tests now (D544);
  - the test phase doubled between 2 and 21 Dec (Windows 69 to 144 s, Linux 177 to 332 s). D1133 found the runners saturated (summed test time about 3.9 times the wall time on 4 vCPUs), so splitting a test (D1134) shortens the longest test but not the phase; it is kept for failures that name their size and scene. D1135 (the layers test read `Cargo.lock`: 28 s to 0.1 s, it was downloading every package) and D1136 (one draw of each state and size feeds the window, BLACKOUT and text-overlap checks) remove work. Left: `tab_walks_every_view_and_each_stop_is_named_and_ringed` (14 s), the 15 s and 10 s probe and capture tests, and the autocontrol library, whose summed time (about 600 s on Linux) is the largest block left; the CI times after the changes are in the pull requests.
  - the decisions index stays lexical (D539): a decision is listed under a crate only if it writes that crate's name.
  - v0.5.0's own archives passed `cargo xtask rc` on LIGHTNING behind the approval gate (2026-11-27, `hardware/AMD.md`), as v0.3.0's had (D548); fullscreen, audio replug and a playlist play-through were not part of that run.
  - v0.6.0's own archives passed the same way on LIGHTNING and on the mini PC (2026-12-11), `lose-context@60` included by hand on both; fullscreen, audio replug and a playlist play-through are still a person's checks.
- **Work:** fullscreen and audio replug by hand at a show machine; read the Linux `linux-timings` JUnit once a few weeks exist (D1133 would reopen on it); cover the device paths when R-01 and P-04 bring hardware tests.
- **Acceptance:** the T480's record cites an `evidence.json` whose verdict is `pass` (done, 2026-11-04). A decision records the LTO, nextest and sccache outcomes with their numbers (LTO, sccache and nextest done: D545 kept fat LTO and dropped sccache, D1133 kept nextest on Windows and Linux). The ruleset requires `ci-ok` and nothing else (done, 2026-11-04: after the stack merged, `ci-ok` passed on master at #87's merge (b3c1398) and the master ruleset's eight named checks were replaced by it).

### D-08 The user guide catches up with D878 and D879
- **Status:** Done (#270, D932, 2026-12-18; review 2026-12-18). The user guide's desktop-control passages describe the live preview and its switch (D878) and the self-reconnect with its reasons (D879); a Command line table lists the show flags, each checked against `cli.rs`.
- **Priority and effort:** P1, S.
- **Evidence:** `docs/USER_GUIDE.md`'s "Controlling it from another Strobe" still says the scene preview shows a placeholder on the controller and that a dropped session is reconnected by hand; since D878 the preview is live for a current host (the placeholder remains for an older one), and since D879 both ends say why a session ended and an approved controller reconnects by itself. The flags a show machine uses (`--render-scale`, `--no-midi`, `--blackout`, `--listen`, `--listen-port`, `--theme`, `--density`, `--no-texture-download`) are not in the guide.
- **Work:** none left.
- **Acceptance:** the guide matches `desktop.rs`'s messages; `cargo test -p strobe-conventions` passes.

### D-09 The register reads true from its first line
- **Status:** Done (#268, #270, and this sweep, D932, 2026-12-18; review 2026-12-18). The register's header counts and every item touched by #251 to #282 are reconciled against the code; ROADMAP and STATUS_AUDIT carry D872 to D876, D879, D880; Q16 is finished; the R-01 default-device run is in `hardware/AMD.md`.
- **Priority and effort:** P2, S.
- **Evidence:** in this file: the release-gates list and the "Suggested execution queue" predate the items since closed; I-08 sits under Epic P, after I-09; U-05 says "Settings > Keyboard" where the page is Shortcuts. ROADMAP.md and STATUS_AUDIT.md do not mention D872 to D876, D879 or D880. `docs/OPEN_QUESTIONS.md`'s Q16 ends mid-sentence. R-01's default-device run has no record in `docs/hardware/`.
- **Work:** none left.
- **Acceptance:** `cargo test -p strobe-conventions` passes; every open item appears in the queue or is marked as left out.

### D-10 `strobe-remote`'s README states its gaps
- **Status:** Done (#270, D932, 2026-12-18; review 2026-12-18). `strobe-remote`'s README has its "Status and known gaps", and `known_gaps` fails any crate README without the heading.
- **Priority and effort:** P2, S.
- **Evidence:** `crates/strobe-remote/README.md` has no "Status and known gaps" section, and `strobe_conventions::known_gaps` checks only the sections that exist, so the crate with the most open items (L-03 to L-07, L-11 to L-22) passes vacuously.
- **Work:** none left.
- **Acceptance:** the conventions test fails when the heading is removed from any crate README.

### D-11 A way into the docs
- **Status:** Done (#270, D932, 2026-12-18; review 2026-12-18). `docs/README.md` indexes every document, PLAN.md has a historical banner, and a conventions test fails for a `docs/*.md` not in the index.
- **Priority and effort:** P3, S.
- **Evidence:** `docs/` has no index; the table in `CLAUDE.md` leaves out twelve documents (the user guide, COMPATIBILITY, BUG_REPORTING and the hardware files among them); `docs/PLAN.md` does not say at its top that it is historical and that DECISIONS wins.
- **Work:** none left.
- **Acceptance:** the check fails for a new document that is not listed.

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
10. What the review left (2026-12-20 sweep): the code is in. Needs code: G-04 and G-07 by design or by platform; M-04's overlay and Linux and macOS capture, M-06's list of senders, NDI audio and alpha, M-08's settings page (features). Everything else waits on a machine (the T480, LIGHTNING, a Linux GPU, a Mac, an HD 4000), a device (a USB audio input, a MIDI controller, phones, a camera, the Vive Pro, the projectors) or a person (tokens and keys, someone at a keyboard), and on #310 merging. L-10 waits only on running the pair with a remote watcher.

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

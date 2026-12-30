# Roadmap and status

[↑ Docs index](README.md)

**Update this file whenever you finish something.** It is the first file
the next agent reads. Design detail lives in [PLAN.md](PLAN.md), decisions
in [decisions/](decisions/), the evidence-based gap list in
[STATUS_AUDIT.md](STATUS_AUDIT.md), and real-hardware results in
[hardware/T480.md](hardware/T480.md). There is no "last updated"
summary line: every branch edited it, so every merge conflicted there
(D531). `git log docs/ROADMAP.md` is this file's history.

## Now

**Owner goal:** a working, testable, benchmarkable VJ engine, down to an
OpenGL 3.3 floor. Prefer measured improvements and explicit acceptance tests over
speculative tuning. "Compiled" is not "verified": say which machine and
which backend proved a claim.

### Implemented and integrated

Reaction cards offer linear, exponential and logarithmic response curves for
Follow, hits and events, including on narrow cards; existing reactions stay
linear, and a button an event presses is offered none (D1371). *Step along* is
offered only on controls that wrap, by name (D1372), third after *Each hit* and
*Loudness*. *Each hit* has a button for its curve and no drawing (D1359). Next:
verify the interaction on the owner's live setup.

| Area | What exists | Verified on |
|---|---|---|
| Workspace | Conventions as tests, pinned toolchain and actions, `cargo xtask ci` lanes that CI runs strictly behind one `ci-ok` check (D533), `cargo xtask changelog \| credits \| decisions \| bench \| symbolicate \| brand \| package \| rc`, release workflow (D50-D59) with third-party notices (D491), gated on CI over the tagged commit (D521); the script-aware corpus gate with baseline frames (D534), a nextest pilot and build timings (D535), one native-dependency pin read by the build, SBOM and `--diagnose`, weekly scheduled checks and Nix on the pinned toolchain (D536), the package checked on every pull request and a T480 release-candidate harness (D537), crate-graph rules, `unsafe_code` and rustdoc as errors, and script lint (D541), property tests and a decisions index by crate (D539); a static C runtime, imports and the loaded ANGLE checked, and a release candidate passing the harness on the T480 (D544); shipping keeps fat LTO and the sccache trial is dropped (D545); master's ruleset requires `ci-ok` alone (D533); what is left is backlog D-07; CI cut for pull requests (2026-12-10): one run per push, nextest on Linux and Windows, the release package only when its inputs change (D850), the decisions index written on demand instead of committed (D851), caches saved by master only (D853), line-table debug info and a sharded, optimised auto-control test (D854), master's runs never cancelled so they save the caches (D855) | CI; the v0.1.0 and v0.2.0 tags (2026-10-14, D270; 2026-10-26); D521's gated release path end to end on the mirror (v0.2.1, 2026-11-04, D544); the T480 release-candidate harness (2026-11-04) |
| `strobe-scene`, `strobe-ssf-lib` | SSF parsing and validation, controls runtime, shader assembly, `PASS_SOURCES` (D90), the SSF GLSL library, which computes what Synesthesia 1.25.4's engine computes (D492) | Headless GL 3.3 core and GLES 3.0 (llvmpipe); Synesthesia's 88 shipped scenes on the GTX 1080 Ti desktop, native and ANGLE (T25). Review follow-ups: a control write allocates nothing (D720), a dropdown or hard-transition value too large for an `f32` loads as 0 with a warning (D721) |
| `strobe-gfx` | Native GL and ANGLE context providers, ANGLE's backend chosen with `--gl angle-d3d11|angle-vulkan|angle-gl|angle-metal` and checked against the renderer (D485), headless EGL, multipass and ping-pong, implicit final pass, images, GPU timer queries, robust contexts and reset status (D66) | llvmpipe; T480 native and ANGLE; the GTX 1080 Ti desktop native and ANGLE on D3D11, Vulkan and GL (2026-10-26) |
| `strobe-bench` | Timings, frames, contact sheet; headless, window and auto contexts (D70-D72), now `strobe_gfx::offscreen` (D140) | llvmpipe; T480 ([BENCHMARKS.md](BENCHMARKS.md)) |
| `strobe-forge` and the `scene-from-image` skill | One written pipeline for scenes made from a photo (D562): the skill's reading, archetypes, template, controls and critique; `check` with frames beside the reference, both dialects, 1080p timing, the From image gates and every control at its extremes; `make`, the same loop driven through the Anthropic API with compile repair and critique rounds. OpenAI and Google providers too (D600), and all three stream their answers with an idle deadline (D864), canned streams only. Open: real-key runs on each (I-07) | the RX 580 desktop, native and ANGLE D3D11: eight scenes built with the skill and checked with `check` (2026-11-07); `make` only against canned replies |
| `strobe-app` | Control window (maximized) and output window on one context; the output starts hidden and the scene frame runs on its own schedule (D96); **Contextual Perform stage 1** (D130-D138): rail, custom title bar with health readouts, preview, transport (prev, next, blackout; hold shown as not wired), first-controls macros, and contextual panes for the scene browser (search, health filter, Preview apart from Load), inspector, diagnostics, import and settings, with saved layout, a focus-aware keyboard model and themes; `--diagnose`, adaptive resolution (D64), context-loss recovery with ANGLE fail-over (D66) | Xvfb (screenshots at 1280x720 and 1440x900 for every state, xdotool for keys); T480: smoke tests, recovery on real WGL (Task 8), hidden output, F11 and the close button (Task 9), the Perform UI at 150% scaling (Task 12) |
| `strobe-app` layout | **Synesthesia-style control window** (D281-D285), reworked from a screenshot review (docs/UI_REVIEW.md, D464-D484): an 84-point rail in words (Library, Controls, Import, Playlist, Editor, Mappings, Diagnostics, Settings; icons only below 1000 points, D473), with Controls a view of its own and no PLAY entry (D479); a persistent side panel at 31% of the window (preview, status strip, fav slots that look empty when they are, D478, and Playlist, Controls, Presets and Scene tabs); every pane on one form grammar (`ui::form`: pages, group cards, setting rows, toggle switches, outlined fields, D465, D466; Material 3 widgets from the owner's `egui-material3` fork in the theme's colours and density, Roboto and Material Symbols since D710; on egui 0.38 with the fork's dense slider, display-only chips, field focus rings and collapsible section since D830), Settings as seven pages with search; control groups as ruled headers over one-row value bars (D510-D512, replacing D477's cards), since D820 titled section cards (a kind section for ungrouped controls, collapsed per scene) flowed into responsive columns with toggles, bangs and colours packed into grids, a short dropdown's options side by side and a mapped control's source marked on its row (D563); the library header in one row (D480) with generated cover art (D474), and thumbnails read by their bytes and cropped to fill the card (D540); native file and folder pickers (D470); title bar readouts only when they need attention (D472); a help bar under the transport and BLACKOUT, which stay put. One click on a card makes it live (D291); a steady frame allocates only what egui does, with a ceiling per state (D800) | Headless shell tests (overflow, nothing over BLACKOUT, no text over text) on every state at ten sizes; screenshot-mode captures on the GTX 1080 Ti desktop at 1600x1000 and 1280x720 for every step; the file pickers opened by the owner on Windows (2026-10-26); **not yet seen on the T480** (U-09 at 150%) |
| `strobe-audio` | Capture with retry and synthetic fallback, analysis, spectrum and level-trail textures, tap tempo (D20-D23, D61) | T480 live mic at 48 kHz |
| `strobe-script` | QuickJS host: events, `update`, controls, `setUniform` compiled in at load, budget and faults (D62) | Xvfb; T480 (`11-script-orbits`) |
| `strobe-diag` | Session logs, structured failures, panic reports, out-of-process minidumps, GL debug output (D40-D45) | Linux; T480 (`overflow` gives a `.dmp`, bug 2) |
| `strobe-shadertoy` | Stage 1: id parser, both JSON shapes, dialect rewrite, converter to a scene folder, `strobe-import` (D90-D95). Stage 2: REST client, texture downloader and cache, shared import pipeline, loopback listener, `strobe-import --id` (D110, D111, D113, D114, D117) | Nine original fixtures on llvmpipe, both dialects; stage 2 against fakes and a loopback mock, never the live site |
| `strobe-autocontrol` | Stage 1: finds candidate literals, rewrites them to uniforms, keeps the ones whose measured effect matters, suggests audio bindings, CLI with `--context auto\|headless\|window` (D123-D126, D140) | llvmpipe, both dialects: 11 of 11 stripped library scenes and 8 of 14 Shadertoy fixtures get controls. In the app through a worker process (D202); T480 Tasks 13 and 23
| `strobe-playlist` | Stage 1, pure core: model, inheritance, TOML, generator, timeline, playback clock, resume (D73-D77). **Stage 2, in the app (D150-D158):** `--playlist` and the LIST pane, precompile with progress, scenes parked at 1x1, warm-up at a quarter of the pixels, the compositor (crossfade, fade-through-black, custom GLSL), real Hold, extend, restart, skip-section and Next/Prev, NOW/NEXT and remaining time, Generate, Save, a file watcher, resume every 5 s, the wall-clock anchor | Unit tests and 4-hour soaks; stage 2 on headless GL in both dialects (`crates/strobe-app/tests/show.rs`) and under Xvfb with llvmpipe. T480 Task 14: the transition demo closed with 0 runtime compiles, transitions at 60 fps costing about 0.5 ms of GPU |
| Brand | Parametric Flow guidelines and concept mark (lnorton89/strobe#6); the default theme in the brand palette, the window and taskbar icon, the title-bar mark, and icon PNGs and `.ico` rendered from SVG with a CI check (D190); the `.exe` resource icon and version block (D241, D244); the wordmark, lockups, one-colour mark, README banner and social preview (D256). Open: a person's look at Explorer and the taskbar (R-06) | Xvfb screenshots; the T480 reads the exes' icon group and version block (Tasks 32 and 33) |
| Website (`site/`) | Static Next.js 16 export adapted from the Cinnabar site, themed to the brand guide (D523): home, download, guide, scenes, compatibility, architecture and roadmap pages, the last four rendered from `docs/` and `scenes/` at build time; social cards rendered by Metaplate; fonts self-hosted; the release read from GitHub at build and again in the browser, so a new release shows with no deploy (D557); light and dark themes. Deployed by hand to Cloudflare with `npm run deploy:cf` (D525, first on 2026-10-30); CI builds it, with its lint, typecheck and unit tests, on every pull request that can reach it (D552); the whole Playwright suite runs there too, and a deploy workflow waits only for the owner's Cloudflare token (D863, W-03) | Locally: lint, typecheck, unit tests, and the Playwright suite (axe in both themes, 390 px overflow, focus traps, a stubbed new release, no console errors) on headless Chromium |
| Sandbox (`/play`, `strobe-web`) | Shadertoy-style sandbox on the website (D524): Strobe's own player compiled to wasm on WebGL2 (the ES 3.00 dialect ANGLE uses), CodeMirror editor for every scene file with errors on their lines, recompile as you type keeping the last good picture, the controls panel, the synthetic track, microphone, another tab's sound (D1280) or a file through `strobe-audio`, `script.js` in a Web Worker behind a shim of the API, autosave, share links with the scene in the URL fragment, `.synScene` zip export and import, the library's scenes to open; pictures a visitor adds for `IMAGES`, `#include` of the scene's own files, `textureFinalPass` through the app's asynchronous readback, and presets as `presets/<name>.json` (D554); Generate controls with progress, Cancel, the app's review and Undo, run a step per animation frame while the scene keeps playing (D558). A lost WebGL context recovers without a reload (D559). From image, a gallery of playing scenes from a picture out of a template library, with CLIP in the browser, a free reading on Workers AI and a visitor's own LLM by OpenRouter sign-in or API key (D560, deployed; not yet run against real providers, W-04). cube maps and a still `MEDIA` picture from pictures the visitor adds (D564). A short share link shows a frame of its scene and the scene's title where it is pasted, sent by the browser that shares it (D565; unit-tested, not yet deployed or seen in a link preview). The Shadertoy audio texture is the analyser's own bytes with live audio, as in the app (D577). Generate controls measures cube maps and a still `MEDIA` picture with the visitor's pictures (D840); the app's meta stage runs in the browser, with presets' meta and media channels and scripts' `meta/` writes (D841); a lost context comes back with the controls' state whole and no bang pressed (D842). A scene that pins its size gets the pointer through its letterbox, and a canvas past the driver's texture limit renders at the largest size of its shape (review, 2026-12-02). W-01 is done; a `MEDIA` sequence stays app-only by design (D564). Open: other browsers (W-02); deploys from CI (W-03) | CI's `site` job (D552): the engine built and bound, and Playwright plays a library scene and marks an error in headless Chromium, and takes the library's scene with no controls through Generate controls' progress and Cancel, and a lighter library scene with its controls baked in through review, accept and undo (D558), and forces a lost context and its recovery (D559). Chromium in the desktop app's pane: all the library's scenes compile and play (18 at the time, D524), an error marks its line, the scripted scene runs, a share link reopens; native tests on headless GLES skip on Windows |
| `strobe-io` | Show control (D170-D179): MIDI input and OSC on two worker threads feeding one bounded queue, drained once per scene frame; game controllers on a third (D1320 to D1324, no real pad yet); the mapping model (source to target, range, curve, invert, button mode, soft takeover), learn with conflict detection, the six target states, the built-in `/strobe/...` OSC space, the Performance Macro set, `show-control.json`. Presets and fav slots in `strobe-scene`. In the app: the MAP pane, the macro strip, the preset row, cue `preset`, configurable hotkeys | Unit tests with no devices, real UDP over loopback, `tests/show.rs` on headless GL in both dialects, and the app under Xvfb with hand-built OSC datagrams and a real click on Learn. **No MIDI hardware has touched it** (the parser and the mapper are tested from recorded bytes). Bug sweep 2026-10-17: nested OSC arrays refused (D370), presses with no release fire every time (D371), a lost device lets go of its held pads (D372), a narrowed fader picks up at the end of its reach (D373), twin controllers and fav slot 0 fixed. Follow-ups: the build with MIDI off is clippy-checked in CI and `cargo xtask ci`, the OSC listener binds again after a socket error with a bounded backoff (D374), a double beyond the f32 range is clamped (D375), a hand-edited macro counter at `u32::MAX` recovers (D376) |
| Scenes | Thirty original scenes: ten over five GPU-load tiers, one scripted, one circuit-board animation (lnorton89/strobe#11), five audio-reactive show pieces (D276-D279, D439), five made for VR's immersive mode that also play on a screen (D761, D762), and eight showpieces added after v0.6.0 (#316, #318, #319, #359, and Sol-lux's Aether of Escha, #474) | llvmpipe, the T480, the GTX 1080 Ti desktop, the RX 580 and the venue mini-PC |
| `strobe-remote` | The opt-in LAN remote (D250-D254): typed protocol, bounded bridge, listener, phone page; pairing is an approval at the host with no code, for phones by name and for desktops (D468, D469), and each paired device is listed by that name with its kind, address, paired and last-seen times (D500); Strobes find each other on UDP 47813 (D468); full desktop control (D275) and venue mode with a trust file (D288, D294); the phone page is a tabbed app with the playlist, library, presets, favourites, macros, meta faders (D763), a host picker (D764), an output preview (D765), the performance feed (D766) and scene pictures (D767) | Socket tests in `tests/server.rs`; the phone page in a browser against a local host; two Strobes finding and approving each other on the GTX 1080 Ti desktop; venue mode on loopback on the mini-PC, **not yet across two machines, and no real phone yet** (L-07) |
| `strobe-projector` | Projector power (D502): PJLink Class 1 with the Panasonic NTCONTROL fallback, the safe power sequence (no command mid-transition, ERR3 and refusal retries, `--wait` through the lamp strike), discovery and DHCP helpers, the token-protected web page on its own HTTP subset bound to the Tailscale or Wi-Fi address, `pj` and the headless service; Settings > Projectors in the app | Fake PJLink and NTCONTROL projectors on loopback (`tests/fake_projector.rs`), the API over sockets, the Settings page headless; the Python tool it replaces was verified on the PT-DZ6700 and VPL-PHZ10; the Rust build on both units at the venue (Task M30), with the reboot check and Settings > Projectors there still to run (L-09) |
| `strobe-capture` | Webcams behind `syn_Media` (D528): Media Foundation listing and open through nokhwa (its frame leak patched, D529), a capture thread per camera with a 5 s watchdog and reconnect by name, YUY2/NV12/MJPEG to RGBA; in the app a camera is the media choice `camera:<name>` (Inspector > Media > Camera, `--media`, cues, presets), `syn_MediaType` 3, one reused texture, black and said once when it fails; `strobe --list-cameras` | A fake camera on every OS; headless GL in both dialects (`crates/strobe-gfx/tests/live.rs`); the Media Foundation listing on the AMD desktop, which has no camera. **No real camera yet** (M-04's checklist) |

### In flight

- **Where the tempo comes from (D1364, 2026-12-27).** Auto, Tap, Manual and MIDI,
  with steps, in the transport strip and in Settings; a tap no longer holds until
  a restart. By tests. Next: with live music.

- **Controls and output on one screen (D1368, 2026-12-27).** Side by side, or the
  output in a corner, and either kept on top. Measured on Windows 11 at 2560x1440.
  Next: other desktops (U-43).

- **A sidebar that collapses, and interface settings (D1367, 2026-12-27).** The
  sidebar shows icons alone when asked and opens under the pointer. A clock, the
  help bar, tooltips, the view Strobe opens on and whether it starts maximised
  are settings. By tests and screenshots.

- **Themes and the Settings layout (D1365, D1366, D1369, 2026-12-27).** From the
  owner's list. Ten more themes, cards that show the window in a theme under the
  pointer, and controls to change each. Settings has two columns, icons and
  shorter words. By tests and screenshots.

- **A show run from one screen (D1356, D1357, 2026-12-27).** A right click on the
  live preview keeps the output above every other window, and the controls beside
  it redraw at 30 Hz where they fell to 2. Fullscreen it is an ordinary window, so
  the controls can still be brought up. From lnorton89/strobe#471 and
  lnorton89/strobe#472. Seen on Windows 11 with an RX 6600. Left: a slow laptop,
  two monitors, Linux and macOS.

- **Aether of Escha has depth and a mirror (2026-12-27).** A dive, an echo, relief and a
  kaleidoscope that works out only its wedge. With them at 0 it is the flat scene of
  lnorton89/strobe#474, which its *Electric Liquid* preset keeps. 8.4 ms at 720p on an Intel
  UHD laptop under Linux. Left: the T480, a long run, and the contact sheet's picture of it.

- **Voronoi Glass controls and faux depth (D1353, 2026-12-27).** Pane colours
  no longer jump each beat or flash the lead white; the owner preferred the
  calmer first revision with live music. Scale, tilt, pan, raised/recessed shading,
  palette, lighting and motion controls plus editable band reactions and a
  slow beat-synced pan are built. Next:
  the owner can try the final depth and response live.

- **Library audio reactions (D1351, D1352, 2026-12-27).** All 30 bundled scenes
  have editable startup reactions to bands, the frequency window or musical
  events, shipped as a `built-in` preset that the operator's own `default` wins
  over. Blacklight Carpet and Electric Bloom integrate the controls that react,
  so a nudge late in a set no longer whirls the picture. Silicon Atlas gains a
  signal control; Cymatic Macro holds the view chosen in its Look control. The
  Aurora reference frames were refreshed from CI and the sandbox generation test
  bakes out Silicon Atlas controls. Next: tune by eye and ear with real music.

- **Nightly builds (D1370, 2026-12-27).** A pre-release of `master`'s newest
  commit that CI passed on, each night something that ships changed, with a list of
  what changed since the last nightly and the last release, linked to pull requests
  and commits. The changelog and release notes link theirs too. Built and tested
  here with a stand-in for GitHub; the workflow has not run yet (R-26).

- **Pause and step (D1342, D1343, 2026-12-24).** P stops a scene that runs by
  itself on its frame (time, script, audio uniforms and feedback), O draws the
  next one, and an Editor reload while paused comes back at the same instant.
  A playlist keeps Hold. By tests on headless Mesa; the T480 check is U-38.
- **One set of LLM clients for the forge and the app (D1284 to D1286,
  2026-12-24).** The forge's Anthropic, OpenAI and Google clients are now
  `strobe-llm`, with streamed text to a callback, cancel, typed errors,
  OpenRouter, Ollama and custom-server presets and model lists. The forge
  behaves as before. Tested on Linux against loopback mock servers. Left: real
  servers (I-07, I-17) and the app's chat panel that will use it.
- **Palettes (D1270 to D1273, D1345 to D1347, 2026-12-24).** The whole output in up to five
  colours: ten built in, the operator's own, or five taken out of a picture.
  A step of Strobe's own after Limit Colors, which is unchanged; off it costs
  nothing. Presets and cues name one, Palette Amount maps and reacts like any
  control, and `next_palette` steps through them. They fade with the picture, the
  phone page chooses one, and their colours are changed in the picker, seen on
  the output as they are. Left: timings on an old Intel GPU (U-37).
- **A suggested reaction is accepted with one click (D1348, 2026-12-24)** in the
  review of generated controls (U-35).
- **On Windows Strobe listens to what the computer plays unless another input is
  chosen (D1340, 2026-12-23).**
- **Audio that follows the music and nothing else (D1227 to D1233, 2026-12-23).** No
  made-up beat with no input or in a quiet room; quiet parts stay quieter than the drop;
  beats 17 ms sooner; the bar line learned from where sections begin; a stop before the
  drop told from a new song; and settings for all of it, saved. Measured on one real track
  and cuts of it besides the 24 generated ones. Left: more real music (P-01, P-02, M-05).
- **The operating-system sweep (D1290 to D1293, 2026-12-23).** A shutdown or a
  log-off of Windows saves and closes like any exit; a fullscreen output whose
  projector goes leaves the operator's screen and returns with it; saves wait for
  a virus scanner or OneDrive; folders with commas open; the Editor keeps what
  another program saved; paths are saved whole. Not checked: a real log-off, a
  real unplug. A second round (D1294 to D1296): copies wait for a clipboard
  another program holds and say when they fail, a paste too long for its field is
  refused, windows rebuilt after a lost context come back where they were last
  up, and a folder Explorer cannot open is said. Not checked: two monitors, or
  two scales, on a real desk.
- **A sweep of every setting (D1260 to D1268, 2026-12-23).** The render scale,
  adaptive resolution, the output's monitor, the browser listener and the Remote
  page's fields are kept across a restart; a flag no longer ends up in the saved
  settings; the interface size survives a lost graphics context; two copies
  running at once, a failed save and a newer build's keys lose nothing. Four
  tests hold every new setting to being saved and findable. By tests and real
  runs on Windows.
- **A frequency window of one's own (D1330 to D1332, 2026-12-24).** A sixth band
  the operator sets over the live spectrum, or with five quick picks, for controls
  to react to. No uniform changes. Its edges are saved, and can be mapped. Left:
  real music, and the window in place of a scene's own bands (U-35).
- **Game controllers (D1320 to D1324, 2026-12-23).** Xbox, PlayStation and
  Switch pads are a control source beside MIDI and OSC, learned the same way. A
  stick pushes a control and leaves it where it is let go, or follows if asked;
  a trigger follows; buttons do what MIDI pads do. A pad pulled out stops what it
  was moving, and works again when it is back. Tested with a scripted pad.
  Left: a real one, Linux, and use while another program is in front (P-31).
- **The website's sandbox hears another tab (D1280, 2026-12-23).** In Chrome and
  Edge on a computer, `/play` takes the sound of a browser tab, so music playing
  there moves the scene. The picture is stopped at once, and nothing leaves the
  page. Not deployed. Left: the browser's own picker by hand (W-12).
- **Blend modes for the staged deck (D1325 to D1327, 2026-12-23).** The staged
  scene can be laid over the live one with Screen, Add, Multiply or Mask as well
  as mixed, over a running playlist too, from the strip, a mapped controller or
  `/strobe/deck/mode`; the choice is saved. Changing it compiles nothing and Mix
  costs what it did. Left: the cost on the T480, and a real controller (U-36).
- **Any control reacts (D1219 to D1224, 2026-12-23).** Right-click a control and
  it moves with a band, an event (beat, downbeat, drop, breakdown, new song) or an LFO, with
  attack, release and amount, round the value the operator set, which nothing
  else ever sees move. A hit or an event can also push it one step along and leave
  it there, a hue a little further round on each beat (D1358, D1359, 2026-12-27,
  lnorton89/strobe#470). Saved in presets. Forty reacting controls cost 0.8
  microseconds a frame on the RX 580 desktop and none costs nothing. Verified there with
  synthetic audio through the real window, and in both GL dialects on Mesa.
  Left: a listen with real music, the remotes, a reaction per cue (U-35).
- **A cue replays recorded control moves (D1300 to D1308, 2026-12-23).** *Record
  moves* on the Playlist page, or its command on a key, a pad or OSC, records
  what the operator does with the controls into the cue that is playing; the cue
  makes the same moves each time, in beats when it counts them. A touched
  control is the operator's until the cue ends, a reaction pushes round the
  replayed value, and a crash resumes in the middle of a sweep. By tests, on
  headless GL too, and over OSC in the real window on the RX 580 desktop. Left:
  a run with a real controller and music, and a timeline editor (P-32).
- **AI provider settings (D1354).** *Settings > AI* takes a provider, model,
  address, token budget and the person's own API key, kept in the system's
  credential store, with List models and Test connection. Tested against
  loopback servers, and the Windows 10 Credential Manager round trip with a
  throwaway value; no real provider or key has been used, and the Keychain and
  Secret Service are untried. The Editor assistant (below) uses it.
- **Pinned code in the Editor (D1328, D1329, U-39).** Several parts of a
  scene's code can be pinned, by button or Ctrl+Shift+P, and the code has line
  numbers. This is what the planned assistant will refer to. Verified headless
  on Mesa only; not yet tried on Windows.
- **The Editor assistant's engine (D1355, U-40, 2026-12-26).** A conversation
  with a model on a worker thread, the prompts, a search-and-replace reply
  format, and a proposal that changes the tabs only when accepted, with undo.
  By tests with a scripted model; no real provider yet.
- **The Editor assistant's chat panel (D1360, U-40, 2026-12-27).** A side tab
  beside the code: pins go with a message, the reply streams, and its edits are
  a diff to accept or discard, with Pause at its head. By tests with a scripted
  model and headless pictures; not yet used in a real window or with a real
  model.
- **Small open items (D1179 to D1181, 2026-12-22).** An anchored show that plays
  once starts again every day (P-28); an NDI sender goes black on its next frame
  and a slow one is no longer two of its own frames late (M-13); a scene's script
  on the website cannot send the page a message, and the host's are measured
  (W-11); a 14-bit fader's second controller counts as taken (P-30). By tests.
- **Fixes from a review of every part (#377 to #410, D1141 to D1174,
  2026-12-21 to 2026-12-22).** A show: an edit or a lost context no longer
  changes blackout, hold, the staged scene or the cue; another playlist opens
  at its first cue; a woken anchored show goes back to its schedule; bars keep
  to the music across a tempo jump, a change of source and a MIDI clock.
  Controllers and the network: held buttons are let go on unplug, a macro held
  from a phone is always let go, timed reads on Windows lose no data, and a
  projector is not commanded twice. Scenes and imports: a Replace keeps what a
  person added, a deeply nested shader no longer ends Strobe, large passes
  share one memory budget, a compile that never finishes sets its scene aside.
  Logs, the support bundle, the website's content policy and its pages, and CI
  have their fixes too. Checked by tests, and where a decision says so on an
  RX 580; the backlog's entries say what still needs a machine or a person.
- **The T480 on 2026-12-21 (#392, #399).** A four-hour soak over 116 scenes ran
  with no context lost and flat memory (backlog P-03), the frame's floor is 0.5
  to 1.1 ms (G-16), and the five scenes of D1151 and D1152 are 20 to 49% faster
  there (BENCHMARKS.md, `hardware/T480.md`).
- **A show walked through (D1153, D1154).** The staged deck's strip is under
  every view, the preview says OUTPUT HIDDEN while nobody sees the output, Back
  returns from a wrong scene, and a playlist can be built from a card's menu
  and saved through a dialog, which was driven on Windows through cancel, a
  folder with no write access, an existing file and names with no ending or
  another (D1172). A person has still to see that it opens in front of Strobe.
- **A show wakes a display that is off (D1167).** Windows composes at a third
  to a half of the refresh rate while the display is off, which the
  keep-awake request does not change. A windowed playlist, and a show run
  from a phone or another computer, now hold the request too. Verified on the T480
  (R-23): woken 2.5 s after it was found off, then 60.0 fps.
- **The rest of the UI items (D968 to D971).** Ctrl+Z undoes the controls
  (the ring of five, a preset or fav recall, and with none left the scene a
  hand load replaced); the active preset shows a dot and a Revert button
  while the controls are off its look; Replace keeps the old file as
  `.json.bak` (U-20). A setting brings back the old hand load, a fav slot of
  another scene asks, the Browse dialog and the Recent list ask before they
  replace a playlist, and the playlist being opened compiles behind the one
  playing and takes over when ready (U-16, U-17). New playlist from the
  favourites or from the search (U-23, U-31). A resume, a refused resume, a
  skipped cue and a playlist nothing in which can play are said, and stay
  until seen (U-24). The U-13 test now fails without its fix.
- **Remote, the rest (backlog L-18, L-20, L-22; D965-D967).** Revoke and
  stop run off the frame, and a phone's tap tempo is timed on the phone's
  clock. A preview write that times out drops the picture and keeps the
  session (the half-written frame is finished before anything else). A
  drawn session's thread sleeps until a frame is published or a message
  arrives, a controller's input method (CJK) composes in the host's field
  with its candidate list at the host's caret, and the font atlas is
  mipmapped on a coarser screen; the controller's worker waits on a wake
  too (10 wake-ups a second idle). Not done: the two-machine run, and splitting presets and favourites from the
  library message.
- **Imports and `make` (backlog I-10, I-14, I-16; D935-D937).** An import's
  feedback buffers ask for Shadertoy's 32-bit floats and two targets, and
  other buffers for neither (a "Half-float buffers" switch in the import pane
  keeps them half for a slow machine; on the T480 the 32-bit feedback buffer costs 0.4 to 1.0 ms, 23 to 37%). An
  import that reads `iMouse` gets Shadertoy's held position and click pulse
  and a Mouse pad and Click toggle that drive it. `strobe-forge make` retries
  three times only what cannot have been billed (429, 503, 529 or never
  connected, D1168), prints and logs the tokens billed, stops at
  `--max-tokens`, clamps `--rounds` to 8 and refuses a non-empty `--out`
  without `--overwrite`.
- **The 2026-12-18 review's batches are merged (#251 to #282, D881-D974).**
  The full app and UI review
  ([reviews/REVIEW_2026-12-18.md](reviews/REVIEW_2026-12-18.md)) listed 97
  backlog items; 79 are Done and 18 In progress, with what is left written in
  each entry ([IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md), checked
  against the code on 2026-12-18); none is untouched. Show
  safety: Close, hand loads and imports ask before they end a show, a scene
  that killed the process or the GPU is not reopened, warnings are counted
  until seen, blackout shows in the title bar, and a shown output is paced when
  vsync does not block (D881, D902). The playlist clock keeps a cue's +30 s,
  blackout and hold across an edit or a restart (D887-D890). Outputs: a failed
  Spout or NDI sender reopens, the pointer hides, and a test card is on Ctrl+T
  (D891, D892, D964). Diagnostics: a frame-loop watchdog, a report for an
  unexplained exit, helper logs apart, a support bundle and probes that run as
  children with a deadline (D898-D900, D954-D956). The phone and desktop
  remotes, the projector page, scene paths, scripts, import Replace, audio and
  MIDI, the renderer, the website, the Controls, Mappings, Playlist and palette
  panes and three heavy scenes each had a batch (D894, D904, D907-D974).
  Open: the real-device checks listed in
  [STATUS_AUDIT.md](STATUS_AUDIT.md). The 2026-12-20 sweep (below) has what is
  Done, Built and Open item by item; the staged deck's U-33 and U-34 are Done
  (#298, D975 to D977).
- **Status sweep (2026-12-20).** Every backlog item that was not Done was
  compared with its acceptance and the evidence of 2026-12-19 and 2026-12-20.
  Newly Done: R-14 and R-16 (the T480's `--diagnose` names the native GL 3.3
  context; its logs carry the system, hitch and memory fields), U-32 to U-34,
  I-03 (133 scenes on the RX 580, #297, #302), I-06, P-08, G-12 and G-13 (scene
  19 on the T480: 27.02 to 15.58 ms at 720p, #294). R-07 is Built and records
  two machines: on the RX 580 a real TDR is recovered on both backends (#301:
  ANGLE rebuilds in about 400 ms, native restarts the frozen show without the
  scene that froze it); on the T480's UHD 620 no event 4101 is logged, native
  recovers in place after 10 s and ANGLE rebuilds in about 550 ms, and the
  playlist hand-on to the next cue was not observed there. R-19 and G-10 are Done (#309 is merged; the real app on
  the T480 ran 63 picture cue changes with no hitch). Needs code: the features
  M-04's overlay, M-06's sender list, G-07's Apple provider. The rest waits on
  a machine, a device or a person; the backlog's execution queue lists them.
- **Library prepared behind a show, and a reset while preparing (2026-12-20, D1115 to D1123, #348 to #354, #358).** G-15: a scene prepared behind a playing scene is finished in steps (D1117), allocates its mip chains with zero levels (D1118), and is built with one-texel targets and finals that are made at full size when it is shown (D1119, D1121); its files, folder stamp and presets are read on a worker (D1122). On the T480 the worst gap behind a show with the library cold went 229.9 to 81.0 to 63.3 ms (warm 59.5 and 44.8; BENCHMARKS.md, `hardware/T480.md`). The two cold gaps of about 50 ms that were left are closed by #354 (D1123): a scene's source text is built once and on the read worker, its programs are looked up in the cache a few a frame, and the link helper hands back the binary it wrote; the worst gap is now 37.4 ms cold and 33.1 ms warm, with none over 100 ms, at the price of about 6 s more to prepare the library cold (51.5 s against 45.5 s; `hardware/T480.md`). Since D1131 a prepared scene's binaries are read on the read worker, and G-15 is Built: a T480 thumbnail-pass log is owed. R-22: a loss blames a scene only when one could have caused it, with several nobody is blamed and scenes are prepared one at a time (D1115, D1116), and a scene set aside after a lost context is said to be, not to have failed to compile or hung the GPU (D1120); driven on the RX 580 and the T480.
- **v0.7.1 released (2026-12-23, 927d51f3).** It holds everything since v0.6.0. v0.7.0 was tagged and
  staged but never published: pressing **Copy them here** in its archive copied nothing (D1202,
  D1217), and the bugs known by then were fixed before the next build (#433 to #437). v0.7.1's own
  archives passed `cargo xtask rc` on the RX 580 desktop and on the T480, and in the unpacked
  program the copy offer, saving a preset, closing with unsaved edits, a lost context and the start
  after a killed run each did what they say. Ten minutes fullscreen on the T480 played 30 cues on
  time. The public download is the file that was tested, byte for byte. Its one known wording fault,
  in the notice after a copy, is fixed on master (#439).
- **Release review of what draws, for v0.7.0 (2026-12-22, D1188, D1189).** The 22 scenes of
  v0.6.0 draw the same frames, bit for bit, on today's renderer as on v0.6.0's: at 640x360,
  1365x767, half scale and 1x1, in both dialects (Mesa llvmpipe); the library's own edits change
  only the four VR scenes that moved work into smaller buffers (D1151, D1152). All 29 compile in
  both dialects and draw at 4K. Fixed: a script that spends its frames in slow built-in calls is
  paused like one that loops (D1188); a global named like a swizzle (`x`, `rgb`) has its
  initializer moved into `main` again, which the array rule of #398 stopped and ANGLE refused;
  Plasma Pulse passes the flash rule (D1189). A shader with one expression of 400,000 terms
  overflows the stack inside Mesa's compiler; that is the driver's, and nothing here stops it.
  One difference from v0.6.0 is left as it is: a mipmapped scene picture's smaller levels are
  cut on the decoding thread since G-10 and no longer by `glGenerateMipmap`, and they differ from
  the driver's by up to 3 steps in 255 (measured on an RX 580, whose own levels round down). Of
  45 scenes of an installed Synesthesia library that draw without their scripts, 39 are
  identical to v0.6.0 and the 6 that differ all read such a picture small.
- **An update offers to bring your scenes along, and smaller losses closed (2026-12-22, D1202 to
  D1204).** A new version started beside an older version's folder shows one notice with one
  button and copies `user-scenes` and the presets on shipped scenes: copy only, nothing replaced,
  links not followed, off the frame thread (`carryover`). The audio input chosen in Settings is
  opened again at the next start. `ui.toml` and `show-control.json` saved as UTF-16 are read. A
  close by Alt+F4, the taskbar or the system's title bar asks before unsaved Editor files or
  playlist edits are lost. CONTRIBUTING says what to press when a release run is red only for a
  macOS job that got no runner.
- **The show-safety work of the week, looked at together (2026-12-22, D1182 to D1184).** R-07,
  G-15: a scene that hangs in the preview is set aside and not the live one, which used to leave
  the output black; a playlist opened while a thumbnail was half made could wait for it for ever; on
  ANGLE going past scenes to the one wanted stopped the show for 0.8 s at each; a scene asked for with
  the control window minimised was compiled on the frame thread; and an edit no longer puts an anchored
  show behind. Driven on the RX 580 before and after. The T480 then found that a freeze with a
  scene in the preview skipped the live scene: #432 brings the live one back and leaves the preview
  closed, and a scene given up on ANGLE no longer holds the show. The T480 confirms both
  (c27b291a, `hardware/T480.md`); the 0.3 s it left on ANGLE at a load is closed by #434.
- **The T480 before v0.7.0 (2026-12-22, 67b4886b).** Ninety minutes over our 29 scenes at 2560x1440
  held 57.5 to 57.8 fps with every cue within 0.03 s and no error; a first start on an empty folder and one on
  v0.6.0's files were clean (`hardware/T480.md`).
- **Release review of running a show (2026-12-22, D1191 to D1193).** Read for v0.7.0:
  the playlist clock and its edits, controllers, the projector page. A fader mapped to the
  staged deck picks the mix up instead of throwing the staged scene onto the output; a MIDI
  device switched off drops its pick-ups, and the first value sent to a replugged one is no
  longer lost (D1191). An edit to the live cue no longer sends the show to a twin of it
  further down the set (D1192). An unreadable `projectors.json` is kept before a switch writes
  a new one, a session that is over does not count as a wrong password, and the phone page
  names the five-minute wait the power sequence keeps (D1193). Nothing here was tried on a
  hardware controller or a projector.
- **Release review of running a show, second round (2026-12-22, D1199 to D1201).** What the
  first round left, and the audio, the scene cache, macros and OSC feedback read. The projector
  page takes nothing from the moment it is switched off, and a power command waiting out a
  cool-down is not sent after it (D1199). MIDI feedback opens a new port when its device left
  and came back, a feedback host name is sent to over IPv4, and a name that was not found is
  looked up again every 30 s (D1200). An autosave no longer lands after a Save; a playing show
  whose schedule has no place for now carries on after a sleep instead of standing still until
  its anchor; the audio delay is as long as set; a device that fails as soon as it opens is
  said to, and a lost one is named; a tapped tempo is not a new song (D1201).
  show behind. Closing a playlist that compiles no longer stops the show there either, a feed or a headset
  counts as a picture everywhere, and a load survives a lost context (D1205). Driven on the RX 580 before and after. The rest is
  owed on the T480.
- **New scenes behind a show, and a freeze with several (2026-12-23, D1210, D1211, #434).** G-15, R-25: a
  scene new to ANGLE is left alone long enough before its first draw, scenes somebody asks for are read on a
  worker, and a freeze with several scenes at the graphics card costs none of them its cue. The T480 confirms it on a busy
  computer: no gap over 100 ms on ANGLE or native, worst 63.1 ms (`hardware/T480.md`). A playlist of ten new
  scenes takes 26.9 s to its first cue there, with the show running on.
- **The release review's suspicions about what draws, each settled (2026-12-22, D1207 to D1209).**
  A Shadertoy re-import no longer takes a folder a person named for the earlier import, so a
  hand-made copy is never offered for replacing or replaced. `#include` opens again on a volume
  that cannot resolve a path (some RAM disks and network drives), where v0.6.0 opened it. The
  log says when the GPU was late with NDI pictures and when reopening a sender held a frame.
  Refuted: a Spout sender that resizes between the connect and the read (Spout checks again
  before it writes), stale NDI pictures while a receiver stays, and a 400,000-term expression
  on the RX 580 (its own driver and ANGLE's three backends compile it; only Mesa falls over,
  R-24). Measured and left: a preset save is 2.7 ms on an NVMe SSD (C-17). Not measurable
  here: how long the NDI runtime takes to open a sender (M-14).
- **The three faults that review left in the backlog, fixed (2026-12-22, D1213 to D1216).** No
  disk can hold a frame for a preset: a save, delete or rename shows at once and its file is
  written by a writer thread, in order, before any reload or the quit, with a failure reported
  (C-17). No NDI runtime can hold one either: senders are opened and closed on a thread of
  their own, the row says "Opening", and one switched off or renamed meanwhile is closed
  unused (M-14). On Linux a statement that chains more than 2,000 operations is a load error
  with its line, where Mesa's compiler used to be killed for memory from 8,000 (R-24). And a
  mistyped command line no longer logs that it was a fullscreen launch: the log says the true
  reason there is no box, and a person at a shell gets the box (D1216).
- **Upgrading from v0.6.0, checked with v0.6.0's own files (2026-12-22, D1185 to D1187).** The
  files v0.6.0 writes are a fixture (`crates/strobe-app/tests/fixtures/v0.6.0/`) and `upgrade.rs`
  loads each with today's code: no setting, mapping, cue, preset, projector or paired phone is
  lost. `show-control.json`, `projectors.json` and `remote-clients.json` no longer fail on a
  byte-order mark, the paired phones survive a key from a newer Strobe, a newer Strobe's
  `ui.toml` keeps its version number through a save, and a second Strobe on the machine is no
  longer told the first one died. The user guide says how to move `user-scenes` and presets to a
  new version's folder, and what going back to v0.6.0 costs.
- **A scene new to the machine no longer stops the show while the library is prepared
  (2026-12-22, D1178).** G-15: a driver may finish a program at its first draw, up to 1.4 s on
  an RX 580, 203 stalls on a first run. Behind a show that draw now waits: on ANGLE until the driver
  has had time to finish by itself, on such a native driver for a free output, and the link helper
  makes it for the next start. A scene somebody asks for there still pays for it once. The T480 has
  no gap over 50 ms on either while the library is prepared, nor on ANGLE in the thumbnails. The crash
  monitor no longer waits for its notice to be dismissed.
- **The thumbnail pass no longer freezes the show (2026-12-22, D1177).** G-15: on
  the T480 it froze the output for up to 35 s and reset the driver, because
  steps were sized by a clock that does not see the GPU. Work behind a show
  now waits until the GPU is done with the last step and is drawn in slices, the
  browser's preview too. The T480 confirms it: no reset, and one or two gaps of
  about 50 ms in a native pass. A thumbnail is made to a fixed piece of sound, so it no
  longer depends on the moment.
- **A GPU that stops without a word (2026-12-21, D1170).** R-07: with the output
  window hidden, a real hang on the T480's native driver left the show dead for
  good: no frame ran, and only a frame's end read the reset status. The event
  loop now watches the GPU itself, takes 8 s without a finished frame as a loss,
  and starts a replacement when no context can be rebuilt. Driven on the RX 580
  with `STROBE_FAULT=stuck-gpu@N` and `silent-loss@N`; on the
  T480 every real hang recovers (#403), and ten-minute runs with nothing wrong
  raise no false alarm. A scene that hangs while it fades out is set aside and its
  partner is not, and the operator is told of a recovery (#409, D1175). A
  minimised output runs on as a hidden one does (#413, D1176).
- **A hang while a scene plays, bars measured on generated music, and scene 29 (2026-12-20 to 2026-12-21, D1124 to D1127, #356, #357, #359 to #361).** R-07, R-22: a lost context with nothing else in flight is the playing scene's in a playlist too (the first loss counts against it, a second or a guilty one quarantines it), the first cue waits (at most 5 s, `SETTLE_HOLD`) for the fences of what was prepared before it, and a scene set aside while it played says so (D1125); the T480 ran a real hang of a scene's 1x1 prime and carried on (one loss, the scene quarantined at it, a 1.95 s freeze, recovery 1057 ms), and a control window that takes 100 ms or more to show after a reset is logged by name, the 500 ms there being Windows' (D1127). P-01, P-02: `strobe-audio`'s `tests/ground_truth.rs` scores the beat, downbeat and event detectors on 24 generated tracks with known beats; the bar estimate now reads the bass's rise into a beat, not its level, and gives itself up when the grid loses the music and its tempo wanders (D1124): every house, ramp, mid-bar, noise and sidechain case is confident and right, none is confidently wrong. Real music is still unmeasured, and the three items the corpus left (backlog P-24 to P-26) are Done (D1128 to D1130), corrected by D1155, with P-27 open. The library has 29 scenes: 29-cymatic-macro, slow-motion macro of water shaken into standing waves, with five looks and a crossfade between them (D854, D1126).
- **The slowest library scenes, faster (2026-12-21, D1151, D1152).** G-16: scenes
  19 to 22 and 29 do their repeated work once (sines turned on by a fixed angle,
  motes listed for each 2x2 block, open air marched once for each 4x4 block, the
  fringe read from a strip). On an RX 580 at 1080p they take 0.63 to 0.86 of the old
  time, and on the T480 0.51 to 0.78 (BENCHMARKS.md).
- **Docs, release hygiene and bench (2026-12-18, D932 to D934).** The user guide
  describes the live preview and the self-reconnect and has a command-line
  table; every crate README must have its gaps section; `docs/README.md`
  indexes every document; the weekly job fails when the ANGLE pin is more than
  six Chromium milestones behind (the pin is ANGLE built from Google's source at
  M159 since #283 and #284, D972, D973) and the `v*` tag ruleset is applied
  (ruleset 29959192, listed by `gh api`; the update notice is `strobe --check-for-updates`, #309);
  `strobe-bench --floor` and `cargo xtask perfrun` measure where a slow
  machine's time goes (R-19, G-16, D-08 to D-11).
- **Playlist, MIDI and audio, the rest (2026-12-18, D941 to D943, D957 to
  D960).** `hold_on` and `hold_off`; encoders, 14-bit faders, velocity and
  pressure as mapping sources; Next during a crossfade keeps the mix instead
  of popping; an unsaved playlist is autosaved 30 s after an edit and Save
  keeps a `.bak`; a resume keeps the active scene's controls and outlives the
  end by 10 s; a cue's note is on the card, beside NEXT and on the phone; a
  MIDI clock can set the tempo; Settings > Audio picks the input channels and
  an audio delay per device and refreshes the device list (P-11 to P-15, P-18
  to P-23). Left: MIDI feedback for the new sources (declined, D959), and a
  real controller (P-04).
- **Interface size, fades, filters (2026-12-18, D947 to D950).** Settings >
  Appearance has an interface size of 80 to 150%; a hand load and the
  blackout can fade (off by default); the renderer line wraps and copies; the
  Controls filter has a Changed toggle and Ctrl+F; settings sliders are value
  bars; the library card shows NEXT (U-18, U-21, U-25, U-27, U-29, U-30).
  Left: a hand-load fade watched in a real window.
- **Renderer, the rest (2026-12-18, D961 to D964).** Pictures upload in bands
  under a frame budget, the 1D audio textures update in place, a restart frees
  its old targets before it allocates, the import clock steps by `dt`, and the
  test card has a key (G-10, G-12, C-16, I-13, M-11). The frame-gap figure
  is measured (G-10, #299: 13 ms banded against 40 ms on the RX 580; the T480
  has a first-use stall in the bench only, none in the real app); `reallocate`'s test is in CI
  (G-12 is Done). Left: the card on a real projector.
- **App-level leftovers (2026-12-18, D928 to D931).** Esc and a scene change
  end an armed learn, Next and Previous follow the browser, "Play next" queues
  a cue without cutting, several scenes go into a playlist, and a ring of five
  control states gives Undo, Reset all and Randomise all (U-19, U-20, U-22,
  U-23, U-31).
- **Website batch 17 (2026-12-18, D951 to D953).** A shared link no longer
  replaces the visitor's autosaved scene (W-06); a link and a stored scene are
  bounded like an upload (W-05); the sandbox says when the engine stopped, holds
  a scene that keeps losing the GPU or never finished compiling, and halves its
  pixels when frames stay slow (W-07, W-10); a scene's script has no network and
  the pages carry a content policy (W-08); the Worker, audio, title and deploy
  loose ends (W-09). `wasm-opt` runs in CI through the pinned `binaryen` package. The Worker's
  routes run in workerd under miniflare (#311, D1030). Still open: a
  real-hardware check of the governor (W-10).
- **Second live slot (2026-12-18, D974).** U-32: a scene staged in the preview is the
  staged deck under Perform's live picture, with a fader that mixes it into the
  output through the compositor, Take, Eject, and the `stage_next`,
  `take_staged` and `eject_staged` commands for MIDI, OSC and the palette; the
  fader is a MIDI-learnable mapping target and `/strobe/deck/mix`. U-33 (D975,
  D977): the fader works over a running playlist, mixing into the deck's own
  compositor target from whatever the output shows, and Take holds the staged
  scene over the show, which stays loaded and keeps running. U-34 (D976): a
  Controls toggle on the strip points the Controls pane at the staged scene's
  controls; mappings and macros stay on the live scene. All three are Done
  (#298; the headless-GL tests ran in CI's Linux lane). The deck costs the
  staged scene's own frame plus the mix: T480 720p `09`+`05` +2.48 ms native,
  +3.07 ms ANGLE; RX 580 1080p +0.75 and +1.32 ms. An HD 4000 is not measured.
- **Renderer batch 12 (2026-12-18, D938 to D940).** Compiled programs are kept
  on disk as driver binaries and fall back to source on any trouble (G-14: 5%
  of the cold load on the RX 580); the thumbnail pass runs in time-bounded
  steps, hands scenes to background compilers and skips its run-up for a
  scene with no history (G-15); a buffer can be read through alias names with
  their own wrap and filter, and the Shadertoy importer uses them (I-15). Still
  to measure on the T480: the cache's warm total and a `perf:` log through a
  thumbnail pass.
- **After v0.6.0: the code work that needs no device (2026-12-11).**
  A playlist's precompile and the launch prerender compile in the
  background where the driver can, so ANGLE-D3D11 no longer freezes the
  output while a show loads: on the RX 580 desktop the worst gap fell from
  1.7-2.9 s to under 50 ms (D859, G-08), and on the T480's UHD 620 from
  2.6 s to about 0.1 s (2026-12-17, which also passed v0.6.0's archives
  through `cargo xtask rc` and the forge's two dialects on ANGLE, I-07). An immersive VR scene's eye
  players compile beside its load and show its `syn_Media` (D860, M-08).
  Selects are named by their row's title for screen readers (D861, U-10).
  The website's whole Playwright suite runs in CI, and a workflow deploys
  the site once a Cloudflare token is added to the `site` environment
  (D863, W-03). The forge streams every provider's answer with an idle
  deadline (D864, I-07). The macro cards take the rows' value bar and its
  gestures, and the rail is gone (D862, U-11). The steady-frame allocation
  test runs in a process of its own, because egui's debug id map is shared
  by every test (D865). Two CI-only races are fixed, the forge's loopback
  stream test and the activity feed's merge specs (D866, D868). The HTTP
  client's TLS (Shadertoy import and the forge) runs on aws-lc-rs as ureq 3.6
  chose, with `ring` gone from the shipping build (D867, 2026-12-16).
- **Auto-controls, the phone's feedback and two UI sweeps (2026-12-17,
  D872-D876, D880).** The auto-control engine types a script's uniforms from
  the script's own value and from how the scene's GLSL uses the name (D872),
  and measures a scene's own noise from four renders, refusing one whose
  renders disagree (D875). The phone page's result toast lays over the top
  bar, not over the controls (D873). The UI sweeps centred inline symbols,
  made screenshots pointer-free and kept words and icons apart in the rail
  (D876), then outlined dropdowns like fields, gave a row's words the room
  its control leaves and spanned the macro strip across the bar (D880).
- **v0.6.0 released (2026-12-11).** A review of the 74 commits since v0.5.1
  by area found no release blockers; its findings were fixed before the tag:
  the LAN remote lets go of every held pad when it stops or rebinds, and a
  proxied phone is rate-limited on its own connection rather than the
  proxy's address (D856); the drop folder is checked off the UI thread and
  ignores JSON that is not a Shadertoy export, a `pow` in a `#define` read
  by a `const` compiles on ES, and VR retries back off (D857); macro cards
  are id scopes and a typed value is bound to its scene (D858). Its own
  archives passed `cargo xtask rc` behind the approval gate on the RX 580 desktop
  (RX 580) and, from the public download, on the mini PC (Vega 3), with
  `lose-context@60` recovering on native and ANGLE on both
  ([hardware/AMD.md](hardware/AMD.md),
  [hardware/MINIPC.md](hardware/MINIPC.md)). Not run: a playlist
  play-through, audio replug, fullscreen and back.
- **Phone remote as an app (2026-12-09, D763-D767, L-06).** The phone page
  became a mobile-first app that never scrolls: Show (output preview, now
  and next, transport, blackout), Cues (jump to a playlist cue), Scenes
  (a grid of scene pictures, with search; tap and load, D767), Pads (favourites, held macros, presets), Mix (master,
  brightness, reactivity and speed faders, input meter, tap) and Stats (the
  performance feed). A picker lists the Strobes on the LAN and moves the
  page between them. An older Strobe gets version 1's transport alone.
  `scripts/remote-relay.mjs` serves the working tree's page against a
  running Strobe. Checked in a desktop browser at phone size against a
  local host and against the venue mini-PC's older build; not yet on a real
  phone, and the preview's cost on the T480 is not measured.
- **The R-04 and R-09 review findings are fixed (2026-12-10, D810-D813).**
  The native crash path asks for the dump first and sends its notes after,
  allocating nothing; reports are renamed into place whole; reports carry
  the pass being drawn; `package-check` and `rc` check a release against
  its own tag; the lint lane, staging folders and scratch folders fail or
  clean up instead of passing silently. Tested on Linux, including real
  crashes; the Windows crash path waits for CI's Windows job and the next
  `cargo xtask rc`.
- **Experimental VR output, built only on request (2026-11-29, D760-D762,
  M-08).** `cargo build -p strobe-app --features vr` adds
  `--vr screen|dome|sphere|immersive`, through OpenXR (SteamVR's OpenGL
  binding, on the app's own WGL context).
  - **Screen, dome and sphere:** the show's picture is hung on a curved
    screen, a tilted fisheye dome or a mirrored sphere, one ray-cast pass
    per eye.
  - **Immersive:** a scene that calls the new `strobe_VrOrigin()` and
    `strobe_VrDir()` (a forward camera on a screen) is rendered once per
    eye by two extra players. Shadertoy imports with `mainVR` work the
    same way.
  - **Demo scenes:** five original ones, 18 Neon Horizon, 19 Orbital
    Nebula, 20 Gyroid Temple, 21 Laser Hall and 22 Aurora Fjord, each with
    a dozen or more settings.
  - **Controllers (D762):** the Vive wands (and Index and Touch) steer the
    playing scene without looking. The right trackpad and trigger change
    its settings or the output's, the left steps scenes and recentres.
    Haptic ticks and a floating label say what changed.
  - **Setup:** [VR.md](VR.md) takes a Vive Pro from SteamVR to a running
    scene.

  The headset paces the loop while its session runs, and no release
  carries any of it. Tested headless and on the RTX 4080, and run on
  the owner's Vive Pro under SteamVR (owner report, 2026-12-19). **Its
  frame-rate and per-mode measurements are not yet taken** (backlog M-08).
- **I-02 import UX finished in code (2026-12-04, D712).** Several Shadertoy
  exports dropped together, or a folder of them, import as one batch: none
  played, one summary with each refusal's reason. An optional watched drop
  folder (Settings > Library, off by default, polled) imports new exports
  and lists new scene folders in place. The Import pane lists each shader's
  result with its rendered thumbnail and the converter's diagnostics.
  Left: a real OS drag on Windows and X11 by a person.
- **The Performance Macro editor is finished (2026-12-04, D713, U-04).**
  Macros reorder from the MAP pane by arrows, which the keyboard reaches, or
  by dragging a row, and the order is saved. Each row says what the macro
  reaches in the playing scene and through which name, or the names it
  tried. Two macros on one control show as a Conflict. A macro whose control
  is missing stays and resolves again later. One the build cannot read is
  kept exactly as written instead of costing the whole show-control file.
  Left: a person's check of the drag and the keyboard path on Windows.
- **U-10: every Tab stop named and ringed, reduced motion from the system,
  WCAG AA on the theme's text roles (2026-12-04, D715).** A headless test
  walks seven views with Tab and checks each stop's AccessKit name and focus
  ring; the painted widgets (rail, title bar, BLACKOUT, macro cards, value
  bars, scene cards, cue rows, group headers, fav slots) now pass through
  `widgets::accessible`, pointer-only surfaces are no longer Tab stops, and a
  focused widget scrolls into view. Reduced motion follows Windows' animation
  setting until the switch is flipped, and stops egui's own animations. Every
  M3 text role clears 4.5:1 on its containers in every theme (Graphite's
  danger lifted). The AccessKit platform adapter is on (D999), checked
  with UI Automation on the RX 580 desktop. Open: a person's keyboard pass and a
  Narrator or NVDA pass on Windows.
- **Playlist authoring: the inheritance inspector, mixed multi-edit, paste
  and unsaved marks (2026-12-04, D714, backlog U-07).** The cue card
  summarises every selected cue: each field is Overridden, Inherited (from
  the section, the playlist or the default) or Mixed, with an Inherit reset
  wherever a selected cue overrides it (`strobe_playlist::inspect`, pure and
  unit-tested). A Shadertoy link pasted over the cue list goes through the
  card's existing import and lands after the selected cue. The pane header,
  card, side panel list and disabled cues mark unsaved edits. Left: a person
  authoring an 80-cue show against the two-minute acceptance.
- **Clocks, Shadertoy audio and OSC presets (2026-12-04; D701, D711).**
  The owner's D701 decisions are built:
  - **P-09:** every audio clock carries on across a microphone drop. The
    synthetic track reads one run-wide clock, so a scene restarting at a
    cue no longer restarts its audio.
  - **I-08:** a Shadertoy import's `iTime` is summed on the host in f64
    (`strobe_ImportClock`), so a slow `st_speed` hours in neither freezes
    nor drifts.

  Synesthesia's `/presets <name>` recalls a preset over OSC (P-08, R23).
  The Shadertoy audio texture takes the browser analyser's Blackman window
  and linear 0.8 smoothing (R26, D711). An import's `iSampleRate` is the
  analyser's real rate (I-09). Verified on CI (Linux headless GL, Windows,
  macOS). Not yet compared side by side with Shadertoy on a track.
- **Spout's library ships in the release zip (2026-11-27, D576, v0.5.1).**
  v0.5.0's Spout output and input asked people to install Spout, whose
  installer does not provide the library, so Spout did not work for the
  first customer to try it. `SpoutLibrary.dll` (2.007.018, static runtime)
  is now pinned in `scripts/native-deps.json` beside ANGLE, packaged with
  its licence, and checked by the package check through `--diagnose`.
- **NDI and Spout output: built to the surveyed tools' feature set
  (2026-11-26, D570 to D573).** M-06's research page now includes a survey
  of how Synesthesia, Resolume, TouchDesigner, MadMapper, OBS, vMix and
  Millumin expose sharing, and Strobe matches their common ground:
  - Settings > Output > Sharing is saved, with editable names, NDI groups, a
    frame-rate cap and a fixed or follow-the-picture size, plus one-run
    flags.
  - The final picture is shared, blacked out with the show.
  - NDI is UYVY packed on the GPU (`strobe_gfx::share`), read back through a
    fenced ring and sent asynchronously, and nothing is done while no
    receiver is connected.
  - Spout is zero-copy at the picture's size, and its object is now released
    on drop.
  - A status line shows receivers and rate.
  - NDI's licence lines are in place.

  The review also fixed the first cut's faults: a leaked Spout object,
  per-frame allocations and a synchronous readback, both senders rebuilt
  when either toggled, broken UI strings, and a manifest that broke the
  Linux build. Verified on the RX 580 desktop: Spout publishes at a fixed 1280x720
  and is released on exit, and the UYVY packing matches its reference on
  Mesa. NDI was then verified end to end with NDI 6 Tools installed: a
  receiver took 1280x720 at the show's 56 fps, first frame 0.43 s after
  connecting. **Left:** a Spout receiver application on screen, NDI to a
  second machine and the T480's frame cost; input is its own entry below
  (M-07, D575). A clean Spout feed, the
  picture before the post stage and never blacked out, is a second sender
  under its own name (D574). `strobe-bench --share` measures each path: at
  1080p on the RX 580 the NDI path costs the frame 0.54 ms of CPU, against
  5.8 ms for the first cut.

- **Spout and NDI input behind `syn_Media` (2026-11-26, D575, M-07).** The
  input half of issue #116: a Spout sender is the media choice
  `spout:<name>` and an NDI source `ndi:<name>`, beside `camera:<name>`,
  from the Inspector's Media row (Spout, NDI), `--media`, a cue or a
  preset; `--list-spout` and `--list-ndi` print the names. Both run on the
  webcam's capture supervisor (watchdog, reconnect by name, said once,
  black when lost), with one upload a frame into one reused texture and
  `syn_MediaType` 3. An idle sender keeps its last picture. Verified on
  the RX 580 desktop Strobe to Strobe over Spout and over NDI: upright and exact,
  lost said once, and NDI from OBS (DistroAV) as a third-party sender.
  **Left:** a third-party Spout sender as the source,
  the T480's cost of the capture-thread copy, and the Media Overlay (C-01).

- **The library's scenes are prerendered, and launch opens on the Library
  (2026-11-03, D542, D543):** at launch and on a rescan every scene is
  loaded at 1x1, drawn once and parked lean (its render targets let go),
  so a scene's first load is a resize and a restart: 1-3 ms instead of
  30-130 ms on the RX 580 desktop. One scene a step, paused while a playlist is
  loaded; on by default, *Settings > Output > Prerender scenes* or
  `--no-prerender`. About 5 MB a scene parked. **Left:** the T480 check of
  a large library's memory against the HD 4000 laptops' RAM.

- **Other scene folders are searched through their subfolders
  (2026-11-04, D546):** a folder of scenes inside `user-scenes` (or any
  folder added in Settings) is listed without adding it by hand, down to
  10 levels, as Synesthesia searches. Checked by a unit test; not yet in
  the app on the RX 580 desktop.

- **Shadertoy imports go to `user-scenes/shadertoy-imports`, and
  thumbnails are rendered (2026-11-04, D547):** the Library's camera
  button renders a thumbnail for every scene without one (3 s at 320x180,
  then the frame is saved as *Use frame as picture* saves it), and a
  finished import gets one too. Unit tests only; not yet run in the app.

- **Adaptive resolution watches missed refreshes, not only the mean GPU time
  (2026-10-16, D314-D320), verified on the projector (M18-M26; D318's
  lock and its expiry seen in the M26 soak):**
  the venue mini PC showed scene 13 at 42-45 fps with a 13.6 ms mean under
  the 16.7 ms budget, about 9% of frames a refresh late, and the controller
  never moved (M16). Each presented output frame's interval now feeds the
  controller; four seconds with about 4% or more late, and the GPU at 60% of
  the cadence or more, lower the scale one step (1.00 -> 0.90 -> 0.80), and it
  climbs back only when the scene gets clearly cheaper. Off without vsync,
  with an unknown refresh rate or a hidden output; the cadence is never
  faster than 60 Hz, so 144 Hz monitors are unaffected. A single hitch no
  longer moves the mean far enough to drop. The perf line gives the scale. A
  minimised control window now draws nothing (the undecorated window kept a
  client area, so the old 0x0 check missed it), but still runs deferred scene
  loads, actions and the playlist compile. M18 on the projector: clean on the
  new scenes (16 at 59.4 fps), but on the old 13 the misses left at 0.80 were
  not the GPU's and the scale hunted 0.65-0.80. D315: a late drop that does
  not halve the misses is undone and the late rule stops at that scale until
  the scene changes; climbing back after a late drop waits for 30 s without
  misses; misses are counted from each window's span (the CPU timestamps are
  not quantised to the refresh); a covered, paint-starved control window runs
  only its chores between 5 s full draws. M19: the covered window works, but
  the halving test undid steps that paid and locked 13 and 16 at 1.00 (16
  fell from 59.4 to 49.2 fps). D316: a step pays when it cuts the missed
  share by a fifth and by 5 points (the old 13 ends at 0.80, 16 at 0.80),
  and the perf line leads with the controller's own missed-refresh count.
  M20 passed: the old 13 from 42.5 to 58.5 fps at 0.70, 16 at 59.8 fps at
  0.80, no hunting, no climb back. Its third step waited three to four
  minutes behind the load line; D317 lets a step that paid lift that gate
  for the next one; M21 confirmed it (0.70 at 18.7 s, 59.9 fps). M21 also
  locked at 1.00 for the night on a first launch whose verdict windows a
  previous process's teardown disturbed; D318 makes the late lock expire (60,
  120, 240 s) and puts off verdicts on disturbed windows (a frame over 100 ms,
  or the GPU time up after a step down). M22 ran clean; M23 showed a
  competitor's GPU load waited out (no step under its stalls, normal steps
  after) but a held 0.70 creeping to 0.60 on noise. D319: a settled scale (a
  paid verdict, or 30 s at it) steps again only when the recent windows (up
  to 10 s) average 1.5 times the drop line. M24 verified D318's put-off
  verdicts (bench loads of 4 s and 31 s inside the first verdict, no lock) and
  D319 (ten minutes at 0.70 with no step on noise). Its one stray step came
  from a 915 ms Windows snapshot (VSS) stall, and D320 keeps a stall's
  windows out of a settled scale's evidence. D320 also logs every put-off
  verdict and every lock that runs out; M25 saw the put-off line on the
  projector and M26 a lock run out with its line (2026-10-17). Open: the snapshots'
  schedule on the venue machine (about three a day, 18:30-19:10).

- **`pow` of a negative base on ANGLE (2026-10-15, D301; redone
  2026-12-02, D700):** D301's ES spelling `exp2(log2(x) * (y))` did not fix
  the bug on hardware (AMD.md Task A15, RX 580), because Direct3D folds it
  back and takes `log2` of `|x|`. The ES dialect now writes `strobe_pow`,
  which returns a NaN built from its bits for a negative base (R24).
  `sprinkles` on ANGLE now matches native exactly and `PLUS` draws its grid
  instead of black; desktop is unchanged. Open: Intel and ANGLE-Vulkan.

- **Six heavy scenes made cheaper for the venue's Vega 3 (2026-10-15, D310),
  measured on the Vega 3 at 1080p (MINIPC.md Task M17, 2026-10-16): 04
  21.0 → 10.7 ms, 05 25.6 → 10.0, 08 17.5 → 7.7, 13 16.0 → 8.5, 14 22.2 →
  18.7, 16 15.5 → 14.9; 04 and 16 pixel-identical, the others visually the
  same. 14 and 16 are still at or over the 16.7 ms budget there.** Exact culling or arithmetic in 04, 13, 14 and
  16, and 05's warp fields, 08's lights and 13's broad noise drawn at reduced
  size. The review put 14's layers and 16's noise back at full size, which
  had changed their look. The llvmpipe ratios are in BENCHMARKS.md;
  the Vega 3 numbers above are the real ones.

- **Linux output and application capture (D1363).** The audio picker lists
  outputs and playing applications, from PipeWire or PulseAudio. A choice
  follows the default output, and an application through restarts and from one
  output to another; one that goes away is waited for in silence, never
  swapped for a microphone. Tested against PipeWire 1.4.2 and PulseAudio 17.0
  with pretend outputs. Real Linux sound hardware remains (R-08).

- **Linux support (2026-10-15, D295), documented and built, not yet seen on
  real Linux hardware:** the README has a Linux section (Debian and Ubuntu
  packages verified on a clean Ubuntu 24.04, Fedora and Arch names from the
  package databases, Wayland and X11, graphics, audio, WSL2), `flake.nix` gives
  a dev shell, a software-GL shell and a wrapped package for x86_64 and
  aarch64 Linux (built and run on x86_64 under Xvfb and Weston), and
  COMPATIBILITY has the rows. Open, in STATUS_AUDIT's "P1: Linux": a real
  Linux GPU, ALSA, PipeWire and PulseAudio capture, MIDI hardware, NixOS, and
  WSL2 with WSLg on the AMD desktop.

- **Venue mode (2026-10-15, D288):** a headless show machine is controlled
  from a laptop with no click at it. Built: `--allow-desktop-control`,
  `--remote-trust FILE` and `--make-remote-trust FILE` on the host; a trust
  file of 32 OS-random bytes; trusted pairing by HMAC-SHA256 challenge and
  response (the secret is never on the wire, nonce single-use, constant-time
  compare); per-address and global backoff on failed proofs; a trusted
  pairing is per connection, listed as *trusted*, revocable for the run, and
  ends with the kill switch; a launch-time `--remote` retries until the
  network is up. **Controller side built (D294):** `strobe --control
  HOST:PORT --remote-trust FILE` opens straight into the viewer; Settings >
  Control another Strobe has "Use a trust file" (the path is remembered, never
  the secret); the proof is made only for the controller's own `trust_start`;
  a stable controller id; and a trusted connection that drops retries by
  itself (1 s, 2 s, 4 s ... 15 s) as a `Stage::Reconnecting` on D286's viewer
  until Disconnect, stopping with the reason on a refusal. Next: a two-machine
  soak on the T480 and the JaJa mini PC.
- **Full desktop remote control (2026-10-13, D275):** native Strobe instances
  can mirror and operate another instance's complete control window,
  including the editor and host file operations. Built on `strobe-remote`'s
  pairing/listener, with a separate desktop grant and host switch, one
  controller lease, bounded input/capture workers, text clipboard and
  in-memory reconnect credentials. Loopback tests cover host editing/saving,
  revocation and unchanged phone permissions; Windows RX 580 native GL
  captures verify the connection form and viewer layouts. Next: two physical
  desktops over Wi-Fi, loss/sleep/minimized-window behavior and a T480
  streaming soak. The raster UI stream was capped at 5 Hz; since D870
  (2026-12-17) the host sends its UI as drawing data instead (shapes, text
  layouts sent once, textures when first used, nothing for an unchanged
  frame), drawn at the controller 1:1 at up to 30 Hz without touching the
  host's window, with the JPEG kept for older hosts. D871 (2026-12-18)
  meters the link at the controller and sends only what changed (shapes as
  a delta, text layouts named by content, rows when they change): an idle
  host went from 285 KB/s to 2 KB/s on one machine, with input to frame at
  a 22-33 ms median. D878 (2026-12-17) gives the controller the live scene
  preview back, which D514 had removed: a 384 px JPEG at about 10 fps, sent
  beside the drawing only when it changed and only to a controller that asked
  (on by default, with a switch). D879 (2026-12-17) makes both ends say
  how a session ended (the host's log line and the controller's card) and
  an approved controller reconnect by itself, 1 to 15 s apart, giving up
  after ten tries with no picture; the cause of two drops on a T480 to
  the RX 580 desktop run is still unnamed. D874 bounds what the paint stream holds
  and ends a session it cannot go on with. Next: the same readings between
  the T480 and the RX 580 desktop.
  Review hardening (2026-10-14): desktop grants end with the switch and are
  never saved, a remote cannot pair devices or open listeners, capture is a
  fenced asynchronous readback, and clipboard text flows only when asked.
  Viewer polish (2026-10-15, D286), from the first T480 to RX 580 test: the
  viewer keeps the last image dimmed when the host drops it, waiting for
  approval shows its seconds and ends at 60 s, a refusal says a new pairing
  code is needed and where it appears, the connect form is its own Settings
  section with a Ctrl+K entry, and the host counts only authenticated
  clients as connected. The T480 to RX 580 re-test of these states is open.

- **Control frames without paints (2026-10-15, D290), verified on the mini
  PC (Task M5: takeover at 3.5 s, about 119 driven redraws a minute, the
  playlist 14/14 at 60 fps); since D315 a covered control window that is not
  streamed draws only every 5 s and runs its chores in between:** at the JaJa show the fullscreen output took every
  `WM_PAINT`, so the control window ran 0 frames a minute and the playlist,
  UI actions and desktop remote stopped with it (85a6b6e restarted only the
  playlist). When a control redraw request goes unanswered for 250 ms and
  4 loop passes, `about_to_wait` now runs the whole control frame itself, at
  2 Hz (5 Hz with a desktop remote), until Windows paints it promptly again.


- **AMD native WGL renders black above about 160x90 offscreen (D296), fixed
  by D311 and verified on the mini PC (Task M17, 2026-10-16):** root-caused there (MINIPC.md
  M11-M14): the Vega 3's driver drops every draw into a target over 16384
  pixels (64 KiB of RGBA8) until the context has drawn into a small target
  once; after that, everything lands. The app escaped it because egui draws
  first; the bench, corpus and autocontrol did not. Every GL context now does
  one 16x16 draw when it is created (`gl::prime`, from `Gl::from_loader`),
  with the state restored; headless-tested for clean state in both dialects,
  which cannot reproduce the bug. On the Vega 3 the prime costs 47-129 ms
  once per context (the driver's first-draw cost, paid there instead of by
  the first scene).

- **Render scale and pinned scenes (D280, D1240), run on
  the RX 580:** a scene with a root `WIDTH` x `HEIGHT`, a literal buffer pass of
  that size, and a shader that reads it with `texelFetch` draws its final
  pass at that size (2 of Synesthesia's 90: `neon_city`, which now shows the
  whole city at every scale, and `entombed_silicon_dreams`). The nine that
  sample such a pass by uv keep the render-scale lever. Since D1240 the frame
  itself shrinks with the render scale, so adaptive resolution governs these
  scenes too, unless they count on its pixels. For every scene it undoes a drop
  that cut under 15% of GPU time per halving; two such verdicts in a row
  lock lowering for 30 s (doubling on each re-lock) or until the next scene.
  Numbers in BENCHMARKS.md, 2026-12-23.

- **Chromatic Rise scene (2026-10-13):** added
  `scenes/13-chromatic-rise.synScene`, an original procedural interpretation
  of the owner's TouchDesigner RISE video, with eleven controls and bass
  response. Rendered and visually inspected at 1280x720 on the RX 580,
  native GL 3.3 and ANGLE GLES 3.0. Next: owner comparison against the
  original network and older integrated-GPU timing; see BENCHMARKS.md.
  **Rebuilt 2026-10-14 (D276)** as a feedback-advected, posterised marbling
  (fibrous striations, ringed bubbles, hard neon hue steps) after the owner
  found the first draft too smooth; twelve controls. Checked headless on
  llvmpipe in both dialects; the Windows and HD 4000 re-run is still open.

- **Scenes 14-16 rebuilt (2026-10-15, D277-D279):** `14-electric-bloom`,
  `15-neon-ribbon-flow` and `16-acid-mirror` replace Codex's first drafts.
  Electric Bloom is a three-layer garden with unfurling petals and drifting
  pollen; Neon Ribbon Flow is five translucent, glowing neon ribbons with
  parallax; Acid Mirror is a double-buffered advected paint buffer folded
  into bilateral symmetry. Each is within 2x of `05-domain-warp` at 1080p on
  llvmpipe, renders identically in desktop GLSL 3.30 and GLSL ES 3.0, and
  keeps a stable palette at 2, 10, 30 s and 5 min. Open: real-GPU timing
  (Vega 3, HD 4000), owner comparison against the reference videos and the
  floral image, which was never available.
  **Reviewed before merge (2026-10-15, the "Revised" notes of D276-D279):**
  13 lost its one-pixel row artifact (an unstable cross-flow sharpen) and
  gained long shear drags, an acid-green palette, bubble clusters and a
  clock (frame-rate independent drag, no jump when a speed slider moves);
  14 lost the black dots at its petal tips and 9% of its cost; 15 is more
  saturated; 16 gained flow-following hairline streaks, crisper edges, more
  black, and re-seeds at once after a resize. All four: 1.1x to 1.5x
  `05-domain-warp` on llvmpipe, identical in both dialects, stable to 5 min.

- **Scene 17, Blacklight Carpet (2026-10-19, D439):** an original
  confetti carpet under a UV tube, after the owner's arcade-carpet photo.
  Fluorescent confetti, sprinkles and coiled helix streamers on black pile,
  in five parallax layers that drift along a slowly turning path while the
  pieces spin and the coils roll. Rendered and inspected at 1920x1080 and
  640x360 on the GTX 1080 Ti desktop, native GL 3.3 and ANGLE GLES 3.0 identical (max
  difference 1/255), stable at 6 s, 5 min and 1 h; autocontrol keeps the
  same 8 controls in both dialects with its controls stripped. 2.2x
  `05-domain-warp` natively, 2.5x on ANGLE. Open: llvmpipe and old-GPU
  (HD 4000, Vega 3) timing, and the owner's look at it in motion.

- **Scene 18, Jester Totem (2026-10-28, D520): withdrawn 2026-10-30
  (D526).** It is a friend's shader, not Strobe's to ship, so it is gone
  from `scenes/` and the website.

- **Perform UI stage 2** (see item 2): the panes built in stage 1 hold the
  generated-controls review (D202, D219); the Playlist workspace's authoring
  is built (U-07, D213, D224, D229-D231, D714), left only for a person's
  80-cue run.
- **LAN remote v1 (D250-D254), built, not yet on a phone:** an opt-in
  listener in `strobe-remote` on its own threads, serving a one-file
  controller page and a WebSocket with protocol v1; pairing by name with
  desktop approval and no code (D468, D469); rotating per-client tokens kept as digests,
  revocable; Host, Origin, size, rate, idle and slow-client limits with
  adversarial tests over real sockets; drained by the app once a frame, with
  "Remote on" and a Stop button in the title bar. Next: real Android and iOS
  devices over Wi-Fi, the Windows firewall prompt and the T480 soak (L-08).
  The page installs as a web app with a service worker (D517); it runs through the HTTPS proxy only, and real phones are still to be tested (L-07).
- **Live performance feed (D567), built; cost measured only with a local watcher (L-10, 2026-12-19):** a desktop
  controller asks for the host's frame timing and gets a sample a second,
  counted as the minute `perf:` line counts, with no lease and no picture
  stream. The desktop viewer draws it as a strip, and `strobe --watch-perf`
  prints it and writes CSV with no window. On the T480, a watcher on the same
  machine cost about 35% more late frames in the saturated minutes (one run per
  arm); the light scenes were clean either way. Next: the same pair with the
  watcher on another computer (L-10, L-11).

## Next, in priority order

Each item names its acceptance test. Evidence is in [STATUS_AUDIT.md](STATUS_AUDIT.md); the complete cross-epic register of open implementation and validation work is [IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md). Keep the roadmap short and update both documents as work lands.

1. **Close out the T480 validation.** Recovery on real WGL, bug 1 at full
   scale, an audio device removed and reconnected, a 30-minute soak with
   scene switches. *Accept:* each result
   recorded in [hardware/T480.md](hardware/T480.md), failures included.
   *Done except the audio reconnect:* recovery (Task 8), bug 1 (Tasks 8 and
   14), and the soak (Task 17: a 30-minute fullscreen playlist, 271
   transitions, 0 runtime compiles, flat memory and handles, 60 fps, exit in
   0.11 s). The minute-6 step is retired (R-02): it matches the output
   leaving fullscreen, not a leak. Four later runs showed no step,
   including 20 minutes fullscreen on the same playlist (Tasks 20, 34 and
   36). Open: unplugging and replugging the audio device.
2. **Perform-first UI.** *Stage 1 built* (D130-D138, rustaman's UI system
   ported, D5): Contextual Perform with the shell, the panes above,
   persistence, the keyboard model and every state in the audit
   (screenshots in [images/perform/](images/perform/)). *Left (stage 2):*
   - ~~a curated, persistent Performance Macro set with target resolution
     and the unavailable, broken, learning and conflict states~~ (built,
     D175; the range and colour editor and pinning from the Inspector are
     built, D210; a shortcut and smoothing per macro are built, D227 and
     D228; reorder, target resolution and the conflict, unavailable and
     broken rows, D713);
   - ~~the Playlist workspace (LIST) with real cues, NEXT and remaining
     time, and Hold wired to it~~ (built: the LIST pane, D157, real Hold,
     D150-D158, and its authoring, U-07, D714); ~~the Editor
     (EDIT) workspace~~ (built, D204) and a full Mappings workspace (the MAP pane with MIDI
     and OSC Learn is built, D177);
   - ~~the generated-controls review panel~~ (built: D202, and keep, drop
     and re-range per control, D219);
     ~~"open the shader error in the Editor"~~ (built, D204);
   - ~~density~~ (built, D220; saved named layouts, D215; scene thumbnails
     from `IMAGE_PATH` or the live frame, D212 and D222; favourites, D211;
     the command palette, Ctrl+K, D200, with scenes and presets, D262);
   - on the T480 and real Windows: the custom title bar's drag, snap and
     resize and DPI behaviour, a maximised undecorated window against the
     taskbar, the UI's frame cost, and a Preview's cost (D132, D136).

   *Accept (stage 1, met on Xvfb):* screenshots at 1280x720 and 1440x900 of
   the empty, loading, failure, missing-audio and script-fault states.
3. **Shadertoy import, stage 2.** Built: the REST client (path B), the
   localhost listener and the "Send to Strobe" userscript (path A), the
   asset downloader and cache, the app's Import panel and file drop (path
   C), `strobe_Date` as local time, the browser-matched audio texture, and
   shader failures that name the pass file (D110-D117). Open:
   - the live site: the REST call, texture URLs and the userscript's route
     to the page's JSON have only been run against fakes (Q19), so one
     real import from each of path A and path B on the T480 is the
     acceptance test;
   - a real file drop on Windows and X11 (the typed path runs the same
     job);
   - ~~thumbnails and the Needs-work bin~~ (built: D212, D222; the LIB
     "Needs work" filter and DIAG's list of this run's failures);
   - ~~a batch route and the watched drop folder~~ (built, D235, D240;
     the watched folder was replaced by scene folders listed in place, D538;
     batch import of exports and a watched drop folder for exports and
     scenes, D712).

   *Accept:* representative single-pass and multipass imports play on
   native and ANGLE, a missing asset fails visibly, and attribution
   survives.
4. **Auto-generated controls.** *Stage 1 built* (`strobe-autocontrol`,
   D123-D126). *Stage 2 built (D202):* the app runs the engine in a worker
   process from the Inspector or the palette, and shows the result for
   review (open the copy or discard it), with keep, drop and re-range per
   control (D219). The window context scores on the T480, native and ANGLE
   (Tasks 13 and 23, D140). ~~the same button on the Import pane after an import~~,
   ~~the speed control not following `st_speed`~~ (both D246), ~~a
   second look at the heuristics on real community scenes~~ (T26's
   findings fixed in D259), ~~and a re-run of T26~~ (the RX 580 desktop, 2026-12-19: 133 scenes, no refusal or hang, hardware/AMD.md). *Accept:* every
   fixture, and every library scene with its `CONTROLS` stripped, gets a
   useful, named, grouped control set that visibly changes the image. Met
   on llvmpipe for all 11 library scenes (the library then; it holds 22 now) and for the fixtures with anything
   tunable in them; 6 of the 14 fixtures are structural and get none, on
   purpose (see `NO_CONTROLS` in `crates/strobe-autocontrol/tests/engine.rs`).
5. **Playlists, stage 2.** *Built* (D150-D158): load-time precompile with
   progress, a second player for warm-up, the transition compositor, the
   Playlist pane and generate card, the file watcher, resume every 5 s, the
   wall-clock anchor and live commands. *Left:*
   - ~~audio-event advance~~ (built, D226: breakdowns and drops heard in
     the raw energy; D237: song changes, from a gap or a new tempo;
     thresholds still to tune on real sets);
   - the Playlist **workspace** proper: ~~the selected cue's inheritance
     inspector and its edits~~ (built, D213, and over the whole selection
     with mixed fields and unsaved marks, D714); ~~multi-select edits, drag
     from the library, pasted Shadertoy URLs, comment-keeping save~~
     (built, D224, D229-D231);
   - ~~real tags in the scene format, so Generate can pick by tag~~ (built:
     Synesthesia's `TAGS`, D205);
   - ~~MIDI and OSC mapping of the cue commands~~ (built: commands, `Cue` jumps and fav slots are mapping targets, and `/strobe/cmd/<id>` and `/strobe/cue/<n>` need no mapping, D173);
   - ~~a downbeat detector, so "bars" line up with the music~~ (built,
     D233, measured on 24 generated tracks and retuned in D1124; not yet heard on real music);
   - the T480: the load time of an 80-scene show, the cost of a transition
     (two scenes at once) on an HD 4000, and VRAM with many scenes parked.

   *Accept:* a 4-hour, 80-cue show authored from tags in under two minutes,
   then a 4-hour soak with zero runtime compiles. Met in part: authoring
   from tags (D205) is a card away, and zero compiles after load is asserted
   by tests and logged by every run; the 4-hour soak has only run as the pure
   clock (strobe-playlist), not with real scenes on real hardware.
6. **SSF and script gaps.** *Partly done (D160-D163), 2026-10-10.*
   - [x] Script `meta/` control writes land in a meta `ControlBank` held by
     the session (D160). **No output post stage reads it yet**, so they
     change nothing on screen; that stage is the next piece.
   - [x] **The output post stage reads it** (D180-D184, 2026-10-11): master,
     invert, brightness, gamma, contrast, hue, saturation and the mirrors
     in one program after the compositor, **no pass at all at neutral**; the
     inspector's "Output (meta)" section; meta reactivity and audio speed
     multiply the Audio panel's gains. Verified on llvmpipe, both dialects
     (`crates/strobe-gfx/tests/post.rs`) and under Xvfb with a script
     (`docs/images/post/`). **Its cost on an HD 4000 / the T480 is
     unmeasured.** `Limit Colors` is built and meta values carry across
     scenes (D207); since D578 the stage follows Synesthesia's order,
     methods and names (C-01). `Alpha Channel` still waits for an output
     that carries alpha: NDI goes out as UYVY (D570), so it is planned with
     C-01's media group ([research/c01-media-group.md](research/c01-media-group.md)).
   - [x] `textureFinalPass` through an asynchronous PBO readback, two frames
     late, never a stall (D162, Q14). Checked on llvmpipe, and on the T480
     on native and ANGLE/D3D11 with `strobe-bench --readback` (D245, Task 33).
   - [x] No shader compiles after load: a late `setUniform` is refused
     (D161).
   - [x] Implicit `int` to `float` written out by a typed rewrite on every
     dialect, `#if` on a non-macro read as 0, and initialised uniforms on
     ES (D163, D199). The owner's 90-scene corpus: 87/90 on desktop and
     87/90 on GLES, up from 85 and 17 (D195).
   
   *Accept:* a fixture per behaviour, on both dialects where it applies.
7. **Presets, MIDI, OSC and hotkeys** on the shared `ControlBank`, without
   duplicating its toggle, bang or smoothing semantics. *Built (D170-D179),
   2026-10-11:*
   - [x] `strobe-io`: MIDI (`midir`) and OSC (`rosc`) workers, a bounded queue
     drained once per frame, hot-plug tolerated, a mapping model with range,
     curve, invert, button mode and soft takeover, learn with conflict
     detection, six target states (unavailable is not an error), the built-in
     `/strobe/...` OSC space. OSC is off until asked for and loopback-only
     unless chosen (D172).
   - [x] Presets (`presets/*.json` in the scene folder) and eight fav slots;
     a cue's `preset` now applies on cue start (D176).
   - [x] The MAP pane (devices, OSC port, mappings, learn, activity), the
     curated Performance Macro strip (D175, D177), configurable hotkeys
     (D178), `show-control.json` (D179).
   - Verified: unit tests with no devices, loopback UDP, headless GL in both
     dialects, and the app under Xvfb driven by real datagrams
     ([STATUS_AUDIT.md](STATUS_AUDIT.md)).

   *Left:*
   - **MIDI on real hardware** (a controller on the T480): port names,
     hot-plug timing, a device another program holds open on WinMM, message
     rates. Nothing here has seen a controller (D171, P-04);
   - ~~an OSC **output** for feedback~~ (built, D209); ~~a MIDI output~~
     (built, D257; not yet seen on a device, P-05);
   - ~~Synesthesia's OSC address layout~~ (built: its addresses are
     aliases where they mean the same, D234);
   - ~~macro range and colour editors, pinning from the Controls pane~~
     (built, D210); ~~a shortcut and smoothing per macro~~ (built, D227 and
     D228);
   - ~~an in-app hotkey editor~~ (built, D208);
   - ~~presets for **media**~~ (built, D223: PLAN's third channel, beside
     media chosen in the Inspector and per cue, D217); ~~renaming a
     preset~~ (built, D214);
   - a MIDI-learn flow exercised by a person on the T480 (the Learn click is
     verified under Xvfb with OSC only).

   *Accept (PLAN Phase 6):* every playlist action and control reachable from
   MIDI and OSC. Met for OSC (built-in addresses, tested) and for MIDI by
   mapping (the mapper does not care where a message came from, and is tested
   from recorded bytes); **not met on hardware**.
7b. **LAN remote from a phone or tablet** (v1 built, D250-D254; real
   devices, the firewall prompt and the T480 soak open). The
   proposal and threat model are in
   [REMOTE_CONTROL_PWA_RESEARCH.md](REMOTE_CONTROL_PWA_RESEARCH.md)
   (lnorton89/strobe#7). It is a same-origin web remote, served by Strobe on
   an opt-in LAN listener, with pairing, per-client tokens, Host and Origin
   checks and rate limits. Commands go over a typed WebSocket protocol into
   a bounded channel that the app thread drains, which is the same path
   OSC takes in item 7. So it reuses that remote command bridge and the
   command table, and opens no second route to the show. *v1* is a LAN web
   remote only. *Installable PWA* waits on a tested HTTPS and certificate
   story on Android and iOS, because a LAN IP over plain HTTP is not a
   secure context. *Accept:* Phase 0 to 2 of the research doc, including
   real-device tests and a T480 soak with no frame-time regression.
8. **Media and cubemaps**, then song-change transitions, then NDI out
   (NDI and Spout output and input built since, D570-D575, M-06, M-07).
   *Built (D185, D186), 2026-10-11:* cube maps from six faces or a
   strip/cross picture, with a missing one reading black and reported through
   the failure path; `syn_Media` as a still or an image sequence (a `MEDIA`
   key or `--media`), decoded off the frame thread and uploaded once, with
   `syn_MediaType` 1 while it shows. Verified on llvmpipe in both dialects
   (`crates/strobe-gfx/tests/assets.rs`) and under Xvfb. *Left:*
   - **webcam input** *built on Windows, 2026-11-03 (D528-D530):* a camera
     is the media choice `camera:<name>`, captured by `strobe-capture`
     (nokhwa on Media Foundation, +87 KiB in the spike), one upload a frame
     into one reused texture, `syn_MediaType` 3, black and said once when it
     fails, back by itself. *Left:* the camera checklist in
     [research/m04-webcam.md](research/m04-webcam.md) (no camera has opened
     it yet), the Media Overlay (with C-01), Linux and macOS capture;
   - **video input**, deliberately later: it needs a decoder decision of its
     own (nothing heavy should be added for it);
   - ~~checking the `MEDIA` / `CUBEMAPS` / `syn_MediaType` shapes against
     SSF's docs~~ (done on the GTX 1080 Ti desktop, T21, Q22; chosen media follows the slot's
     settings, D238); ~~a media picker in the UI~~ and ~~media per playlist
     cue~~ (built, D217: the Inspector's Media row and a cue's `media` key);
   - ~~the T480: the cost of uploading a long sequence, and memory with
     192 MiB of frames on shared memory~~ (measured, T480 Task 28, D225:
     about 4 s to load, about 280 MB, flat, 60 fps).

   *Accept:* a cube-map fixture where each direction returns its face, a
   missing one failing visibly while the scene runs, and an image read
   through `syn_Media`. Met on llvmpipe.
9. ~~**A real tagged release.**~~ **Done (v0.1.0, 2026-10-14; v0.2.0, 2026-10-26; v0.3.0, 2026-11-05; through v0.7.1, 2026-12-23).** The zip, the
   ANGLE DLL provenance, the matching PDB archive, the SBOM, the checksums
   and both attestations were inspected on the published release page, after
   the workflow was proven end to end on a throwaway mirror (Q12 resolved,
   D270). The ordered checklist is [RELEASE_PLAN.md](RELEASE_PLAN.md). The
   downloaded v0.2.0 archive ran outside the checkout on the T480 and its
   crash symbolicated with the release's own PDB (Task 50, R-03, R-04); what
   is left is a person's checks at the T480 (R-03). Since D521 the workflow
   also runs all of `ci.yml` on the tagged commit before it publishes, and
   refuses to rebuild a published release. That path ran end to end on the
   mirror (v0.2.1, run 41792295320, 2026-11-04, D544): the tag resolved to
   one commit, `ci.yml` passed on it, and the provenance names the tagged
   commit (a second run against the published release is not recorded). A
   release candidate also passes `cargo xtask rc` on the T480 (2026-11-04).
   v0.3.0 (2026-11-05) was the first release through the approval gate
   (D548): staged as a draft, its own archives passed `cargo xtask rc` on
   the RX 580 desktop, and it was published on the owner's approval. v0.4.0, v0.5.0,
   v0.5.1, v0.6.0 and v0.7.1 went through the same gate; v0.6.0's archives passed
   on the RX 580 desktop before the publish and on the mini PC from the public
   download after it, and v0.7.1's on the RX 580 desktop and the T480 before it.
10. **Modern graphics APIs (Vulkan, wgpu, DX12, Metal): research only.** The
   plan is in [GFX_API_RESEARCH.md](GFX_API_RESEARCH.md)
   (lnorton89/strobe#8). OpenGL 3.3 and ANGLE stay the reference and the
   fallback. The gating risk is shader compatibility, not API coverage: Naga
   rejects real SSF and Shadertoy GLSL (see DECISIONS on why glow and not
   wgpu). So stage 0 comes first, and it is useful on its own: a
   machine-readable compatibility report (compile, image checksum, frame
   time, failure category) over the library, the Shadertoy fixtures and
   owner-supplied local shaders, on llvmpipe, the T480 and the GTX 1080 Ti desktop. Then
   come a narrow renderer seam with GL unchanged (stage 1), and a spike
   comparing wgpu/Naga with GLSL to SPIR-V into Vulkan on that same corpus
   (stage 2). A backend ships only behind a flag, until the research doc's
   acceptance matrix passes on the T480 and the GTX 1080 Ti desktop. *Accept (stage 0):* the
   report runs in CI on llvmpipe and catches a deliberately broken shader.
   *Stage 0 built (D195), 2026-10-13:* `cargo xtask corpus` (the
   `strobe-corpus` binary) loads every scene the way the app does, script
   included, renders it in both dialects in a child process per scene, and
   writes `target/corpus/report.{json,md}` with a cause per failure. Its
   integration test runs synthetic scenes on llvmpipe, and since D534 CI's
   `render` lane runs it on `scenes/` and its fixtures as a gate, against
   expected statuses and baseline frames. Windows has no headless EGL, and the harness falls
   back to a window context there: the T480 ran it on `scenes/` in both
   dialects (Task 30) and the GTX 1080 Ti desktop on the owner's corpus (T18).
   *Stages 1 and 2 done (D255), 2026-10-13:*
   - **The seam** is a contract, [RENDERER_SEAM.md](RENDERER_SEAM.md), with
     no code moved.
   - **The spike** (`docs/research/g03-frontends/`) rules naga out: it has no
     combined samplers in either front end, so 0 of 51 passes go through
     its GLSL input. glslang -> SPIR-V -> SPIRV-Cross is viable as a front
     end: 51 of 51 to SPIR-V, HLSL and MSL for 50.
   - **No backend is started:** that waits for a platform that needs one.

   *Follow-up (D292), 2026-10-15:*
   - **The full corpus agrees with the spike.** The owner's 90 Synesthesia
     scenes plus the library, 120 scenes and 288 passes: naga's GLSL input
     takes 0. glslang takes all 227 corpus passes, and SPIRV-Cross writes
     HLSL and MSL for every one.
   - **naga 30.0.1 is still the newest**, with no combined-sampler work.
     Splitting the samplers in SPIR-V first gets naga 60 of 60 library
     passes but only 56 of 227 corpus passes.
   - **The second backend is ANGLE's.** ANGLE's Vulkan backend, already
     inside the shipped Electron build, rendered the library and the
     corpus with no code change (`ANGLE_DEFAULT_PLATFORM=vulkan`, on
     lavapipe). ANGLE's Metal backend is the macOS answer, and needs an EGL
     provider of our own because glutin has no EGL on Apple.
   - See [research/angle-backends.md](research/angle-backends.md).
   - **Next:** backlog G-07, ANGLE-Metal on a Mac. ANGLE-Vulkan has run on
     the GTX 1080 Ti desktop and the T480 (G-05) and `--gl angle-d3d11|angle-vulkan|angle-gl`
     chooses the backend (G-06), both D485. A new renderer (G-04) stays
     deferred.

### Auto-generated controls (stage 1 built)

Most Shadertoy shaders, and many community SSF scenes, have no controls:
their character is baked into literal numbers. Strobe should find those
numbers and generate a control set automatically, so an import is
performable the moment it lands. This generalises PLAN.md §6.3's manual
"promote-to-control" into an engine that also runs on SSF scenes whose
`scene.json` has no `CONTROLS`.

- **Find candidates by static analysis** of the GLSL. The token stream
  from `strobe-shadertoy`'s dialect stage already exists. Candidates
  include:
  - top-level `#define NAME <number>` and `const float NAME = <literal>;`;
  - literals that scale time (`iTime * 0.3`, `TIME * k`), which become
    speed;
  - loop bounds and step counts, which become quality, with a cap so a
    slider cannot hang the GPU;
  - colour literals (`vec3(0.9, 0.4, 0.1)`), which become colour
    controls;
  - zoom, scale and frequency factors applied to the coordinates.
- **Rank candidates by measured effect.**
  - Render a few frames headless at low resolution with each candidate
    nudged up and down, and score the image difference. The bench's
    headless renderer is already the tool.
  - Keep the ones that visibly matter, drop the dead ones, and order the
    rest by effect.
  - Reject any candidate whose nudge produces NaN or black.
- **Generate the controls.**
  - Rewrite each kept candidate into a uniform, in the local copy only,
    keeping line numbers.
  - Derive a range from the default: `[0, 2x]`, symmetric for negatives,
    integer for loop counts.
  - Name it readably from its identifier or context, and put it in a
    group (Motion, Colour, Shape, Quality).
  - Write the result as ordinary SSF `CONTROLS`, so it survives export
    and runs anywhere.
- **Suggest audio bindings.** Propose a default reactive mapping for the
  strongest few controls, for example bass to scale or zoom and highs to
  brightness or colour. Use the same `syn_*` values as the "Strobe"
  control group (D92). Bindings stay off until the operator accepts them.
- **Review before keeping.** An Import or Inspector panel lists the
  generated controls with live previews, and the operator can rename,
  re-range, drop or keep each one. Nothing is applied to a scene that
  already has authored controls unless the operator asks.
- **Deterministic.** The same shader gives the same controls. Analysis and
  scoring use fixed frames and seeded audio, so golden tests can pin the
  output.

It lives in the `strobe-autocontrol` crate (D123), so SSF scenes need not
pull in the importer. Scoring needs a GL context, so it runs at import time,
never per frame.

**Built (stage 1):**
- analysis, the line-preserving rewrite, scoring by measured effect, naming,
  audio suggestions (opt-in bindings that default to off), the report and a
  scene writer that never edits in place (D124-D126);
- the `strobe-autocontrol <scene-dir> [--out DIR] [--keep N] [--report]`
  binary, with `--force-merge`, `--analyze-only`, `--audio-bindings`,
  `--api gles` and `--context auto|headless|window` / `--gl` (a hidden-window
  context where there is no EGL device, shared with the bench, D140);
- headless tests in both dialects over every library scene (controls
  stripped) and 14 Shadertoy fixtures.

**Left:**
- ~~the Inspector review panel and the app calling `generate` with its own
  context~~ (built: D202, D219); ~~the same review from the Import pane
  and renaming a control~~ (D246), and live previews;
- accepting a suggested audio binding in the app, now as a reaction, which a
  speed control can have too (D1221, U-35);
- ~~verifying on a real GPU and the T480~~ (Tasks 13 and 23); ~~trying
  community scenes~~ (GTX 1080 Ti desktop, T26 ran the owner's 65; its six findings are
  fixed in D259); ~~a re-run of T26 to confirm~~ (RX 580 desktop, 2026-12-19);
- ~~speed controls that also follow `st_speed` and `st_audio_time`
  (D125)~~ (D246: they tick at the import clock's rate);
- vector and `xy` candidates (an offset, a centre) and dropdown candidates
  (a mode switch) are not generated.

## Phases

| Phase | Scope | State |
|---|---|---|
| 0 | Workspace, conventions, CI, GL contexts | Done. Tagged and published as v0.1.0 on 2026-10-14 (D270). |
| 1 | Renderer, SSF, controls, output window | Done, with the Perform-first UI at stage 1 (D130-D138). Images, cube maps and `syn_Media` stills and sequences work (D185, D186); a webcam is built on Windows and waits on a camera (D528); video does not. |
| 2 | JavaScript API | Integrated (D62). `meta/` writes land in a meta bank (D160) that the output post stage and audio gains read (D180, D184); `textureFinalPass` is an asynchronous readback (D162); late uniforms are refused (D161). |
| 3 | Audio | Integrated (D61). The bench still uses the synthetic stand-in. |
| 4 | Shadertoy import | The converter (D90-D95), acquisition (REST client, texture downloader, localhost listener), the Import panel, file drop and the userscript (D110-D117) are built, auto-generated controls with their review in the app (D123-D126, D202, D219), drops routed by kind (D218) and a URL on a playlist cue (D229). batch import (D235); other scene folders listed in place (D538), replacing the watched folder (D240); batch import of exports, a watched drop folder and per-shader results with thumbnails and diagnostics (D712). Open: live-site verification (Q19), a real OS drop by a person. |
| 5 | Playlists | The pure core (D73-D77), the app integration (D150-D158), cue editing with inheritance shown (D213), media per cue (D217), drag, disable, multi-select, URL import and comment-keeping save (D224, D229-D231), the inheritance inspector over a selection (D714), and audio-event advance (D226, D237) are built. Verified on the T480 (Tasks 14, 26). Open: hearing the downbeat estimate (D233) and the audio events on real music. |
| 6 | Presets, MIDI, OSC, hotkeys | Built (D170-D179): `strobe-io`, presets and fav slots, the MAP pane, macros stage 2, hotkeys, a hotkey editor (D208), OSC feedback (D209), macro reach and colour (D210), the preset media channel (D223), a glide and a key per macro (D227, D228), MIDI feedback output (D257) and the macro editor's reorder and target states (D713). Open: a controller on the T480. |
| 7b | LAN remote / PWA | LAN web remote v1 built (D232, D236, D250-D254): listener, pairing, tokens, revocation, abuse limits, the controller page, the app integration with a kill switch, and the user guide's section. Tested over loopback sockets only. Next: real phones over Wi-Fi, the Windows firewall prompt, the T480 soak; the installed web app (D517) on real phones through the HTTPS proxy. See [REMOTE_CONTROL_PWA_RESEARCH.md](REMOTE_CONTROL_PWA_RESEARCH.md). |
| 7 | NDI, media input, song-change transitions | Media stills and image sequences (D186), chosen in the Inspector, per cue and per preset (D217, D223), bounded by shrinking (D225); breakdown and drop detection (D226) and song changes (D237) feed playlists. A webcam behind `syn_Media` is built on Windows (D528), not yet seen with a camera; NDI and Spout output and input are built (D570-D575); video is open. `HARD`/`SMOOTH_TRANSITIONS` change on a song change or the `new_song` command (D489); measured against Synesthesia 1.25.4 on 2026-12-02, hard ones now repeat and families fade exponentially (D703). The first probe run (`tools/syn-probes`) also fixed `bang smooth` (D702), dropdown and untyped-control shapes (D704) and two script globals (D705). |

## Known gaps in what exists

- The performer-facing UI is at stage 1 plus the Playlist pane (D157), the MAP pane (D177) and the Editor (D204), with named layouts (D215) and density (D220); little of it has been used on the T480 by a person with real input.
- Context-loss recovery is verified under Xvfb and on real WGL on the T480
  with injected losses: native rebuild, ANGLE fail-over and give-up (Task 8,
  D66). Real driver resets have been seen there since and recover, with the
  output shown or hidden (backlog R-07, D1170).
- The bench feeds `syn_Spectrum` and `syn_LevelTrail` from the synthetic
  track (D496), and does not run scripts. `11-script-orbits` drives controls
  instead (D62).
- `syn_Media` shows a still, an image sequence (D186) or, on Windows, a
  webcam (D528), which **no camera has opened yet** (the M-04 checklist);
  **video is later** and reads as no media. A camera shows only in scenes
  that read `syn_Media` until the Media Overlay (C-01). Cube maps load (D185). The
  `MEDIA` and `CUBEMAPS` shapes and `syn_MediaType`'s values are checked
  against SSF's documentation (GTX 1080 Ti desktop, T21, Q22, D238); cube orientation is
  not documented there. The bench has no media or cube-map scene.
- The meta controls follow Synesthesia's stage (D578, C-01): its stored
  values (`0..1`, 0.5 neutral) through its measured ranges (R20), its
  order and methods (R16), its names with Strobe's old ones as aliases, old
  presets converted on load, and Transition and Fit or Fill. About 0.1 ms at
  1080p on the RX 580 with every control on; the cost on an old Intel GPU is
  unmeasured, and `Alpha Channel` and the media group wait (D207).
  `textureFinalPass` is two frames late, on llvmpipe and on the T480's
  native and ANGLE contexts (D162, D245); what a real script expects of it
  is Q14.
- Implicit int-to-float is written out by a typed, parser-backed rewrite on
  every dialect (D199, R8), not only `PASSINDEX == 0.0` (D163). On ES it
  also types function-like macro calls through their expansions, and on
  every dialect a sampler chosen with `?:` inside a call is moved outside
  it (D261); both are checked on llvmpipe only, not yet on ANGLE hardware
  or the owner's corpus. The base library is written ES-clean.
- Adaptive-resolution thresholds are validated on one machine, the T480.
  The missed-refresh rule, its verdict and the fast third step (D314-D317)
  are verified on the mini PC (M20-M24), as are D318's put-off verdicts
  and D319's settled line. D318's lock expiry happened there in the M26
  soak with D320's line for it, and D320's put-off line in M25 (2026-10-17). D320's stall exclusion is
  checked on synthetic sequences only: no system stall landed in M25's
  settled hold.
- Native crash capture cannot see a bare `abort()` on Windows, which is a
  fast-fail ([DEBUGGING.md](DEBUGGING.md)).

### Shadertoy import (stages 1 and 2)

- Stage 2 is built but has never touched shadertoy.com (Cloudflare blocks
  the cloud containers). Path B needs an API key (`STROBE_SHADERTOY_KEY`
  or `shadertoy.key` in the data directory, D117). The userscript's route
  to the page's JSON is a best guess and says what it tried when it fails
  (D115, Q19).
- The listener is off by default (`--listen`, or the Import panel's
  switch) and its token is shown in the panel (D114).
- A real file drop was not exercised under Xvfb; the typed-path route runs
  the same job and was (D116).
- Built since: thumbnails (D212, D222), the "Needs work" filter and list,
  batch import of a dropped folder of scenes (D235) and a watched folder
  (D240), set in Settings and saved (D265), since replaced by other scene
  folders listed in place, `user-scenes` by default (D538); then batch
  import of exports, a watched drop folder for exports and scenes, and
  per-shader results with thumbnails and diagnostics (D712). Still open: a
  real OS drop by a person.
- Built since: where Synesthesia is installed, its scenes are in the
  library by default (D271, backlog I-05): the ones it ships read-only
  after the library folder's, then the scene folders in its own settings.
  A write into the install is refused with "Copy to my library". Settings
  and `--no-synesthesia` turn it off. Checked with fake installs and a
  fake install over the private corpus on Xvfb; open: a real Windows
  install by a person.
- Built since: `cubemap` inputs are scene cube maps with Shadertoy's face
  names, order and `vflip`, and a `keyboard` input is its 256x3 texture
  with every key up (D553, backlog I-06); the Needs-work bin is closed,
  since the library's Needs work filter and the Diagnostics card hold the
  same failures (D553).
- Not supported:
  - `volume` inputs, and `sound` and `cubemap` passes: these are errors
    (D553);
  - `video` and `webcam` inputs: they read black, with a warning; the
    keyboard has no key feed, by decision (D553);
  - `srgb` textures: not decoded (Q16);
  - packing built-ins on a 3.30 context: not rewritten. Implicit
    int-to-float is written out by D199's typed rewrite (R8).
- A resize restarts `iFrame` at 0 only when it wipes a buffer that reads
  it (`resize` on an import with buffers, D91), which a buffer initialising
  on `iFrame == 0` needs; `iTime` runs on through every resize (D495).
- Every buffer is double-buffered, even one that never reads itself (D95).

### Playlists (stages 1 and 2)

The app plays playlists (D150-D158). Known gaps:

- **Audio-event advance** (`drop`, `breakdown`, `song`) fires from
  `strobe_audio::events` (D226) and `strobe_audio::song` (D237), tested on
  synthetic structure, not yet on real music. A tempo-matched DJ mix with
  no gap gives no song change.
- **The downbeat estimate** (D233) moves the bar lines a beat-locked cue
  ends on to the beat it hears as "one", once it is sure; while unsure
  (even kicks, the first eight bars) bars count from the grid's origin
  (D75). Tested on synthetic kicks and on 24 generated tracks with known bars (D1124), not yet on real music.
- **The Playlist pane** edits one cue or several (D213, D230), takes scenes
  dragged from the library and Shadertoy URLs (D224, D229), and its save
  keeps a hand-written file's comments (D231). Not yet timed against the
  80-cue, two-minute acceptance by a person.
- **Tags are edited for the playing scene only** (the Inspector), and the
  Generate form has no exclude field yet (D205).
- **A cue's `preset` applies** (D176); `meta` overrides and presets reach
  the session's meta bank, which the output post stage reads (D180).
- **Two scenes render during a transition**, doubling the cost for its
  length. Unmeasured on the T480.
- **Loading a scene by hand unloads the playlist** (D150).
- **Context loss** reloads the playlist and compiles every scene again
  before it resumes; on a big show that is a pause the length of the load.
- Everything here was verified on llvmpipe under Xvfb. On the T480: the
  transition demo (Task 14), a 30-minute show (Task 17) and media per cue
  (Task 26).

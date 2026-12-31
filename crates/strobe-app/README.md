# strobe-app

The desktop app, built as the `strobe` binary (plus a library so its logic is
testable). It opens two windows that share one GL context: a control window
(egui, laid out as Synesthesia's: a rail of views, Library, Controls, Import,
Playlist, Editor, Mappings, Diagnostics and Settings, beside a persistent
side panel with the live preview, and the transport, BLACKOUT and macros
along the bottom; docs/UI_REVIEW.md) and a
fullscreen-capable output window that shows the scene letterboxed and waits
for vertical blank. It wires the other crates together: it loads scenes,
drives the frame loop, runs each scene's `script.js`, feeds live or synthetic
audio to the shaders, measures GPU time for adaptive resolution, and recovers
from a lost GL context.

## Role in the workspace

- **Depends on:** `strobe-scene`, `strobe-gfx`, `strobe-diag`, `strobe-audio`,
  `strobe-script`, `strobe-autocontrol`, `strobe-remote`, `strobe-projector`,
  `strobe-capture` and `strobe-output` (Spout and NDI sharing, with its `ndi`
  feature on, D570), plus `winit`, `egui`, `egui_glow`, `egui-winit` (0.38),
  `egui-material3` (the chips, sliders and focus rings), `rfd` (native file
  dialogs, D470), `clap`, `image`, `jiff` (local time), `toml`, `serde`,
  `serde_json`, `sha2`, `base64`, `log`, `thiserror` and `anyhow`. The `vr`
  feature (off; a release never turns it on) adds experimental OpenXR output
  through `strobe-gfx/xr` (D760).
- **Depended on by:** nothing. It is the top of the graph.
- Also depends on `strobe-io` (show control, `remote.rs`: MIDI, OSC, mappings,
  macros, fav slots; D170-D179), `strobe-playlist` and `strobe-shadertoy`: the playlist tick,
  transitions between two scenes and the Playlist pane are in the frame loop
  ([`ARCHITECTURE.md`](../../docs/ARCHITECTURE.md), "A frame" and
  "Playlists").
- **The meta controls work (D180-D184).** The live session's meta bank drives
  the output post stage (master, invert, brightness, gamma, contrast, hue,
  saturation, mirrors, Limit Colors) through `strobe_gfx::Post`, run in `App::apply_post`
  after the compositor and **skipped entirely at neutral**; its reactivity and
  audio speed multiply the Audio panel's gains (`AudioInput::set_meta_gains`);
  and the "Output controls" cards under the scene's controls edit them (D477). They carry across
  scene changes and cues, under whatever the new scene's preset, cue or
  script sets (D207). A **palette** puts the output into up to five colours in
  the same stage (D1270); each session asks for one by name, and a preset or a
  cue can name it (D1272). Blackout is separate and applied after the post stage
  (D181).
- **Show control (D170-D179).** `Remote` owns the MIDI and OSC workers and
  the mapper; `Running::drain_remote` runs once per scene frame before the
  scene advances and writes the live session's banks through `ControlBank`;
  commands, cue jumps, fav slots and presets come back as `Action`s. The
  Mappings view (`ui::map`), the macro strip (`ui::macros`), the Presets tab
  and fav slots (`ui::presets`) and `commands::Bindings` (hotkeys) are the UI
  side.
  `show-control.json` is written by the debounced saver, never in screenshot
  mode.
- **LAN remote (D250-D254, D468, D469).** `lan::Lan` owns the `strobe-remote`
  listener and its discovery responder while it runs; `Running::drain_lan`
  takes its commands once per scene frame (never waiting) and publishes the
  state at 10 Hz. Phones and other Strobes ask, and the host approves or
  denies them; there is no code. Settings' Remote page (`ui::lan`), its
  request banners and the title bar's "Remote on" with its Stop button are
  the UI. Controlling another Strobe is `desktop` (the viewer and its
  worker), `trusted` (venue mode's trust file, D294) and `venue` (D288).
- **Does not:** play video files (backlog M-04).
- The Windows cross-check from Linux excludes the app, because it depends on
  `strobe-script`, whose C needs MSVC (D63). Little is lost: apart from
  `dialog` and `link_helper` its Windows branches are `cfg!` values, which every
  host type-checks. Keep it that way.

## Main types / entry points

The binary entry is `src/main.rs`; everything else is in the library. A
second binary, `strobe-corpus` (`src/corpus_main.rs`, run with `cargo xtask
corpus -- --library <dir>`), is the compatibility harness (D195): it loads
every scene in a folder through `Session::load`, script included, renders it
in both GLSL dialects in a child process per scene, and writes
`target/corpus/report.{json,md}` (module `corpus`). With `--expect
<file.json>` it is a regression gate (D534, module `corpus::gate`): the
run must match the file's statuses scene by scene, with nothing missing
and nothing new, and the listed scenes' final frames must match their
baselines within tolerance. CI's Linux `render` lane gates
`tests/corpus-gate/fixtures/` (scripts that create uniforms, feedback, a
buffer pass, transitions, smoothing, and two scenes that are meant to fail)
and `scenes/` this way.

| Module | What |
|---|---|
| `main.rs` | Start-up order: register the crash notifier, run as the crash monitor if asked, `strobe_diag::init()`, `--diagnose`, arm crash capture, open windows, run the event loop. |
| `cli` | The clap `Cli` (flags below). |
| `app` | The winit application and the frame loop (`redraw_output` is the frame). |
| `session` | One scene: load, advance (clock, audio, script, controls), render, prime, restart its clock. |
| `show` | A playlist being played (D150-D158): `run::Show` (precompile, now in the background where the driver compiles in parallel, D859; clock events, warm-up, transitions), `cache`, `resolve`, `start`, `resume`, `watch`, `view`, `generate`, `beat`, `moves` (control moves recorded into a cue and replayed, D1300), and the authoring side, `edit` (one pure function per change to a cue) and `paste` (a Shadertoy URL or id pasted onto the cue list). |
| `audio` | `AudioInput`: live capture started on a thread, silence when no input is open, and settings (device, levels and hits, moments, speed) and where the tempo comes from: Auto (the default), Tap, Manual or MIDI clock (D1364). |
| `prerender` | The library's scenes loaded and drawn once at launch and after a rescan, parked lean, compiled in the background (D859), and handed out only while their folder is unchanged (D542). |
| `projectors` | Projector power (D502): `projectors.json`, power and status on worker threads, and the web page's service. |
| `script`, `mouse` | A scene's `script.js` at run time, and the pointer uniforms. |
| `perf` | GPU timer ring and adaptive resolution. |
| `recovery`, `fault` | The context-loss policy (a pure state machine) and `STROBE_FAULT` injection. |
| `ui` | The control window: a shell, panes and widgets as a function of a `Model` that returns `Action`s (D120, D130-D138). |
| `react` | Hands each scene's reacting controls the bands, the beat grid and the counts of drops, breakdowns and songs, as `strobe-scene`'s `Signals` (D1220). `ui::reactions` is the editor under a control's row (D1224), and `ui::band_window` sets the frequency window a reaction can follow (D1330, D1332). |
| `workspace`, `prefs`, `commands` | The pane model and how it fits a window, the saved UI preferences (`ui.toml`), and the keyboard command table with its focus rule. Pure. |
| `assistant`, `llm_settings` | The Editor's AI assistant (D1355): its conversation, the requests on a thread of their own, and edits taken only when accepted; and the provider's settings, with the key in the system's credential store (D1354). `ui::assistant` is the chat panel (D1360) and `ui::ai` the settings page. |
| `deck`, `fade` | The staged deck's mix and blend modes (D974, D1325), and the fades for a hand load and for blackout. |
| `editor` | The Editor's documents: a scene's source files as tabs, unsaved state, atomic saves, backups in the data directory, error locations and the GLSL highlighter (D204). No egui. |
| `commands`, `command_palette` | The command table and focus rule, and what the Ctrl+K palette lists, how it ranks a query, and why an entry is unavailable. No egui. |
| `colour_palettes` | The palettes the output can be put into (D1270): the operator's own in `palettes.toml`, and taking one out of a picture on a worker thread (D1273). `ui::palettes` is the picker. Not `palette`, which is the interface's theme. |
| `color`, `palette`, `motion`, `icon` | The UI system ported from rustaman (D5): colour maths, themes with WCAG tests, durations and reduced motion, geometry icons. No egui. |
| `library`, `console`, `stats` | The data the UI shows: scenes with their tags (D205), health and search over names and tags, the console, frame timings. |
| `lan` | The LAN remote as the app holds it: the `strobe_remote::server` listener and the discovery responder and scanner, the app end of its bridge, which commands may run now (`refusal`), the 10 Hz state publish, and what Settings and the title bar show (D254, D468). |
| `desktop`, `trusted`, `venue` | Controlling another Strobe: the viewer, input translation and the bounded JPEG capture and decode workers (D275); the controller's proof of a venue trust file, its retry schedule and what a refusal says (D294); venue mode's launch-time pieces, `--make-remote-trust` and loading `--remote-trust` so a failure is reported without stopping the show (D288). |
| `placement` | Where each window was when last up, so that the pair rebuilt after a lost context goes back there, across monitors and scales (D1295); and where the two go when they share one screen (D1368). Pure. |
| `theme_tweak` | What the operator changed about a theme, laid over it so that it can still be read (D1366). Pure. |
| `picker` | Native file and folder dialogs (`rfd`, the Browse buttons) on a thread of their own, polled for their answer, so the frame loop never waits on one (D470). |
| `output_monitor` | Which monitor the output goes to, followed by name, position and size across display changes (D400, D451). |
| `import` | Shadertoy import: the worker thread that runs the converter, the panel's state, and the listener's handler (D113, D114, D116). |
| `intake`, `watch` | What a dropped file or folder is for (a Shadertoy export, a playlist, media, a scene folder) and the copy into the library; and the watched drop folder, read on a thread of its own, reporting each new export once it has stopped changing (D712). |
| `live`, `share_input`, `output` | Live sources behind `syn_Media` (webcams, Spout senders, NDI sources): the registry, the capture sink and listing off the frame thread; Spout and NDI input as capture backends; and the Spout and NDI senders the operator turned on, with the GPU stage that sizes, blacks out and packs the picture (D570-D575). `senders` is the saved list of senders (protocol, name, source, NDI options; at most eight, names unique per protocol, old settings migrated, D1075) and `output` runs it: one stage per source, so senders of one picture share a readback (D1076), each failing alone (D1078). |
| `lan_show`, `lan_preview`, `lan_thumbs` | The phone remote's show surface (the cue, library, preset, favourite and macro lists, and the checks an argument-taking action passes), its downsampled output preview read back without a stall and JPEG-encoded on a worker, and scene pictures for it (D763-D767). The same preview feed serves a desktop controller (D878): 384 px, ten a second, changed pictures only. |
| `remote_controls`, `perf_feed`, `perf_watch` | The controls as data over the desktop remote, the controller's side of the host's live performance feed, and `--watch-perf` (a windowless performance watcher that prints a line a second and appends CSV rows). |
| `behind` | When work for something not on the output (a thumbnail, the browser's preview) may be queued behind a playing scene, and how much GPU time the show leaves it (D1177). No GL of its own. |
| `song`, `snapshot`, `thumbnails` | Hearing a new song start (or taking the operator's word, `new_song`), a scene's thumbnail taken from its live frame, and thumbnails made by rendering scenes offscreen. |
| `awake`, `display_wake`, `foreground`, `localtime`, `brand` | Keeping the computer awake while a show is up (D556, D1167), waking a display that is off for it and saying when slow frames are its doing (D1167), noticing when the fullscreen output is not the foreground window, local time for `strobe_Date` (cached offset, no allocation), and the window icons. |
| `vr`, `vr_remote` | Experimental OpenXR output and steering a show from the controllers (the `vr` feature; D760-D762). Eye players compile beside the scene's load and follow `syn_Media` (D860). |
| `vr_settings` | The VR page's model, in every build: the saved choice and the run's with `--vr` laid over it, one edit at a time, the headset's state, what is sent, and the words for both (D1070-D1074). |
| `failures`, `dialog`, `gldebug`, `diagnose`, `screenshot` | Errors, crash dialogs, driver messages, `--diagnose` and `--screenshot`. |

## Usage

```bash
cargo run --release -p strobe-app -- --scene 05-domain-warp
cargo run --release -p strobe-app -- --gl angle --render-scale 0.5
cargo run --release -p strobe-app -- --scene 05 --screenshot target/shot --frames 60
cargo run --release -p strobe-app -- --diagnose
```

Flags (from the clap `Cli`):

| Flag | Default | Meaning |
|---|---|---|
| `--library <dir>` | `scenes` | Folder of scene folders. |
| `--scene <name>` | none | Scene to load at start: a folder name or a unique prefix. |
| `--gl auto\|native\|angle\|angle-d3d11\|angle-vulkan\|angle-gl\|angle-metal` | `auto` | Native GL 3.3 first, then ANGLE; or force one. `angle-*` also names ANGLE's backend, and fails with a message if ANGLE cannot start on it (D485). |
| `--no-synesthesia` | off | Leave Synesthesia's installed scenes out of the library for this run (D271). |
| `--no-prerender` | off | Do not prerender the library's scenes this run, whatever Settings says (D542). |
| `--render-scale <f>` | `1.0` | Render resolution as a fraction of the output window, 0.25 to 1.0. |
| `--no-adaptive` | off | Turn adaptive resolution off; the scale stays where you put it. |
| `--audio auto\|synthetic\|ambient` | `auto` | Capture an input device (silence with none open), always the fixed 120 BPM pattern, or that pattern without its hits and beats. |
| `--spout <name>`, `--spout-clean <name>`, `--ndi <name>`, `--ndi-groups <list>`, `--ndi-fps <n>`, `--share-size <WxH\|picture>` | off | Turn on and name the list's first Spout sender of the full output, the clean Spout sender (the picture before the output's look, never blacked out) and the first NDI sender, adding one if the list has none; set the NDI groups and frame-rate cap on every NDI sender; and the shared size. For this run; Settings > Output > Sharing is the list of senders that is saved (D570-D574, D1075, D1077). |
| `--show-output`, `--fullscreen`, `--output-monitor <n>` | off | Show the output window at launch, fullscreen, on monitor N as Settings numbers them (D451 waits for one not connected yet). |
| `--playlist <file>`, `--no-resume` | none | Load a playlist at launch (everything compiles before the first cue); start it from the top rather than where it was. |
| `--osc` | off | Listen for OSC on `127.0.0.1` for this run (the Mappings view's switch saves it). |
| `--osc-port <n>` | `9000` | The UDP port, for this run. |
| `--osc-all-interfaces` | off | Listen on every network interface, for this run only. OSC has no password (D172); never saved. |
| `--no-midi` | off | Do not open MIDI input devices, for this run. |
| `--no-gamepad` | off | Do not read game controllers, for this run (D1320). |
| `--show-control <file>` | data dir's `show-control.json` | Read mappings, macros, fav slots and hotkeys from this file. |
| `--screenshot <path>` | none | Render `--frames` frames, write `<path>-control.png` and `<path>-output.png`, exit. |
| `--frames <n>` | `60` | Frames before the screenshot; requires `--screenshot`. |
| `--remote`, `--remote-bind <ip>`, `--remote-port <n>` | off, LAN address, `47812` | Start the LAN remote for this run (Settings' Remote page does the same; never saved). A public address is refused (D250-D254). |
| `--remote-proxy <name[:port]>` | none | The name of your own HTTPS reverse proxy on this computer, let in as the page's origin (D258). |
| `--allow-desktop-control`, `--remote-trust <file>` | off | Allow full desktop control for this run; venue mode, where a controller that proves this trust file is paired with no click (D288). |
| `--control <host:port>` | none | Open straight into the viewer of another Strobe (D275, D294). |
| `--make-remote-trust <file>` | | Write a new trust file, print how to use it, and exit. |
| `--watch-perf <host:port>`, `--perf-csv <file>`, `--perf-seconds <n>` | none | With `--remote-trust`: watch another Strobe's live performance feed with no window, one line a second, optionally appending CSV rows and stopping after N seconds. |
| `--vr screen\|dome\|sphere\|immersive`, `--vr-scale`, `--vr-distance`, `--vr-arc`, `--vr-tilt`, `--vr-lift` | off | Experimental VR output; only in a build made with `--features vr` (D760, D761). Settings > VR keeps the same choices, saved under `[vr]` in `ui.toml`; a flag wins for one run and is never saved (D1070). |
| `--listen`, `--listen-port <n>` | off, `47811` | Accept shaders from the "Send to Strobe" userscript on 127.0.0.1 (the Import panel's switch does the same; the panel shows the token). |
| `--no-texture-download` | off | Do not download textures on import; they read black and are listed in `images/pending-assets.json`. |
| `--diagnose` | off | Print a machine/build/GL/audio report, save it beside the logs, exit. On Windows it also checks the ANGLE DLLs against the pin and names the ANGLE that loads (D544). |
| `--check-for-updates` | off | Ask GitHub once whether a newer release exists, print one line, exit. Strobe never checks by itself, at launch or in the background (D934, D1001).
| `--list-cameras`, `--list-spout`, `--list-ndi` | off | Print the cameras, Spout senders or NDI sources this machine finds, by the names `--media "camera:<name>"`, `"spout:<name>"` or `"ndi:<name>"` takes; then exit (D528, D575). |
| `--reveal-setting <title>` | none | Scroll Settings to the row or group with this title and light it, as a search result does (`--reveal-setting Sharing`): for screenshots of a page's lower groups. |
| `--open-pane <list>` | saved layout | Open panes at launch, comma separated: `browser`, `controls`, `import`, `playlist`, `editor`, `map`, `inspector` (the side panel), `diagnostics`, `settings`, or `settings:<page>`. |
| `--no-panes` | off | Close every pane first: the main view is then the large preview. |
| `--window-size WxH` | maximized | Open the control window at exactly this size, not maximized (reproducible screenshots; bare Xvfb has no window manager). |
| `--browser-query <text>` | saved | Put this in the scene browser's search field. |
| `--preview <scene>` | none | Prepare this scene in the browser's Preview at launch, without making it live. |
| `--blackout` | off | Start with the output blacked out. |
| `--media <path>` | none | Show this `.png`/`.jpg` file, or a folder of them played as a sequence in name order, behind `syn_Media` in every scene loaded by hand (instead of the scene's `MEDIA`). Decoded off the frame thread (D186). A missing path is reported and the scene runs with black media. `camera:<name>` shows that webcam instead (D528). |
| `--request-load <scene>` | none | With `--screenshot`: ask for this load through the UI path on the frame before the control capture, so the capture shows "Preparing". |
| `--theme <id>` | saved | Use a theme for this run: `strobe`, `amber`, `graphite`, `midnight`, `void`, `high-contrast`, `daylight`, `studio`, `terminal`, `blueprint`, `synthwave`, `darkroom`, `fjord`, `forest`, `paper`, `blossom`, `concrete`, or a file in `<data dir>/themes/`. |
| `--density comfortable\|compact` | saved | Use this density for this run (D220). |
| `--system-title-bar` | off | Use the system's title bar for this run (D132); Settings has the saved choice. |
| `--generate-controls <scene>` | | Hidden: the app starts itself this way to generate controls in a worker (D202). Not for people. |
| `--palette <text>` | closed | Open the command palette at launch with this text typed (screenshots). |
| `--help`, `--version` | | Standard clap flags. |

Keys (D134; the table is `commands.rs`, rebound in Settings > Shortcuts):
Left and Right step the scene, `Space` holds the cue (with a playlist), `B`
blacks the output out, `F11` toggles fullscreen on the output window,
`Ctrl+F` opens the library's search, `Ctrl+L` flips between the library and
the Controls view (D479), `Esc` does the innermost thing: it leaves a field or control that has the
keyboard or closes an open list, and only with none of those closes the
topmost pane, never the last main view (and leaves output fullscreen), `T` taps tempo, and `Ctrl+K` opens
the command palette (D200): every command, view, scene and preset by name,
with its shortcut, or why it cannot run now. The side panel's Scene tab
shows the playing scene's tags and writes them into its `scene.json` (D205).
In the Editor, `Ctrl+S` saves and `Ctrl+Enter` saves and reloads the scene
(D204); typing alone never changes the output.
None fires while a text field has focus or the palette is open, and the
arrows and Space stay with a focused slider. The control window always opens
maximized (D65) unless `--window-size` is given.

UI preferences (open panes and their widths, the browser's query and filter,
the theme, reduced motion, the title-bar choice, and the last scene loaded,
which the next launch reopens unless `--scene` or `--playlist` says
otherwise) are saved to `ui.toml` in the
data directory (D133), debounced and off the UI thread. Screenshot mode never
reads or writes it.

The app also reads these environment variables (details in
[`DEBUGGING.md`](../../docs/DEBUGGING.md)): `STROBE_LOG`, `STROBE_LOG_STDERR=1`,
`STROBE_GL_DEBUG`, `STROBE_FAULT` (e.g. `lose-context@60`),
`STROBE_NO_CRASH_MONITOR=1`, `STROBE_DIAG_DIR`, `STROBE_REDUCED_MOTION` and `STROBE_SHADERTOY_KEY`. Logs and crash reports go
under `%LOCALAPPDATA%\strobe` (Windows) or `~/.local/share/strobe` (Linux).
The Windows release build has no console of its own (`windows_subsystem =
"windows"`), so startup failures appear in a dialog and in the session log. The
modes that print and exit (`--help`, `--version`, `--diagnose`, the list flags,
`--make-remote-trust`, an argument error) print on the console of the shell that
started it, or to its redirect, with no dialog; double-clicked, the dialog stays
(D1055). ANGLE needs
`libEGL.dll` and `libGLESv2.dll` beside the executable, and
`--gl angle-vulkan` also `vulkan-1.dll` (all fetched by
`scripts/fetch-angle.ps1`, D12, D485).

## Testing

```bash
cargo test -p strobe-app
```

The unit tests cover the CLI, the recovery policy, fault parsing and parts of
the UI (layout and widgets) as pure logic. `tests/script_uniforms.rs` runs script-created
uniforms end to end on a headless context in both GL dialects; it needs
headless EGL (`libegl1 libegl-mesa0`) and skips without it unless
`STROBE_REQUIRE_HEADLESS_GL=1`, which CI's Linux job sets.
`tests/script_meta.rs` checks that a script's `meta/` writes reach the session's meta bank,
and `tests/transitions.rs` that a new song changes a scene's hard and smooth
transitions, in both dialects. `tests/generate.rs` runs the real `strobe`
executable as a generate-controls worker and `tests/exit_codes.rs` checks its
exit status for a command line it refuses; `tests/corpus.rs` runs the corpus
harness over synthetic scenes. The steady-frame allocation test runs in a
process of its own (D865).
`tests/show.rs` plays a whole playlist on a headless context in both
dialects: a failed scene skipped, warm-up, a crossfade seen in the mixed
frame, hold, next, a reload, and zero shader compiles after the load. The
pure parts of the show (beat mapping, cache, overrides, start order, resume
writer, watcher, Generate form) are unit tests in `src/show/`.

To check what the windows actually draw with no display or person present,
use screenshot mode under Xvfb (what CI does). A playlist is a flag away, and
`--frames` then counts frames of *playback* (after the load), so a capture
lands mid-transition on purpose:

```bash
strobe --playlist playlists/transition-demo.toml --screenshot target/demo --frames 660 \
  --window-size 1280x720 --audio synthetic --no-adaptive --open-pane playlist
```

The log says `transition 1 started`, `warming up cue 4` and, at close,
`closed with 0 runtime shader compile(s)`. Resume is never read or written in
screenshot mode; for a real run use `STROBE_DIAG_DIR` to keep it out of your
profile. The general form:

```bash
apt-get install -y xvfb libegl1 libegl-mesa0 mesa-utils libgl1-mesa-dri
xvfb-run -a -s "-screen 0 1920x1080x24" cargo run -p strobe-app -- --scene 01 --screenshot target/ci-shot --frames 10
```

Context-loss recovery can be exercised the same way with `STROBE_FAULT`; the
runs are listed in [`DEBUGGING.md`](../../docs/DEBUGGING.md).

## Design notes

- **Native GL, ANGLE as the fallback** (D1, D2): `--gl auto` tries native then
  ANGLE; a forced backend is retried, never abandoned (D66).
- **The console is a view of `strobe-diag`'s ring** (D60), not a second log;
  failures are structured records.
- **Audio belongs to the app, and with no input open nothing reacts** (D61,
  D1227), so switching scenes never restarts capture or loses a tapped tempo.
- **Script uniforms are compiled in at load** from the script's first frame
  (D62), so no shader compiles during playback.
- **GPU timing never waits, and adaptation holds for a second after a scene
  load** (D64); the render-scale slider becomes the ceiling while adaptive is on.
- **A lost context is rebuilt, on ANGLE if native keeps failing** (D66): both
  windows and the context are recreated and the scene reloads at its clock;
  a playlist is compiled again and resumes at its cue (D150).
- **A playlist compiles everything at load, one scene per frame, parks scenes
  at 1x1 and proves it compiled nothing later** (D151, D152); two scenes
  render during a transition and the compositor mixes them (D154).

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- The web player cannot choose a palette, and what one costs is not measured on
  the T480 or an HD 4000 (backlog U-37).
- Reactions are set in this window only; the remotes show the operator's value
  and no movement, and a cue brings reactions through its preset (backlog U-35).
- A cue's recorded control moves are cleared by control or replaced by recording
  again; no editor moves a point, and the remotes show no recording (backlog
  P-32).
- The staged deck's blend modes have not been timed on the T480 or moved by a real
  controller (backlog U-36).
- The frequency window is a source for reactions only: it cannot replace what
  feeds a scene's audio uniforms (backlog U-35, part 10).
- The control window is Synesthesia's layout (D281-D285) with every pane
  rebuilt on one form grammar after a screenshot review (D464-D484,
  [`UI_REVIEW.md`](../../docs/UI_REVIEW.md)): the Playlist workspace with its
  cue editor (D157, D213, D475), Mappings (D177, D467), the Editor (D204,
  D482), the command palette (D200), named layouts (D215) and density
  (D220). Left: the rebuilt layout on the T480, with the title bar's drag,
  Aero Snap, edge resizing and DPI changes at 150% (backlog U-09).
- Real-hardware evidence is the ThinkPad T480 (Intel UHD 620), TORNADO
  (GTX 1080 Ti), the AMD desktop (RX 580) and the venue mini-PC (Vega 3):
  native and ANGLE, live capture, scripts, adaptive resolution and
  `--diagnose`; on the T480 also F11, the hidden output (Task 9) and the
  first Perform UI at 150% scaling (Task 12)
  ([`hardware/`](../../docs/hardware/)).
- Screen readers: the AccessKit adapter is on for the control window
  (D999), verified with UI Automation on LIGHTNING. Left: a pass with
  Narrator or NVDA by a person, and VoiceOver and AT-SPI, which this
  machine cannot run (backlog U-10).
- T480 bug 1 (native `make_current` failing on `09-sdf-cathedral` at full
  scale) no longer reproduces under adaptive resolution, nor at a forced
  scale of 1.0 (Task 8). Context recovery (D66) is verified under Xvfb and
  on real WGL with injected losses: native rebuild, ANGLE fail-over and
  give-up (T480 Task 8). A real driver reset has been seen and is recovered (backlog R-07): on the RX 580 both backends, with a native restart of the frozen show (#301, D983, D984); on the T480's UHD 620 no event 4101 is logged and ANGLE rebuilds, and on native GL a silent loss is noticed too, whether or not a frame is drawn, and a context that cannot be rebuilt restarts Strobe (D1170). A hang recovers there with the output shown, hidden or minimised; what is left is in backlog R-07.
- Playlists are built (stage 2, D150-D158), verified on llvmpipe and on the
  T480 (the transition demo, Task 14; media per cue, Task 26). Audio-event
  advance is built (drops and breakdowns, D226; song changes, D237) and so
  are the scene transitions a song change drives (D489); all are measured on
  one real track (D1231 to D1233), not yet on real sets (backlog P-01, P-02, M-05); the
  clock counts bars on the analyser's own beat grid, not on `syn_BeatTime`
  (D1128, `show::bar_cue_tests`). NDI and Spout
  output are built and verified on LIGHTNING (backlog M-06); the playlist
  precompile and the launch prerender compile in the background (D859, backlog
  G-08).
- Show control (D170-D179) is built and verified under Xvfb with real OSC
  datagrams, a real click on Learn, and headless GL for cue presets. On the
  T480: OSC in and out (Task 25), a macro's key and glide (Task 29, D227,
  D228) and Synesthesia's OSC addresses (Task 31, D234). OSC feedback
  (D209), MIDI output (D257), the macro range and colour editor (D210),
  shortcuts in Settings > Shortcuts (D208) and explicit blackout commands
  (D201) are built. **No MIDI controller has been used yet** (backlog P-04,
  P-05).
- Cube maps and `syn_Media` stills and sequences work (D185, D186). A
  webcam is built on Windows (D528) but has not opened a real camera yet;
  video is not built (backlog M-04). Script `meta/` writes
  land in the session's meta bank, which the post stage renders from
  (D180); its cost on an HD 4000 is unmeasured (backlog P-03). Meta values
  carry over a scene change (D207). `textureFinalPass` is a two-frame-late
  asynchronous readback (D162).
- Built after the 2026-12-18 review (D881-D977) and checked by tests and
  screenshots here, not yet on the machines they are for: the test card on a real projector (backlog M-11), the cue keys
  after a click in a real window (backlog U-13), the thumbnail pass on the
  T480 with D1177 (backlog G-15: the library prepared behind a show has a worst cold gap
  of 37.4 ms there and none over 100 ms, D1117 to D1123), and the
  open-while-playing changeover in a real window (backlog U-17; its test is
  `tests/show.rs`, `App::commit_incoming` has none). The second live slot (D974 to D977) mixes over a running playlist and has
  its own controls; its cost is measured on the RX 580 and the T480 and not
  on an HD 4000 (backlog P-03). `--diagnose` on the T480 names the native GL
  3.3 context, and its logs carry the `system:`, `hitch:` and memory fields.
- VR output (the `vr` feature, D760-D762, D860) is experimental. It has been run
  on the owner's Vive Pro under SteamVR (owner report, 2026-12-19); the
  acceptance figures (frame rate without reprojection, each mode's
  measurements) are not yet measured (backlog M-08). Settings > VR (D1070-D1074)
  is tested without a headset (the loader missing, no runtime, the states the
  code reaches and the page's words); what the page shows with a headset on is
  not yet checked.
- Linux has run under Xvfb, on Wayland (Weston) and under WSL2 with Mesa,
  including Mesa's D3D12 driver on an RX 580, but not yet on a real Linux
  GPU (backlog R-08); macOS is not built yet (no CGL provider, D55; backlog
  G-07).

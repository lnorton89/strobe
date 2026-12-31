# Debugging Strobe

[↑ Docs index](README.md)

Strobe runs on a projector, often on a laptop nobody is sitting at, so
when it hangs, crashes or misbehaves the evidence has to already be on
disk. This page says where it is and how to ask for more. The mechanism
lives in the `strobe-diag` crate (decisions D40 to D45); the app wiring is
D60. Context-loss recovery is D66.

## Where things go

Everything is under one base directory:

| Platform | Base directory |
|---|---|
| Windows | `%LOCALAPPDATA%\strobe` |
| Linux | `~/.local/share/strobe` |
| macOS | `~/Library/Application Support/strobe` |

`STROBE_DIAG_DIR` replaces the base (tests and the crash demo use it so
they never touch a real profile). Inside it:

| Path | What |
|---|---|
| `logs/` | One session log per run, newest first, the last 10 kept (ordered by file modification time, so a clock reset does not delete the newest, D397). A file stops at 64 MiB with a line saying so (D380); the console and crash reports keep the newest lines. The first lines say the build, the filter, and any filter directive that did not parse. A line at warning or above is on the disk before the next one, so a kill or a power cut does not lose it (D1171). Times are seconds since process start. |
| `crashes/crash-*.txt` | A readable report: the panic or crash summary, the session context (GL renderer, backend, scene, render size, frame count), recent structured failures, and the tail of the log. |
| `crashes/crash-*.dmp` | A minidump of a *native* crash (a driver access violation, a stack overflow, an abort), written by a second process. A panic has a `.txt` only, and a panic followed by `panic = "abort"` shares one stem. The newest 20 `.txt`/`.dmp` pairs are kept, and the first crash of a crash loop (three or more within thirty minutes of each other) is kept beyond that, as the one that says why (D954); older ones are deleted at start-up, by file modification time, not by the name (D396). Copy a crash you want to keep out of the folder. |
| `crashes/crash-*-unexplained.txt` | An exit nobody explained (D898): the app's link to its monitor closed with no goodbye, no panic report and no dump. On Windows that is `abort()` (a fast-fail), an allocation failure, End Task or a power cut. It holds the session facts as of start-up, the end of the session log and the last `perf:` line. No message box. |
| `crashes/stall-*.txt`, `stall-*.dmp` | A frozen frame loop (D898): the watchdog's report and, on Windows, a minidump of the live process, taken after ten seconds without a frame. The process is not stopped. Kept and pruned with the crashes. |
| `logs/helper-<role>-*.log` | The log of a helper run (`--screenshot`, `--diagnose`, a list flag, a generate worker, `--watch-perf`, `--make-remote-trust`). Five are kept, apart from the show's ten; a helper never prunes a show log or a crash file and starts no system probe (D899). |
| `support/strobe-support-*.zip` | The support bundle the Diagnostics pane's Support card writes (R-17). |
| `crashes/crash-*.txt.tmp` | A report still being written: a report goes to this name first and is renamed to the `.txt` once whole, so a `.txt` is never half-written (D813). One left by a writer that died is deleted at the next start-up once it is a minute old. |
| `crashes/monitor.log` | The crash monitor's own trouble, appended only when there is some: it could not listen, a dump file or a report could not be written. The monitor's stderr goes nowhere (no console over the show), so this is the one place that says why a crash left no report. A dump that could not be made still gets a `.txt` and a notice saying so. |
| `run/` | The crash monitor's socket file (Windows and macOS). Linux uses an abstract socket with no file. |

`strobe --diagnose` prints a report of the machine, build, GL and audio
setup, saves it beside the logs (`diagnose.txt`, with the run before kept
as `diagnose.previous.txt`), and exits. Attach it to
bug reports. On Windows it also says whether the ANGLE DLLs beside
`strobe.exe` match the pinned build (D536) and names the ANGLE that
actually loads, from a hidden ANGLE window's `GL_VERSION` (D544). It lists the
displays and the MIDI ports too. The probes that can hang in a driver or a
service (headless GL, native GL, the display list, MIDI, the ANGLE window) each run in
a child process, `strobe --diagnose-probe <name>`, ended at six seconds
with a `timed out` row (D955).

## Environment variables

| Variable | Effect |
|---|---|
| `STROBE_LOG` | Log filter. A comma-separated list: a bare level (`debug`) sets the default, `target=level` sets one target and everything under it (`strobe_gfx=trace,warn`). Levels `off`, `error`, `warn`, `info`, `debug`, `trace`. No level is compiled out of any build, but `trace` adds almost nothing to `debug`: the only trace lines of our own are two per mapped MIDI or OSC event, and the libraries underneath are capped (next). The most specific directive wins. Default is `info` in release builds and `debug` in debug builds; noisy third-party targets (`winit`, `egui`, `glutin`, `x11rb` and others) are capped at `warn` unless named, as in `STROBE_LOG=winit=debug`. The HTTP client (`ureq`, `ureq_proto`) never logs at `trace`, whatever is named: its trace lines print every byte sent, an API key included (D1197). A directive that does not parse is skipped and reported in the log's first lines. |
| `STROBE_SNAP_DIR` | A folder. While it is set, a file `snap.txt` in it holding a bare name (`one`) makes the next control-window frame write `<name>-control.png` there, read from the window's own back buffer as `--screenshot` does, and removes the request. For a picture of a real, running window with its real settings, which `PrintWindow` cannot take of an OpenGL window (it returns black). Unset, nothing is checked. |
| `STROBE_LOG_STDERR=1` | Mirror log lines to stderr. Debug builds do it anyway. The Windows release build has no console, so this is for a console build on a test laptop, and for runs under Xvfb. |
| `STROBE_GL_DEBUG` | Driver debug output (`KHR_debug`), routed to the log under the target `gl_driver`. Unset: warnings and errors in debug builds, errors only in release. `1` or `all`: everything. `errors`, `warn`, `info` pick a level. `0` or `off` turns it off. Old Intel drivers without `KHR_debug` report that it is unavailable. `STROBE_LOG=gl_driver=debug` shows the notification-level messages too. A message the driver repeats is logged in full five times, then once a minute as `(repeated N times in the last 60 s)`, and in full again if it returns after a quiet minute (D422). |
| `STROBE_GL_TRACE` | Records where the renderer binds, draws, clears, blits and reads: the framebuffer (0 is the window's) and viewport of each, once per distinct event, under the log target `gl_trace`, with a count summary (`strobe-bench` prints it at the end). `1` turns it on; a number caps the distinct events kept. The first time each viewport is set it is read back from the driver and a mismatch warns, which shows a driver clamping it. Off by default and free when off; for a machine that renders black (D296). `strobe-bench --probe` is the companion. |
| `STROBE_GL_NO_PRIME=1` | Skip the once-per-context prime: the 16x16 draw every GL context makes when it is created, because AMD's WGL driver drops draws into targets over 16384 pixels until a context has drawn into a small one (D311). For checking whether a driver still needs it; expect black offscreen frames on the mini PC's Vega 3 with it set. `STROBE_LOG=strobe_gfx=debug` shows the prime's `GL prime: ... landed in N us` line. |
| `STROBE_NO_PARALLEL_COMPILE=1` | Make the context report no `KHR_parallel_shader_compile`, as the T480's native driver does, so the path that links on the frame thread (D994) or in the link helper (D1056) can be measured on a driver that has the extension. |
| `STROBE_NEW_SHADERS=1` | Make every scene's programs new to the graphics driver in this run (D1178). See "A truly cold run" below. |
| `STROBE_PRIME_FINISH=1` | After each library scene's prime (the one-pixel first draw behind a show, D1097) wait for the GPU and log how long it needed: the `prerender: <scene>: the driver was done` line then ends `then the GPU needed N ms`, next to `prime N ms` (the frame thread's own time). For telling a driver's work at a program's first draw from the frame thread's. A diagnostic: the wait is itself a stall. |
| `STROBE_BACKGROUND_LINKS=1` | Lift the gate (D994) whatever the driver and the helper: prepare the library (prerender, thumbnails) while a scene plays. With a working link helper the gate is lifted by itself (D1095), so this is for measuring a driver with no helper (`STROBE_NO_LINK_HELPER=1`) or a helper that has turned itself off. |
| `STROBE_NO_LINK_HELPER=1` | Do not start the link helper (D1056, D1178): a driver without background compiles then links scenes on the frame thread, a native one with them compiles as it does for a scene asked for, and nothing makes a program's first draw ahead. ANGLE with background compiles has no helper anyway. The helper runs with the program cache on. The log says `link helper:` once at start, and `logs/helper-link-helper-*.log` is its own log. |
| `STROBE_FAULT` | Fault injection, to exercise context-loss recovery without a broken driver. See below. |
| `STROBE_FINISH_AFTER_SWAP` | Whether the output waits (`glFinish`) for each swap to complete, so switching the context to the control window does not (D221). Unset: only after the control window has been seen waiting (NVIDIA, windowed output), and not while a fullscreen output covers it. `1`: always. `0`: never. |
| `STROBE_NO_CRASH_MONITOR=1` | Do not start the crash monitor process or attach the native crash handler. Use it under a debugger. |
| `STROBE_DIAG_DIR` | Replace the base directory above. |
| `STROBE_REQUIRE_HEADLESS_GL=1` | Make the headless-GL tests fail instead of skip when no EGL device exists. CI's Linux job sets it. |
| `STROBE_GLSL_PATH` | A path list of extra folders the scene `#include` search looks in, after the including file's folder and the scene folder and before Synesthesia's own `lib` and user `glsl` folders, when it is installed. |
| `STROBE_DUMP_GLSL=<dir>` | Write each pass's assembled fragment shader to `<dir>` when a scene loads, as `<title>.<dialect>.pass<N>.frag` (dialect `glsl330`, `glsl410` or `es300`). Use it to compare what the desktop and ANGLE drivers are given. A failed write is a log warning. |

### A truly cold run

Two caches stand between a scene and a compile, and only one is Strobe's:

| Cache | Where | Made cold by |
|---|---|---|
| Strobe's program binaries | `shader-cache` in the data folder | a new folder (`STROBE_DIAG_DIR`), or `STROBE_NO_PROGRAM_CACHE=1` |
| The graphics driver's own | the driver's folder, shared by every run | programs it has not seen: `STROBE_NEW_SHADERS=1` |

The driver keeps what it compiled for good, so a scene drawn once on a machine is never cold
there again, whatever Strobe's cache holds. A run "with a cold cache" that only had a
new data folder measured the driver's cache: D1132 missed stalls of up to 1.4 s that way
(D1178). `STROBE_NEW_SHADERS=1` adds a constant to every scene's colour, too small to see
and different in each run, so every program is new to both. Never delete the driver's folder
for a measurement: it is shared by every program on the machine.

A measurement of a first start needs `STROBE_NEW_SHADERS=1`. One of a second start needs the
same programs twice, so run without it.

### A frozen frame loop, and an exit with no report

The frame loop beats once per event-loop turn (one counter bump). A watchdog
thread looks each second. After 3 s without a beat it logs once at ERROR,
`frame loop stalled for N s: scene …, pass …, frame …, phase: …`, and
flushes the log. After 10 s it asks the crash monitor for a minidump of the
live process and writes `stall-*.txt` beside it, without stopping the app;
when the beats return it logs `frame loop recovered after a stall of N s`.
Off Windows the dump is not taken yet and the `.txt` is written by the app
itself. A watchdog is armed by the first beat and disarmed at shutdown, and
a machine that slept is not a stall. Dragging the window by its title bar
holds Windows' event loop and logs as a stall; the dump after ten seconds of
it is harmless. Drill it: `STROBE_FAULT=hang@120` freezes the loop for 15 s
after 120 output frames.

After 15 s without a beat the watchdog asks whether a GPU reset froze the
loop for good (R-07, D983): a System-log event 4101 newer than the stall,
read with `wevtutil`. If Windows logged one it reports "the graphics driver
reset ... Restart N of 3", starts a replacement Strobe with the same
arguments (it waits for this one to end, `restart N after a driver reset`
in its log), tells the crash monitor goodbye and ends the frozen process.
Under `--fullscreen` it only ends the process and the launcher restarts it
(D450). With no logged reset, or after three restarts in a row, it says so
plainly (`the loop is frozen but Windows has not logged a display driver
reset ...`, or `will not restart again`) and leaves the process for you to
close. A context that reports resets (ANGLE on Direct3D 11) never gets here:
it is rebuilt in place (D66, D984). Drill the restart on any machine with
`STROBE_FAULT=freeze@200` (the loop blocks for good and a reset is taken as
confirmed).

A clean shutdown tells the monitor goodbye. If the link closes with no
goodbye and no dump, the monitor writes `crash-*-unexplained.txt` (see the
table above). R-11's run marker is what covers the monitor dying too.

A shutdown, restart or log-off of Windows is a clean shutdown as well (D1291):
the log says `the Windows session is ending: saving and closing`, and what was
unsaved is kept and named at the next start.

The log also says what the machine is (`system:` when the probe finishes),
names a gap of more than four frame budgets and 100 ms (`hitch:`, at most one
line in five seconds, with a count of the ones held back), and ends each
`perf:` line with the process's working set, private bytes and handle count.

## Context loss and `STROBE_FAULT`

A failed `make_current` or swap, or a driver reset report, is not fatal.
The app counts failed frames, asks the driver (once a second, and after a
failed swap) for `glGetGraphicsResetStatus`, and rebuilds the context,
failing over from native GL to ANGLE if the policy says so. See
ARCHITECTURE.md ("Context loss") and DECISIONS.md D66 for the rules.

Each loss and each rebuild is a structured `CONTEXT` record in the log and
the console:

```text
CONTEXT
scene=09-sdf-cathedral
phase=lost
window=output
reset_status=not queried (the context was not current)
backend=native
message=3 failed output frames in a row: make current: [6] The handle is invalid. (os error 6)
action=failing over to angle; the output goes dark until it is up
```

followed by a `phase=rebuild` record (`backend_before`, `backend_after`,
`elapsed_ms`, `outcome=recovered|failed`) and an `INFO` line,
`Output recovered on angle in 30 ms; 09-sdf-cathedral reloaded`. At start
the log also says which context it got: `GL context: robust (lose context
on reset)`, or that robustness was refused and a driver reset will not be
reported.

A driver can also lose the context and say nothing (D1170). The event loop
watches for that itself, shown or hidden: a GPU that has finished nothing for
8 s, or that no longer draws after a stall of 2 s or more, is taken as lost. The
log then has an ERROR line ending `taking the graphics context as lost (D1170)`
that says how it was known, and the record has `reset_status=none reported`.
With `STROBE_LOG=debug`, `the GPU has finished no frame for N s; the driver says
...` comes once a second before it. When no context can be rebuilt, Strobe
starts a replacement of itself (three at most) that skips the scene.

`STROBE_FAULT` is read once, at startup, and is a comma-separated list:

| Item | Effect |
|---|---|
| `lose-context@60` | After 60 scene frames (shown or hidden output) the context dies: every `make_current`, on both windows, fails with an injected error until the context is rebuilt, and the `Gl` is marked lost, as if the driver had reset. |
| `lose-context@60,120` | Two losses, at frames 60 and 120. |
| `fail-rebuild:native` / `fail-rebuild:angle` | Rebuilding on that backend fails. |
| `lose-context-guilty@60` | As `lose-context@60`, but the driver blames the playing scene (a guilty reset): it is quarantined and not reloaded into the new context (D954). |
| `lose-context-preparing:glow` | The context is lost on the frame after the scene named `glow` begins to be prepared (the prerender, the thumbnail pass or a playlist's precompile), every time. `=guilty` or `=innocent` sets what the driver says, `=once` fires only the first time (`glow=guilty+once`). The log blames `glow` and says it happened while it was being prepared; an unknown first loss defers it, a guilty or second one quarantines it, an innocent one blames nobody (D1060, D1061). |
| `lose-context-playing:glow` | The context is lost while the scene named `glow` plays. Options as for `lose-context-preparing`. |
| `slow-disk@200` | Reading a scene's folder, and checking it for changes, takes 200 ms longer. |
| `lose-context-fading:glow=unknown` | The context is lost each time the scene named `glow` begins to fade out, in a playlist or by hand, as if it hung at the end of its cue. The first loss suspects both scenes of the fade, the second sets `glow` aside (D1175). Options as for `lose-context-preparing`. |
| `lose-context-previewing:glow` | The context is lost when `glow` has been drawn in the library's preview, as if it hung there. The first loss suspects it and the live scene, the second sets it aside (D1182). |
| `ask@300=preview:glow` | After 300 output frames the preview of `glow` is opened, as a click does. `load:<scene>`, `playlist:<file>` and `rescan` are the others, and it may be given several times: it puts what a person does in the middle of any background work (D1182). |
| `freeze-preparing:glow` | The frame loop blocks for good when `glow` begins to be prepared: the watchdog's restart should name `glow`, not the scene playing (D1064). |
| `never-compiles:text` | The driver never says it has finished a program whose shader holds `text`. After two minutes that scene is set aside from preparation, or passed over in a playlist, and the log says so (D1164). Set `STROBE_NO_PROGRAM_CACHE=1` too: a cached program is not compiled. |
| `thumbnails@30` | After 30 output frames the thumbnail pass is queued, as the library's button does. |
| `hang@120` | After 120 output frames the frame loop freezes for 15 s (once): the drill for the stall watchdog. Expect the `stalled` line at about 3 s, `stall-*.txt` and `stall-*.dmp` at about 10 s, and the `recovered` line at 15 s. |
| `freeze@200` | After 200 output frames the frame loop blocks for good, as the main thread does after an AMD driver reset on a native context, and a reset is taken as confirmed. After 15 s the watchdog starts a replacement and ends this process (D983). Only the first process of a restart chain freezes. |
| `stuck-gpu@200` | After 200 output frames the GPU "finishes" nothing more and nobody says so: no timer query or frame fence is ever ready and every call succeeds. A hidden output stops at once, as the T480's did (D1170). Expect the loss 8 s later. `=late3000`: the driver reports an unknown reset 3 s later, and the loss is read within a second of that. `=notimer`: a context without timer queries, where only the frame fence tells. Repeat the item for a second loss. |
| `silent-loss@200` | After 200 output frames the swap is held for 5 s, and after it nothing is drawn though every query answers. The small draw after the stall finds it at once (D1170). |
| `display-off` | The display is taken to be off for the whole run, so the wake, its log lines and the Diagnostics row can be seen on a machine in use (D1167). |
| `crash@300` | After 300 output frames the app overflows its stack on purpose: the crash drill for the **real app**, packaged or not. It writes `crash-*.dmp` and `.txt` like `crash_demo overflow`. |

One malformed item is logged and turns the whole list off. Under Xvfb with Mesa (where
"ANGLE" is the EGL/GLES backend):

```bash
apt-get install -y xvfb libegl1 libegl-mesa0 mesa-utils libgl1-mesa-dri
cargo build --release -p strobe-app
run() { STROBE_LOG_STDERR=1 STROBE_FAULT="$1" xvfb-run -a -s "-screen 0 1920x1080x24" \
  target/release/strobe --scene 03-kaleido-tunnel --screenshot target/recover/shot --frames 200 "${@:2}"; }
run lose-context@60                                  # rebuild in place, native
run lose-context@60,120                              # second loss within 60 s: fail over to ANGLE
run lose-context@60,fail-rebuild:native              # the native rebuild fails: ANGLE
run lose-context@60,fail-rebuild:native,fail-rebuild:angle   # gives up: the failure dialog (without --screenshot, up to three replacements first, D1170)
run lose-context@60,120 --gl native                  # a forced backend is retried, never abandoned
```

The output window is hidden unless `--show-output` is added; both modes recover
and keep their visibility (`xdotool search --name Strobe` and `xwininfo -id`
show the output's `Map State`). Each run except the give-up one writes `target/recover/shot-output.png`
and `-control.png`; open them to check the output is not black.

## Frame rate and the `perf:` line

Once a minute the app logs one line (D206):

```
perf: 59.9 fps over 60 s, 0 late of 3594 frames, worst gap 17.9 ms, gpu 2.10 ms, control 1800 redraws 2.40 ms (worst 6.1 ms, 0 unpainted): make-current 0.10, layout 1.20, paint 0.80, swap 0.30 ms
```

- **late**: frames whose gap was over 1.5 frame budgets, so each is a
  missed vertical blank.
- **gpu**: the scene's mean GPU time. Late frames with a low GPU time mean
  the time went somewhere else.
- **control**: the control window's redraws and their whole cost, then the
  mean of each part: making the context current, egui's layout, egui's GL
  paint, and the buffer swap. A part near one refresh period (16.7 ms at
  60 Hz) is a wait for a vertical blank, and each such wait makes an output
  frame late (GTX 1080 Ti desktop).
  The count drops to about 120 a minute while the fullscreen output covers
  the control window ("control window covered" in the log).
  **unpainted** counts the redraws the event loop ran because Windows sent
  the control window no paint (D290): an output above it in z-order takes
  every `WM_PAINT`. After `control window: no paint from Windows for ...`
  in the log, expect about 120 a minute, all of them unpainted (300 while
  a desktop remote is connected). **`control 0 redraws` with the output
  shown is a bug**: nothing in the control window's frame is running (its
  actions, the desktop stream, the playlist compile).

If make-current sits near a refresh period, the control window is waiting
for the output's vsynced swap. The app then slows the control window to
10 Hz and logs `control window: making it current waits ...` (D216), and
logs again when it recovers.

Late frames on a one-screen show machine can come from a window over the
fullscreen output: Windows then composes the output instead of presenting
it directly (5-11% of refreshes in the M26 soak). When the output covers
the control window's monitor and has not had the focus for 2 s, the log
says `output: the fullscreen output is not the foreground window (...
has the focus)` once as a warning, and later spells and their ends as
info lines (D453). "another program" means a dialog, console or taskbar
took the focus; "the control window" means the launch left the focus
behind the show. A two-screen setup is never flagged.

A soak should show `0 late` minute after minute. The fps in the control
window's status bar is only as fresh as that window's last paint; while the
fullscreen output covers it, Windows hardly repaints it (the event loop
redraws it at 2 Hz then, D290), so trust the log. To compare with an older
run, grep the log for `perf:`.

### A display that is off

While the computer's display is off, Windows composes at a third to a half of
the refresh rate, and Strobe's output and its Spout and NDI feeds with it (18
to 23 fps on a ThinkPad T480). A show therefore wakes it (D1167), and the log
tells the story on lines that begin `display:`:

- `off while ...; waking it with a mouse event that moves nothing`, then
  `on again, N s after it was found off`: it worked.
- `waking it again, with the pointer moved one step and back`: the first event
  did not.
- `still off after two mouse events`: Strobe leaves it. Move the mouse.
- `off, and not woken: ...`: the session is locked, over Remote Desktop, or
  not the one on the screen.
- `frames arrive at 21 fps of 60 while one needs only ...`: the frames are
  slow because the display is off, not because of the scene. Diagnostics says
  the same in its Output card.

![Diagnostics with the display on, then taken to be off](images/d1167-display-row.png)

A monitor or projector switched off at its own button counts as on, because
Windows does not know.

An output that is hidden or minimised wakes no display by itself; one that is
also shared, or run from a phone or another computer, does.

To check it on a machine whose display goes off by its own timeout (written for
the T480, 30 minutes on mains). No power setting is changed and nothing is
locked. Plug it in, unlocked, and do not touch it during the waits; 2100 is 35
minutes in seconds, five more than the timeout.

1. `powercfg /query SCHEME_CURRENT SUB_VIDEO VIDEOIDLE` only prints the timeout
   (`0x708` is 30 minutes). If it is another, wait five minutes longer than it.
2. Windowed playlist, display already off:
   `Start-Sleep 2100; .\strobe.exe --playlist <show.toml> --show-output`. The
   display must come on by itself about a second after Strobe is up. The log has
   `keeping the computer and display awake: a playlist is playing`, a `waking it`
   line and `on again`. **Note which event did it.** The next `perf:` line should
   be near 60 fps, and the display still on 35 minutes later.
3. Close it, and repeat with `--fullscreen`, then with `--spout Strobe
   --show-output` and no playlist.
4. An idle window: `Start-Sleep 2100; .\strobe.exe --show-output`. The display
   must stay off, with no `waking it` line. After about ten seconds the log has
   `frames arrive at ...`. Then send a command from a paired phone: the display
   must come on.
5. `powercfg /requests` in an administrator terminal lists `strobe.exe` under
   DISPLAY and SYSTEM in steps 2 and 3, and not in step 4 before the phone.

A locked session is covered by the unit tests alone.

`STROBE_FAULT=display-off` plays the same path on a machine in use, with the
display on: two events that leave the pointer where it is, the log lines, and
the Diagnostics row.

### A desktop session that ended

Both ends say how a desktop session ended, at info (D879). The host's line
is `remote: ADDR stopped controlling this desktop after N s: HOW`: HOW is end
of stream with no close frame (the controller or something between closed the
socket), a read or write error with its kind (`ConnectionReset`,
`ConnectionAborted`, `TimedOut`), the peer's close frame, a bad frame, or the
code and reason this host closed with (`idle`, `revoked on the desktop`,
`desktop input refused`). The controller's `desktop controller: ended (Lost)`
line gives the same: the host closed, the connection was reset or aborted, a
frame was too large or malformed. An approved controller then reconnects by
itself, up to 10 tries.

### Watching it live from another computer

The same counting goes out once a second to a desktop controller that asks
for it (D567). There are two ways to see it, and neither asks for the picture
of the host's window, which would cost the host redraws of its own:

- **The desktop viewer** (Settings > Remote > Connect by address, or
  `--control`) shows a strip under its toolbar. It has the second's numbers
  in the words of the `perf:` line and a one-minute trend of the frame rate
  against the refresh rate. It turns the warning colour on a late or missed
  frame, a slowed control window, or an output that lost the focus. The
  viewer does stream the picture, so for numbers to compare, use the next
  way.
- **`strobe --watch-perf HOST:PORT --remote-trust FILE`** opens no window.
  It proves the venue trust file, so the host needs `--remote
  --allow-desktop-control --remote-trust FILE` (D288), and prints a line a
  second until Ctrl+C or `--perf-seconds N`. `--perf-csv soak.csv` appends a
  row per sample, flushed at once, for a spreadsheet. The Windows release
  build is a GUI program with no console of its own (D1055): it joins the
  console of the shell that started it, so the lines print there and Ctrl+C
  stops it, although `cmd` and PowerShell hand back their prompt at once. Start
  it from Explorer, a scheduled task or a service and there is no console to type
  in: it runs to `--perf-seconds`. PowerShell's `> perf.txt` does not capture a
  GUI program: use `--perf-csv`, or `cmd`'s `>`.

```bash
strobe --watch-perf 192.168.1.50 --remote-trust venue.trust --perf-csv soak.csv --perf-seconds 1800
```

The live numbers and the minute's `perf:` line come from the same counting
(`stats::PerfWindow`), so sixty seconds of samples add up to the minute's
line. A watcher costs the host one message of about 400 bytes a second. A
host from before D567 has no feed: the viewer goes without the strip, and
`--watch-perf` says so and stops.

## GL problems

1. Run with `STROBE_GL_DEBUG=1 STROBE_LOG=gl_driver=debug` and read the
   `gl_driver` lines before the failure.
2. `--gl native` and `--gl angle` force a backend, and `--gl angle-d3d11`,
   `angle-vulkan` or `angle-gl` names ANGLE's own backend too (D485). The
   first log lines name the backend, renderer and driver version, and every
   crash report carries them. If ANGLE starts on a backend other than the
   one asked for, the attempt fails and says so ("asked ANGLE for Vulkan,
   and it started on another backend"). `angle-vulkan` needs
   `vulkan-1.dll` beside `strobe.exe`: an earlier ANGLE (Electron 38's) did not start on
   the loader an NVIDIA driver installs in System32 (GTX 1080 Ti desktop, 2026-10-26).
3. Check the context line: robust or not, and what
   `reset_status` said after a failure.
4. A GPU timing line says whether adaptive resolution can work on this
   context.
5. Frames black on one machine and fine on another: `STROBE_GL_TRACE=1`, and
   for the bench `--probe` (D296, `hardware/MINIPC.md`). `STROBE_GL_DEBUG` is
   also read by `strobe-bench` and `strobe-autocontrol`, off unless set. A
   `GL prime` warning in the log means the once-per-context prime (D311)
   did not land, and large targets may be black on an AMD WGL driver.

## Crashes

A panic writes `crash-*.txt` with a backtrace. A native crash writes
`crash-*.txt` and `crash-*.dmp`; the **monitor** process shows the message
box, so it works even when the app cannot open a window. The box goes up
after the crashed app has been let go, so the app exits at once and does not
wait for the click. A panic's box is raised by the panicking process
itself, which waits for the click before it aborts. An unattended run
(`--screenshot`) raises no box from either process; the files are written
as usual. Neither does a `--fullscreen` launch (D450), and a stop after its
windows opened is only logged, so a restart script sees the exit at once. A
start that fails (a mistyped flag, say) raises its box unless standard error
goes to a file or a pipe, where the program that started the run reads it;
the log's "no box:" line says which reason applied (D1216). A crash in the
first moments, before the monitor link is up, is not captured. A bare
`abort()` on Windows is a fast-fail that bypasses exception filters and
leaves no minidump (the `.txt` of a panic that led to it still exists).

If the monitor process dies while the show runs (antivirus, task manager,
out of memory), a watcher thread notices within 30 seconds and reports one
`DIAGNOSTICS` failure, "the crash monitor process exited while Strobe was
still running", in the log and the failure list. From then on a native crash
leaves no minidump (a panic still writes its `.txt`); restart Strobe to
re-arm (D398).

The report's System section comes from a probe whose child processes
(PowerShell on Windows) share a ten-second budget (D395). If WMI hangs, the
child is killed, the report is still written, and the section says
`probe  system probe timed out after 10s`; the OS and RAM lines are then
`unknown`.

**Before sharing crash files.** A `.txt` report names only the `STROBE_*`
variables and `RUST_BACKTRACE`, but its paths (the log file, the data
directory, `STROBE_DIAG_DIR`) contain the user name, and its log tail has
the scene names and the LAN addresses of paired phones. A `.dmp` is the
crashed process's memory. On Linux it also carries the process's whole
environment (`/proc/<pid>/environ`, and the top of the main thread's
stack), so `STROBE_SHADERTOY_KEY` and any other secret set in the
environment is in it: this was checked by crashing `crash_demo` with a
dummy key set. A Windows dump is written with `MiniDumpNormal` (stacks and
modules, no environment block); that is still to be confirmed on the T480.
Keep the Shadertoy key in `shadertoy.key` rather than the environment, and
send a `.dmp` only to whoever is debugging it.

### Symbolicating a `.dmp`

You need the debug information of the *same build*. For a local release
build, that is the `.pdb` files under `target/release` (on Linux or macOS,
the unstripped binaries). For a published release, it is the
`strobe-<tag>-<target>-symbols.zip` archive (D53); keep every supported
release's archive. Release builds have line tables (D42), so frames show
function names and `file:line`.

No debugger is needed:

```bash
cargo install dump_syms minidump-stackwalk --locked     # once
cargo xtask symbolicate path/to/crash-….dmp             # uses target/release's PDBs
cargo xtask symbolicate crash.dmp --symbols strobe.pdb --out stack.txt
```

The command runs `dump_syms` on each PDB and files the `.sym` where
`minidump-stackwalk` looks for it (`target/symbols/<debug-file>/<id>/<name>.sym`,
read from the `MODULE` line). Then it prints the stack: the crash reason and
address, and every thread's frames, the crashed thread first.

Verified on the T480 (R5): a stack overflow came back as

```
Crash reason:  EXCEPTION_STACK_OVERFLOW
 1  crash_demo.exe!crash_demo::recurse() [crash_demo.rs : 32 + 0xc]
246  crash_demo.exe!crash_demo::main() [crash_demo.rs : 90 + 0x19]
```

WinDbg or Visual Studio work too: put the PDB folder on the symbol path
(`.sympath+ <folder>`, `.reload`, `!analyze -v`).

### The crash drill (T480 checklist)

`strobe-diag` ships a demo that installs the whole pipeline and then fails
on purpose:

```bash
STROBE_DIAG_DIR=target/diag cargo run --release -p strobe-diag --example crash_demo -- <mode>
```

| Mode | Expected files |
|---|---|
| `panic` | `.txt` only |
| `abort` | session log only on Windows: Rust's `abort` is `__fastfail`, which no in-process handler sees (confirmed on the T480, 2026-10-09). `.txt` and `.dmp` on Linux |
| `overflow` | `.txt` and `.dmp` |
| `panic-abort-profile` | one stem shared by the panic report and the dump |
| `ok` | a session log only |

The same drill on the app itself, for a packaged build (R-04): run
`strobe.exe` with `STROBE_FAULT=crash@300` and it overflows its stack
after 300 output frames, writing the same `.dmp` and `.txt`. A packaged
build's PDB is under `target/x86_64-pc-windows-msvc/release`, which
`cargo xtask symbolicate` searches first.

On the laptop, `overflow` should produce its files within a few seconds.
An agent driving the laptop runs inside the Claude desktop app's MSIX
package context, where `%LOCALAPPDATA%` is virtualised and the monitor
socket cannot be connected (`os error 10022`); it must set
`STROBE_DIAG_DIR` to a folder inside the repo. A person in an ordinary
terminal needs no override (T480 bug 2). Then, per run: confirm the notifier message appeared,
the `.txt` names the GL renderer and the scene, and the session log's last
lines are present. Report the paths of the files, not their contents, and
attach the `--diagnose` report.

## The UI's saved state and screenshots

The control window's layout is `ui.toml` in the data directory (beside the
logs; `STROBE_DIAG_DIR` moves it). A malformed file is ignored with a warning
in the log, so deleting it is always safe. Custom themes go in
`<data dir>/themes/*.toml` (the format is in `crates/strobe-app/assets/themes.toml`).
*Settings > Appearance > Reduce motion* follows the system's animation
setting until it is switched there (on Windows, *Show animations in
Windows*, read once at start-up; macOS and Linux are not read yet, D715).
`STROBE_REDUCED_MOTION=1` forces reduced motion on for that run and is
never saved.

To see what the UI looks like without a screen, use
`strobe --window-size 1280x720 --open-pane browser --screenshot out/shot`
under Xvfb (`Xvfb :99 -screen 0 1440x900x24`); the flags are in the
strobe-app README. To drive keys, `xdotool windowfocus` the window first (there
is no window manager to focus it) and capture with `import -window root`.

## Playlists

A playlist logs every step it takes, all at `info`, all prefixed `playlist`:

```
playlist "Transition demo": 5 cue(s), 6 step(s) to compile before it plays
playlist: compiled 03-kaleido-tunnel (5/5) in 142 ms
playlist "Transition demo": 4 scene(s) compiled, 1 failed; shader compiles from here on are counted (12 so far)
playlist: cue 2 started: 06-feedback-trails (loop pass 0)
playlist: warming up cue 4 (02-plasma-pulse) at 480x270
playlist: transition 1 started: cue 2 to cue 4 (Custom(0))
playlist: cue 3 (ghost-scene) skipped: its scene failed to compile
playlist "Transition demo": closed with 0 runtime shader compile(s) (...)
```

- **Where the driver compiles in the background** (D859) a precompile step
  hands up to three scenes over at once and parks each when the driver is
  done, so the `compiled ... in N ms` lines follow the driver's order, not
  the playlist's, and the "n of m" progress counts only parked scenes.
- **A scene that will not play** is a `PLAYLIST` / `phase=precompile` failure
  block naming the scene (a reference that is not in the library, or the
  compile error), and its cues are `skipped` in the Playlist view.
- **`N shader compile(s) happened during playback`** (a warning) means the
  zero-compile promise broke (D152). A late script uniform used to be the
  cause; D161 now refuses it instead of recompiling, so this is a bug: report
  it with the log lines before it.
- **A playlist that will not load** is `PLAYLIST` / `phase=load` with the file
  and the TOML error (`line 3, column 13: "3mn" is not a duration`); on a hot
  reload it is `phase=reload` and the old playlist keeps playing.
- **The resume point** is `resume.toml` in the data directory (five lines;
  `STROBE_DIAG_DIR` moves it). `--no-resume` neither reads nor writes it, and
  screenshot mode never does. `playlist: not resuming: ...` says why a saved
  point was refused. Delete the file to start from the top.
- **Screenshots of a playlist**: `--frames N` counts frames after the load
  finishes, at a fixed 1/60 s step, so `--frames 360` on
  `playlists/transition-demo.toml` is 1 s into the first transition, every time.

## MIDI, OSC and show control

Show control (D170-D179) logs at `info`, prefixed `show control:`, `OSC:`,
`MIDI:` and `learned`:

```
OSC: listening on 127.0.0.1:9000
show control: /strobe/control/hue_shift 0.800: applied
show control: /strobe/control/nope 0.500: unavailable: "nope" is not a control of the scene that is playing
show control: /strobe/cmd/toggle_blackout 1.000: applied
blackout on
learned /9/fader -> macro #1
MIDI: nanoKONTROL2 connected
MIDI: nanoKONTROL2 disconnected          (a warning)
```

One line per *new* thing heard: a fader sweep folds into one line (the MAP
pane's Activity shows the count). The Mappings view is the first place to look: its
Connections block says whether OSC is listening and each MIDI device's state,
and Activity shows the last messages and what each did.

- **OSC "Cannot listen"** (`OSC: cannot listen on 127.0.0.1:9000: ... is
  another program using port 9000?`): the port is taken. Pick another in the
  pane, or `--osc-port`. OSC is **off** until `--osc` or the pane's switch.
- **OSC messages do not arrive:** check the address and the port with the
  Activity monitor. From the same machine use `127.0.0.1`. From a phone or
  another computer the listener must be on every interface (`--osc-all-interfaces`
  or the pane's checkbox, which logs a warning because OSC has no password,
  D172) **and** the machine's firewall must allow UDP on that port (Windows asks
  the first time). `--osc` alone never accepts other machines.
- **`unmapped`** in Activity: nothing is mapped to it and, for an OSC address,
  it is not one of the built-in `/strobe/...` addresses (the README of
  `strobe-io` lists them) or built-ins are off. **`unavailable: ...`**: it is
  mapped, but the control is not in the scene that is playing. Not an error.
- **`waiting for pickup`:** the mapping uses Pickup and the fader has not yet
  reached the control's value; move it through the value, or set the mapping's
  Fader to Jump.
- **A mapping shows Conflict:** two enabled mappings answer to the same
  source. Replace or delete one.
- **A macro shows Conflict, Unavailable or Broken** in MAP (D713):
  *Conflict* means another switched-on macro drives the same
  value, and the last to move wins; *Unavailable* means the playing scene
  has none of the controls it names (its row says which names it tried);
  *Broken* means its entry in `show-control.json` could not be read. It is
  kept as written, and the log says `macro N: ... (kept as written)`, until
  you delete it.
- **`MIDI is not available here: no MIDI service`:** on Linux there is no ALSA
  sequencer (`/dev/snd/seq`; `sudo modprobe snd-seq`; a container usually has
  none). On Windows a driver problem. The app carries on with OSC and the
  keyboard. It tries again every few seconds.
- **A MIDI device is listed but "Could not open":** on Windows another program
  (a DAW) may hold the device; close it and press Refresh. The error text is
  the driver's.
- **A device was unplugged:** `MIDI: X disconnected`, and it reconnects by
  itself when it returns, with its mappings, because they name the device by
  its name without ALSA's `20:0` suffix or WinMM's `2- ` prefix. A mapping that
  names a device spelled differently ("Any device" in the row's options matches
  every device).
- **`N input message(s) dropped (queue full)`:** the app did not drain for a
  while (a long load). Harmless for faders, which resend; a missed button press
  is the cost.
- **`show-control.json` had parts that could not be read:** the log names each
  skipped mapping (`mapping 3: unknown variant ...`); the rest loaded and the
  original is kept beside it as `show-control.json.bak`. `--show-control
  <file>` reads another file; screenshot mode reads it and never writes it.
- **A hotkey does not change:** `hotkeys: ...` warnings at start name unknown
  commands, unreadable chords and clashes. A key changed in Settings works at once;
  after editing the file by hand, restart.
- **Testing MIDI without a controller:** there is no virtual port in a
  container. The parser is tested from recorded byte sequences
  (`strobe-io/src/message.rs`); on a desktop, `aconnect`/`amidi` (Linux) or
  loopMIDI (Windows) make a virtual port Strobe will list.
- **Driving OSC by hand:** `strobe-io`'s README has a ten-line `python3` sender
  that needs no library.

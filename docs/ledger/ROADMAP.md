# Roadmap ledger: merged work

[↑ Docs index](../README.md) · [Roadmap](../ROADMAP.md)

Work that was in the roadmap's "In flight" and is merged (D1376). Each entry is as it
was written. What an entry lists as left is held by the
[backlog](../IMPLEMENTATION_BACKLOG.md), under the item it names, or by
[STATUS_AUDIT.md](../STATUS_AUDIT.md); this page is history, not a list of work.

- **Look something up:** search for its decision (`D1356`), or find its row in the
  tables and follow the link.
- **Add an entry:** in the change that finishes the work, move it here from the
  roadmap: a row in its area's table, and its text under the area's entries. Both are
  in the order of the first decision named, not newest first, so that two branches
  seldom write on the same line. If it names something left that no backlog item
  holds, add that to the backlog first.

## Interface and settings

| Work | Date | Decisions |
|---|---|---|
| [Perform UI stage 2](#perform-ui-stage-2) | 2026-10-13 | [D202](../decisions/D202.md), [D219](../decisions/D219.md), [D213](../decisions/D213.md) |
| [Every Tab stop named and ringed, reduced motion, WCAG AA (U-10)](#every-tab-stop-named-and-ringed-reduced-motion-wcag-aa-u-10) | 2026-12-04 | [D715](../decisions/D715.md) |
| [Auto-controls, the phone's feedback and two UI sweeps](#auto-controls-the-phones-feedback-and-two-ui-sweeps) | 2026-12-17 | [D872](../decisions/D872.md) to [D876](../decisions/D876.md), [D880](../decisions/D880.md), [D872](../decisions/D872.md) |
| [App-level leftovers](#app-level-leftovers) | 2026-12-18 | [D928](../decisions/D928.md) to [D931](../decisions/D931.md) |
| [The rest of the UI items](#the-rest-of-the-ui-items) | 2026-12-18 | [D968](../decisions/D968.md) to [D971](../decisions/D971.md) |
| [A sweep of every setting](#a-sweep-of-every-setting) | 2026-12-23 | [D1260](../decisions/D1260.md) to [D1268](../decisions/D1268.md) |
| [A suggested reaction is accepted with one click](#a-suggested-reaction-is-accepted-with-one-click) | 2026-12-24 | [D1348](../decisions/D1348.md) |
| [Themes and the Settings layout](#themes-and-the-settings-layout) | 2026-12-27 | [D1365](../decisions/D1365.md), [D1366](../decisions/D1366.md), [D1369](../decisions/D1369.md) |
| [A sidebar that collapses, and interface settings](#a-sidebar-that-collapses-and-interface-settings) | 2026-12-27 | [D1367](../decisions/D1367.md) |
| [Controls and output on one screen](#controls-and-output-on-one-screen) | 2026-12-27 | [D1368](../decisions/D1368.md) |

### Perform UI stage 2

**Perform UI stage 2** (see item 2): the panes built in stage 1 hold the
generated-controls review (D202, D219); the Playlist workspace's authoring
is built (U-07, D213, D224, D229-D231, D714), left only for a person's
80-cue run.

### Every Tab stop named and ringed, reduced motion, WCAG AA (U-10)

**U-10: every Tab stop named and ringed, reduced motion from the system,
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

### Auto-controls, the phone's feedback and two UI sweeps

**Auto-controls, the phone's feedback and two UI sweeps (2026-12-17,
D872-D876, D880).** The auto-control engine types a script's uniforms from
the script's own value and from how the scene's GLSL uses the name (D872),
and measures a scene's own noise from four renders, refusing one whose
renders disagree (D875). The phone page's result toast lays over the top
bar, not over the controls (D873). The UI sweeps centred inline symbols,
made screenshots pointer-free and kept words and icons apart in the rail
(D876), then outlined dropdowns like fields, gave a row's words the room
its control leaves and spanned the macro strip across the bar (D880).

### App-level leftovers

**App-level leftovers (2026-12-18, D928 to D931).** Esc and a scene change
end an armed learn, Next and Previous follow the browser, "Play next" queues
a cue without cutting, several scenes go into a playlist, and a ring of five
control states gives Undo, Reset all and Randomise all (U-19, U-20, U-22,
U-23, U-31).

### The rest of the UI items

**The rest of the UI items (D968 to D971).** Ctrl+Z undoes the controls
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

### A sweep of every setting

**A sweep of every setting (D1260 to D1268, 2026-12-23).** The render scale,
adaptive resolution, the output's monitor, the browser listener and the Remote
page's fields are kept across a restart; a flag no longer ends up in the saved
settings; the interface size survives a lost graphics context; two copies
running at once, a failed save and a newer build's keys lose nothing. Four
tests hold every new setting to being saved and findable. By tests and real
runs on Windows.

### A suggested reaction is accepted with one click

**A suggested reaction is accepted with one click (D1348, 2026-12-24)** in the
review of generated controls (U-35).

### Themes and the Settings layout

**Themes and the Settings layout (D1365, D1366, D1369, 2026-12-27).** From the
owner's list. Ten more themes, cards that show the window in a theme under the
pointer, and controls to change each. Settings has two columns, icons and
shorter words. By tests and screenshots.

### A sidebar that collapses, and interface settings

**A sidebar that collapses, and interface settings (D1367, 2026-12-27).** The
sidebar shows icons alone when asked and opens under the pointer. A clock, the
help bar, tooltips, the view Strobe opens on and whether it starts maximised
are settings. By tests and screenshots.

### Controls and output on one screen

**Controls and output on one screen (D1368, 2026-12-27).** Side by side, or the
output in a corner, and either kept on top. Measured on Windows 11 at 2560x1440.
Next: other desktops (U-43).

## Shows, playlists and the staged deck

| Work | Date | Decisions |
|---|---|---|
| [Playlist authoring: the inheritance inspector, mixed multi-edit, paste and unsaved marks](#playlist-authoring-the-inheritance-inspector-mixed-multi-edit-paste-and-unsaved-marks) | 2026-12-04 | [D714](../decisions/D714.md) |
| [Playlist, MIDI and audio, the rest](#playlist-midi-and-audio-the-rest) | 2026-12-18 | [D941](../decisions/D941.md) to [D943](../decisions/D943.md), [D957](../decisions/D957.md) to [D960](../decisions/D960.md) |
| [A show wakes a display that is off](#a-show-wakes-a-display-that-is-off) | 2026-12-21 | [D1167](../decisions/D1167.md) |
| [Small open items](#small-open-items) | 2026-12-22 | [D1179](../decisions/D1179.md) to [D1181](../decisions/D1181.md) |
| [The show-safety work of the week, looked at together](#the-show-safety-work-of-the-week-looked-at-together) | 2026-12-22 | [D1182](../decisions/D1182.md) to [D1184](../decisions/D1184.md) |
| [Release review of running a show](#release-review-of-running-a-show) | 2026-12-22 | [D1191](../decisions/D1191.md) to [D1193](../decisions/D1193.md) |
| [A cue replays recorded control moves](#a-cue-replays-recorded-control-moves) | 2026-12-23 | [D1300](../decisions/D1300.md) to [D1308](../decisions/D1308.md) |
| [Blend modes for the staged deck](#blend-modes-for-the-staged-deck) | 2026-12-23 | [D1325](../decisions/D1325.md) to [D1327](../decisions/D1327.md) |
| [Pause and step](#pause-and-step) | 2026-12-24 | [D1342](../decisions/D1342.md), [D1343](../decisions/D1343.md) |

### Playlist authoring: the inheritance inspector, mixed multi-edit, paste and unsaved marks

**Playlist authoring: the inheritance inspector, mixed multi-edit, paste
and unsaved marks (2026-12-04, D714, backlog U-07).** The cue card
summarises every selected cue: each field is Overridden, Inherited (from
the section, the playlist or the default) or Mixed, with an Inherit reset
wherever a selected cue overrides it (`strobe_playlist::inspect`, pure and
unit-tested). A Shadertoy link pasted over the cue list goes through the
card's existing import and lands after the selected cue. The pane header,
card, side panel list and disabled cues mark unsaved edits. Left: a person
authoring an 80-cue show against the two-minute acceptance.

### Playlist, MIDI and audio, the rest

**Playlist, MIDI and audio, the rest (2026-12-18, D941 to D943, D957 to
D960).** `hold_on` and `hold_off`; encoders, 14-bit faders, velocity and
pressure as mapping sources; Next during a crossfade keeps the mix instead
of popping; an unsaved playlist is autosaved 30 s after an edit and Save
keeps a `.bak`; a resume keeps the active scene's controls and outlives the
end by 10 s; a cue's note is on the card, beside NEXT and on the phone; a
MIDI clock can set the tempo; Settings > Audio picks the input channels and
an audio delay per device and refreshes the device list (P-11 to P-15, P-18
to P-23). Left: MIDI feedback for the new sources (declined, D959), and a
real controller (P-04).

### A show wakes a display that is off

**A show wakes a display that is off (D1167).** Windows composes at a third
to a half of the refresh rate while the display is off, which the
keep-awake request does not change. A windowed playlist, and a show run
from a phone or another computer, now hold the request too. Verified on the T480
(R-23): woken 2.5 s after it was found off, then 60.0 fps.

### Small open items

**Small open items (D1179 to D1181, 2026-12-22).** An anchored show that plays
once starts again every day (P-28); an NDI sender goes black on its next frame
and a slow one is no longer two of its own frames late (M-13); a scene's script
on the website cannot send the page a message, and the host's are measured
(W-11); a 14-bit fader's second controller counts as taken (P-30). By tests.

### The show-safety work of the week, looked at together

**The show-safety work of the week, looked at together (2026-12-22, D1182 to D1184).** R-07,
G-15: a scene that hangs in the preview is set aside and not the live one, which used to leave
the output black; a playlist opened while a thumbnail was half made could wait for it for ever; on
ANGLE going past scenes to the one wanted stopped the show for 0.8 s at each; a scene asked for with
the control window minimised was compiled on the frame thread; and an edit no longer puts an anchored
show behind. Driven on the RX 580 before and after. The T480 then found that a freeze with a
scene in the preview skipped the live scene: #432 brings the live one back and leaves the preview
closed, and a scene given up on ANGLE no longer holds the show. The T480 confirms both
(c27b291a, `hardware/T480.md`); the 0.3 s it left on ANGLE at a load is closed by #434.

### Release review of running a show

**Release review of running a show (2026-12-22, D1191 to D1193).** Read for v0.7.0:
the playlist clock and its edits, controllers, the projector page. A fader mapped to the
staged deck picks the mix up instead of throwing the staged scene onto the output; a MIDI
device switched off drops its pick-ups, and the first value sent to a replugged one is no
longer lost (D1191). An edit to the live cue no longer sends the show to a twin of it
further down the set (D1192). An unreadable `projectors.json` is kept before a switch writes
a new one, a session that is over does not count as a wrong password, and the phone page
names the five-minute wait the power sequence keeps (D1193). Nothing here was tried on a
hardware controller or a projector.

### A cue replays recorded control moves

**A cue replays recorded control moves (D1300 to D1308, 2026-12-23).** *Record
moves* on the Playlist page, or its command on a key, a pad or OSC, records
what the operator does with the controls into the cue that is playing; the cue
makes the same moves each time, in beats when it counts them. A touched
control is the operator's until the cue ends, a reaction pushes round the
replayed value, and a crash resumes in the middle of a sweep. By tests, on
headless GL too, and over OSC in the real window on the RX 580 desktop. Left:
a run with a real controller and music, and a timeline editor (P-32).

### Blend modes for the staged deck

**Blend modes for the staged deck (D1325 to D1327, 2026-12-23).** The staged
scene can be laid over the live one with Screen, Add, Multiply or Mask as well
as mixed, over a running playlist too, from the strip, a mapped controller or
`/strobe/deck/mode`; the choice is saved. Changing it compiles nothing and Mix
costs what it did. Left: the cost on the T480, and a real controller (U-36).

### Pause and step

**Pause and step (D1342, D1343, 2026-12-24).** P stops a scene that runs by
itself on its frame (time, script, audio uniforms and feedback), O draws the
next one, and an Editor reload while paused comes back at the same instant.
A playlist keeps Hold. By tests on headless Mesa; the T480 check is U-38.

## Audio and reactions

| Work | Date | Decisions |
|---|---|---|
| [Any control reacts](#any-control-reacts) | 2026-12-23 | [D1219](../decisions/D1219.md) to [D1224](../decisions/D1224.md) |
| [Audio that follows the music and nothing else](#audio-that-follows-the-music-and-nothing-else) | 2026-12-23 | [D1227](../decisions/D1227.md) to [D1233](../decisions/D1233.md) |
| [A frequency window of one's own](#a-frequency-window-of-ones-own) | 2026-12-24 | [D1330](../decisions/D1330.md) to [D1332](../decisions/D1332.md) |
| [Windows listens to what the computer plays](#windows-listens-to-what-the-computer-plays) | 2026-12-23 | [D1340](../decisions/D1340.md) |

### Any control reacts

**Any control reacts (D1219 to D1224, 2026-12-23).** Right-click a control and
it moves with a band, an event (beat, downbeat, drop, breakdown, new song) or an LFO, with
attack, release and amount, round the value the operator set, which nothing
else ever sees move. A hit or an event can also push it one step along and leave
it there, a hue a little further round on each beat (D1358, D1359, 2026-12-27,
lnorton89/strobe#470). Saved in presets. Forty reacting controls cost 0.8
microseconds a frame on the RX 580 desktop and none costs nothing. Verified there with
synthetic audio through the real window, and in both GL dialects on Mesa.
Left: a listen with real music, the remotes, a reaction per cue (U-35).

### Audio that follows the music and nothing else

**Audio that follows the music and nothing else (D1227 to D1233, 2026-12-23).** No
made-up beat with no input or in a quiet room; quiet parts stay quieter than the drop;
beats 17 ms sooner; the bar line learned from where sections begin; a stop before the
drop told from a new song; and settings for all of it, saved. Measured on one real track
and cuts of it besides the 24 generated ones. Left: more real music (P-01, P-02, M-05).

### A frequency window of one's own

**A frequency window of one's own (D1330 to D1332, 2026-12-24).** A sixth band
the operator sets over the live spectrum, or with five quick picks, for controls
to react to. No uniform changes. Its edges are saved, and can be mapped. Left:
real music, and the window in place of a scene's own bands (U-35).

### Windows listens to what the computer plays

**On Windows Strobe listens to what the computer plays unless another input is
chosen (D1340, 2026-12-23).**

## Scenes and the library

| Work | Date | Decisions |
|---|---|---|
| [Render scale and pinned scenes](#render-scale-and-pinned-scenes) | 2026-10-14 | [D280](../decisions/D280.md), [D1240](../decisions/D1240.md) |
| [Six heavy scenes made cheaper for the venue's Vega 3](#six-heavy-scenes-made-cheaper-for-the-venues-vega-3) | 2026-10-15 | [D310](../decisions/D310.md) |
| [Scene 18, Jester Totem, withdrawn](#scene-18-jester-totem-withdrawn) | 2026-10-28 | [D520](../decisions/D520.md), [D526](../decisions/D526.md) |
| [Import UX finished in code (I-02)](#import-ux-finished-in-code-i-02) | 2026-12-04 | [D712](../decisions/D712.md) |
| [Imports and make](#imports-and-make) | 2026-12-18 | [D935](../decisions/D935.md) to [D937](../decisions/D937.md) |
| [Library prepared behind a show, and a reset while preparing](#library-prepared-behind-a-show-and-a-reset-while-preparing) | 2026-12-20 | [D1115](../decisions/D1115.md) to [D1123](../decisions/D1123.md), [D1117](../decisions/D1117.md), [D1118](../decisions/D1118.md) |
| [The slowest library scenes, faster](#the-slowest-library-scenes-faster) | 2026-12-21 | [D1151](../decisions/D1151.md), [D1152](../decisions/D1152.md) |
| [The thumbnail pass no longer freezes the show](#the-thumbnail-pass-no-longer-freezes-the-show) | 2026-12-22 | [D1177](../decisions/D1177.md) |
| [A scene new to the machine no longer stops the show while the library is prepared](#a-scene-new-to-the-machine-no-longer-stops-the-show-while-the-library-is-prepared) | 2026-12-22 | [D1178](../decisions/D1178.md) |
| [New scenes behind a show, and a freeze with several](#new-scenes-behind-a-show-and-a-freeze-with-several) | 2026-12-23 | [D1210](../decisions/D1210.md), [D1211](../decisions/D1211.md) |

### Render scale and pinned scenes

**Render scale and pinned scenes (D280, D1240), run on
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

### Six heavy scenes made cheaper for the venue's Vega 3

**Six heavy scenes made cheaper for the venue's Vega 3 (2026-10-15, D310),
measured on the Vega 3 at 1080p (MINIPC.md Task M17, 2026-10-16): 04
21.0 → 10.7 ms, 05 25.6 → 10.0, 08 17.5 → 7.7, 13 16.0 → 8.5, 14 22.2 →
18.7, 16 15.5 → 14.9; 04 and 16 pixel-identical, the others visually the
same. 14 and 16 are still at or over the 16.7 ms budget there.** Exact culling or arithmetic in 04, 13, 14 and
16, and 05's warp fields, 08's lights and 13's broad noise drawn at reduced
size. The review put 14's layers and 16's noise back at full size, which
had changed their look. The llvmpipe ratios are in BENCHMARKS.md;
the Vega 3 numbers above are the real ones.

### Scene 18, Jester Totem, withdrawn

**Scene 18, Jester Totem (2026-10-28, D520): withdrawn 2026-10-30
(D526).** It is a friend's shader, not Strobe's to ship, so it is gone
from `scenes/` and the website.

### Import UX finished in code (I-02)

**I-02 import UX finished in code (2026-12-04, D712).** Several Shadertoy
exports dropped together, or a folder of them, import as one batch: none
played, one summary with each refusal's reason. An optional watched drop
folder (Settings > Library, off by default, polled) imports new exports
and lists new scene folders in place. The Import pane lists each shader's
result with its rendered thumbnail and the converter's diagnostics.
Left: a real OS drag on Windows and X11 by a person.

### Imports and make

**Imports and `make` (backlog I-10, I-14, I-16; D935-D937).** An import's
feedback buffers ask for Shadertoy's 32-bit floats and two targets, and
other buffers for neither (a "Half-float buffers" switch in the import pane
keeps them half for a slow machine; on the T480 the 32-bit feedback buffer costs 0.4 to 1.0 ms, 23 to 37%). An
import that reads `iMouse` gets Shadertoy's held position and click pulse
and a Mouse pad and Click toggle that drive it. `strobe-forge make` retries
three times only what cannot have been billed (429, 503, 529 or never
connected, D1168), prints and logs the tokens billed, stops at
`--max-tokens`, clamps `--rounds` to 8 and refuses a non-empty `--out`
without `--overwrite`.

### Library prepared behind a show, and a reset while preparing

**Library prepared behind a show, and a reset while preparing (2026-12-20, D1115 to D1123, #348 to #354, #358).** G-15: a scene prepared behind a playing scene is finished in steps (D1117), allocates its mip chains with zero levels (D1118), and is built with one-texel targets and finals that are made at full size when it is shown (D1119, D1121); its files, folder stamp and presets are read on a worker (D1122). On the T480 the worst gap behind a show with the library cold went 229.9 to 81.0 to 63.3 ms (warm 59.5 and 44.8; BENCHMARKS.md, `hardware/T480.md`). The two cold gaps of about 50 ms that were left are closed by #354 (D1123): a scene's source text is built once and on the read worker, its programs are looked up in the cache a few a frame, and the link helper hands back the binary it wrote; the worst gap is now 37.4 ms cold and 33.1 ms warm, with none over 100 ms, at the price of about 6 s more to prepare the library cold (51.5 s against 45.5 s; `hardware/T480.md`). Since D1131 a prepared scene's binaries are read on the read worker, and G-15 is Built: a T480 thumbnail-pass log is owed. R-22: a loss blames a scene only when one could have caused it, with several nobody is blamed and scenes are prepared one at a time (D1115, D1116), and a scene set aside after a lost context is said to be, not to have failed to compile or hung the GPU (D1120); driven on the RX 580 and the T480.

### The slowest library scenes, faster

**The slowest library scenes, faster (2026-12-21, D1151, D1152).** G-16: scenes
19 to 22 and 29 do their repeated work once (sines turned on by a fixed angle,
motes listed for each 2x2 block, open air marched once for each 4x4 block, the
fringe read from a strip). On an RX 580 at 1080p they take 0.63 to 0.86 of the old
time, and on the T480 0.51 to 0.78 (BENCHMARKS.md).

### The thumbnail pass no longer freezes the show

**The thumbnail pass no longer freezes the show (2026-12-22, D1177).** G-15: on
the T480 it froze the output for up to 35 s and reset the driver, because
steps were sized by a clock that does not see the GPU. Work behind a show
now waits until the GPU is done with the last step and is drawn in slices, the
browser's preview too. The T480 confirms it: no reset, and one or two gaps of
about 50 ms in a native pass. A thumbnail is made to a fixed piece of sound, so it no
longer depends on the moment.

### A scene new to the machine no longer stops the show while the library is prepared

**A scene new to the machine no longer stops the show while the library is prepared
(2026-12-22, D1178).** G-15: a driver may finish a program at its first draw, up to 1.4 s on
an RX 580, 203 stalls on a first run. Behind a show that draw now waits: on ANGLE until the driver
has had time to finish by itself, on such a native driver for a free output, and the link helper
makes it for the next start. A scene somebody asks for there still pays for it once. The T480 has
no gap over 50 ms on either while the library is prepared, nor on ANGLE in the thumbnails. The crash
monitor no longer waits for its notice to be dismissed.

### New scenes behind a show, and a freeze with several

**New scenes behind a show, and a freeze with several (2026-12-23, D1210, D1211, #434).** G-15, R-25: a
scene new to ANGLE is left alone long enough before its first draw, scenes somebody asks for are read on a
worker, and a freeze with several scenes at the graphics card costs none of them its cue. The T480 confirms it on a busy
computer: no gap over 100 ms on ANGLE or native, worst 63.1 ms (`hardware/T480.md`). A playlist of ten new
scenes takes 26.9 s to its first cue there, with the show running on.

## Editor, assistant and scene making

| Work | Date | Decisions |
|---|---|---|
| [One set of LLM clients for the forge and the app](#one-set-of-llm-clients-for-the-forge-and-the-app) | 2026-12-24 | [D1284](../decisions/D1284.md) to [D1286](../decisions/D1286.md) |
| [Pinned code in the Editor](#pinned-code-in-the-editor) | 2026-12-24 | [D1328](../decisions/D1328.md), [D1329](../decisions/D1329.md) |
| [The Editor assistant's engine](#the-editor-assistants-engine) | 2026-12-26 | [D1355](../decisions/D1355.md) |
| [The Editor assistant's chat panel](#the-editor-assistants-chat-panel) | 2026-12-27 | [D1360](../decisions/D1360.md) |

### One set of LLM clients for the forge and the app

**One set of LLM clients for the forge and the app (D1284 to D1286,
2026-12-24).** The forge's Anthropic, OpenAI and Google clients are now
`strobe-llm`, with streamed text to a callback, cancel, typed errors,
OpenRouter, Ollama and custom-server presets and model lists. The forge
behaves as before. Tested on Linux against loopback mock servers. Left: real
servers (I-07, I-17) and the app's chat panel that will use it.

### Pinned code in the Editor

**Pinned code in the Editor (D1328, D1329, U-39).** Several parts of a
scene's code can be pinned, by button or Ctrl+Shift+P, and the code has line
numbers. This is what the planned assistant will refer to. Verified headless
on Mesa only; not yet tried on Windows.

### The Editor assistant's engine

**The Editor assistant's engine (D1355, U-40, 2026-12-26).** A conversation
with a model on a worker thread, the prompts, a search-and-replace reply
format, and a proposal that changes the tabs only when accepted, with undo.
By tests with a scripted model; no real provider yet.

### The Editor assistant's chat panel

**The Editor assistant's chat panel (D1360, U-40, 2026-12-27).** A side tab
beside the code: pins go with a message, the reply streams, and its edits are
a diff to accept or discard, with Pause at its head. By tests with a scripted
model and headless pictures; not yet used in a real window or with a real
model.

## Drawing, recovery and speed

| Work | Date | Decisions |
|---|---|---|
| [Control frames without paints](#control-frames-without-paints) | 2026-10-15 | [D290](../decisions/D290.md), [D315](../decisions/D315.md) |
| [AMD native WGL renders black above about 160x90 offscreen](#amd-native-wgl-renders-black-above-about-160x90-offscreen) | 2026-10-16 | [D296](../decisions/D296.md), [D311](../decisions/D311.md) |
| [Renderer, the rest](#renderer-the-rest) | 2026-12-18 | [D961](../decisions/D961.md) to [D964](../decisions/D964.md) |
| [A hang while a scene plays, bars measured on generated music, and scene 29](#a-hang-while-a-scene-plays-bars-measured-on-generated-music-and-scene-29) | 2026-12-20 | [D1124](../decisions/D1124.md) to [D1127](../decisions/D1127.md) |
| [A GPU that stops without a word](#a-gpu-that-stops-without-a-word) | 2026-12-21 | [D1170](../decisions/D1170.md) |
| [Release review of what draws, for v0.7.0](#release-review-of-what-draws-for-v070) | 2026-12-22 | [D1188](../decisions/D1188.md), [D1189](../decisions/D1189.md) |
| [The release review's suspicions about what draws, each settled](#the-release-reviews-suspicions-about-what-draws-each-settled) | 2026-12-22 | [D1207](../decisions/D1207.md) to [D1209](../decisions/D1209.md) |
| [The three faults that review left in the backlog, fixed](#the-three-faults-that-review-left-in-the-backlog-fixed) | 2026-12-22 | [D1213](../decisions/D1213.md) to [D1216](../decisions/D1216.md) |
| [Palettes](#palettes) | 2026-12-24 | [D1270](../decisions/D1270.md) to [D1273](../decisions/D1273.md), [D1345](../decisions/D1345.md) to [D1347](../decisions/D1347.md) |

### Control frames without paints

**Control frames without paints (2026-10-15, D290), verified on the mini
PC (Task M5: takeover at 3.5 s, about 119 driven redraws a minute, the
playlist 14/14 at 60 fps); since D315 a covered control window that is not
streamed draws only every 5 s and runs its chores in between:** at the JaJa show the fullscreen output took every
`WM_PAINT`, so the control window ran 0 frames a minute and the playlist,
UI actions and desktop remote stopped with it (85a6b6e restarted only the
playlist). When a control redraw request goes unanswered for 250 ms and
4 loop passes, `about_to_wait` now runs the whole control frame itself, at
2 Hz (5 Hz with a desktop remote), until Windows paints it promptly again.

### AMD native WGL renders black above about 160x90 offscreen

**AMD native WGL renders black above about 160x90 offscreen (D296), fixed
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

### Renderer, the rest

**Renderer, the rest (2026-12-18, D961 to D964).** Pictures upload in bands
under a frame budget, the 1D audio textures update in place, a restart frees
its old targets before it allocates, the import clock steps by `dt`, and the
test card has a key (G-10, G-12, C-16, I-13, M-11). The frame-gap figure
is measured (G-10, #299: 13 ms banded against 40 ms on the RX 580; the T480
has a first-use stall in the bench only, none in the real app); `reallocate`'s test is in CI
(G-12 is Done). Left: the card on a real projector.

### A hang while a scene plays, bars measured on generated music, and scene 29

**A hang while a scene plays, bars measured on generated music, and scene 29 (2026-12-20 to 2026-12-21, D1124 to D1127, #356, #357, #359 to #361).** R-07, R-22: a lost context with nothing else in flight is the playing scene's in a playlist too (the first loss counts against it, a second or a guilty one quarantines it), the first cue waits (at most 5 s, `SETTLE_HOLD`) for the fences of what was prepared before it, and a scene set aside while it played says so (D1125); the T480 ran a real hang of a scene's 1x1 prime and carried on (one loss, the scene quarantined at it, a 1.95 s freeze, recovery 1057 ms), and a control window that takes 100 ms or more to show after a reset is logged by name, the 500 ms there being Windows' (D1127). P-01, P-02: `strobe-audio`'s `tests/ground_truth.rs` scores the beat, downbeat and event detectors on 24 generated tracks with known beats; the bar estimate now reads the bass's rise into a beat, not its level, and gives itself up when the grid loses the music and its tempo wanders (D1124): every house, ramp, mid-bar, noise and sidechain case is confident and right, none is confidently wrong. Real music is still unmeasured, and the three items the corpus left (backlog P-24 to P-26) are Done (D1128 to D1130), corrected by D1155, with P-27 open. The library has 29 scenes: 29-cymatic-macro, slow-motion macro of water shaken into standing waves, with five looks and a crossfade between them (D854, D1126).

### A GPU that stops without a word

**A GPU that stops without a word (2026-12-21, D1170).** R-07: with the output
window hidden, a real hang on the T480's native driver left the show dead for
good: no frame ran, and only a frame's end read the reset status. The event
loop now watches the GPU itself, takes 8 s without a finished frame as a loss,
and starts a replacement when no context can be rebuilt. Driven on the RX 580
with `STROBE_FAULT=stuck-gpu@N` and `silent-loss@N`; on the
T480 every real hang recovers (#403), and ten-minute runs with nothing wrong
raise no false alarm. A scene that hangs while it fades out is set aside and its
partner is not, and the operator is told of a recovery (#409, D1175). A
minimised output runs on as a hidden one does (#413, D1176).

### Release review of what draws, for v0.7.0

**Release review of what draws, for v0.7.0 (2026-12-22, D1188, D1189).** The 22 scenes of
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

### The release review's suspicions about what draws, each settled

**The release review's suspicions about what draws, each settled (2026-12-22, D1207 to D1209).**
A Shadertoy re-import no longer takes a folder a person named for the earlier import, so a
hand-made copy is never offered for replacing or replaced. `#include` opens again on a volume
that cannot resolve a path (some RAM disks and network drives), where v0.6.0 opened it. The
log says when the GPU was late with NDI pictures and when reopening a sender held a frame.
Refuted: a Spout sender that resizes between the connect and the read (Spout checks again
before it writes), stale NDI pictures while a receiver stays, and a 400,000-term expression
on the RX 580 (its own driver and ANGLE's three backends compile it; only Mesa falls over,
R-24). Measured and left: a preset save is 2.7 ms on an NVMe SSD (C-17). Not measurable
here: how long the NDI runtime takes to open a sender (M-14).

### The three faults that review left in the backlog, fixed

**The three faults that review left in the backlog, fixed (2026-12-22, D1213 to D1216).** No
disk can hold a frame for a preset: a save, delete or rename shows at once and its file is
written by a writer thread, in order, before any reload or the quit, with a failure reported
(C-17). No NDI runtime can hold one either: senders are opened and closed on a thread of
their own, the row says "Opening", and one switched off or renamed meanwhile is closed
unused (M-14). On Linux a statement that chains more than 2,000 operations is a load error
with its line, where Mesa's compiler used to be killed for memory from 8,000 (R-24). And a
mistyped command line no longer logs that it was a fullscreen launch: the log says the true
reason there is no box, and a person at a shell gets the box (D1216).

### Palettes

**Palettes (D1270 to D1273, D1345 to D1347, 2026-12-24).** The whole output in up to five
colours: ten built in, the operator's own, or five taken out of a picture.
A step of Strobe's own after Limit Colors, which is unchanged; off it costs
nothing. Presets and cues name one, Palette Amount maps and reacts like any
control, and `next_palette` steps through them. They fade with the picture, the
phone page chooses one, and their colours are changed in the picker, seen on
the output as they are. Left: timings on an old Intel GPU (U-37).

## Controllers, cameras and shared video

| Work | Date | Decisions |
|---|---|---|
| [NDI and Spout output](#ndi-and-spout-output) | 2026-11-26 | [D570](../decisions/D570.md) to [D573](../decisions/D573.md) |
| [Spout and NDI input behind syn_Media](#spout-and-ndi-input-behind-syn_media) | 2026-11-26 | [D575](../decisions/D575.md) |
| [Spout's library ships in the release zip](#spouts-library-ships-in-the-release-zip) | 2026-11-27 | [D576](../decisions/D576.md) |
| [Experimental VR output, built only on request](#experimental-vr-output-built-only-on-request) | 2026-11-29 | [D760](../decisions/D760.md) to [D762](../decisions/D762.md) |
| [Game controllers](#game-controllers) | 2026-12-23 | [D1320](../decisions/D1320.md) to [D1324](../decisions/D1324.md) |

### NDI and Spout output

**NDI and Spout output: built to the surveyed tools' feature set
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
second machine and the T480's frame cost; input is the next entry
(M-07, D575). A clean Spout feed, the
picture before the post stage and never blacked out, is a second sender
under its own name (D574). `strobe-bench --share` measures each path: at
1080p on the RX 580 the NDI path costs the frame 0.54 ms of CPU, against
5.8 ms for the first cut.

### Spout and NDI input behind syn_Media

**Spout and NDI input behind `syn_Media` (2026-11-26, D575, M-07).** The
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

### Spout's library ships in the release zip

**Spout's library ships in the release zip (2026-11-27, D576, v0.5.1).**
v0.5.0's Spout output and input asked people to install Spout, whose
installer does not provide the library, so Spout did not work for the
first customer to try it. `SpoutLibrary.dll` (2.007.018, static runtime)
is now pinned in `scripts/native-deps.json` beside ANGLE, packaged with
its licence, and checked by the package check through `--diagnose`.

### Experimental VR output, built only on request

**Experimental VR output, built only on request (2026-11-29, D760-D762,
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
- **Setup:** [VR.md](../VR.md) takes a Vive Pro from SteamVR to a running
  scene.

The headset paces the loop while its session runs, and no release
carries any of it. Tested headless and on the RTX 4080, and run on
the owner's Vive Pro under SteamVR (owner report, 2026-12-19). **Its
frame-rate and per-mode measurements are not yet taken** (backlog M-08).

### Game controllers

**Game controllers (D1320 to D1324, 2026-12-23).** Xbox, PlayStation and
Switch pads are a control source beside MIDI and OSC, learned the same way. A
stick pushes a control and leaves it where it is let go, or follows if asked;
a trigger follows; buttons do what MIDI pads do. A pad pulled out stops what it
was moving, and works again when it is back. Tested with a scripted pad.
Left: a real one, Linux, and use while another program is in front (P-31).

## Remote and website

| Work | Date | Decisions |
|---|---|---|
| [LAN remote v1](#lan-remote-v1) | 2026-10-13 | [D250](../decisions/D250.md) to [D254](../decisions/D254.md), [D468](../decisions/D468.md), [D469](../decisions/D469.md) |
| [Live performance feed](#live-performance-feed) | 2026-11-25 | [D567](../decisions/D567.md) |
| [Website batch 17](#website-batch-17) | 2026-12-18 | [D951](../decisions/D951.md) to [D953](../decisions/D953.md) |
| [Remote, the rest](#remote-the-rest) | 2026-12-18 | [D965](../decisions/D965.md) to [D967](../decisions/D967.md) |
| [The website's sandbox hears another tab](#the-websites-sandbox-hears-another-tab) | 2026-12-23 | [D1280](../decisions/D1280.md) |

### LAN remote v1

**LAN remote v1 (D250-D254), built, not yet on a phone:** an opt-in
listener in `strobe-remote` on its own threads, serving a one-file
controller page and a WebSocket with protocol v1; pairing by name with
desktop approval and no code (D468, D469); rotating per-client tokens kept as digests,
revocable; Host, Origin, size, rate, idle and slow-client limits with
adversarial tests over real sockets; drained by the app once a frame, with
"Remote on" and a Stop button in the title bar. Next: real Android and iOS
devices over Wi-Fi, the Windows firewall prompt and the T480 soak (L-08).
The page installs as a web app with a service worker (D517); it runs through the HTTPS proxy only, and real phones are still to be tested (L-07).

### Live performance feed

**Live performance feed (D567), built; cost measured only with a local watcher (L-10, 2026-12-19):** a desktop
controller asks for the host's frame timing and gets a sample a second,
counted as the minute `perf:` line counts, with no lease and no picture
stream. The desktop viewer draws it as a strip, and `strobe --watch-perf`
prints it and writes CSV with no window. On the T480, a watcher on the same
machine cost about 35% more late frames in the saturated minutes (one run per
arm); the light scenes were clean either way. Next: the same pair with the
watcher on another computer (L-10, L-11).

### Website batch 17

**Website batch 17 (2026-12-18, D951 to D953).** A shared link no longer
replaces the visitor's autosaved scene (W-06); a link and a stored scene are
bounded like an upload (W-05); the sandbox says when the engine stopped, holds
a scene that keeps losing the GPU or never finished compiling, and halves its
pixels when frames stay slow (W-07, W-10); a scene's script has no network and
the pages carry a content policy (W-08); the Worker, audio, title and deploy
loose ends (W-09). `wasm-opt` runs in CI through the pinned `binaryen` package. The Worker's
routes run in workerd under miniflare (#311, D1030). Still open: a
real-hardware check of the governor (W-10).

### Remote, the rest

**Remote, the rest (backlog L-18, L-20, L-22; D965-D967).** Revoke and
stop run off the frame, and a phone's tap tempo is timed on the phone's
clock. A preview write that times out drops the picture and keeps the
session (the half-written frame is finished before anything else). A
drawn session's thread sleeps until a frame is published or a message
arrives, a controller's input method (CJK) composes in the host's field
with its candidate list at the host's caret, and the font atlas is
mipmapped on a coarser screen; the controller's worker waits on a wake
too (10 wake-ups a second idle). Not done: the two-machine run, and splitting presets and favourites from the
library message.

### The website's sandbox hears another tab

**The website's sandbox hears another tab (D1280, 2026-12-23).** In Chrome and
Edge on a computer, `/play` takes the sound of a browser tab, so music playing
there moves the scene. The picture is stopped at once, and nothing leaves the
page. Not deployed. Left: the browser's own picker by hand (W-12).

## Platforms

| Work | Date | Decisions |
|---|---|---|
| [Linux support](#linux-support) | 2026-10-15 | [D295](../decisions/D295.md) |
| [The R-04 and R-09 review findings are fixed](#the-r-04-and-r-09-review-findings-are-fixed) | 2026-12-10 | [D810](../decisions/D810.md) to [D813](../decisions/D813.md) |
| [Linux output and application capture](#linux-output-and-application-capture) | 2026-12-27 | [D1363](../decisions/D1363.md) |

### Linux support

**Linux support (2026-10-15, D295), documented and built, not yet seen on
real Linux hardware:** the README has a Linux section (Debian and Ubuntu
packages verified on a clean Ubuntu 24.04, Fedora and Arch names from the
package databases, Wayland and X11, graphics, audio, WSL2), `flake.nix` gives
a dev shell, a software-GL shell and a wrapped package for x86_64 and
aarch64 Linux (built and run on x86_64 under Xvfb and Weston), and
COMPATIBILITY has the rows. Open, in STATUS_AUDIT's "P1: Linux": a real
Linux GPU, ALSA, PipeWire and PulseAudio capture, MIDI hardware, NixOS, and
WSL2 with WSLg on the AMD desktop.

### The R-04 and R-09 review findings are fixed

**The R-04 and R-09 review findings are fixed (2026-12-10, D810-D813).**
The native crash path asks for the dump first and sends its notes after,
allocating nothing; reports are renamed into place whole; reports carry
the pass being drawn; `package-check` and `rc` check a release against
its own tag; the lint lane, staging folders and scratch folders fail or
clean up instead of passing silently. Tested on Linux, including real
crashes; the Windows crash path waits for CI's Windows job and the next
`cargo xtask rc`.

### Linux output and application capture

**Linux output and application capture (D1363).** The audio picker lists
outputs and playing applications, from PipeWire or PulseAudio. A choice
follows the default output, and an application through restarts and from one
output to another; one that goes away is waited for in silence, never
swapped for a microphone. Tested against PipeWire 1.4.2 and PulseAudio 17.0
with pretend outputs. Real Linux sound hardware remains (R-08).

## Releases, reviews and machine runs

| Work | Date | Decisions |
|---|---|---|
| [v0.6.0 released](#v060-released) | 2026-12-11 |  |
| [After v0.6.0: the code work that needs no device](#after-v060-the-code-work-that-needs-no-device) | 2026-12-11 |  |
| [The 2026-12-18 review's batches are merged](#the-2026-12-18-reviews-batches-are-merged) | 2026-12-18 | [D881](../decisions/D881.md) to [D974](../decisions/D974.md) |
| [Docs, release hygiene and bench](#docs-release-hygiene-and-bench) | 2026-12-18 | [D932](../decisions/D932.md) to [D934](../decisions/D934.md) |
| [Status sweep](#status-sweep) | 2026-12-20 |  |
| [Fixes from a review of every part](#fixes-from-a-review-of-every-part) | 2026-12-21 | [D1141](../decisions/D1141.md) to [D1174](../decisions/D1174.md) |
| [The T480 on 2026-12-21](#the-t480-on-2026-12-21) | 2026-12-21 | [D1151](../decisions/D1151.md), [D1152](../decisions/D1152.md) |
| [Upgrading from v0.6.0, checked with v0.6.0's own files](#upgrading-from-v060-checked-with-v060s-own-files) | 2026-12-22 | [D1185](../decisions/D1185.md) to [D1187](../decisions/D1187.md) |
| [The T480 before v0.7.0](#the-t480-before-v070) | 2026-12-22 |  |
| [An update offers to bring your scenes along, and smaller losses closed](#an-update-offers-to-bring-your-scenes-along-and-smaller-losses-closed) | 2026-12-22 | [D1202](../decisions/D1202.md) to [D1204](../decisions/D1204.md) |
| [v0.7.1 released](#v071-released) | 2026-12-23 | [D1202](../decisions/D1202.md), [D1217](../decisions/D1217.md) |
| [Nightly builds](#nightly-builds) | 2026-12-27 | [D1370](../decisions/D1370.md) |

### v0.6.0 released

**v0.6.0 released (2026-12-11).** A review of the 74 commits since v0.5.1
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
([hardware/AMD.md](../hardware/AMD.md),
[hardware/MINIPC.md](../hardware/MINIPC.md)). Not run: a playlist
play-through, audio replug, fullscreen and back.

### After v0.6.0: the code work that needs no device

**After v0.6.0: the code work that needs no device (2026-12-11).**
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

### The 2026-12-18 review's batches are merged

**The 2026-12-18 review's batches are merged (#251 to #282, D881-D974).**
The full app and UI review
([reviews/REVIEW_2026-12-18.md](../reviews/REVIEW_2026-12-18.md)) listed 97
backlog items; 79 are Done and 18 In progress, with what is left written in
each entry ([IMPLEMENTATION_BACKLOG.md](../IMPLEMENTATION_BACKLOG.md), checked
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
[STATUS_AUDIT.md](../STATUS_AUDIT.md). The 2026-12-20 [sweep](#status-sweep) has what is
Done, Built and Open item by item; the staged deck's U-33 and U-34 are Done
(#298, D975 to D977).

### Docs, release hygiene and bench

**Docs, release hygiene and bench (2026-12-18, D932 to D934).** The user guide
describes the live preview and the self-reconnect and has a command-line
table; every crate README must have its gaps section; `docs/README.md`
indexes every document; the weekly job fails when the ANGLE pin is more than
six Chromium milestones behind (the pin is ANGLE built from Google's source at
M159 since #283 and #284, D972, D973) and the `v*` tag ruleset is applied
(ruleset 29959192, listed by `gh api`; the update notice is `strobe --check-for-updates`, #309);
`strobe-bench --floor` and `cargo xtask perfrun` measure where a slow
machine's time goes (R-19, G-16, D-08 to D-11).

### Status sweep

**Status sweep (2026-12-20).** Every backlog item that was not Done was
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

### Fixes from a review of every part

**Fixes from a review of every part (#377 to #410, D1141 to D1174,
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

### The T480 on 2026-12-21

**The T480 on 2026-12-21 (#392, #399).** A four-hour soak over 116 scenes ran
with no context lost and flat memory (backlog P-03), the frame's floor is 0.5
to 1.1 ms (G-16), and the five scenes of D1151 and D1152 are 20 to 49% faster
there (BENCHMARKS.md, `hardware/T480.md`).

### Upgrading from v0.6.0, checked with v0.6.0's own files

**Upgrading from v0.6.0, checked with v0.6.0's own files (2026-12-22, D1185 to D1187).** The
files v0.6.0 writes are a fixture (`crates/strobe-app/tests/fixtures/v0.6.0/`) and `upgrade.rs`
loads each with today's code: no setting, mapping, cue, preset, projector or paired phone is
lost. `show-control.json`, `projectors.json` and `remote-clients.json` no longer fail on a
byte-order mark, the paired phones survive a key from a newer Strobe, a newer Strobe's
`ui.toml` keeps its version number through a save, and a second Strobe on the machine is no
longer told the first one died. The user guide says how to move `user-scenes` and presets to a
new version's folder, and what going back to v0.6.0 costs.

### The T480 before v0.7.0

**The T480 before v0.7.0 (2026-12-22, 67b4886b).** Ninety minutes over our 29 scenes at 2560x1440
held 57.5 to 57.8 fps with every cue within 0.03 s and no error; a first start on an empty folder and one on
v0.6.0's files were clean (`hardware/T480.md`).

### An update offers to bring your scenes along, and smaller losses closed

**An update offers to bring your scenes along, and smaller losses closed (2026-12-22, D1202 to
D1204).** A new version started beside an older version's folder shows one notice with one
button and copies `user-scenes` and the presets on shipped scenes: copy only, nothing replaced,
links not followed, off the frame thread (`carryover`). The audio input chosen in Settings is
opened again at the next start. `ui.toml` and `show-control.json` saved as UTF-16 are read. A
close by Alt+F4, the taskbar or the system's title bar asks before unsaved Editor files or
playlist edits are lost. CONTRIBUTING says what to press when a release run is red only for a
macOS job that got no runner.

### v0.7.1 released

**v0.7.1 released (2026-12-23, 927d51f3).** It holds everything since v0.6.0. v0.7.0 was tagged and
staged but never published: pressing **Copy them here** in its archive copied nothing (D1202,
D1217), and the bugs known by then were fixed before the next build (#433 to #437). v0.7.1's own
archives passed `cargo xtask rc` on the RX 580 desktop and on the T480, and in the unpacked
program the copy offer, saving a preset, closing with unsaved edits, a lost context and the start
after a killed run each did what they say. Ten minutes fullscreen on the T480 played 30 cues on
time. The public download is the file that was tested, byte for byte. Its one known wording fault,
in the notice after a copy, is fixed on master (#439).

### Nightly builds

**Nightly builds (D1370, 2026-12-27).** A pre-release of `master`'s newest
commit that CI passed on, each night something that ships changed, with a list of
what changed since the last nightly and the last release, linked to pull requests
and commits. The changelog and release notes link theirs too. Built and tested
here with a stand-in for GitHub; the workflow has not run yet (R-26).

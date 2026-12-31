<div align="center">

<img src="assets/brand/banner.png" alt="Strobe, shader visualizer: the ribbon mark beside the wordmark">

**A fast VJ engine for audio-reactive GLSL scenes, in Rust on native OpenGL. The frame loop never allocates and never queries the driver.**

[![CI](https://github.com/lnorton89/strobe/actions/workflows/ci.yml/badge.svg)](https://github.com/lnorton89/strobe/actions/workflows/ci.yml)
&nbsp;[Release v0.7.1](https://github.com/lnorton89/strobe/releases/latest)
&nbsp;·&nbsp;[MIT + Commons Clause](LICENSE)
&nbsp;·&nbsp;[Browser sandbox](https://strobe.lnorton89.workers.dev)

[Docs](docs/README.md) · [Getting started](docs/GETTING_STARTED.md) · [User guide](docs/USER_GUIDE.md) · [Building](docs/BUILDING.md) · [Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Contributing](CONTRIBUTING.md)

<img src="docs/images/hero-reel.webp" width="720" alt="A twelve-second loop of six Strobe scenes cutting on the bar to a 120 BPM beat: a black hole with a glowing disc bent over its top, flowing rainbow ribbons, a glowing jellyfish, a paper-cut theatre that folds from night to day, a neon grid horizon with dancing level bars, and coloured ink curling through pale water.">

<sub>Six of the library's 30 scenes, rendered by `strobe-bench --sequence` on an AMD RX 580 through native OpenGL 3.3 at 1280x720 and the bench's synthetic 120 BPM track, cut on the bar. [More scenes](docs/FEATURES.md#scene-library).</sub>

</div>

Strobe plays Synesthesia's `.synScene` scenes (GLSL plus a JavaScript API)
unchanged, imports Shadertoy shaders from the page, and runs long
playlists on a projector or LED wall. It draws through native OpenGL 3.3
core, with ANGLE on Direct3D 11 for machines whose GL driver fails.
Source-available, Windows first, with Linux building and running too.

> **Status: for testing, not yet for production.** Windows is the target; Linux builds and runs;
> macOS does not. What is verified, and on which machine, is in [`STATUS_AUDIT.md`](docs/STATUS_AUDIT.md)
> and [Compatibility](#compatibility).

**On this page:** [Why Strobe](#why-strobe) · [Tour](#a-tour) · [Scene gallery](#scene-gallery) · [Write a scene](#write-a-scene-in-two-minutes) · [A frame](#what-happens-in-a-frame) · [Surviving a show](#how-it-survives-a-show) · [Performance](#performance) · [Engineering](#the-engineering) · [Synesthesia](#strobe-and-synesthesia) · [Quick start](#quick-start) · [New to VJing?](#new-to-vjing) · [FAQ](#faq) · [Licence](#licence-and-credits)

## Why Strobe

- **Native GL, not wgpu.** Scenes are GLSL handed straight to the driver's
  compiler, because naga's frontend rejects too much real Shadertoy and SSF
  code ([D1](docs/decisions/D1.md)). It needs only OpenGL 3.3 core.
- **Fast by design.** Shaders compile before they play, per-frame paths neither
  allocate nor query the driver, audio and control input run on their own threads,
  and adaptive resolution holds the frame rate when a scene is heavy. A raymarched
  1080p scene takes 3.2 ms on an RX 580 ([numbers](#performance)).
- **`.synScene` with its JS API.** Multi-pass scenes, every control type,
  images, cube maps, media, transitions and `script.js` (QuickJS, with an
  interrupt budget so a `while(true){}` cannot hang the show).
- **Shadertoy import.** A userscript posts a shader from its page; buffers
  A to D become passes and the audio channel is your live sound. Controls can
  be generated for scenes that have none.
- **Long playlists.** TOML you can write by hand or generate from scene tags;
  every scene is compiled before it plays, the next one warms up off screen,
  and the show resumes after a crash.
- **Show safety.** BLACKOUT always in the same place, the last good scene keeps
  playing if an edit fails to compile, a lost GL context is rebuilt, a frame-loop
  watchdog, and crashes leave a report and a minidump. After a GPU reset, ANGLE
  rebuilds on a fresh display (falling over to native if it cannot), and a frozen
  native show restarts without the scene that caused the reset
  ([D983](docs/decisions/D983.md), [D984](docs/decisions/D984.md)); tested with real
  resets on the RX 580 only.
- **A staged deck, and remotes.** Stage a scene and mix it over the running show;
  drive it from MIDI and OSC, or from a phone or another Strobe over the LAN
  (opt-in, trusted networks only).
- **VR, Spout and NDI.** An experimental OpenXR output (screen, dome, sphere,
  immersive; tried on one headset, a Vive Pro; built from source), and the finished picture
  shared by Spout and NDI.
- **A browser `/play`.** [Strobe's own player compiled to wasm](https://strobe.lnorton89.workers.dev),
  as a Shadertoy-style sandbox on WebGL2.

Strobe is an independent project: it is not made by, endorsed by or
affiliated with Synesthesia's makers, and it ships none of their scenes. How the
two compare, and where Synesthesia is ahead, is [further down](#strobe-and-synesthesia).

## A tour

Every picture below is the app's own `--screenshot` (1600x900, synthetic 120 BPM
audio, the library that ships in `scenes/`), `strobe-bench`, or the website. Each
section links the document that goes deeper.

### The library and the staged deck

![The Library with a scene staged: the strip under the cards has the staged picture, a fader at one half, Take and Eject, and the live picture in the side panel shows the mix](docs/images/tour/deck.jpg)

The rail on the left holds the views (Library, Controls, Import, Playlist, Editor,
Mappings, Diagnostics, Settings). The live picture stays in the side panel, and the
transport, **BLACKOUT** and the macro strip along the bottom, whatever view is up.

Click a card in the Library and the scene plays (it says PREPARING while it compiles,
and if it fails the scene that was playing carries on, with the reason on the card).
Clicked the wrong one? **Back**, beside Next, loads the scene before with its controls.
*Preview without loading* does something else: it **stages** the scene. A strip appears
under every view with a LIVE-to-STAGED fader, a blend mode, a **Take** and an
**Eject**, and the controls pane can point at the staged scene. The picture above is
that fader at one half, `09-sdf-cathedral` live and `15-neon-ribbon-flow` staged,
mixed with the blend a manual change uses. Over a running playlist the mix holds the
staged scene while the playlist keeps running underneath
([D974](docs/decisions/D974.md), [D975](docs/decisions/D975.md),
[D977](docs/decisions/D977.md)). It is a cued next scene rather than an A/B deck: there
is no second always-on renderer, and the staged slot is the same preview session the
browser uses. The mode is Mix, or Screen, Add, Multiply or Mask, which lay the staged
scene over the live one instead ([D1325](docs/decisions/D1325.md),
[D1326](docs/decisions/D1326.md)):

![The live scene alone, then Mix, Screen, Add, Multiply and Mask with the staged scene](docs/images/deck-modes/modes.jpg)

> **In Synesthesia** ([FAQ](https://app.synesthesia.live/docs/faq/), checked 2026-12-19): a scene change is a crossfade or a fade to
> black, chosen in Settings, with a mix duration. **In Strobe:** those two, a cut
> and your own GLSL, plus a staged scene on a fader you can hold at any mix over a
> running playlist, with the controls pane pointed at it to set it up before it goes
> out ([D976](docs/decisions/D976.md)).

### Playlists and transitions

![The Playlist pane with the example lobby playlist running: eleven cues in three sections, minute and bar lengths, crossfades, fade-through-black and a cut, and the live picture beside it](docs/images/tour/playlist.jpg)

A playlist is a TOML file, and a cue that names only a scene is complete: its
duration, how it advances and its transition come from its section, then from the
playlist's `[defaults]`. A cue can still override any of it, set controls
(`overrides`), recall a preset, or advance on a timer, on a drop in the audio, or
by hand. Durations are seconds or **bars**, so a cut lands on the bar:

```toml
name = "Example: lobby, weekday"
loop_mode = "loop"
anchor = "09:00"                       # the wall-clock time the show starts

[defaults]
duration = "3m"
transition = { kind = "crossfade", duration = "4s" }

[[sections]]
name = "Morning"
defaults = { duration = "rand(2m, 4m)" }          # seeded, so the preview is exact
cues = [
  { scene = "01-aurora-gradient" },
  { scene = "04-voronoi-glass", overrides = { density = 0.4, edge = 0.7 } },
  { scene = "09-sdf-cathedral", duration = "64 bars", transition = { kind = "cut" } },
]
```

That is [`playlists/example.toml`](playlists/example.toml), trimmed. The picture runs the whole file with its `anchor` line removed, so it starts at once. Transitions are a
cut, a crossfade, fade-through-black, or **your own GLSL** (the
[transition demo](playlists/transition-demo.toml) wipes with
[`wipe.glsl`](playlists/transitions/wipe.glsl)); a cue whose scene will not compile is
skipped with a line in the log. The countdown at the bottom right counts down with a
minus sign (`-02:16`), and counts up with a plus when a cue has no length. The **Generate**
card builds a section from scene `TAGS`, a length and a transition with a seed.
Before a show starts every scene in it is compiled, the next one warms up off
screen, and `resume.toml` puts a closed show back where it was (`--no-resume`
starts from the top). The anchor holds the show until a time of day, so a lobby
loop starts itself at 09:00.

> **In Synesthesia:** playlists launch scene and preset pairs with a countdown per entry ([1.16 changelog](https://www.synesthesia.live/public-release/changelog/1.16.3.3.html)),
> and OSC steps them ([OSC manual](https://app.synesthesia.live/docs/manual/osc.html), checked 2026-12-19).
> **In Strobe:** the playlist is a text file whose settings inherit down playlist,
> section and cue, durations can be bar counts, a generator builds sections from
> tags, and a playlist can be anchored to a time of day.

### Controls, macros, MIDI and OSC

![The Controls view for Electric Bloom: grouped sliders, the output controls, presets, and the macro strip along the bottom](docs/images/tour/controls.jpg)

Every control type in the format is there: sliders, knobs, colours, toggles, XY
pads, buttons and counters, with smoothing, speed and bangs. Click to type a
number, double-click to reset, right-click a name to pin it as a **macro** on the
strip at the bottom, or to make it **react** to the music: to a band, a beat, a
drop or an LFO, with attack, release and amount. Under the scene's own controls are the **output controls**
(master, colour, mirrors, Limit Colors), which carry from scene to scene. Presets
save a look under a name; eight **fav slots** recall a scene with its look.

![The Mappings view: add a mapping, macros, the activity monitor and the OSC switch](docs/images/tour/mappings.jpg)

**Mappings** drives all of it from hardware. *Add*, then move a fader, press a
pad or send an OSC message and it binds (*Learn*), with soft takeover so a fader
that is out of place does not jump the value, and curves. OSC input is off until
you switch it on, listens on loopback unless you allow every interface (it has no
password, and the pane says so), and has Synesthesia's address forms as aliases.
OSC feedback goes the other way so TouchOSC or motorised faders follow the show,
and MIDI feedback can light LED rings and pads. Mappings, macros and keys live in
one plain file, `show-control.json`. Every shortcut can be rebound in
Settings > Shortcuts, and **Ctrl+K** opens a command palette with every command,
pane, scene and preset by name.

Not yet verified: no MIDI controller has been used with the app (backlog
[P-04](docs/IMPLEMENTATION_BACKLOG.md)); the MIDI path is tested from recorded
bytes, and learn is checked through OSC only.

> **In Synesthesia:** MIDI is mappable with output to LED rings and a pickup mode
> ([MIDI & OSC FAQ](https://app.synesthesia.live/docs/faq/midi_osc.html), checked 2026-12-19), and OSC needs the Pro licence ([licence FAQ](https://app.synesthesia.live/docs/faq/license.html)).
> Settings move between machines as a whole showfile backup ([1.16 changelog](https://www.synesthesia.live/public-release/changelog/1.16.3.3.html)).
> **In Strobe:** the same feedback and soft takeover, OSC in the one build, and
> mappings in one plain JSON file, `show-control.json`, that you can read, edit, diff
> and copy on its own.

### Generated controls

Plenty of scenes, Shadertoy imports above all, have no controls. **Generate
controls** finds the numbers that shape a scene (colours, scales, speeds, loop
counts), rewrites them to uniforms, renders the scene to score each one, and keeps
only the ones that measurably change the picture. It runs in a worker process
while the show keeps playing. You review the sliders, keep the ones you like, and
save them into the scene (the files they replace are backed up first) or into a
copy. It also runs in the browser sandbox. A scripted scene is measured with its
script running, and a scene it cannot measure is reported as that, rather than as
"no controls" ([D995](docs/decisions/D995.md)).

### Shadertoy import

![The Import pane: a Shadertoy URL or id, a file, and the browser userscript switch](docs/images/tour/import.jpg)

Paste a Shadertoy URL or id (fetched with your API key), pick an exported `.json`,
drop a file or a folder of them anywhere on the window, or use the **Send to
Strobe** userscript, which posts the shader from its page to a listener on
`127.0.0.1` (off until you switch it on). The result is an ordinary scene folder:
buffers A to D become passes, the audio channel is your live sound, pictures are
fetched and cached, and the source, author and licence are kept in the folder.
A generated control group adds speed, audio-driven time, a bass flash, zoom and
hue. Most Shadertoy shaders are CC BY-NC-SA by default, so check the licence
before showing one in a paid setting.

Honest limit: live import from Shadertoy's site is not yet verified end to end;
the converter is tested against exported JSON. See
[COMPATIBILITY.md](docs/COMPATIBILITY.md).

> **In Synesthesia:** a Shadertoy URL pasted into the Import tab is converted ([FAQ](https://app.synesthesia.live/docs/faq/), checked 2026-12-19);
> since 1.24, audio channels are approximated with its spectrum texture, cubemaps work
> and volume textures become noise ([1.24 changelog](https://www.synesthesia.live/public-release/windows/changelog/1.24.0.142.html)).
> **In Strobe:** the shader is sent from its own page by a userscript, buffers A to D
> become passes, the audio channel is your live sound, and the source and licence are
> kept in the folder. Both are conversions, and both warn that some shaders need edits.

### The scene editor

Covered in [Write a scene](#write-a-scene-in-two-minutes) below: the Editor view,
**Save and reload**, and the guarantee that a broken edit leaves the last good scene
playing.

### Remotes

**From a phone.** Settings > Remote > *Let others connect* serves a small web page
from Strobe itself: no app, no account, no internet. The phone names itself and
**you approve it on the laptop**, no code to type. Tabs: *Show* (a live picture,
current and next scene, Next, Previous, Hold, Restart, +30 s, Skip section, Tap,
Blackout), *Cues*, *Scenes* (the library as pictures), *Pads* (fav slots, macros,
presets), *Mix* (master, brightness, reactivity, audio speed, tempo) and *Stats*.
**From another Strobe:** desktops with remote control on find each other; the
host approves or denies, and a venue **trust file** lets a laptop drive the show
machine and reconnect by itself. It is off until you switch it on, for trusted
networks only (it refuses a public address and runs without HTTPS unless you put
your own proxy in front), and it has not yet been tried on real phones. The
guide is in [USER_GUIDE.md](docs/USER_GUIDE.md#remote-control-from-a-phone).

> **In Synesthesia:** the documentation describes control from outside through MIDI and
> OSC ([manual](https://app.synesthesia.live/docs/manual/osc.html), checked 2026-12-19). **In Strobe:**
> MIDI and OSC too, plus a phone page and desktop-to-desktop control that you approve on
> the laptop, and `--watch-perf` to watch a show machine's frame rate.

### Outputs

![Settings > Output: the output window, monitor, manual change and blackout fade, and sharing](docs/images/tour/output.jpg)

The output window starts hidden; **F11** or *Show output* puts it fullscreen on
the projector, or `--fullscreen --output-monitor 2` does it at launch for a venue
autostart. *Manual change* (a cut by default) and a **blackout fade** are
settings, and a failed Spout or NDI sender is reopened rather than ending the show.

- **Spout** (Windows) and **NDI** share the finished picture with Resolume, OBS,
  TouchDesigner or MadMapper, at the size you choose, and Strobe can take their
  senders back in as a scene's `syn_Media`. A **clean feed** (before the look and
  mirrors, never blacked out) can go out beside it. An NDI stream can carry the sound
  Strobe hears too, from a switch that is off until you turn it on. NDI needs the NDI 6
  runtime.
- **VR.** `--vr screen|dome|sphere|immersive` through OpenXR: the picture on a curved
  screen, over you as a dome, all round you, or, for the five scenes written for
  it, drawn per eye from where each eye is. It is experimental, built from source
  with the `vr` feature, and has been tried on one headset, a Vive Pro under SteamVR, and
  no other, and the 90 Hz measurements are not yet taken ([VR.md](docs/VR.md)).
  *Settings > VR* keeps the choices and says whether the loader and the
  headset are found; the flags win for one run.
- **Projector power.** PJLink with a Panasonic NTCONTROL fallback from
  Settings > Projectors, a phone page with a token, and a `pj` command, never
  sending a command mid-transition and waiting out a lamp's warm-up.
- **A test card** on **Ctrl+T** (or an OSC command or a pad): a grid, coloured
  corner marks so a flip shows at once, 16:9 and 4:3 frames, a sixteen-step grey
  ramp and a moving bar so a frozen feed shows. It goes over the final picture and
  the Spout and NDI shows, and is not in the preview, the phone's picture or VR
  ([D964](docs/decisions/D964.md)). Not yet seen on a real projector.

> **In Synesthesia:** Spout and Syphon output come with Standard, NDI and OSC with Pro
> ([licence FAQ](https://app.synesthesia.live/docs/faq/license.html), checked 2026-12-19); its site says video goes to and from other software
> ([features](https://synesthesia.live/features)). **In Strobe:** Spout and NDI, in and
> out, are in the one build, with a clean feed beside the show picture, projector power
> and a test card.

### The browser sandbox

![The sandbox on the website: the Electric Bloom scene open in a code editor beside the live picture and its controls](docs/images/tour/sandbox.jpg)

[`/play`](https://strobe.lnorton89.workers.dev/play) runs Strobe's own scene player as
WebAssembly on WebGL2, with no server and nothing to install. Open any library
scene, edit `main.glsl` and `scene.json` with errors on their lines (it recompiles
as you type and keeps the last good picture), play it to a test track, your
microphone, a file or the music in another tab (Chrome and Edge), use `script.js` in a Web Worker, generate controls, and
share a short link or export a `.synScene` zip. *From image* makes a scene from a
picture. It is the quickest way to try a shader without installing anything.

## Scene gallery

Thirty original scenes ship in [`scenes/`](scenes/), each a folder you can
open. The stills are real renders on an RX 580 (Aether of Escha's on an RX
6600). Of the numbered library, the first ten are a ladder of GPU load; the rest are
a script demo, show pieces and scenes made for VR.

| Showpieces | |
|---|---|
| ![A black hole with a glowing disc bent over its top](docs/images/gallery/26-event-horizon-groove.jpg)<br>**[Event Horizon](scenes/26-event-horizon.synScene/main.glsl)**<br>A black hole with every light ray bent on its way to you. The disc burns brighter with the bass, and the drop fires its jets. | ![A glowing jellyfish with a swarm around it](docs/images/gallery/27-leviathan-drop.jpg)<br>**[Leviathan](scenes/27-leviathan.synScene/main.glsl)**<br>A jellyfish that swims on the kick. The drop sends a pressure wave through the swarm and lights it in turn. |
| ![Glowing ink curling on black](docs/images/gallery/ink-bloom-drop.jpg)<br>**[Ink Bloom](scenes/25-ink-bloom.synScene/main.glsl)**<br>Ink in clear water, simulated as a fluid. The drop flips the water to black and sets the ink glowing. | ![A paper-cut city on a toy stage](docs/images/gallery/paper-theatre-city.jpg)<br>**[Paper Theatre](scenes/28-paper-theatre.synScene/main.glsl)**<br>A toy theatre of cut card. The set folds flat and pops up again as a forest, a city, a sea or a desert. |
| ![Mirror-metal blobs merging in a bright studio](docs/images/gallery/23-liquid-chrome-groove.jpg)<br>**[Liquid Chrome](scenes/23-liquid-chrome.synScene/main.glsl)**<br>Blobs of mercury that merge and part in a photo studio, reflecting softboxes and black flags. The drop slams them into one mirror sphere, holds it, then bursts it. | ![A rainy night street seen through a wet window](docs/images/gallery/24-midnight-rain-hang.jpg)<br>**[Midnight Rain](scenes/24-midnight-rain.synScene/main.glsl)**<br>A wet window on a night street, each drop a small upside-down lens. The drop is a rack focus: the lens pulls to the sharp wet city, then slams back in a burst of bokeh and a sheet of runners. |
| ![Black water with thick banded rainbow strokes along its ridges, one sharp band and soft colour discs either side](docs/images/gallery/cymatic-macro-rainbow.jpg)<br>**[Cymatic Macro](scenes/29-cymatic-macro.synScene/main.glsl)**<br>Slow-motion macro of water shaken into a standing wave under split light: black glossy liquid, thick banded rainbow strokes, one sharp band and soft bokeh either side. Five looks to pick from (ripples, rings, cells, flooded bands, streaks), and Splash raises a droplet on a stalk. | ![Folds of silver fluid in relief, with mint and violet light, round a dark centre](docs/images/gallery/30-aether-of-escha.jpg)<br>**[Aether of Escha](scenes/30-aether-of-escha.synScene/main.glsl)**<br>Silver-mint aether from Sol-lux's game ESCHA. A swirl draws it into threads that stand up as solid relief while you fly in, each kick drops in a new blob, and each bass hit turns the colours one step round the wheel. The Mirror control folds it into a kaleidoscope. |

The rest of the library:

| | | |
|---|---|---|
| ![](docs/images/gallery/01-aurora-gradient.jpg)<br>**[Aurora Gradient](scenes/01-aurora-gradient.synScene/main.glsl)**<br>Drifting colour bands, a horizon that swells on the kick. Tier 1. | ![](docs/images/gallery/02-plasma-pulse.jpg)<br>**[Plasma Pulse](scenes/02-plasma-pulse.synScene/main.glsl)**<br>Interference plasma that breathes with the mids. Tier 1. | ![](docs/images/gallery/03-kaleido-tunnel.jpg)<br>**[Kaleido Tunnel](scenes/03-kaleido-tunnel.synScene/main.glsl)**<br>A mirrored polar tunnel that lurches on the kick. Tier 2. |
| ![](docs/images/gallery/04-voronoi-glass.jpg)<br>**[Voronoi Glass](scenes/04-voronoi-glass.synScene/main.glsl)**<br>Stained glass whose panes drift in colour with the mids, tilted in perspective. Tier 2. | ![](docs/images/gallery/05-domain-warp.jpg)<br>**[Domain Warp](scenes/05-domain-warp.synScene/main.glsl)**<br>Three layers of fractal noise warping each other: marbled smoke. Tier 3. | ![](docs/images/gallery/06-feedback-trails.jpg)<br>**[Feedback Trails](scenes/06-feedback-trails.synScene/main.glsl)**<br>Shapes stamped on the beat smear through a feedback loop. Tier 2. |
| ![](docs/images/gallery/07-reaction-diffusion.jpg)<br>**[Reaction Diffusion](scenes/07-reaction-diffusion.synScene/main.glsl)**<br>Gray-Scott coral grown in five passes of float buffers; the kick seeds growth. Tier 3. | ![](docs/images/gallery/08-bloom-orbs.jpg)<br>**[Bloom Orbs](scenes/08-bloom-orbs.synScene/main.glsl)**<br>Orbiting lights through a separable bloom. Tier 2. | ![](docs/images/gallery/09-sdf-cathedral.jpg)<br>**[SDF Cathedral](scenes/09-sdf-cathedral.synScene/main.glsl)**<br>A raymarched nave with soft shadows and occlusion; the camera surges on the kick. Tier 4. |
| ![](docs/images/gallery/10-volume-clouds.jpg)<br>**[Volume Clouds](scenes/10-volume-clouds.synScene/main.glsl)**<br>Low over a sunset cloud deck, marched through 3D noise. The heaviest scene. Tier 5. | ![](docs/images/gallery/11-script-orbits.jpg)<br>**[Script Orbits](scenes/11-script-orbits.synScene/script.js)**<br>Four orbs on springs, pushed around by a `script.js` physics loop. | ![](docs/images/gallery/12-silicon-atlas.jpg)<br>**[Silicon Atlas](scenes/12-silicon-atlas.synScene/main.glsl)**<br>An animated, fictional flagship GPU board, with no buffers or textures. |
| ![](docs/images/gallery/13-chromatic-rise.jpg)<br>**[Chromatic Rise](scenes/13-chromatic-rise.synScene/main.glsl)**<br>Paint dragged through a feedback loop into combed, embossed striations. | ![](docs/images/gallery/14-electric-bloom.jpg)<br>**[Electric Bloom](scenes/14-electric-bloom.synScene/main.glsl)**<br>A garden of glowing flowers in three depth layers; bass opens the blooms. | ![](docs/images/gallery/15-neon-ribbon-flow.jpg)<br>**[Neon Ribbon Flow](scenes/15-neon-ribbon-flow.synScene/main.glsl)**<br>Translucent neon ribbons that twist and cross, with iridescent cross-sections. |
| ![](docs/images/gallery/16-acid-mirror.jpg)<br>**[Acid Mirror](scenes/16-acid-mirror.synScene/main.glsl)**<br>Bilateral liquid paint: a feedback buffer, a mirror, glossy enamel. | ![](docs/images/gallery/17-blacklight-carpet.jpg)<br>**[Blacklight Carpet](scenes/17-blacklight-carpet.synScene/main.glsl)**<br>Fluorescent confetti, rings and streamers on black pile. | ![](docs/images/gallery/18-vr-neon-horizon.jpg)<br>**[Neon Horizon (VR)](scenes/18-vr-neon-horizon.synScene/main.glsl)**<br>A neon grid under a striped sun, ringed by 64 spectrum bars. |
| ![](docs/images/gallery/19-vr-orbital-nebula.jpg)<br>**[Orbital Nebula (VR)](scenes/19-vr-orbital-nebula.synScene/main.glsl)**<br>Motes of light within reach, a ringed gas giant and a nebula. | ![](docs/images/gallery/20-vr-gyroid-temple.jpg)<br>**[Gyroid Temple (VR)](scenes/20-vr-gyroid-temple.synScene/main.glsl)**<br>A chamber in an endless gyroid lattice; each bass hit sends out a ring of light. | ![](docs/images/gallery/21-vr-laser-hall.jpg)<br>**[Laser Hall (VR)](scenes/21-vr-laser-hall.synScene/main.glsl)**<br>A ring of laser emitters whose beams sweep, fan and close into a tunnel. |
| ![](docs/images/gallery/22-vr-aurora-fjord.jpg)<br>**[Aurora Fjord (VR)](scenes/22-vr-aurora-fjord.synScene/main.glsl)**<br>Still water under a sky-wide aurora, ringed by mountains. | | |

The VR scenes play on a flat screen too, through a forward camera that drifts round.
The five VR scenes never flash or strobe.

**Adding to the gallery.** A scene is a folder in `scenes/`. Render its still with
`cargo xtask bench -- --size 1920x1080 --filter <scene>`, shrink the PNG from
`target/bench/` to a 480x270 JPEG in `docs/images/gallery/`, and add one cell to
the table above: a picture, a link to the source, and a line. The benchmark ladder
and the corpus gate pick the scene up from the folder by themselves.

## Write a scene in two minutes

A scene is a folder with two files. This one is complete and lives in
[`docs/examples/ripple-bloom.synScene`](docs/examples/ripple-bloom.synScene).

`scene.json` names it and declares the controls:

```json
{
  "TITLE": "Ripple Bloom",
  "CREDIT": "Strobe",
  "DESCRIPTION": "Neon rings that fold into six petals and surge on the bass.",
  "CONTROLS": [
    { "NAME": "rings", "TYPE": "slider", "MIN": 2.0, "MAX": 20.0, "DEFAULT": 7.0, "UI_GROUP": "shape" },
    { "NAME": "spin", "TYPE": "slider smooth", "MIN": -2.0, "MAX": 2.0, "DEFAULT": 0.3, "UI_GROUP": "motion" },
    { "NAME": "kick", "TYPE": "knob smooth", "MIN": 0.0, "MAX": 2.0, "DEFAULT": 1.0, "PARAMS": 0.1, "UI_GROUP": "audio" },
    { "NAME": "tint", "TYPE": "slider", "MIN": 0.0, "MAX": 1.0, "DEFAULT": 0.55, "UI_GROUP": "colour" }
  ],
  "TAGS": ["2d", "colorful", "light"]
}
```

`main.glsl` is one function. Each control becomes a uniform of its own name, and the
audio arrives as `syn_*` uniforms:

```glsl
// Ripple Bloom: rings that fold into six petals and surge on the bass.

vec4 renderMain(void) {
    vec2 p = _uvc;                                   // centred, aspect-correct
    float r = length(p);
    float a = atan(p.y, p.x) + TIME * spin;
    float petal = abs(fract(a * 6.0 / 6.28318) - 0.5) * 2.0;

    float wave = r * rings - TIME * 0.25 - syn_BassLevel * kick * 0.5;
    float d = abs(fract(wave + petal * 0.5) - 0.5);
    float line = 0.012 / (d + 0.012);                // thin neon line

    vec3 col = _palette(r * 0.6 + tint + TIME * 0.05,
        vec3(0.5), vec3(0.5), vec3(1.0), vec3(0.0, 0.33, 0.67));
    col *= line * smoothstep(1.4, 0.1, r) * (0.6 + syn_BassLevel * kick);
    return vec4(col, 1.0);
}
```

![Ripple Bloom: neon rings folded into six petals, orange at the centre to violet at the edge](docs/images/tour/ripple-bloom.jpg)

**Run it.** Point Strobe at the folder that holds it (any folder of `.synScene`
folders works, and `--library` takes one):

```bash
strobe --library docs/examples --scene ripple
```

**Change it live.** The Editor view opens `main.glsl` and `scene.json` beside the
preview, and its state says Ready, Unsaved changes or Error:

![The Editor view with Ripple Bloom's main.glsl beside the live preview and the scene's controls](docs/images/tour/editor.jpg)

*Save* writes the files and the show keeps what it has; **Save and reload** writes
them and loads the scene again with its new code. If the shader will not compile,
the scene that was playing carries on; if `scene.json` would not load, nothing is
written and the error has a button to its line and column. Edit the files in any
other editor and use the Library's rescan button to pick the change up. In the
browser sandbox the same scene recompiles as you type. Add `script.js` for a
physics loop or a state machine (`setup`, `update`, `setUniform`, `setControl`),
more entries to `PASSES` for feedback and blurs, and `IMAGES` or `MEDIA` for
pictures. The format is Synesthesia's SSF, so its public docs apply; where Strobe
differs, [COMPATIBILITY.md](docs/COMPATIBILITY.md) says how.

## What happens in a frame

![How Strobe makes a frame: scene folders, show control and audio feed one event-loop thread that owns the GPU; it compiles scenes before they play, then each frame drains input, ticks the playlist clock, advances and renders the scenes, and mixes them for the output and control windows](docs/images/architecture.svg)

**Sound in.** A capture thread reads the input device (or, on Windows, an output
device as loopback) through `cpal` into a lock-free queue. `strobe-audio` runs a
2048-point FFT at a hop of 512 and gives four bands (bass, mid, mid-high, high)
their levels, hits and presence, a tempo estimate between 50 and 220 BPM, beat and
bar timing, breakdown and drop events, and the `syn_Spectrum` and `syn_LevelTrail`
textures. It does no I/O and has no clock, so tests feed it synthetic signals. With
no device it serves silence and retries every two seconds, and the title bar says
so.

**One thread owns the GPU.** Audio, MIDI, OSC, OSC feedback, the import listener,
the remote and its discovery, webcams, file dialogs, file saving and the crash
monitor run on workers and only hand values to the frame thread through bounded
queues it never waits on. Each output frame, in order:

1. Drain MIDI and OSC into the control banks and commands, and queue feedback for
   what changed.
2. Advance the playlist clock: start cues, warm up the next scene, run transitions.
3. For each live scene: read its audio, run its script, tick its controls, render
   its passes (one compiled program per pass, `PASSINDEX` a compile-time constant).
4. Mix the outgoing and incoming scenes while a transition (or the staged fader) runs.
5. Apply the meta stage (master, colour, mirrors, Limit Colors), skipped entirely
   when every value is neutral.
6. Present to the output window, which is the only vsynced swap.
7. Read the GPU timer of an earlier frame and let adaptive resolution move the
   render scale.

The control window redraws at 30 Hz in its own event, never inside the output
frame. Nothing compiles while a show plays, because playlists compile every scene
first, and on a driver that links on the frame thread the launch prerender waits
until no scene is playing ([D994](docs/decisions/D994.md)). Once a minute a `perf:`
log line records frame rate, late frames, GPU time and the control window's cost.
The step-by-step walk-through, with the code that does each step, is
[ARCHITECTURE.md](docs/ARCHITECTURE.md#a-frame).

## How it survives a show

The output is on a projector, so the engine is written to carry on. Each of these is
a decision with its reasons, and most have a test behind them.

- **A scene that fails to compile never replaces the one that is playing.** The
  card says why, and the Editor keeps the last good scene up through a broken edit.
- **A script cannot freeze the frame.** QuickJS runs under a 4 ms per-frame budget
  and a 64 MiB heap: a `while(true){}` is interrupted and the scene keeps rendering,
  and three faulted frames in a row disable the script.
- **BLACKOUT** is one key (**B**), one button in the same place in every view, an
  OSC command and a pad, with an optional fade. It shows in the title bar, and a
  playlist keeps its place, hold and +30 s across a blackout and a restart. A
  **Close**, a hand load and an import ask before they end a show.
- **A lost GL context is rebuilt.** Three failed frames or any reset report mean a
  rebuild; a second native rebuild inside a minute, or a failed one, means ANGLE (with
  `--gl auto`) ([D66](docs/decisions/D66.md)). On the T480's UHD 620 the drill that
  injects the fault recovered the output on native in 181 ms with the scene reloaded,
  and a second fault fell over to ANGLE, recovered in 171 ms.
- **A GPU reset is recovered on both backends.** On the RX 580 the scene `tdr_long`
  holds the GPU past Windows' two-second timeout, which logs a real event 4101. Before
  the fix, ANGLE on Direct3D 11 tried four rebuilds inside one millisecond, gave up and
  the app stopped, and native WGL (the driver refused a robust context) blocked its
  main thread inside the driver until it was killed. Now ANGLE terminates the dead
  display, pauses between tries and rebuilds on a fresh one: reported at 4.8 s,
  recovered in 412 ms. On native, a watchdog sees the stall, confirms the reset in the
  Windows event log and starts a replacement Strobe about 15 s after the reset
  (restart at 20.3 s into the run) that is told which scene froze and skips it. With the
  scene on the command line the replacement loaded the next scene in 0.37 s; in a
  playlist it skipped the cue and started the next one 0.38 s after launch. It restarts
  up to three times ([D983](docs/decisions/D983.md), [D984](docs/decisions/D984.md),
  [AMD.md](docs/hardware/AMD.md)). Not verified: a reset on the T480, and a freeze
  that is not a reset.
- **A frozen frame loop is told.** A watchdog notices a stalled loop, and after ten
  seconds without a frame writes a report and a minidump of the live process; a
  monitor process tells an exit with no report from a clean close
  ([D898](docs/decisions/D898.md)).
- **Crashes leave evidence.** A crash report and minidump go to the user data folder,
  and `cargo xtask symbolicate <crash.dmp>` turns one into a stack with file and line.
  Release builds use `panic = "abort"`, so a panic ends the process rather than half
  running it.
- **Audio can fail without ending the show.** A device that goes away serves
  silence and retries; with none open the picture carries on and nothing reacts.
- **It does not run a scene that already killed it.** A scene that killed the process
  or the GPU is not reopened on the next launch.
- **Stays up for a long time:** a 30-minute run on the T480 held 60.0 fps in every
  minute after the first with flat memory and no runtime compiles (details under
  [Performance](#performance)).

> **In Synesthesia:** the 1.24 changelog says a crash that only takes down the
> interface tries to recover and relaunch without restarting the app
> ([changelog](https://www.synesthesia.live/public-release/windows/changelog/1.24.0.142.html), checked 2026-12-19),
> and its troubleshooting page covers a corrupt settings file, black scenes and low
> frame rates ([page](https://app.synesthesia.live/docs/faq/troubleshooting.html)).
> **In Strobe:** a runaway script is interrupted, a failed edit keeps the last good
> scene up, a GPU reset is recovered on both backends, ANGLE stands in for a broken GL
> driver, and a closed or crashed show resumes.

## Performance

Performance is a feature: the per-frame path does not allocate or ask the
driver anything, and adaptive resolution lowers the render scale when a scene
goes over its budget. That leaves headroom on a desktop GPU and makes integrated
graphics usable: the slowest GPU measured is a UHD 620, where the heaviest scenes
do not make 60 fps. Mean frame time from `strobe-bench`,
the newest measurement of each scene on each machine (60 fps needs under 16.7 ms):

| Machine | Scene | Size | Frame |
|---|---|---|---:|
| RX 580 | 04-voronoi-glass | 1920x1080 | 0.65 ms |
| RX 580 | 09-sdf-cathedral | 1920x1080 | 3.18 ms |
| RX 580 | 10-volume-clouds | 1920x1080 | 12.87 ms |
| Ryzen 3 3200U, Vega 3 mini PC | 05-domain-warp | 1920x1080 | 9.96 ms |
| Ryzen 3 3200U, Vega 3 mini PC | 14-electric-bloom | 1920x1080 | 18.74 ms |
| ThinkPad T480, UHD 620 | 19-vr-orbital-nebula | 1280x720 | 10.22 ms |
| ThinkPad T480, UHD 620 | 09-sdf-cathedral | 1280x720 | 20.43 ms |
| ThinkPad T480, UHD 620 | 10-volume-clouds | 1280x720 | 70.18 ms (33.6 ms at its cheapest settings) |

`10-volume-clouds` is the stress scene at the top of the load ladder, and it
stays under 30 fps on the UHD 620 even at its cheapest settings; render scale and
adaptive resolution are the lever on that class of GPU.

**Staying up.** A 30-minute soak on the T480 held 60.0 fps in every minute after
the first, with flat memory (working set 216 MiB throughout) and no runtime
compiles. That run played only two scenes. Two more runs cycled all 22 scenes at
60 s cues for 30 minutes: the working set went from 213 to 224 MiB over the half
hour (up about 11 MiB, with no steady climb, and 199 to 246 MiB in between as the
scenes changed). Every light-scene minute had no late frame and no missed refresh;
the heavy scenes dropped frames while adaptive resolution sat at its lowest steps
(the unwatched run: 458 late of 103,942 frames in minutes 2 to 30).

**The rules behind the numbers.** Uniform locations and sampler units are resolved
at link time, capabilities once. No `glGet*` runs in the frame loop, which a test
asserts by counting state queries while a scene plays ([D497](docs/decisions/D497.md)).
Float passes default to half floats, which made reaction-diffusion 2.8x faster on
the UHD 620 ([D13](docs/decisions/D13.md)). Culling and smaller fields roughly
halved the heaviest scenes on the venue Vega 3 (04 from 21.0 to 10.7 ms, 05 from 25.6
to 10.0 ms) without a visible change ([D310](docs/decisions/D310.md)). A playlist
compiles in the background, and its worst hitch on ANGLE fell from about 2.6 s to
about 0.1 s on the T480 ([D859](docs/decisions/D859.md)). ANGLE is a full fallback:
within 5 to 10% of native in the T480's first sweep, though on the RX 580 it measured
14 to 40% slower on three scenes.

The dates, builds and every table are in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md); the soak is in its
[2026-12-19 section](docs/BENCHMARKS.md#2026-12-19-the-library-at-1080p-on-the-rx-580-and-the-t480s-newest-figures-and-30-minute-soak).

## The engineering

A Cargo workspace of 22 crates with enforced layers: **only the app knows
about everything, only `strobe-gfx` touches the GPU, and everything that can be
tested without a GPU is.** About 370,000 lines of Rust and over 4,300 test functions.

```mermaid
flowchart TD
    app["strobe-app<br/>windows, frame loop, UI"]
    shadertoy["strobe-shadertoy<br/>Shadertoy to a scene folder"]
    autocontrol["strobe-autocontrol<br/>control generation"]
    script["strobe-script<br/>QuickJS, the JS API"]
    audio["strobe-audio<br/>capture, FFT, BPM"]
    io["strobe-io<br/>MIDI and OSC"]
    gfx["strobe-gfx<br/>GL"]
    scene["strobe-scene<br/>scene.json, controls, shaders"]
    ssf["strobe-ssf-lib<br/>SSF GLSL library"]
    others["playlist, remote, projector,<br/>capture, output, diag"]

    app --> shadertoy & autocontrol & script & audio & io & gfx & others
    autocontrol --> gfx
    shadertoy --> scene
    script & audio & io & gfx --> scene
    scene --> ssf
```

Arrows point at what a crate depends on (the main edges;
[`ARCHITECTURE.md`](docs/ARCHITECTURE.md) has every one). Beside the app sit
`strobe-bench` (frames, a contact sheet and timings), `strobe-forge` (the
scene-from-image checker), `strobe-web` (the website's sandbox),
`strobe-conventions` (the house rules as tests) and `xtask`.

| Crate | Owns |
|---|---|
| [`strobe-gfx`](crates/strobe-gfx/README.md) | The GL boundary (all `unsafe` is in `gl/`), context providers (native, ANGLE, headless), the scene player, compositor, post stage, adaptive resolution |
| [`strobe-scene`](crates/strobe-scene/README.md) | The SSF model, control runtime, meta controls, presets and the shader assembler. No GL, no clock |
| [`strobe-script`](crates/strobe-script/README.md) | The QuickJS host for Synesthesia's JavaScript API |
| [`strobe-audio`](crates/strobe-audio/README.md) | Capture, FFT, bands, onsets, BPM, the audio textures |
| [`strobe-playlist`](crates/strobe-playlist/README.md) | Playlists, TOML, inheritance, the generator and the clock. Pure |
| [`strobe-io`](crates/strobe-io/README.md) | MIDI and OSC, mappings with learn and soft takeover, macros, OSC feedback |
| [`strobe-shadertoy`](crates/strobe-shadertoy/README.md) | Shadertoy import and its loopback listener |
| [`strobe-autocontrol`](crates/strobe-autocontrol/README.md) | Control generation: find literals, rewrite to uniforms, render to score |
| [`strobe-remote`](crates/strobe-remote/README.md) | The LAN remote: protocol, pairing, scoped revocation, the phone page |
| [`strobe-output`](crates/strobe-output/README.md) | Spout and NDI, sending the finished picture and receiving other senders |
| [`strobe-diag`](crates/strobe-diag/README.md) | Logging, structured failures, the panic hook and out-of-process crash capture |
| [`strobe-app`](crates/strobe-app/README.md) | The `strobe` binary, the frame loop and the egui UI |

The rest (`strobe-ssf-lib`, `strobe-net`, `strobe-projector`, `strobe-capture`, `strobe-forge`, `strobe-llm`,
`strobe-web`, `strobe-bench`, `strobe-conventions`, `xtask`) are in
[ARCHITECTURE.md](docs/ARCHITECTURE.md#crate-guide).

**House rules the build enforces.** They are tests and lints, not a style guide:

- Every source file opens with a header banner naming its module, description and
  dependencies, and the name must match the path.
- No `unwrap`, `expect`, `panic!`, `todo!` or `unreachable!`, not even in tests;
  tests return `anyhow::Result` and every `assert!` has a message.
- `unsafe` lives only in `strobe-gfx/src/gl/` and three named native files, one
  safe function per unsafe call, each with a `// SAFETY:` argument; no `pub unsafe fn`.
- Every GL object has an owning type with a `Drop`; nothing outside `gl/` holds a raw handle.
- `allow` is denied (use `#[expect(lint, reason = "...")]`) and wildcard enum arms
  are denied, so a new control type cannot silently render nothing.
- The crate graph keeps its layers: the scene model cannot reach a GPU, nor the
  renderer an importer.
- A relative link in the Markdown must resolve, and every cited `D<n>` must be a file.
- A warning is a build failure.

**CI** runs `cargo xtask ci --strict <lanes>` and one `ci-ok` check gates master.
The lanes are `fmt`, `lint` (actionlint, shellcheck, PSScriptAnalyzer), `check`
(clippy, with the optional features off and the wasm and Windows targets
cross-checked), `test`, `deny`, `generated` (changelog, brand assets, credits),
`render` (the scene library and the corpus on Mesa under Xvfb), `build` and `package`
(the Windows zip, unpacked and checked), and `site` (lint, types, unit tests, the wasm
build and Playwright). `cargo xtask ci` runs the same commands locally, and a
docs-only change runs just the conventions tests.

**The decision log.** Every non-obvious choice is a file in
[`docs/decisions/`](docs/decisions/), over 800 of them, with the main ones listed
by topic in [`DECISIONS.md`](docs/DECISIONS.md), each with the context, the choice, why and what would
reopen it. Some of the more interesting:

- **[D1](docs/decisions/D1.md): native GL through glow, not wgpu.** naga's GLSL frontend
  rejects too much real Shadertoy and SSF code, and native GL hands GLSL to the
  vendor's compiler as Synesthesia does; ANGLE covers machines whose WGL driver breaks.
- **[D13](docs/decisions/D13.md): float passes are half floats by default.** Measured on
  a UHD 620, it made the bandwidth-bound reaction-diffusion scene 2.8x faster and
  nothing slower.
- **[D194](docs/decisions/D194.md): literal pass sizes are absolute pixels, as in
  Synesthesia,** and `$WIDTH` expressions are fractions of the design resolution, so
  our own scenes can follow the render scale.
- **[D310](docs/decisions/D310.md): heavy scenes are cut for the venue GPU** by exact
  culling first, then by drawing smooth fields smaller, and each was measured against
  the master image before it was kept. One tried version blurred flower centres and was
  reverted.
- **[D485](docs/decisions/D485.md): `--gl angle-*` names ANGLE's backend and checks
  it got it.** A backend ANGLE cannot start on is reported, never quietly swapped.
- **[D983](docs/decisions/D983.md): a frozen frame loop is replaced, not waited on.** A
  real driver reset froze the main thread inside the driver, so the answer is a new
  process that skips the scene that caused it.
- **[D995](docs/decisions/D995.md): control generation runs a scene's script while it
  measures,** because a scripted scene is black without it and "no controls" there was
  a finding about the measurement, not the scene.
- **[D998](docs/decisions/D998.md): this README and the docs map.**

## Strobe and Synesthesia

Synesthesia is the behavioural reference for the scene format, the controls and the
meta stage. Strobe is independent and not affiliated with it. The right-hand column is
what Strobe does; the left is from Synesthesia's own pages (the
[FAQ](https://app.synesthesia.live/docs/faq/), [features](https://synesthesia.live/features),
[pricing](https://synesthesia.live/pricing), [changelogs](https://www.synesthesia.live/public-release/windows/changelog/1.24.0.142.html))
and from our tests of its 1.25.4 install, all checked 2026-12-19. Prices and editions change; its pricing page is
the authority.

| | Synesthesia | Strobe |
|---|---|---|
| Scene files | SSF | The same `.synScene` folders, read as they are, so your scenes move over at no cost ([COMPATIBILITY.md](docs/COMPATIBILITY.md)). Strobe adds optional keys of its own, not tested in Synesthesia |
| Platforms | macOS 10.13 and Windows 10 or later; the FAQ names no other ([FAQ](https://app.synesthesia.live/docs/faq/)) | Windows is the target; Linux builds and runs on Mesa; macOS does not run yet |
| Hardware | OpenGL 3.3 or later and a dedicated graphics card, with a GTX 1060 as the baseline it names ([FAQ](https://app.synesthesia.live/docs/faq/)) | OpenGL 3.3 floor, with ANGLE for a broken driver; measured on a UHD 620 laptop and a Ryzen 3 3200U mini PC, which run the lighter scenes and not the heaviest ([BENCHMARKS.md](docs/BENCHMARKS.md)) |
| Price | Free with a watermark and no time limit; Standard $199 and Pro $399, one-time, 30-day online sync ([pricing](https://synesthesia.live/pricing), [licence FAQ](https://app.synesthesia.live/docs/faq/license.html)) | Free source-available (MIT with the Commons Clause): run it for pay, do not sell it ([LICENSE](LICENSE)) |
| OSC | Pro only, input and output ([MIDI & OSC FAQ](https://app.synesthesia.live/docs/faq/midi_osc.html)); off on the free install ([RX 580 desktop log](docs/hardware/AMD.md)) | In the one build, off until you switch it on |
| MIDI | Mappable, with LED feedback and pickup mode ([MIDI & OSC FAQ](https://app.synesthesia.live/docs/faq/midi_osc.html)); settings are backed up as a whole showfile ([1.16 changelog](https://www.synesthesia.live/public-release/changelog/1.16.3.3.html)) | Mappable, with feedback and soft takeover; mappings are one plain JSON file you can read, edit and copy |
| Spout, Syphon, NDI | Spout and Syphon output in Standard; NDI in Pro ([licence FAQ](https://app.synesthesia.live/docs/faq/license.html)) | Spout and NDI, in and out, in the one build (NDI needs its runtime) |
| Shadertoy | Imports a pasted URL, with audio inputs approximated since 1.24 ([changelog](https://www.synesthesia.live/public-release/windows/changelog/1.24.0.142.html)) | Imports from the shader's page, buffers A to D as passes, live audio |
| Playlists | Scene and preset pairs, with a countdown per entry ([1.16 changelog](https://www.synesthesia.live/public-release/changelog/1.16.3.3.html)) | Inherited settings, a tag generator, bar-length cues and a time-of-day anchor |
| Scene changes | Crossfade or fade to black ([FAQ](https://app.synesthesia.live/docs/faq/)) | Cut, crossfade, fade through black, custom GLSL, and a staged fader with five blend modes |
| An interface crash | The 1.24 interface-only crashes try to relaunch themselves ([changelog](https://www.synesthesia.live/public-release/windows/changelog/1.24.0.142.html)) | A lost GL context or GPU reset is rebuilt; a frozen show restarts without the scene that caused it |
| A show with no audio input | 1.25.4 has no mute and no "none" device ([T480.md](docs/hardware/T480.md), 2026-12-02) | `--audio synthetic` or `ambient`; with no input the picture carries on without reacting |

**Also in Strobe.** Things Strobe does that we have no comparison for, so there is no
Synesthesia column:

- Generated controls for scenes and imports that have none, measured and reviewable.
- A script interrupted within a 4 ms frame budget, so a runaway loop cannot freeze the show.
- A phone page and desktop-to-desktop control, with approval on the laptop and a venue trust file.
- An experimental OpenXR output: screen, dome, sphere and an immersive mode.
- Projector power over PJLink, and a test card on Ctrl+T.
- A browser sandbox, and `strobe-forge` to make a scene from a picture.
- Resume after a crash, and a last good scene that stays up through a failed edit.

**Where Synesthesia is ahead.** It is a shipped commercial product with support, and
Strobe is still for testing. It runs on macOS, and ships 80 to 100 or more scenes with
a marketplace of free and paid ones (its pages give both figures), where Strobe ships
29 and has no marketplace. Its editor has a debugger, autocomplete and a built-in
Lygia library. It is the reference for the meta controls, and Strobe's are rated
Degraded against them: of 17 scenes compared with its thumbnails, 3 drew the same, 8
close and 5 different ([COMPATIBILITY.md](docs/COMPATIBILITY.md)). Its scenes stay
under its licence: Strobe reads your own install and never writes to it.

## Quick start

**Run it (Windows).** Download the zip from
[Releases](https://github.com/lnorton89/strobe/releases), unzip, run
`strobe.exe`. Nothing installs and nothing goes in the registry. Click a scene,
press **F11** to put the output on the second screen, pick your input under
**Settings > Audio**.

**Build it.** rustup fetches the toolchain pinned in `rust-toolchain.toml`; on
Windows that needs the MSVC build tools, on Linux three packages
(`build-essential pkg-config libasound2-dev libpulse-dev`); [Building](docs/BUILDING.md) has
the rest for Debian, Ubuntu, Fedora, Arch, Nix and WSL2.

```bash
git clone https://github.com/lnorton89/strobe && cd strobe
cargo run --profile release-fast -p strobe-app                      # optimised, quick to rebuild
cargo run --release -p strobe-app -- --scene 05-domain-warp --show-output
cargo run --release -p strobe-app -- --playlist playlists/example.toml
cargo run --release -p strobe-app -- --gl angle                     # force ANGLE
cargo run --release -p strobe-app -- --diagnose                     # GPU, driver and audio report
cargo xtask bench -- --size 1280x720                                # render and time every scene
```

**Command line.** Each flag applies to one run and changes no saved setting.
`--help` lists them all; the ones a show machine uses:

| Flag | Does |
|---|---|
| `--library <dir>` | A folder of scene folders (default `scenes`) |
| `--scene <name>`, `--playlist <file>` | Load a scene (a unique prefix is enough) or a show at launch |
| `--show-output`, `--fullscreen`, `--output-monitor <n>` | Show the output, fullscreen, on a monitor, for a venue autostart |
| `--gl auto\|native\|angle\|angle-vulkan\|angle-gl\|angle-d3d11` | Pick the GL backend |
| `--render-scale <0.25..1>`, `--no-adaptive` | Render at a fraction of the output size, and keep it there |
| `--audio auto\|synthetic\|ambient` | Live capture, a fixed 120 BPM pattern, or a slow swell with no beat |
| `--spout <name>`, `--ndi <name>`, `--spout-clean <name>` | Share the output; the clean feed beside it |
| `--ndi-audio` | Send the sound Strobe hears in every NDI stream, for this run |
| `--osc`, `--osc-port <n>`, `--no-midi`, `--no-gamepad` | OSC in on loopback, its port, MIDI off, game controllers off |
| `--listen` | Accept shaders from the "Send to Strobe" userscript |
| `--screenshot <prefix>` with `--frames`, `--window-size`, `--open-pane` | Render and write PNGs without a window to look at |
| `--blackout`, `--no-resume` | Start blacked out, or from the top of the playlist |
| `--diagnose` | Print a report of this machine and save it beside the logs |

**Keys.**

| Key | Does | Key | Does |
|---|---|---|---|
| Left, Right | Previous, next scene or cue | **B** | Blackout |
| Space | Hold the cue | **T** | Tap the tempo |
| E, R | Extend the cue 30 s, restart it | **F11** | Output fullscreen |
| Shift+Right | Skip the section | **Ctrl+T** | The test card |
| Ctrl+K | The command palette | Ctrl+L | Library and Controls |
| Ctrl+F | Search the library | Esc | Leave a field or control that has the keyboard, else close the top pane |

Settings > Shortcuts rebinds any of them. Settings, mappings, logs, crash reports and
editor backups live in `%LOCALAPPDATA%\strobe` on Windows and `~/.local/share/strobe`
on Linux.

## New to VJing?

**VJing** is to video what DJing is to music: someone plays visuals live, in time
with the music, on the screens at a club, a gig or a festival. Strobe is a tool for
that, and for anyone who wants a screen that dances to their music.

Each visual is a **scene**: a small program, a *shader*, that runs on the graphics
card and draws every pixel of every frame, about sixty times a second. A scene can
read the music (the bass, the beat, the tempo) and has **controls**, sliders and
buttons that change how it looks. Shaders are written in a language called
**GLSL**; you never need to read it to use Strobe, but you can edit any scene.

Strobe borrows two well-known sources, so there is a lot it can play:
**Synesthesia** ([synesthesia.live](https://synesthesia.live)) is a commercial music
visualizer for macOS and Windows whose scenes are folders ending in `.synScene`
(the *Synesthesia Shader Format*, SSF) holding a shader, its controls and
sometimes a script, and Strobe plays those folders unchanged. **Shadertoy**
([shadertoy.com](https://www.shadertoy.com)) is a site where people share
shaders, and Strobe imports one and makes it react to your music.

It suits a DJ, band or venue that wants visuals on a projector from a laptop or
mini-PC; a VJ running long nights who wants the show to play itself with a hand on
the controls when it matters; Synesthesia users who want their scenes on more
machines; and shader artists who want an audience-ready player for their work.

**Try it:** download the release, run `strobe.exe`, click a scene, press F11. The
[getting started page](docs/GETTING_STARTED.md) has the glossary (scene, preset,
macro, cue, transition, MIDI, OSC, ANGLE, BLACKOUT) and the
[user guide](docs/USER_GUIDE.md) walks through the first show.

## FAQ

**Is it free?** It is source-available under the MIT licence with the Commons Clause
and an added permission: you can use, change and share it and run it for pay
(performances, installations, events); you cannot sell Strobe itself
([licence](#licence-and-credits)).

**What do I need?** A GPU with OpenGL 3.3 core, or Direct3D 11 for ANGLE. Windows is
the target, with the release zip; Linux builds from source.

**Does it play my Synesthesia scenes?** Yes, the folders as they are. If Synesthesia
is installed it lists its own scenes read-only after yours, and `--no-synesthesia`
hides them. Strobe never writes into its install; editing one offers *Copy to my
library*. A scene that uses `#include` of lygia or hg_sdf needs Synesthesia's `lib`
folder, since Strobe does not ship them.

**What hardware do I need?** Any GPU with OpenGL 3.3. An RX 580 runs the whole
library; on integrated graphics the lighter scenes run far under budget on a UHD 620
and the heaviest do not, with adaptive resolution and a render-scale control to help.
See [BENCHMARKS.md](docs/BENCHMARKS.md).

**The window will not open, or the picture is black.** Run `strobe --diagnose`; try
`--gl angle` (or `angle-vulkan`); on Linux check the run-time libraries in
[BUILDING.md](docs/BUILDING.md#linux). Logs and crash reports are under the user data
folder, and [DEBUGGING.md](docs/DEBUGGING.md) covers `STROBE_LOG` and GL debug output.
For a bug report, attach the `--diagnose` file ([BUG_REPORTING.md](docs/BUG_REPORTING.md)).

**It does not react to my music.** On Windows Strobe listens to what the computer
plays; for a mixer or a microphone, choose it in Settings > Audio, and check the
Windows microphone privacy setting. The title bar says *Listening, no music* when an
input is open and silent, and *No audio input* when none is.
The [user guide](docs/USER_GUIDE.md#audio) has the rest.

**Can I run it unattended?** Yes: `--fullscreen --output-monitor <n> --playlist <file>`
with an anchored playlist and a trust file to control it from a laptop. It is still
labelled for testing, so watch the first nights.

**How do I make a scene from a picture?** The `strobe-forge` tool and the sandbox's
*From image* do ([LLM_SHADER_CREATION.md](docs/LLM_SHADER_CREATION.md)).

**Mac?** Not yet. The macOS GL context (CGL) is not built.

## Compatibility

Windows is the target, and has been checked on four real machines: a ThinkPad
T480 (Intel UHD 620), desktops with a GTX 1080 Ti and an RX 580, and a venue
mini-PC (Ryzen 3 3200U, Vega 3) driving a projector. Linux builds and runs on X11
and Wayland, checked on Mesa's software renderer and not yet on a real Linux GPU,
with a Nix flake and package lists for Debian and Ubuntu. macOS does not run yet.
Not yet verified: MIDI hardware, live Shadertoy import, phones, a GPU slower than a UHD 620.
The supported, degraded and unsupported matrix, each status with its evidence, is
[`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md). Synesthesia 1.25.4's own installed
scenes (88 at the T480, 90 on llvmpipe) compile and render in both GL dialects.

## Status and roadmap

[`ROADMAP.md`](docs/ROADMAP.md) shows what is done and what is next,
[`IMPLEMENTATION_BACKLOG.md`](docs/IMPLEMENTATION_BACKLOG.md) is the one
register of open work, and [`STATUS_AUDIT.md`](docs/STATUS_AUDIT.md) holds the
evidence for each verified claim. The [docs map](docs/README.md) lists every document.

## Contributing

Read [`CONTRIBUTING.md`](CONTRIBUTING.md) and [`CLAUDE.md`](CLAUDE.md) first.
One command runs what CI runs, as lanes:

```bash
cargo xtask ci          # fmt, lint, check, test, deny, generated, render, build, package, site
cargo test --workspace
```

Open a pull request from the [template](.github/pull_request_template.md) with
a conventional commit subject (`feat:`, `fix:`, `docs:` ...): they build the
changelog.

## Licence and credits

MIT with the [Commons Clause](https://commonsclause.com/) and an added
permission. You may use, change and share Strobe, and run it for pay:
performances, installations, events, hosting it for others. You may not sell
Strobe itself: its source, programs built from it (modified or not), or a
product that includes it or a substantial part of it, under its own name
or any other. That makes it source-available, not open source. See
[LICENSE](LICENSE) for the exact terms. Releases up to v0.1.0 were MIT alone.

Every Shadertoy shader carries its author's licence, and most are
non-commercial (CC BY-NC-SA 3.0 by default). Strobe records the source and
author of every import; check the licence before showing an imported shader in
a paid setting. Strobe ships only its own scenes, and Synesthesia's scenes are
covered by Synesthesia's EULA.

Strobe is built on many open-source projects. [THIRD_PARTY.md](THIRD_PARTY.md)
credits the contributors and lists every crate in the program with its licence
(generated by `cargo xtask credits`); the app shows it under Settings > About.

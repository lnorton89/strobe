# Features

[↑ Docs index](README.md)

What Strobe does, in detail, and the scene library that ships with it. The
[README](../README.md) has the short version; the [user guide](USER_GUIDE.md)
shows how to use each part, and [COMPATIBILITY.md](COMPATIBILITY.md) says what
is verified, and on which machine.

## What it does

**Plays Synesthesia scenes as they are.** It reads `main.glsl`,
`scene.json` and `script.js`, including:
- scenes drawn in several passes, and SSF's library of shader helpers;
- every control type, with smoothing, speed, bangs and counters;
- images, cube maps, media (a picture, a folder of pictures or, on Windows,
  a webcam, a Spout sender or an NDI source), and transitions that give a scene a new look
  when a new song starts (or when you press **New song**);
- the JavaScript API (`setup`, `update`, `setControl`, `setUniform`,
  `meta/` writes, `textureFinalPass`).

Real-world results:
- **A set of scenes on NVIDIA:** 63 of 65 play with their scripts; the other two
  have bugs of their own.
- **A 90-scene corpus:** 87 compile and render in both GL dialects.

**Imports Shadertoy shaders.** A "Send to Strobe" userscript
([`tools/userscript/`](../tools/userscript/)) posts a shader from its page to
the app's local listener. The app converts it into an ordinary scene folder
that keeps the source and licence:
- buffers A to D become passes;
- the audio channel is your live sound;
- a generated control group adds speed, audio-driven time, a bass flash,
  zoom and hue.

**Generates controls for scenes that have none.** It finds the numbers
that shape a scene (colours, scales, speeds and loop counts) and turns them
into sliders, keeping only those that measurably change the picture. You
review them, keep the ones you like, and save them into the scene (the
files they replace are backed up first) or into a copy. This runs in a
worker process, so the show keeps playing.

**Runs long shows from playlists.**
- **Inheritance:** a cue that names only a scene is complete. Duration,
  advance and transition come from its section and the playlist.
- **Writing a show:** playlists are TOML you can write by hand
  ([`playlists/`](../playlists/)), or the Generate card builds a section from
  scene `TAGS` with a seed.
- **During the show:** every scene is compiled before it starts, the next
  scene warms up off screen, crossfades and custom transitions mix two live
  scenes, and the show resumes after a crash.

**Takes show control** from hardware and other software.
- **Any control reacts** to a band, a beat, a downbeat, a drop or an LFO: right-click
  it, and set the attack, release and amount.
- **MIDI and OSC in**, with learn, soft takeover and curves.
- **OSC feedback out**, so TouchOSC or motorised faders follow the show.
- **Performance Macros**, presets, and eight fav slots.
- **Keyboard shortcuts**, which you can rebind in the app.
- **Output-wide meta controls**: master, colour, mirrors and Limit Colors.
- **Palettes**: the whole output in up to five colours, from a built-in list or
  out of any picture; a preset or a cue can name one.
  They carry from scene to scene.

**Feeds other programs.**
- **Spout (Windows) and NDI senders**, as many as you need up to eight, each
  with its own name, and each carrying either the full output or the clean
  picture before the output's look. Add, rename, switch and remove them while
  the show runs; senders of one picture share one scale and one readback, so
  a longer list costs the show almost nothing, and one that fails does not
  touch the others.
- **Sound in an NDI stream.** Each NDI sender has a Sound switch, off until you
  turn it on, because what Strobe hears can be a microphone and an NDI stream goes
  to everyone who can see it. It sends the audio input being analysed, every
  channel at the device's own rate, with picture and sound stamped from one clock
  so a receiver keeps them together. Nothing is captured for it while no receiver
  is connected, and a changed or lost input never stops the picture.

**Has a performer-first UI.**
- **A rail of views:** Library, Controls, Import, Playlist, Editor, Mappings,
  Diagnostics and Settings, beside a side panel that is always there: the
  live preview, frame rate and audio, the eight fav slots, and the
  playlist, controls, presets and scene tabs.
- **The transport and BLACKOUT stay put** at the bottom, with the macro strip.
- **A command palette** (Ctrl+K).
- **A scene editor:** Save and reload, with the last good scene kept playing
  if the edit fails to compile.
- **Tag search, favourites and scene thumbnails** in the library, and native
  file and folder pickers wherever a path is asked for.

**Takes remote control over the LAN** (opt-in, trusted networks only).
- **From a phone:** open the address Settings shows, give the phone a name,
  and approve it on the laptop. No code to type.
- **From another Strobe:** Strobes with remote control on find each other on
  the network; a desktop asks, and the host approves or denies it.
- **Venue mode:** a trust file lets a laptop drive the show machine and
  reconnect by itself.

**Performance and failure.**
- **It needs only OpenGL 3.3 core.** Measured from an RX 580 and a GTX 1080 Ti
  down to integrated graphics: an Intel UHD 620 and an AMD Vega 3.
- **The frame loop does not wait.** Audio, MIDI, OSC and the remote run on
  workers behind bounded queues, and per-frame paths neither allocate nor
  query the driver.
- **Adaptive resolution** lowers the render scale when a scene goes over its
  frame budget, or when frames keep missing the display's refresh.
- **ANGLE fallback:** when the native GL driver fails, Strobe uses ANGLE
  (OpenGL ES on Direct3D 11). `--gl angle-vulkan` (or `angle-gl`) runs ANGLE
  on another of its backends.
- **Context recovery:** a lost GL context is rebuilt and the show carries on.
- **Runaway scripts are stopped** within a per-frame budget.
- **Crashes leave evidence:** a report and a minidump that
  `cargo xtask symbolicate` turns into a stack with file and line.

How this compares with Synesthesia, with a source for each claim and where Synesthesia is
ahead, is in the [README](../README.md#strobe-and-synesthesia).

---

## Scene library

`scenes/` holds thirty original scenes. Each starts with a few audio
reactions on its controls (its `built-in` preset), which can be changed or
taken off; those on the frequency window follow the operator's Audio settings.
The scenes are tagged:

- **Benchmark tiers:** ten span five tiers of GPU load, from a gradient,
  through feedback, Voronoi, domain warping, reaction-diffusion and bloom, to
  a raymarched cathedral and volumetric clouds.
- **`11-script-orbits`** is driven by a `script.js` physics loop.
- **`12-silicon-atlas`** is an animated, fictional circuit board.
- **Five show pieces:** `13-chromatic-rise` (feedback marbling),
  `14-electric-bloom` (a glowing garden), `15-neon-ribbon-flow`,
  `16-acid-mirror` (mirrored liquid paint) and `17-blacklight-carpet`
  (confetti under a blacklight), all audio-reactive.
- **Five VR scenes**, `18-vr-neon-horizon` to `22-vr-aurora-fjord`, made for
  the headset modes described in [`VR.md`](VR.md) (they play on a
  flat screen too). In a build with VR, *Settings > VR* chooses the mode and
  where the picture hangs, applies it at once and says in words whether the
  loader and the headset are found.
- **Showpieces:** `26-event-horizon` (a black hole whose light is bent by a
  per-pixel ray integration) and `27-leviathan` (a bioluminescent jellyfish
  that swims on the kick).
- **Two more showpieces:** `23-liquid-chrome` (mirror-metal blobs in a bright
  studio that slam into one chrome sphere on the drop) and `24-midnight-rain`
  (a wet night street seen through a window of lens-like drops; the drop is a
  rack focus from the glass to the sharp street and back).
- **`25-ink-bloom`** is coloured ink in clear water shot like a macro photograph:
  a vorticity simulation in buffer passes, pale or black grounds, and a drop that
  sets off five plumes and turns the palette over.
- **`28-paper-theatre`** is a toy theatre of layered cut card (soft shadows,
  paper fibre, parallax); a drop folds the set flat and pops up forest, city,
  sea or desert.
- **`29-cymatic-macro`** is slow-motion macro of water shaken into a standing
  wave under split light: black glossy liquid, thick banded rainbow strokes,
  one sharp band and soft spectral bokeh either side. It has five looks
  (ripples, rings from a central drop, a honeycomb of cells, flooded bands and
  vertical streaks) chosen with the Look control, and a glass droplet on a
  stalk on the splash button.
- **`30-aether-of-escha`** is a fluid of silver-mint aether from the game ESCHA:
  threads drawn out by a swirl, fresh blobs on the kick, and a hue that each bass
  hit turns one step further (D1358). Its *Electric Liquid* preset also sets the
  output's contrast, gamma and colour.

![Twelve of Strobe's own scenes, rendered by strobe-bench](images/hero-scenes.jpg)

*Twelve of the 30 scenes, rendered by `strobe-bench` at 1920x1080 on an AMD RX 580 through native OpenGL 3.3, including three of the VR scenes.*

![All 30 scenes of the library, in order](images/contact-sheet.jpg)

*All 30, rendered by `strobe-bench`, here in a hidden window on the GTX 1080 Ti; on
Linux it renders headless. Timings for llvmpipe, the T480, the GTX 1080 Ti
and the RX 580 are in [`docs/BENCHMARKS.md`](BENCHMARKS.md).*

## Licensing of imported shaders

Every Shadertoy shader carries its author's licence, and most are
non-commercial (CC BY-NC-SA 3.0 by default). Strobe records the source and
author of every import; check the licence before showing an imported shader
in a paid setting. Strobe ships only its own scenes. It reads scene folders
you point it at, and Synesthesia's scenes are covered by Synesthesia's EULA.

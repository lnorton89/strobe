# Strobe user guide

[↑ Docs index](README.md)

This is for someone running Strobe, not building it. You do not need Rust
or a compiler. Everything here applies to the Windows release; the
command-line flags work the same on Linux, where there is no download yet and
you build Strobe from source ([BUILDING.md](BUILDING.md), "Linux"; settings and logs are in
`~/.local/share/strobe`). For logs in depth, see
[DEBUGGING.md](DEBUGGING.md).

## Install

1. Download `strobe-vX.Y.Z-x86_64-pc-windows-msvc.zip` from the project's
   GitHub Releases page and unzip it anywhere you can write to, for example
   `C:\Strobe`. There is no installer and nothing goes in the registry,
   and no Visual C++ redistributable is needed: the C runtime is built
   into `strobe.exe`.
2. The zip holds one folder, `strobe-vX.Y.Z-x86_64-pc-windows-msvc`, with:

   | File | What it is |
   |---|---|
   | `strobe.exe` | The app. |
   | `libEGL.dll`, `libGLESv2.dll`, `d3dcompiler_47.dll` | ANGLE: OpenGL ES on Direct3D 11, for machines whose OpenGL driver is broken. These are built from Google's ANGLE source at a pinned commit, are checked against pinned hashes when the release is built, and are covered by `LICENSE.angle.txt` beside them. Keep them next to `strobe.exe`. |
   | `vulkan-1.dll` | The Vulkan loader built with the same ANGLE, for `--gl angle-vulkan`. |
   | `SpoutLibrary.dll` | Spout's library, for sharing the picture with other programs and showing their senders (see *The output*), with its licence in `LICENSE.spout.txt`. |
   | `scenes\` | The thirty scenes that ship with Strobe (five of them made for VR, see *The output*). |
   | `README.md`, `LICENSE` | The project and its licence: MIT with the Commons Clause, which lets you run Strobe for pay but not sell Strobe itself. |
   | `THIRD_PARTY.md`, `THIRD-PARTY-NOTICES.txt` | The contributors and every crate in `strobe.exe` with its licence, and those licences' full texts. |

   A separate `...-symbols.zip` holds `strobe.pdb`. You only need it to
   turn a crash report into function names (see *When something goes
   wrong*).
3. Double-click `strobe.exe`. Windows SmartScreen may warn about an
   unrecognised app the first time: choose *More info*, then *Run anyway*.

**What the machine needs:** a GPU with OpenGL 3.3 or, failing that,
Direct3D 11. Strobe picks one by itself; see
*Graphics* below.

### Nightly builds

A nightly is Strobe as it is on `master`, for trying a fix before its release.
They are on the [releases page](https://github.com/lnorton89/strobe/releases),
marked *Pre-release* and named `nightly-<date>-<commit>`. Each lists what changed
since the nightly before, and since the last release, with links to the pull
requests and commits.

Nobody tries a nightly on a real machine first, so do not take one to a show. It
uses the same settings as the release you have. Only the newest fourteen are kept.
*Settings > About* says which build you are running.

### Updating to a new version

A release unzips into a folder named for its version, so a new one lands
beside the old one, not over it. Two kinds of things are yours, and they are
kept in different places:

- **Settings** are in `%LOCALAPPDATA%\strobe` (see *When something goes
  wrong*): the layout, favourites, MIDI and OSC mappings, macros, keys, the
  senders, paired phones and the projectors. The new version reads them
  where they are. Nothing to do.
- **What you made in the program's folder** stays in the old folder until
  you copy it:
  - `user-scenes\`, beside `strobe.exe`: your own scenes and everything
    imported from Shadertoy (`user-scenes\shadertoy-imports`). Copy the
    whole folder beside the new `strobe.exe`.
  - `scenes\<scene>\presets\`: the presets you saved on the scenes that
    ship with Strobe. Copy each `presets` folder into the same scene's folder
    in the new version, except `built-in.json`, which is the look that version
    of Strobe ships.
  - A shipped scene you edited in the Editor. The new version brings its own
    copy of that scene; keep yours by copying its folder into `user-scenes`
    under another name.

  **Strobe offers to do this.** When a new version starts from its
  unzipped folder, has no `user-scenes` of its own yet, and finds an older
  version's folder beside it with your scenes or presets in it, it shows
  one notice with a **Copy them here** button. It copies and never moves:
  the old folder is left exactly as it was, a file that already exists in
  the new folder is never replaced, and links to other folders are not
  followed. The notice then says how many files were copied and how many
  were left alone. *Dismiss* is a no, and that folder is not offered again.
  It does not copy a shipped scene you edited, because it cannot tell your
  edit from a change the update made: do that one by hand.

  Until they are copied, those scenes and presets are missing from the
  library, a playlist's cues on them say the scene was not found, and a fav
  slot recalls its scene without its preset. Nothing is deleted: it is all
  still in the old folder.

Playlists are wherever you saved them and open as before. Close the old
version before starting the new one: two Strobes share one settings folder,
and the one that saves last wins.

To go back, start the old version again. It keeps the settings it does not
know for the newer one. Three things do not survive the trip back to
v0.6.0: a playlist with a cue note or recorded moves does not open there
(take the `note` and `moves` out of the file), a show does not resume where it was, and phones may
have to pair again.

## First run

Strobe opens one window, the **control window**. The **output window**
(what the projector shows) starts hidden, so nothing appears on a second
screen until you ask.

- Nothing plays on the very first start: the preview says *No scene
  playing* until you click a scene's card. The scene you last played is
  reopened on later launches. Strobe opens on the **Library** view, unless
  *Settings > Appearance > Open on* says another.
- **Scenes are prerendered.** For the first several seconds after launch
  (and after the library is refreshed) Strobe compiles every scene in the
  background, one at a time, so playing a scene for the first time does
  not stutter the output. Settings shows how far it has got. Turn it off
  in *Settings > Output > Prerender scenes*, or for one run with
  `strobe.exe --no-prerender`; each scene kept ready costs a few MB of
  memory. It waits while a playlist is loaded.
- **Show output** (the monitor button under the panel's preview, or the
  button on the preview while the output is hidden), or **F11**, shows the
  output. Use **Settings > Output > Monitor** to put it on the
  projector, then F11 for fullscreen. During a show,
  Windows does not sleep, turn the display off or start the screen saver,
  and Strobe wakes a display that is already off. A show is the output
  fullscreen or shared over Spout or NDI, a playlist playing on a shown
  output, or someone running Strobe from a phone (until an hour after the
  last command) or another computer. An output that is minimised wakes no
  display by itself. Otherwise Windows' own power settings
  apply.
- **With one screen**, use *Settings > Output > Arrange windows*, or right-click
  the live preview. *Side by side* puts the controls on the left and the output on
  the right; *Corner* (*Small, in the corner* on the right-click menu) maximises
  the controls with a small output on top. *Keep on
  top* holds the output or the controls above other windows, except while the
  output is fullscreen. On a Wayland desktop, use the desktop's own tiling.
- The window is Synesthesia's three columns. The **rail** on the left
  switches the main view: **Library** (the scene library, the default),
  **Controls** (the playing scene's controls at full size), **Import** (a
  Shadertoy shader), **Playlist**,
  **Editor** (the scene's code), **Mappings** (MIDI, game controllers, OSC, macros),
  **Diagnostics** and **Settings**. The button at its top collapses it to
  icons, which open again under the pointer; a narrow window always has the
  icons only. The **panel**
  on the right stays whatever the view is: the live preview, a status strip
  (output, fullscreen, frame rate, audio level and tempo, and a snapshot
  button), the eight fav slots, and four tabs: **Playlist** (the loaded
  show's cues), **Controls** (the playing scene's controls), **Presets**
  (the scene's saved looks, and saving a new one) and **Scene** (tags,
  picture, media, *Add generated controls* for a scene that has controls, *Open in Editor*). Drag its edge to resize it;
  until you do it is about a third of the window, and a double-click on
  the edge puts it back to that. In a short window the fav slots move into
  the Presets tab and the panel drops its preview. In a narrow window it opens
  over the main view, and when closed it is a thin strip you click to open.
  **BLACKOUT** and the macros are always on the bottom strip, and the bar
  under it says what the control under the pointer does. A macro card's
  value bar works like a control's row in Controls: drag anywhere on it to
  move the value by how far the pointer moved (Shift for a tenth as fast),
  click to type a number, and double-click or middle-click to reset.

### Keys

| Key | Does |
|---|---|
| Left, Right | Previous and next scene (or cue) |
| Space | Hold the cue (with a playlist) |
| E | Extend the cue by 30 s |
| R | Restart the cue |
| Shift+Right | Skip the section |
| B | Blackout on and off |
| T | Tap the tempo |
| F11 | Output fullscreen |
| Ctrl+F | Search the library |
| Ctrl+K | The command palette: every command, pane, scene and preset by name |
| Ctrl+Z | Undo the last control change (outside a text field) |
| Ctrl+T | The test card on the output, on and off |
| Ctrl+L | Switch between the Library and the live scene's Controls |
| Esc | Does one thing, the innermost: it gives up a typing field or a control that has the keyboard (and clears the library search first), or closes an open list; only with none of those does it close the top pane |

Settings > Shortcuts changes any of them. Tab moves through every control
in the window, with a ring round the one Enter or Space will press.
*Settings > Appearance > Reduce motion* turns off the window's animations;
until you change it, it follows Windows' *Show animations in Windows*.

## Scenes

- **Library** lists the scenes in the library folder: `scenes\` beside
  `strobe.exe` by default, or the folder given with `--library <dir>`.
  The toolbar has *New scene* (it opens Import), a rescan and the S, M and
  L thumbnail sizes. The row under it has the count ("88/88"), the search
  (names, authors and tags), a sort (library order, name, author,
  favourites first) with a direction arrow, a star that shows only your
  favourites, and a menu that shows only scenes that loaded or that need
  work. Each card shows the picture, the title, the author and a **...**
  menu (also the right-click menu); star favourites. **Click a card to
  play it**, as in Synesthesia: it says PREPARING while it compiles, and if
  it fails the scene that was playing carries on and the card says why. A
  double-click is still one load. With the keyboard, Tab to a card and
  press Enter, or type in the search and press Enter. *Preview without
  loading* (in the **...** menu, or *Preview:* in Ctrl+K) stages a scene:
  a strip under every view shows it, with a fader that mixes it into the
  output, *Take* to make it live and *Eject* to drop it. *Blend mode* there says
  how the two mix: *Mix*, *Screen*, *Add*, *Multiply* or *Mask*. Clicked the wrong
  card? **Back**, on the bottom strip, loads the scene before with its
  controls (with a playlist, use Previous). The clicked scene's tags
  show above the grid, and *Edit* changes them. The panel's **Scene** tab does the same for the playing
  scene, and the Import pane for the scene it just imported.
- A scene is a folder with `main.glsl` and `scene.json`, the Synesthesia
  scene format (`.synScene`). Synesthesia scenes you own can be played by
  pointing `--library` at their folder, or by dropping a scene folder on
  the window (it is copied into the library). Dropping a folder *of* scene
  folders adds them all without playing any; a banner says how many were
  added.
- **Other scene folders.** *Settings > Library > Scene folders* lists
  more folders of scenes after your library's own, where they are:
  nothing is copied, and editing one of their scenes changes it there.
  `user-scenes` is on the list to begin with. Each folder is searched
  through its subfolders too, so `user-scenes\club` lists its scenes
  without being added on its own (D546). Type a folder (or *Browse...*)
  and *Add*; *Remove* stops listing one and leaves its scenes alone. Each
  folder shows how many scenes it lists, subfolders included, or that it
  was not found.
- **Drop folder.** *Settings > Library > Watch a drop folder* watches a folder
  you choose, Downloads for example, and imports the Shadertoy exports and scenes
  that arrive in it. It plays none of them.
- *Settings > Library > Ask before a hand load ends a playlist*: loading a scene
  by hand stops the playlist, and this asks first. MIDI, OSC and the phone remote
  never ask.
- **Pictures for scenes without one.** The camera button beside the
  Library's refresh renders a thumbnail for every scene that has none:
  it plays each one for three seconds at a small size and keeps the last
  frame (D547), to a fixed piece of music of Strobe's own and not to what
  you play (D1177). Its tooltip shows the progress, the output keeps
  drawing, and it waits while a playlist is loaded. While a scene plays
  the pass takes only the time the show leaves, so it is slower then, and on
  some graphics cards scenes the computer has never drawn wait until the
  output is hidden (D1178). A
  scene far too heavy for the graphics card gets no picture and Strobe
  says so (D1177). A dull frame can be replaced with *Use frame as
  picture*.
- **Synesthesia's scenes.** If Synesthesia is installed on this computer,
  Library also lists its scenes after your own, each marked *Synesthesia*:
  - the scenes it ships (in `release` and `default` under
    `C:\Program Files (x86)\Synesthesia`, or `C:\Program Files\Synesthesia`). These are **read-only**: Strobe never changes
    Synesthesia's files. Tagging one, *Use frame as picture*, saving it in
    the Editor or saving a preset for it says so and offers **Copy to my
    library**, which copies the scene into your library folder (under a
    new name if you already have one called that). The copy is yours to
    change, and if it was playing it carries on from the copy;
  - the scene folders you added in Synesthesia's own Settings (Custom
    Scene Folder). Those are yours, so tags and edits work as usual.

  Search for `synesthesia` to see only them. A scene that is in both your
  library and Synesthesia's shows twice; `--scene`, playlists and fav slots
  use your own. To hide them, untick **Settings > Library > Show
  Synesthesia's scenes** (remembered), or start with
  `strobe.exe --no-synesthesia` for one run. Strobe ships none of
  Synesthesia's files: it only reads your own install, the same way it
  finds Synesthesia's `lib` folder for scenes that `#include` it. If
  Synesthesia is somewhere unusual, set `STROBE_SYNESTHESIA_DIR` to its
  folder (and `STROBE_SYNESTHESIA_DATA` to its data folder,
  normally `%LOCALAPPDATA%\Synesthesia\Data`).
- **Needs work** (a Library filter, and a list in Diagnostics) shows the scenes that
  failed to load this run, each with its reason.
- **Controls** shows the playing scene's sliders, colours and buttons, each
  group in a card of its own and the output controls (master, colour,
  mirror, audio) in cards under them. It is in two places: large, as the
  **Controls** view on the rail (Ctrl+L flips between it and the library),
  and compact, as a tab of the panel for when another view is up. While
  the Controls view is up the panel shows Presets beside it rather than
  the same controls twice.
  The camera button in the status strip, or *Use frame as picture* in the
  Scene tab, saves the current frame as the scene's library picture.
- **Any control can react**: right-click it, or see *Making a control react*
  below.
- **Presets** (a tab of the panel): save the current look under a name in
  *Save the controls*, and click a preset in the list to recall it, or
  recall it from a controller. The active preset's cross deletes it (two
  clicks). A preset saved while a picture is
  chosen for `syn_Media` remembers it.
- **Editor** opens the scene's files, with their state beside the scene's
  name (Ready, Unsaved changes, Error). *Save* (Ctrl+S) writes them and the
  show keeps what it has; *Save and reload* (Ctrl+Enter) writes them and loads
  the scene again. *Revert* and *Restore backup* are in the **...** menu. If
  `scene.json` would not load, *Save and reload* writes nothing and shows
  the error with a button to its line and column. Lines are numbered. Select
  some code and press *Pin selection* (Ctrl+Shift+P) to keep it marked: pin as
  many parts as you like, click a pin's chip to go to it, and its cross to
  remove it. Pins follow their code as you edit, and last while the scene is
  open. *Ask about the code*, below, sends them to a model.

### Ask about the code

While the Editor is open, the side panel has an **Assistant** tab, which asks
the model set up in [*Settings > AI*](#your-own-ai-model) about the scene.

1. **Pause**, if it helps to look at one frame: the button at the head of the
   tab, or Ctrl+Shift+Space while typing. *Resume* lets it run again. The model
   is not sent the picture.
2. **Pin** the code you mean: select it and press Ctrl+Shift+P. Each pin shows
   as a ticked chip over the message box, naming its file and lines. Press a
   chip to leave that pin out of one message; it stays pinned.
3. **Ask**, or ask for a change, and press Enter (Shift+Enter makes a new
   line). The pins, the open file and any compile error on screen go with it.
   The answer arrives as it is written; **Stop** ends it.
4. **Accept or discard.** A change is shown as a diff: `+` lines are added, `-`
   lines removed. **Accept changes** puts them in the tabs as unsaved edits, so
   *Save and reload* applies them and Ctrl+Z takes them back. Parts that could
   not be placed are listed with the reason. The buttons stay over the
   message box while you scroll the diff.

**New conversation** forgets what was said. Changing the provider or model
starts a new one too, and nothing is kept after closing Strobe.

![The assistant tab with a proposed change](images/d1360-assistant-proposal.png)

### Making a control react

Right-click any control, on its row or on its card along the bottom, and
choose **React to the music**. It starts moving
with the bass at once, and its settings open under the row:

- **When**: a band of the sound (all of it, bass, mid, mid-high, high, or a window
  of your own, below); an event (beat, downbeat, drop, breakdown, new song); or an
  *LFO*, a steady movement of its own.
- **Do**: *Fall back* moves the control and lets it return to your value. *Step
  along* pushes it one step further each time, and it stays there; it is offered
  for a hue, which looks the same at both ends of its range. *Follow* keeps
  it as far as the band is loud. An LFO moves *One way* from your value or *Both
  ways*.
- The drawing beside them shows the movement, with a dot where it is now;
  click it to choose another shape, or for *Fall back* and *Follow* how the
  control answers: *Linear*, *Exponential* (small sounds move it less) or
  *Logarithmic* (small sounds move it more). A button an event presses has
  nothing to choose there. *Try it* shows a drop without waiting for one.

Under them are the settings of what you chose:

- **Attack** and **Release**: how long it takes to rise and to fall back.
- **Along**, **Steps a turn** and **Glide**, for *Step along*: a *Ramp* goes on
  from the other end and suits a hue, and an *Exponential* or *Logarithmic* one
  takes its small steps first or last; a *Triangle* or a *Sine* turns round and
  comes back. Glide is how long a step takes.
- **Shape** and **One turn**, for an LFO: in time with the music (1 beat to 16
  bars) or *Free*, at a speed you set.
- **Amount**: how far it goes, as a share of the control's range. Below zero
  it goes down instead of up.
- **Direction**, for a pad: *Both*, *Left-right* or *Up-down*.
- **Sensitivity**, for a button a band presses: how small a hit is enough.

The bar stays at your value and the bright line beside it is where the
control is now. Drag the slider, or move the fader mapped to it, and it reacts
round the new place. *Stop reacting* puts it back at exactly your value. For the
scene's own controls, Undo in *All controls* brings the reaction back, and *Stop
all reactions* is there too.

The word on the row (*Bass*, *Drop*, *LFO*) opens the settings again. Without
a mouse, press the Menu key or Shift+F10 on a control.

Sliders, knobs, pads and colours move; a colour goes lighter, or darker below
zero. A speed control runs faster or slower. A switch flips, a list steps
through its options and a button is pressed. Three output controls stay in your hands:
Master, Reactivity and Audio speed.

**A band of your own.** *Settings > Audio > Frequency window* shows the sound now.
Drag an edge, or the lit part whole, or press *Sub*, *Kick*, *Snare*, *Vocal* or
*Hats*; then set a control's *When* to *Window*. There is one window for the whole
app, kept across restarts, and it changes nothing else a scene hears. A preset
remembers that a control follows the window, not where the window was. Its two
edges can be mapped to faders, and the five picks to keys, buttons and pads.

A preset saves what reacts as well as the values, so a playlist cue with a
preset brings its reactions. A cue without one starts as the scene does.

A playlist that resumes after a restart brings back its scene's values and
reactions. A scene opened by itself starts as its preset called *default* says,
so save one by that name for a look you want back. Without one it starts as it
was made: the scenes that come with Strobe have a preset called *built-in*,
with a few reactions already on their controls. Your *default* wins over it.

**Flashing.** An LFO turns at most three times a second, and a switch, list or
button is moved by a reaction no more often than that. A slider that follows
hits has no such limit, so keep the amount low on brightness and the like when
flashing could harm someone in the room.

## Audio

On Windows, scenes react to **what the computer plays**: start a song in any
program and they follow it. On macOS and Linux they listen to the default
recording device. On Linux with PulseAudio or PipeWire, *Settings > Audio* also
offers *What this computer plays*, each output and each program that is playing;
this has not been tried on a real Linux machine yet.

- **Settings > Audio** chooses the device, and the choice is kept for the
  next start. A chosen device that is not plugged in is waited for; pick
  another, or the default, to stop waiting. With no input
  open, scenes keep playing and nothing reacts; the title bar says
  *No audio input*. It says *Listening, no music* when an input is open and
  hears only the room.
- For music from a mixer, a line-in or the room, choose *Default input* in
  Settings > Audio, or the device by name.
- **Windows privacy:** if a microphone or line-in never appears, check
  *Settings > Privacy & security > Microphone*. *Microphone access* and
  *Let desktop apps access your microphone* must both be on.
- **Settings > Audio > Levels and hits** shapes the reaction. *Room noise*
  is ignored: through a microphone, only a steady beat or loud sound
  counts as music, so people talking do not move the picture, and quiet
  music is picked up a few seconds in. *Ignore more* is for a noisy crowd,
  and *React to it* for music with no beat. What the computer plays always
  counts. Then
  a gain for each band, how fast levels rise and fall, how long a hit
  lasts, and *Quiet parts stay quiet*: turned down to 0, a breakdown is
  brought up to the level of the rest.
- **Settings > Audio > Moments in the music** says how readily drops and
  breakdowns are called, and new songs. Raise it if they are missed; lower
  it if they come when nothing happened. A mix that holds one tempo with no
  gap between songs is not heard as a new song: use the New song command.
- **The tempo** follows the music (*Auto*) until you tap it (*Tap*) or set a
  BPM (*Manual*); choose *Auto* to follow the music again. *MIDI* follows a
  clock from a mixer or sequencer. Click the BPM beside BLACKOUT for these, for
  one BPM up or down, half and double, and *Beat one*, which lines the bars up.
  *Settings > Audio > Tempo* has the same, and can round taps to a whole BPM.
  There, *Tempo source* chooses between the four, *Manual BPM* takes 50 to 220,
  *Adjust BPM* nudges, halves or doubles the current tempo, and *Round to whole
  BPM* (off by default) applies to taps only.
- **Settings > Audio > Half or double time** says which octave of the tempo to
  prefer when music can be felt at two speeds, such as drum and bass at 87
  or 174 BPM. *Automatic* picks the one a person would tap; *Prefer the
  faster reading* or *Prefer the slower reading* leans the other way when
  the music supports both, and can double or halve other music (a 90 BPM
  hip hop track as 180, a 124 BPM house track as 62). Use it when a track
  sits at the wrong speed and tapping the tempo each time is a nuisance;
  Tap tempo and a MIDI clock still win.
- `--audio synthetic` forces the built-in pattern, for testing without
  sound.
- `--audio ambient` is the built-in pattern with no beat: hits and beat
  triggers stay at zero, the levels swell slowly and the audio clocks run
  smoothly, so scenes keep moving without flashing on a beat the room
  cannot hear. Use it for a show with
  no microphone.

### What the audio numbers mean

A band's level is its RMS divided by its own recent peak RMS, so it runs from 0
to 1 whatever the volume: automatic gain, per band. The peak decays with a 10 s
time constant. The bands are fixed: bass 20 to 150 Hz, mid 150 Hz to 2 kHz,
mid-high 2 to 6 kHz, high 6 to 16 kHz.

The gains come after that and clip at 1. With a band's gain at 2, every level
above 0.5 reads 1.

| Setting | Range | Default | What it does |
|---|---|---|---|
| Reactivity | 0 to 4 | 1 | Gain on every level and hit. |
| Audio speed | 0 to 4 | 1 | Gain on how fast the music moves scenes, not on how strongly they react. |
| Bass, Mid, Mid-high, High | 0 to 2 | 1 | Gain on that band's level and hits, multiplied with Reactivity. |
| Level rise | 0 to 0.5 s | 0.03 s | Attack time constant (63% of the way). |
| Level fall | 0.02 to 2 s | 0.2 s | Release time constant; 95% down after three times this. |
| Hit fade | 0.02 to 1 s | 0.1 s | Release time constant of a hit. |
| Quiet parts stay quiet | 0 to 1 | 1 | At 0 the peak is the 10 s one alone, so a breakdown is brought up to full. At 1 a slower peak (45 s) is used when it is higher, so a breakdown stays lower. |
| Audio sync | 0 to 500 ms | 0 ms | Delays the reaction, for speakers that sound late. Kept for each device. |
| Channels | | All, mixed | Listens to all channels, one input or a pair. Kept for each device. |

## How the window looks

**Settings > Appearance** has seventeen themes, dark and light. Rest the pointer
on one to see the window in it, and click to keep it. *Customise* changes the
chosen theme's accent, background tint, brightness, text contrast and corners.
Each theme keeps its own changes, and *Reset this theme* takes them off. To write
a theme of your own, put a `.toml` file in `themes\` in Strobe's data folder; the
shipped ones in `crates/strobe-app/assets/themes.toml` show the format.

The same page has the interface size, density, the sidebar, a clock, the help bar,
tooltips, and what Strobe opens on.

- **Strobe title bar**: off uses the system's own.
- **Sidebar labels**: off shows only icons; **Open sidebar on hover** then opens
  it under the pointer.
- **Start maximised**: on by default.

**Settings > Appearance > Layouts** saves the open panes, their order and widths
under a name. *Apply* brings one back and *Delete* removes it.

## The output

- **In a VR headset** (experimental, only in a build you make yourself
  with `--features vr`): see [VR.md](VR.md) for the Vive Pro setup, the
  screen, dome, sphere and immersive modes, and the five scenes made for
  VR. *Settings > VR* holds the same choices in a page: what the headset
  shows, how far away it hangs, and whether the OpenXR loader and the
  headset are found, each failure in words, with **Try again**. Choices
  apply at once and are saved; `--vr` and its options win for one run and
  the page says which they hold. A build without `--features vr`, which
  every download is, has no VR page.
- **Pause** (P, or the button under the preview; Ctrl+Shift+Space while typing in
  the Editor) stops a scene that runs by itself on the frame it is showing,
  and **Step** (O, Ctrl+Shift+O) draws the next one. PAUSED shows on the
  preview and in the title bar. Save and reload while paused comes back at
  the same instant, though a scene's trails start over. With a playlist
  loaded, use Hold.
- **Show output** / F11 as above. **Blackout** (B, or the button) darkens
  the output while the scene keeps running in the preview.
- For a machine that starts Strobe by itself (a venue PC), put the output
  on the projector from the command line:
  `strobe --output-monitor 2 --fullscreen`. Monitors are numbered as
  **Settings > Output > Monitor** numbers them; `--fullscreen` alone uses the
  monitor saved there, or with none saved the one the output opens on. If monitor 2 is not connected yet (the
  projector is switched on after the computer), the output opens where it
  is and moves to the projector when it appears, unless someone has
  placed it by hand meanwhile.
- **Settings > Output** holds the render scale and adaptive
  resolution, which lowers the render size by itself when the GPU falls
  behind; `--no-adaptive` turns it off for a run. Both, and the monitor you
  chose, are there again the next time Strobe starts.
- **Changes** in *Settings > Output* is for scenes you load by hand; a playlist
  has its own. *Manual change* is a cut (the default), a crossfade or a fade
  through black, and *Change length* is 0.5 to 4 s (1 s by default). *Blackout
  fade* is 0 to 5 s; 0, the default, is at once.
- The output's look (brightness, hue, mirror, colour limits and the like)
  is under *Output (meta)* in Controls (the page or the panel's tab). It
  carries over from scene to scene. The controls work as Synesthesia's do:
  brightness, gamma, contrast, hue, saturation, reactivity and audio speed change
  nothing at their middle, 0.5, *Master* is full at 1, and *Fit or Fill*
  chooses whether a picture covers the frame or fits inside it. *Transition*
  gives a scene with song transitions a new look at once. Presets saved by
  an older Strobe are converted as they load. A playlist's `meta` values
  are read on the same 0 to 1 scale, so an old playlist that sets meta
  values needs them moved: brightness 0 becomes 0.5, for example.
- **Sharing the picture with another program.** Settings > Output > Sharing
  keeps a short list of **senders**, up to eight. Each is **Spout**
  (Windows: Resolume, OBS with the Spout plugin, TouchDesigner, MadMapper,
  Notch and anything else that reads Spout) or **NDI** (the network: OBS,
  vMix, Resolume or NDI Studio Monitor on another computer), and has its
  own switch, **name** (what a receiver lists: type a new one and press
  Enter) and **picture**, in one row; for NDI, **Groups and frame rate** are
  folded under the row until set or opened. **Add Spout** and **Add NDI** put
  a new one at the end; the cross takes one out; the switch turns one on or
  off while the show runs. Changing the picture or the frame rate changes the
  running sender without a receiver dropping out; a new name or group is a
  different stream and starts it again. The list is saved.
  Two senders of one protocol cannot share a name (a receiver could not tell
  them apart), and Settings says so when you try.
- **What goes out** depends on the sender's **picture**:
  - **The full output** is the finished picture, after the output's look and
    mirrors. **Blackout blackens it too**, so a mixer fed from Strobe goes
    dark with your projector: with a **Blackout fade** it dims over the same
    time as the output, stays black, and fades back up with it. While no
    scene is playing, black goes out, so
    a receiver that connects first shows black rather than nothing.
  - **The clean picture** is the scene before the output's look and mirrors,
    and blackout leaves it alone. Use it when a mixer wants the raw picture
    beside the show, or needs to keep a picture while the projector is dark.
    Spout or NDI can carry either picture, so an NDI stream can be clean.
  - **Shared size** is one setting for every sender: the picture's own, which
    follows the render scale, or a fixed size (720p to 4K) that a mixer input
    can rely on whatever the scene renders at.
- **Senders cost little to add.** Senders that carry the same picture share
  the work: the picture is scaled once, and read back from the graphics card
  once, for all the NDI senders of it. At most two readbacks a frame happen
  however long the list is (one for each picture), and a sender with nobody
  connected asks for none.
- **A sender that fails stays alone.** If one cannot start (NDI's runtime is
  missing, a name is taken) or stops (the network went), its own row says
  what happened in words, once, and Strobe tries it again by itself; the
  other senders and the show carry on.
- **NDI options**, for each NDI sender:
  - **Frame rate** caps how many frames a second go out (60, 50, 30, 25 or every
    frame); a lower rate eases a busy network.
  - **Groups** limit which receivers see the stream.
  - **Sound** sends what Strobe hears (the audio input it is analysing: a
    microphone, a line-in or what the speakers play) to everyone who can see
    the stream. It is **off** until you turn it on, for every sender, and
    stays off for settings saved before it existed. It sends every channel of
    the input at the input's own sample rate. With `--audio synthetic` there
    is no input, so there is no sound, and the row says so. If the input
    changes or goes away the picture carries on, and the sound returns with
    the input.
  - While no receiver is connected, Strobe does no NDI work at all: no
    picture packed and no sound taken from the input.
  - Each sender's row says what is going out: the size, how many NDI
    receivers are connected and the rate.
- **Settings from before the list** are kept: a Spout, clean feed or NDI
  sender you had turned on or named is in the list, under the same name.
- **From the command line**, for a launcher, for this run only (Settings
  stays as you left it). `--spout` turns on, and names, the list's first
  Spout sender of the full output (adding one if there is none),
  `--spout-clean` the Spout clean picture's, `--ndi` the NDI full output's;
  `--ndi-groups`, `--ndi-fps` and `--ndi-audio` (the sound, off otherwise)
  apply to every NDI sender:

  ```text
  strobe --spout "Strobe" --spout-clean "Strobe Clean" --ndi "Strobe" --ndi-fps 30 --ndi-groups "Stage" --share-size 1920x1080
  ```

  `--share-size picture` follows the picture.
- **Spout's library ships with Strobe** (D576): the release zip carries a
  64-bit `SpoutLibrary.dll` beside `strobe.exe`, so Spout needs nothing
  installed. Only a source build, or a zip older than v0.5.1, needs one put
  there by hand (or anywhere on the `PATH`): the `Spout-SDK-binaries`
  download from the Spout 2.007 release at
  [github.com/leadedge/Spout2](https://github.com/leadedge/Spout2/releases),
  from its `MT/bin` folder, which needs no Visual C++ runtime. A 32-bit copy
  (some applications ship one) cannot be loaded by the 64-bit build, and
  Settings says so. If a receiver lists the sender but shows black, often on an Intel
  GPU, open SpoutSettings and turn on CPU sharing.
- **NDI needs its runtime**, which NDI Tools installs, from
  [ndi.video/tools](https://ndi.video/tools/). Strobe loads it when NDI is
  turned on, and says so if it is missing. NDI® is a registered trademark of
  Vizrt NDI AB.

### Palettes

A palette puts the whole output into up to five colours of your choosing: the
dark parts of the picture take the palette's dark colours and the bright parts
its light ones, over black. It works on any scene and is off until you choose
one.

- In the output controls, under **Palette**, click the row that says which
  palette is on. A list opens under it: **None**, ten built-in palettes, then
  your own. Click them one after another and watch the output. **Palette
  Amount** mixes the palette with the scene's own colours. **Reset output**
  turns the palette off with the rest.
- **From a picture...** takes five colours out of a PNG or JPEG: a poster, a
  record sleeve, a photo of the room. While the list is open you can also drop
  the picture on the window. Give the colours a name and press **Save and
  use**. To remove one of yours, choose it and press **Delete** twice.
- **On a controller:** map Palette Amount like any other control, or make it
  react to the music. The command `next_palette` steps through the palettes
  and then to none; give it a pad, a key or `/strobe/cmd/next_palette`.
- **In a preset:** saving a preset saves the palette with the other output
  settings.
- **In a playlist:** set it on a cue's card, or write `palette = "Ember"` on a
  cue, in a section's `defaults` or in the playlist's. `palette = "none"` turns
  it off. A cue that names none keeps the one that is on.

Your palettes are in `palettes.toml` in the settings folder, as names and
`#RRGGBB` colours, so you can edit them or copy them to another computer. If a
playlist names one that is not there, the scene plays in its own colours, and
the log and the Palette row say so.

## Media behind a scene

Scenes that read `syn_Media` show a picture, a looping folder of
pictures (PNG or JPEG) or, on Windows, a webcam, a Spout sender or an
NDI source.

- In the panel's Scene tab, **Media > Choose** takes a file or folder
  path; *Scene's own* gives the scene its own back. Dropping a picture or a folder of
  pictures on the window does the same.
- **Media > Camera** lists the webcams and shows the one you click. From
  the command line, `strobe.exe --list-cameras` prints their names and
  `--media "camera:<name>"` shows one; a cue can name one the same way.
  A camera that fails or is unplugged shows black, says so once, and comes
  back by itself when it can. **It has not yet been tried with a real
  camera**; please report what you find.
- **Media > Spout** lists the Spout senders running on this computer
  (Resolume, TouchDesigner, OBS with its Spout plugin, another Strobe) and
  shows the one you click; **Media > NDI** lists the NDI sources found on
  the network. From the command line, `--list-spout` and `--list-ndi`
  print their names, and `--media "spout:<name>"` or `--media
  "ndi:<name>"` shows one; a cue can name one the same way. A sender that
  pauses keeps its last picture; one that closes shows black, says so
  once, and comes back by itself when it starts again. Spout uses the
  `SpoutLibrary.dll` that ships beside `strobe.exe`, as Spout output does; NDI needs the NDI 6
  runtime from NDI Tools ([ndi.video/tools](https://ndi.video/tools/)).
  Both have been tried Strobe to Strobe, and NDI from OBS; please report
  how other apps' feeds behave.
- A playlist cue can name its own media, and that wins for the cue.
- Very long sequences are shrunk to fit 192 MiB of memory rather than cut
  short.

## A new look for each song

Some scenes change their look when the music does: a number jumps to
another of its values, or a colour scheme fades into the next (Synesthesia's
`HARD_TRANSITIONS` and `SMOOTH_TRANSITIONS`; many of its own scenes have
them). The panel's Scene tab says "A new song gives it a new look" for such
a scene.

- With live audio, Strobe listens for the next track: a gap between tracks,
  or a new tempo that holds. A DJ mix that keeps one tempo with no gap is
  not heard.
- **New song** (the button in the Scene tab, the command palette, or a
  MIDI pad or OSC address mapped to `new_song`) says a new song started.
  It does what a heard one does, a playlist cue that waits for a new song
  included.

## Command line

`strobe.exe --help` lists every flag. These are the ones a show machine
uses; each applies to this run only and none changes your saved settings.

| Flag | What it does |
|---|---|
| `--scene <name>` | Load this scene at start: its folder's name, or a unique beginning of it. |
| `--show-output` | Show the output window at start. |
| `--render-scale <0.25 to 1.0>` | Render at a fraction of the output's size (default: the one in Settings). Adaptive resolution may still move it; add `--no-adaptive` to keep it where you put it. |
| `--no-midi` | Do not open MIDI input devices. |
| `--no-gamepad` | Do not read game controllers. |
| `--osc` | Listen for OSC on this computer, port 9000 unless `--osc-port <port>` says another. |
| `--osc-all-interfaces` | Let other computers on the network send OSC. OSC has no password. |
| `--show-control <file>` | Read mappings, macros and fav slots from this file. |
| `--blackout` | Start with the output blacked out. |
| `--listen` | Accept shaders from the "Send to Strobe" browser userscript, on this computer only (127.0.0.1). |
| `--listen-port <port>` | The port `--listen` uses. |
| `--no-texture-download` | Do not download Shadertoy textures when importing; they read black and are listed in the scene's `images/pending-assets.json`. |
| `--theme <id>` | Use this theme, for example `high-contrast`, instead of the saved one. |
| `--density <comfortable or compact>` | Use this density instead of the saved one. |

## Playlists

A playlist is a TOML file listing scenes in sections, with how long each
plays and how it hands over. `playlists\example.toml` (in the source
repository) shows the format.

- **Playlist** opens one: type its path and press **Open**, or press
  **Browse...** to choose it in the system's file dialog (it opens at
  once). You can also start with `--playlist <file>`, or drop the `.toml`
  file on the window. The page lists the last five playlists that loaded
  under **Recent**, each with **Open**. With a playlist loaded, **Open...**
  in its header chooses another. **Generate** builds a section from your
  library by tag and length. Its *Exclude* field leaves out scenes with a
  tag (`heavy`) or a name, and the preview says which were skipped.
- To build one by hand, Ctrl-click the scenes in the Library in the order
  you want and press **New playlist from these**. Or use a card's **...**
  menu: *New playlist from this scene*, then *Add to playlist* on each of the
  others. It starts playing at once. **Save** asks where to keep it.
- Select a cue to change its length, transition, preset, media or palette; the
  card says where each setting comes from: *Overridden* on the cue,
  *Inherited* (from the section or the playlist), or *Mixed* when the
  selected cues differ. *Inherit* hands a field back to what it inherits.
  Ctrl-click several cues to change them together, Shift-click to take
  the run from the selected cue to the one you click, or press Ctrl+A
  over the list for every cue; a mixed field writes only what you type. Drag a scene from Library onto a cue to add it after.
- **Paste a Shadertoy link** (Ctrl+V with the pointer over the cue list)
  to import that shader as a new cue after the selected one.
- A cue can also end on the music: `advance = "audio-drop"`,
  `"audio-breakdown"` or `"audio-song"` (the next track started: a gap
  between tracks, or a new tempo), alone or in a list such as
  `["timer", "audio-song"]` for whichever comes first. They need live
  audio. A DJ mix that keeps one tempo with no gap gives no song change;
  **New song** tells Strobe instead.
- **Record moves** records what you do with the controls into the cue that is
  playing: press it, move sliders, pads, colours and buttons with the mouse,
  a controller or a phone, and press **Stop recording**, or let the cue end.
  The strip at the bottom shows REC meanwhile. From then on the cue makes the
  same moves each time it plays. A cue counted in bars or beats counts them in
  beats while the tempo is sure, so they follow the music's speed.
  - Touch a control while the cue replays it and it is yours until the cue
    ends. Next time the cue replays it again.
  - The cue's card lists the recorded controls, each with **Clear**, and
    **Clear all**. Recording a control again replaces its moves and no other's.
    *Hold* keeps the last values when the recording runs out, *Loop* starts it
    over.
  - Both have a command (*Record control moves*, *Clear recorded moves*) for a
    key in Settings, a MIDI pad or OSC. The master is never recorded.
- **Save** writes the file. Comments you wrote in it are kept. Until then
  the page and the cue card are marked *Unsaved*.
- A playlist resumes where it was if Strobe is closed mid-show;
  `--no-resume` starts from the top.
- If the `--playlist` file cannot be loaded at launch (missing, unreadable
  or invalid), the log says why and the last scene you played (or the
  library's first) plays instead of a black output.

## Controllers: MIDI, gamepads and OSC

**Mappings** connects MIDI devices, game controllers and OSC (off by default;
turn it on and choose a port). *Learn* binds the next knob, fader, pad, stick,
button or OSC message to whatever you click. **Macros** are named controls that keep working across
scenes; each can have a reach, a colour, a glide (smoothing) and a
keyboard key that drives it while held. Drag a macro's row, or use its
arrows, to change the order. Each row says which control it reaches in the
playing scene, or that the scene has none and it waits for one that does.
Two macros that drive the same value are marked *Conflict*: both still
move it, and the last one moved wins. A macro the file could not read is
kept as *Broken* until you delete it.

### Game controllers

Plug in an Xbox, PlayStation or Switch controller, or pair it over Bluetooth in
Windows, and it is listed under *Gamepads* in Mappings. To map it, right-click a
control, choose *Map to MIDI, gamepad or OSC*, then push a stick, pull a trigger
or press a button. For an XY control, push a stick: both directions are
mapped at once.

- **A stick pushes.** The control moves while you push, faster the further you
  push, and stays where you let go. In the mapping's options, *Speed* sets how
  fast, and *Stick* can be set to *Follow position* instead: the control is where
  the stick is, and goes back when you let go.
- **A trigger follows your finger**, and goes back when you let go.
- **Buttons** flip a switch, fire a trigger, recall a favourite slot or run a
  command such as Next scene.
- **If a control drifts by itself**, raise the mapping's *Dead zone*.
- **If it is unplugged**, what it was moving stops where it is. Plug it back in
  and it carries on; its mappings are kept while it is away.

**Windows sends a game controller only to the program in front**, so it works
while a Strobe window has the focus. Game controllers are not read on Linux yet.
**No real controller has been tried yet**; please report what you find.

### Options of a mapping

- **Fader**: *Pickup* waits until the fader reaches the control's value, so
  nothing jumps; *Jump* follows at once.
- **Knob type**: *Absolute* for a fader or a knob with stops. An endless encoder
  needs one of the three encodings; *Click size* is how far one click moves it.
- **14-bit** pairs a controller with the one 32 above it, for a finer fader.
- **Velocity** follows how hard a key is struck.
- **Press at** is where a fader counts as pressed when it drives a button.

*Send MIDI feedback* sends each mapped control back to its device, for motorised
faders and LED rings. It needs a mapping on a named device.

### OSC

With OSC on, nothing needs mapping: `/strobe/control/<name>`,
`/strobe/cmd/next_scene` and the like work at once. A TouchOSC layout
made for Synesthesia also works for scene and meta controls (by name or as
`/controls/global/slider/1`), fav slots, `/presets <name>` (recalls that
preset) and playlist next, previous and play; its other addresses are
ignored.

- **Port** is 9000 (UDP) unless you change it.
- **All network interfaces** lets other computers send. OSC has no password:
  anyone who reaches the port can change scenes and black out the output. When it
  is off, only this computer can.
- **Send feedback** sends the show's state back on the same addresses, to the
  **Feedback address** (port 9001 by default), at most 30 times a second.

## Remote control from a phone

A phone or tablet on the same Wi-Fi can run the show. The page is laid out
like a phone app, with tabs along the bottom:

- **Show**: a small live picture of the output, the current and next scene,
  the cue's time left, Next and Previous, Hold, Restart, +30 s, Skip
  section, Tap tempo and Blackout.
- **Cues**: the playlist. Tap a cue, then **Jump**.
- **Scenes**: the library as a grid of pictures, with a search box. A scene
  with no picture shows the same coloured cover as on the desktop. Tap a
  scene, then **Load**.
- **Pads**: your favourite slots, pinned macros (a macro plays while you
  hold it) and the playing scene's presets.
- **Mix**: faders for master, brightness, reactivity and audio speed, the
  input level and the tempo.
- **Stats**: the frame rate, GPU and CPU time and dropped frames, as
  Strobe measures them.

If more than one Strobe runs on the network, tap the name at the top to
pick another; each one approves the phone on its own screen the first
time. A Strobe from before this version shows the Show tab's buttons
only. It is a web page that
Strobe serves itself; there is nothing to install, and no account or
internet connection is involved. **It has not yet been tried on real
phones**; please report what you find.

**It is off until you switch it on**, and it never switches itself on at
launch.

1. Open **Settings**, choose **Remote**, and switch on **Let others
   connect**. *Address* under *Network*, at the bottom of the page, stays
   empty to use this computer's address on its network, or takes one of its
   own addresses. Strobe refuses a public internet address.
   To start it with Strobe instead, add `--remote` to the shortcut's
   *Target* (and `--remote-bind 192.168.1.20` or `--remote-port 47812` if
   you need them).
2. **Windows Firewall** asks, the first time, whether Strobe may accept
   connections. Allow it on **private networks only**, never public ones.
   If you dismissed the prompt, allow `strobe.exe` for private networks in
   *Windows Security > Firewall & network protection > Allow an app through
   firewall*. Your network must also be set to *Private* in Windows'
   network settings.
3. *Phone address* shows an address such as `http://192.168.1.20:47812/`.
   Type it into the phone's browser exactly as shown: a name instead of
   the numbers is refused, on purpose.
4. The phone's page asks for a name for the device (*Lighting desk iPad*,
   say). Type one and press *Ask*.
5. Strobe shows *"Lighting desk iPad, iPhone at 192.168.1.23 wants to
   control the show"* at the top of the Remote page, and the title bar says
   so. Press **Approve** if that is your phone, **Deny** if it is not. The
   phone is paired and keeps working after both restart; it does not ask
   again. Anyone on the network can ask, so approve only a device you
   recognise: the address in the request is where it really came from.

**The title bar shows "Remote on"** with the number of connected phones
whenever it is listening, and a **Stop remote** button beside it. Stop
drops every phone at once. *Paired devices* lists each one under the name
it asked with (a desktop under its computer's name), with what it is (a
phone remote, or a Strobe desktop), the address it last connected from,
when it was paired and last seen, and whether it is connected now.
**Revoke** (or **Revoke all**) there makes a phone pair again; a connected
one is dropped at once. Revoking works with the remote off too.

On the phone, Blackout sends "black out" or "bring it back" according to
what the screen last showed, never a plain toggle. If the connection
drops (the phone slept, the Wi-Fi roamed) the page says so, disables its
buttons and reconnects by itself. *Forget this device* on the page
removes its pairing from that browser.

**Use it only on a network you trust.** The remote is plain HTTP, not
HTTPS: someone on the same Wi-Fi who is watching the traffic can see the
phone's key as it is issued, and could then control the show until you
revoke it. A home or venue network you
control is fine; a public or shared Wi-Fi is not.

**Keep it on the home screen.** The remote can be installed as an app.
Through your own HTTPS proxy (`--remote-proxy`), Chrome offers
*Install app* at the foot of the page, and the installed remote opens
even with Strobe off, saying it is looking for Strobe until it connects.
Over plain HTTP, use the browser's *Add to Home Screen* (on an iPhone,
from the Share menu): it opens full screen, but only while Strobe is
reachable. The projector page installs the same way.

### Control another Strobe desktop

Both computers must run a build with desktop control support. On the host,
open **Settings > Remote** and switch on **Let others connect** and **Allow
full desktop control**. Other Strobes on the same network now list it by
its computer name.

On the controlling computer, open **Settings > Remote**. Under **Control
another Strobe**, the host appears within a couple of seconds, marked
*Ready*; press **Connect**. On the host, a banner says *"STAGE-LAPTOP at
192.168.1.40 wants to control this Strobe, files included"*, and the title
bar warns too: press **Approve** (or **Deny**). There is no code to type.

A host that is not listed (a different subnet, or a network that drops
broadcasts) is reached with **Connect by address**: its IP, and the port
if it is not 47812, for example `192.168.1.20`. It asks for approval the
same way. Windows asks the host, once, whether Strobe may accept
connections: allow private networks, which covers both the remote and its
discovery reply (UDP port 47813).

A request names the computer and the address it really comes from. Any
computer on the network can ask, so only approve one you recognise. Four
requests can wait at once, one per address, and an address you deny waits
30 seconds before it may ask again.

Text is sharpest when both computers use the same display scale (for
example both at 100 %). The controller draws the host's window from the
host's own text rendering, so with different scales (a 4K host at 150 % and a
1080p controller at 100 %) the picture is the right size but its text is
softer. When the controller's screen is the coarser of the two, Strobe draws
the host's text with smoothing so small text stays readable, but only
matching scales make it sharp. The host's mouse cursor (an I-beam over a
text field, resize arrows over a splitter) is shown over the picture. Typing
with an input method (Japanese, Chinese, Korean) works: the unfinished text
shows in the host's field and your system's candidate list opens at the
host's caret.

The host's entire Strobe control window replaces the controller's local UI.
Click in the image to focus it, then use its controls, keyboard shortcuts,
editor, playlist, presets and file operations as usual. All edits, imports
and file paths refer to the **host computer**. Clipboard text can be pasted
into the host; Copy/Cut in a host widget returns selected text to the
controller. Paste at most 64 KiB at a time, 32 KiB in a one-line field. Local file drops/uploads and
operating-system dialogs are outside this Strobe window stream.

The host's window is not sent as a picture. The host sends what its window
draws (its shapes, its text and the thumbnails on screen) as data, only when
something changes, and the controlling computer draws it itself: sharp, and
at full size, exactly as the host's window shows it. The host's window does
not change while it is controlled; only its title bar says so. The
controlling computer adds no bar of its own: the address and **Return to
local Strobe** sit at the right end of the bottom status bar, and pointing at
the address shows the host's performance line. If the
controlling window is smaller than the host's, the drawing is fitted into it.
On the Controls page and the side panel, every control's
row is drawn by the controlling computer itself as well, so sliders,
toggles and buttons there move as fast as your hand, and only their values
cross the network. Both computers need a build from 2026-12-17 or later for
the drawing (D870). With an older host, the window arrives as a picture a
few times a second, fitted into the viewer, as before.

The scene preview is live on the controlling computer (D878). A current
host sends a small picture of its preview (at most 384 pixels across, about
ten times a second when the scene moves) and the controller draws it in the
preview's own place in the host's window; if nothing arrives for two
seconds it is dimmed. **Hide preview** / **Show preview**, small, in the line
at the right end of the bottom bar, switches it off and on; it starts on. A
host from before D878 never sends the picture, so there the preview stays
out of the window ("Preview off while another Strobe controls this one"),
and no switch is offered. Either way, watch the projector output for the
real picture. The window itself is only sent when something in it changed,
which keeps the host's processor free for the show.

**Return to local Strobe** always belongs to the controlling computer;
Ctrl+Shift+F12 is its keyboard shortcut (Command+Shift+F12 on macOS).
Only one desktop can control a host at once. The host title bar says
**Desktop access on**, and **Desktop controlled remotely** (with a warning
sign) while a controller holds the controls; **Stop remote**, disabling full
desktop access, or revoking the controlling device disconnects it and
releases held inputs. Existing phone tokens retain performance-only access,
even while desktop access is enabled. Desktop approval is a separate
permission.

A controller can do anything in the host's Strobe window except widen who
can reach the host: pairing or approving devices, starting a listener,
switching desktop access on, changing OSC and connecting the host to another
desktop are refused from the remote and must be done at the host itself.
Treat a full desktop approval like handing someone the host's keyboard: it
includes editing and saving scenes, typing host file paths and quitting.

When a session ends, both computers say why (the host's log, and the card
on the controller: the host closed it, the connection was reset, it timed
out, a frame was refused; D879). A desktop that you approved and that was
live when the connection dropped reconnects by itself, with no second
approval: the last picture stays, dimmed, under **Reconnecting**, and it
tries again after 1, 2, 4 and 8 seconds, then every 15, giving up after ten
tries with no picture. Then press **Reconnect**. The pairing is kept only in
memory during the controller's app session and its credential is rotated on
each connection; after restarting the controller, the host approves it again.
A refusal from the host (revoked, not paired, a different version) is final
and offers **Ask again**; a host address that was never reached is not
retried. On the host, a desktop pairing is never saved: switching full
desktop access off, **Stop remote** or restarting Strobe revokes every
desktop pairing, so each new session is approved again. Phone pairings are
kept.

The native client uses a private IP connection on the trusted LAN; it does
not use the HTTPS proxy described below. The host's window follows at up to
30 frames a second, and a viewer at most 4096 points on a side. With an
older host the picture is limited to five frames a second and 4096 pixels
per edge. Input is disabled while the host is not heard from, and queued
input is never replayed after reconnecting. Rendering the projector output continues on the host.

### Venue mode: an unattended show machine

Normally pairing a desktop needs someone to click **Approve** at the host.
At a venue the show machine may have no screen, so venue mode replaces the
click with a **trust file**: a small text file holding a secret. A controller
that proves it has the same file is paired for full desktop control, with no
approval.

**1. Make the file, once, on any computer you own.**

```text
strobe --make-remote-trust "C:\Users\you\venue.trust"
```

Strobe writes 32 random bytes as hex, tells you what to do next, and refuses
to overwrite a file that is already there. Keep it in your user profile (the
default permissions on your profile folder let only you and administrators
read it) and never post it, email it or commit it. On Linux and macOS the
file is created readable by you only, and Strobe will not use one that other
users can read.

**2. Copy it to the other computer.** Use a USB stick or a copy over a
channel you trust, and delete the stick's copy afterwards. Both computers
use the same file.

**3. Start the show machine** (start-up shortcut or script):

```text
strobe --remote --allow-desktop-control --remote-trust "C:\Users\you\venue.trust" --fullscreen
```

**Windows Firewall, before the first unattended start.** The first time
Strobe listens on the network, Windows asks whether to allow it. On a machine
with no one at the screen nobody answers, and Windows quietly adds **Block**
rules for `strobe.exe`, so the laptop cannot connect. Seen on a Ryzen 3 3200U mini PC.
Do one of these once, as an administrator, before the show:

```text
netsh advfirewall firewall add rule name="Strobe remote" dir=in action=allow program="C:\path\to\strobe.exe" enable=yes profile=private
```

or start Strobe once with `--remote` while someone is at the screen and click
**Allow** on the private network. If Block rules already exist, delete them in
*Windows Defender Firewall > Advanced settings > Inbound Rules* (both are
named `strobe.exe`). A rule is per program path, so a new build in a new
folder needs it again.

`--remote` starts the listener (it retries every few seconds if the network
is not up yet at boot). With no `--remote-bind`, it listens on the address
Windows gives the machine, and if that address changes while Strobe runs
(the machine booted before the router and took a temporary `169.254.x.x`
address, or the router handed out a new one) the remote moves to the new
address within about 10 seconds; the log says so, and connected devices
reconnect. Ask the router for a fixed address (a DHCP reservation) for the
show machine, so the laptop's `--control` address stays right. An address
given with `--remote-bind` is never changed. `--allow-desktop-control` switches **Allow full
desktop control** on for this run; `--remote-trust` names the file, which is
read once at launch. Give the whole path, as above: a bare `venue.trust` is
looked for in the folder Strobe was started in, and a scheduled task starts it
in another one (often `C:\Windows\System32`). Strobe turns whatever you give
into the whole path it reads, so the log names exactly where it looked. If the
file cannot be used, Strobe says so in its log and carries on without trusted
pairing, so the show still starts. Nothing here is
saved: after a restart the switches come from the command line again.

**4. The laptop.** Copy the trust file to the laptop (step 2), then start
Strobe there with the show machine's address:

```text
strobe --control 192.168.1.50:47812 --remote-trust "C:\Users\you\venue.trust"
```

`192.168.1.50` is the show machine's address, shown in its **Settings >
Remote** (and in its log); the port is `47812` unless you started it with
`--remote-port`. A bare IP takes `47812`. The laptop opens straight into the
show machine's window, with no click anywhere, and reads the file when it
connects. `--control` is for the laptop only: it cannot be combined with
`--remote`. Without `--remote-trust`, `--control HOST:PORT` opens
**Settings > Remote** at *Control another Strobe* with the address filled in,
to connect with the host's approval.

Or, from the running laptop, open **Settings > Remote**, and under *Control
another Strobe* type the address in **Connect by address**, tick **Use a
trust file (venue mode)**, type or paste the file's path and press
**Connect**. Strobe remembers the address, the path (never the
file's contents) and the choice for next time.

**If the connection drops, the laptop reconnects by itself.** After a host
restart, a Wi-Fi blip or the show machine booting later than the laptop, the
viewer keeps the last image dimmed and says **Reconnecting... (attempt N)**
and why. It tries again after 1 s, 2 s, 4 s, 8 s and then every 15 s, for as
long as it takes, and takes the controls back when the host answers. Press
**Disconnect** to stop. If the host says no, it stops and says why instead:
the file is not the one the host was started with, the controller was
revoked at the host, or the host was not started with `--remote
--allow-desktop-control --remote-trust FILE`. **Reconnect** tries the file
again once you have fixed it. (A connection approved at the host keeps its
manual **Reconnect**.)

What you see at the host: the title bar says **Desktop controlled remotely**
while the laptop is in control, and **Settings > Remote** lists the laptop
under its controller id (its computer's name) as *Strobe desktop, trusted by
the venue file*. **Revoke** there ends that
session and refuses that controller until Strobe restarts. **Revoke all**, or
switching **Allow full desktop control** off, shuts the trust file out;
switching it off ends every desktop session at once, and trusted pairing is
refused while it is off.

**What it protects, and what it does not.**

- **Whoever has the file has full control** of the show machine: scenes,
  files, quitting. Treat it like a key. If it may have leaked, make a new one
  and relaunch both computers.
- **LAN only, plain HTTP.** The secret is never sent. The laptop answers a
  fresh random challenge with a keyed hash that is good once, for that host
  only, so someone watching the network cannot learn the secret or replay an
  earlier answer. But the picture and your clicks and typing are not
  encrypted, and someone able to sit between the two machines on your
  network could hijack a session. Use a network you control, not a public one.
- Wrong guesses are slowed and logged: a few free tries per address, then
  pauses that grow to five minutes, and a shared pause if many addresses fail
  at once. A flood on the network can therefore delay a *new* connection for a
  while; a session already open is not affected.
- Keep the file out of any folder Strobe writes scenes to: a controller with
  the full UI can save files on the host.

### Watching a show's frame rate from another computer

When you control another Strobe, point at *Controlling* and the address, at the
right end of the bottom status bar, to see the host's performance line, updated
every second. A host running an older Strobe sends none.

To watch without taking control, and without the picture stream that the
viewer uses, start Strobe on the other computer like this, with the venue
trust file:

```text
strobe --watch-perf 192.168.1.50 --remote-trust "C:\Users\you\venue.trust" --perf-csv "C:\Users\you\soak.csv"
```

The show machine must be started as in venue mode above. Strobe opens no
window. It writes a row to the CSV file every second, which opens in a
spreadsheet. It keeps going until you press Ctrl+C in the window you started
it from, or for `--perf-seconds N` seconds, and reconnects by itself if the
network drops. The command prompt or PowerShell gives you the prompt back at
once, but the lines print there and Ctrl+C still stops it. If you start it
by double-click or as a scheduled task there is no window to press Ctrl+C in,
so give it `--perf-seconds`. In PowerShell `> perf.txt` captures nothing: use
`--perf-csv`. Watching costs the show one small message a second.

### HTTPS through your own proxy (advanced)

Strobe has no certificate of its own, and it will never ask you to click
past a browser's security warning. If you own a domain name, you can put
the remote behind HTTPS yourself, with a reverse proxy on the same
computer. That encrypts the traffic, so the phone's
key can no longer be read off the Wi-Fi. **This has not been tried on real
phones yet.**

1. In your domain's DNS, point a name at this computer's LAN address, for
   example `strobe.example.com` to `192.168.1.20`. Some routers refuse to
   answer a public name with a private address ("DNS rebinding
   protection"); allow your name there if the phone cannot find it.
2. Run a reverse proxy that gets a real certificate for that name.
   [Caddy](https://caddyserver.com) with a DNS-provider plugin can do it,
   since a LAN-only address cannot pass the usual web challenge. Its
   configuration is one block:

   ```
   strobe.example.com {
       reverse_proxy 127.0.0.1:47812
   }
   ```

3. Start Strobe with `--remote --remote-proxy strobe.example.com`. With no
   `--remote-bind`, the remote then listens on `127.0.0.1` only, where the
   proxy reaches it. Strobe accepts that name only from this computer,
   which means only from the proxy. It accepts the socket only from the
   page at `https://strobe.example.com`.
4. Open `https://strobe.example.com` on the phone and pair as above.

The proxy, its certificate and its renewals are yours to run: Strobe
does not run them or check them.

## Projector power

Settings > Projectors switches networked projectors on and off over PJLink,
with a Panasonic's own NTCONTROL as a fallback (D502).

1. Switch on **Projector control**.
2. Under **Connections**, Add each projector: a name, its address on the
   projector network and its PJLink password (empty for none), then Save.
3. Each projector shows its power, input, lamp or laser hours and errors,
   read every 30 s. **On** switches it on; **Off** asks once more
   ("Confirm off") before it switches off.

A projector warming up or cooling down takes no command, so Strobe waits
(up to five minutes) and never sends one mid-transition. A lamp projector can take
three minutes to cool.

**Web page** serves a page with the same On and Off for a phone on the venue
Wi-Fi or your tailnet. It asks for a password: set it as **Page password**
under Connections (at least 8 characters) and Save. **Copy link** copies the
page's address; a phone signs in once and stays signed in until the password
changes. It is plain HTTP: never forward its port.
*Listen on* set to Auto uses Tailscale when it is up, else Wi-Fi.

**NTCONTROL fallback** is for Panasonic only: when PJLink fails it uses the
projector's own web interface, with the *Web user* and *Web password* you give it.

The settings live in `%LOCALAPPDATA%\strobe\projectors.json`. To have the
page when Strobe is closed, and the `pj` command line, see
[`tools/projector-control`](../tools/projector-control/README.md).

## Importing from Shadertoy

The **Import** pane (on the rail) takes a Shadertoy URL or id, or an exported
`.json` file, and writes a scene into `user-scenes\shadertoy-imports`,
not into the library folder, since an imported shader is someone else's
work (D547). The Library lists it from there, with a picture rendered for
it. **Browse...** chooses
the file in the system's dialog and imports it at once; dropping a `.json`
on the window does the same. Scene folders (*Settings > Library*) and
a venue trust file (*Settings > Remote*) have a **Browse...** button too.
While a file dialog is open the show keeps playing: the dialog runs beside
Strobe, not in front of its frame loop.

*Half-float buffers* on the Import page is for a slow machine: imports made from
then on run faster, but long build-ups of light or motion can stall.

**Licences are your responsibility.** Most Shadertoy shaders are
CC BY-NC-SA 3.0: no commercial use without the author's permission.
Strobe records each import's author and source in the scene; check them
before using a shader at a paid event.

**Generate controls** is on the Controls view (and the panel's Controls tab)
whenever the playing scene has no controls. It measures the scene's numbers
in the background, while the show keeps playing, and proposes controls for
the ones that change the picture. In the review you keep or drop each one,
rename it and set a slider's range, then choose:

- **Save to this scene** writes the kept controls into the scene itself and
  reloads it. Every file it replaces is backed up first, so the Editor's
  *Restore backup* undoes it. It refuses, and changes nothing, if the scene
  was edited while it was being measured, or is open in the Editor with
  unsaved changes.
- **Open** (or **Keep as**, once you have edited the review) keeps them in a
  copy, `<name>-auto`, and leaves the original untouched. A copy you already
  have is left alone: the next one is `<name>-2-auto`. A copy is the only
  choice for one of Synesthesia's own scenes, which Strobe never changes.
- **Discard** throws them away.

A scene that already has controls gets *Add generated controls* in the
panel's Scene tab, which adds new ones beside them in the same way.

## Making a scene from a picture

The website's sandbox at `/play` has **From image**, which makes new scenes
inspired by a picture: its colours and feel, drawn by the scene's own rules.
It is not a copy, and it never samples the picture.

1. Choose a picture and drag the corners onto the part that matters. A
   straightened painting gives far better colours than a photo of a room.
2. Check the layout, motif and mood, and click any that look wrong. To have them
   read for you, use *In this browser* (a one-off download of about 89 MB; the
   picture stays on your machine) or *Free service* (sends a small copy, keeps
   nothing, and is limited each day).
3. Press **Make scenes** and pick from the gallery. It opens in the editor with
   its controls, and exports as a `.synScene` for the app like any other scene.

The built-in templates cannot draw a particular subject. For a one-off scene,
open **Use your own AI model**, then sign in with OpenRouter or paste an API key
from Anthropic, OpenAI or Google. The picture goes from your browser straight to
that provider, your key never reaches Strobe's site, and it may cost you money on
that account. A ChatGPT or Claude subscription does not include an API key.

Every scene is screened for flashing and rejected if it fails. That is a check
and not a certificate, so take care if your audience may include people with
photosensitive epilepsy.

## Your own AI model

*Settings > AI* connects Strobe to a model on your own account, for the scene
editor's assistant ([*Ask about the code*](#ask-about-the-code)). Nothing is sent
until you press one of the page's buttons or send a message there.

1. Pick the **AI provider**: Anthropic, OpenAI, Google, OpenRouter, Ollama on
   your computer, or a custom server that speaks OpenAI's Chat Completions.
   Ollama and a custom server also take a **Server address**; with a key, a
   server on another computer must be reached over `https`.
2. Paste your **API key** and press **Save**. It goes to your computer's
   credential store (Windows Credential Manager), not to any Strobe file, and is
   not shown again. **Remove** deletes it. Ollama needs no key.
3. Type a **Model** id, or press **List models** and click one.
4. Press **Test connection**. It sends one very short message, so a paid
   provider bills it as a very small request.

A ChatGPT or Claude subscription does not include an API key.

![Settings, the AI page](images/d1354-ai-settings.png)

## Graphics

Strobe tries the GPU's OpenGL driver first and falls back to ANGLE
(Direct3D 11) by itself if it fails. You can choose:

- `strobe.exe --gl angle` forces ANGLE (try this first if scenes draw
  wrongly or the app will not start);
- `strobe.exe --gl native` forces OpenGL;
- `strobe.exe --gl angle-vulkan` runs ANGLE on the GPU's Vulkan driver
  instead of Direct3D 11, and `--gl angle-d3d11` and `--gl angle-gl` name
  its other backends. If ANGLE cannot start on the one asked for, Strobe
  says so and does not quietly use another;
- `strobe.exe --diagnose` writes a report of the machine, GPU, driver and
  audio devices, and names the ANGLE it loaded, for a bug report. In the app,
  *Diagnostics > Support* copies the system info, opens the log and crash
  folders and exports a support bundle;
- `strobe.exe --check-for-updates` asks GitHub once whether a newer release
  exists and prints one line. Strobe never checks by itself: nothing at
  launch, nothing in the background.

To run with a flag, make a shortcut to `strobe.exe` and add the flag at
the end of its *Target*.

## When something goes wrong

Everything Strobe writes lives in `%LOCALAPPDATA%\strobe`:

| Folder or file | What |
|---|---|
| `logs\` | A log per session, newest last. |
| `crashes\` | A report (`.txt`) and a minidump (`.dmp`) per crash. |
| `ui.toml` | Window and pane layout, theme, density, favourites, and what Settings keeps: the output's scale and monitor, scene folders, fades, senders, audio, VR. |
| `show-control.json` | MIDI, game controller and OSC settings, mappings, macros, keys. |
| `remote-clients.json` | Phones paired with the remote (no usable keys: only their fingerprints). Deleting it un-pairs every phone. |
| `projectors.json` | Settings > Projectors: the projectors and the projector page. |
| `resume.toml` | Where a playlist was, so it resumes after a close. |
| `resume-controls.toml` | The controls of the scene that was playing then, put back with it. |
| `run-marker.txt`, `run-marker.lock` | There while Strobe runs: how the next start knows the last one did not close properly. |
| `*.bak` | The original of a settings file that could not be read in full, kept before Strobe wrote over it. |
| `diagnose.txt` | The last `--diagnose` report. |
| `diagnose.previous.txt` | The one before it. |
| `backups\` | The Editor's copies of files before it saved over them. |

- **The Diagnostics pane** shows the GPU, the backend, frame timing, the
  scenes that failed to load this run (each with its reason and *Open in
  Editor*) and the console, without opening a file.
- **A scene fails to load:** a red banner names the error and offers *Open
  in Editor* at the line (and the column, on drivers that give one); the
  show keeps the previous scene.
- **Strobe stops:** a dialog names the log. The crash report and minidump
  are in `crashes\`. Send the `.txt`, the `.dmp` and the session log with
  a bug report; the maintainer turns the dump into function names with the
  matching symbols zip.
  With `--fullscreen` (a venue autostart) there is no dialog: it would
  sit over the show, and one waiting for a click would keep Strobe from
  exiting, so a restart script could not start it again. The log, the
  report and the minidump are written as always. A failure to *start*
  (a mistyped flag, no OpenGL) still shows its dialog.
- **Exit status, for a script that restarts Strobe:** 0 after a normal
  quit (including a `WM_CLOSE` to the window titled "Strobe"); 2 when the
  command line was refused (a mistyped flag, a value out of range), which
  restarting will not fix, so stop the loop; 1 when Strobe failed to start
  or stopped on a fault, which a restart may cure. A crash ends the process
  with the system's crash status. For example, in a `.cmd` loop:
  `if %ERRORLEVEL%==2 goto bad_command_line`.
- **Black output on a laptop with two GPUs:** in Windows *Graphics
  settings*, set `strobe.exe` to *High performance*.
- **Choppy output with the control window beside it (NVIDIA):** Strobe
  detects this and adapts (the log says *the output now waits for its own
  swap*). Fullscreen output on the projector avoids it entirely.
- **More detail in the log:** set the environment variable `STROBE_LOG`
  to `debug` before starting (DEBUGGING.md explains the options).

## Credits and licences

**Settings > About** says which build this is, links to the source and the
licence, and credits the people and projects Strobe is made from: its
contributors, the libraries it is built on with their licences, Synesthesia
(whose SSF scene format Strobe plays; Strobe is independent and not
endorsed by it) and Shadertoy (what Import reads). **Every crate > Show**
lists all the open-source crates compiled into `strobe.exe`, each with its
licence. The same list is [THIRD_PARTY.md](../THIRD_PARTY.md), and the
release zip's `THIRD-PARTY-NOTICES.txt` has every licence's full text.

## Where to read more

- [GETTING_STARTED.md](GETTING_STARTED.md): what Strobe is and the words it uses.
- [BUILDING.md](BUILDING.md): building it from source, Linux, Nix and WSL2.
- [FEATURES.md](FEATURES.md): everything it does, and the scene library.
- [README.md](../README.md): the project at a glance.
- [DEBUGGING.md](DEBUGGING.md): logs, `STROBE_LOG`, GL debug output, crash
  symbolication.
- [ROADMAP.md](ROADMAP.md): what is built and what is next.
- [COMPATIBILITY.md](COMPATIBILITY.md): what works, what is degraded and
  what is not, with evidence.

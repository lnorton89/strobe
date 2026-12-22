# VR on a Vive Pro (experimental)

[↑ Docs index](README.md)

Strobe can show its output in a VR headset through OpenXR. It is
experimental and **not in any release**: you build Strobe yourself with
the `vr` feature to get it. This page takes a Vive Pro from nothing to a
scene playing around you. The design is in [D760](decisions/D760.md)
(screen, dome and sphere) and [D761](decisions/D761.md) (immersive mode),
and what is left is backlog M-08 in
[`IMPLEMENTATION_BACKLOG.md`](IMPLEMENTATION_BACKLOG.md).

> **Status:** experimental. Built and tested headless (the geometry, the
> shaders, the per-eye uniforms, and a run that finds no runtime), and run
> on the owner's Vive Pro under SteamVR (owner report, 2026-12-19). The
> measurements (90 Hz without reprojection, each mode and scene) are not
> yet taken. If something on this page
> does not match what you see, the log (see [Troubleshooting](#troubleshooting))
> says what Strobe tried.

## What it does

`--vr` takes one of four modes:

| Mode | What you see | Works with |
|---|---|---|
| `screen` | The show's picture on a curved screen 4 m ahead, 90° wide | every scene, playlists, transitions |
| `dome` | The picture over you as a 180° planetarium dome, leaning 30° forward | every scene (dome masters look right) |
| `sphere` | The picture all round you, mirrored behind so there is no seam | every scene |
| `immersive` | A scene written for VR drawn around you, once per eye, from where each eye is | scenes that ask for VR rays; anything else falls back to `screen` |

The library has five scenes made for immersive mode. Each has a dozen or
more settings, all of which the controllers can change (see
[Controllers](#controllers)):

- **18 Neon Horizon (VR):** a neon grid floor, a striped sun over
  mountains, and a ring of 64 spectrum bars around you. Grid size, sun,
  mountains, stars, colours and reflections are all settings. Light: it
  holds 90 Hz easily.
- **19 Orbital Nebula (VR):** drifting motes of light within reach, a
  ringed gas giant, a nebula and stars. The planet's size, distance, spin
  and rings are settings. Light.
- **20 Gyroid Temple (VR):** a hollow chamber in an endless lattice, with
  rings of light on the beat. The lattice can be a gyroid, Schwarz P or
  diamond surface. Ray-marched: the heavy one.
- **21 Laser Hall (VR):** a ring of laser emitters around you, with beams
  that fan, close into a tunnel, cross and scan through haze, and burn
  spots into the floor. Light.
- **22 Aurora Fjord (VR):** still water under a sky-wide aurora, ringed by
  snowy mountains, with the aurora reflected in the ripples. Look up.
  Medium.

None of them flash or strobe: a strobe that fills a headset is a seizure
risk.

On a screen (the output window, the preview, Spout, NDI) they play through
a forward camera that drifts slowly round, so they work in a normal show
too.

## 1. What you need

- **A Vive Pro or Vive Pro Eye** with its link box, two base stations, and
  the headset's DisplayPort cable in the **graphics card**, not the
  motherboard. A Vive Pro 2 works too, but needs HTC's VIVE Console for
  SteamVR as well as SteamVR.
- **A real GPU.** Strobe's usual floor (an old laptop) cannot drive a
  headset. Any RTX card is comfortable; a GTX 1070 is about the least for
  the light scenes.
- **Windows 10 or 11**, [Steam](https://store.steampowered.com/about/), and
  **SteamVR** (in Steam's library, under Tools).
- **The tools to build Strobe:** Git, rustup (it fetches the pinned
  toolchain from `rust-toolchain.toml` by itself), and Visual Studio's
  build tools with "Desktop development with C++" and a Windows SDK.
  [`CONTRIBUTING.md`](../CONTRIBUTING.md) has the rest.

## 2. Set up the headset in SteamVR

1. Plug in the link box, the base stations and the headset, and start
   SteamVR. Run **Room Setup** from SteamVR's menu if you have not. Room
   scale or standing only are both fine.
2. Wait until the headset and both base stations show **green** in the
   SteamVR window.
3. **Make SteamVR the OpenXR runtime.** In SteamVR: menu ☰ > Settings,
   turn on **Advanced Settings** (Show), open the **OpenXR** tab, and press
   **Set SteamVR as OpenXR Runtime** if it does not already say SteamVR is
   the current one. (Oculus, Windows Mixed Reality and Virtual Desktop can
   each claim this, and Strobe would then talk to them instead.)

   To check from PowerShell, this should print a path ending in
   `steamxr_win64.json`:

   ```powershell
   (Get-ItemProperty HKLM:\SOFTWARE\Khronos\OpenXR\1).ActiveRuntime
   ```

## 3. Build Strobe with VR

From the checkout:

```powershell
cargo build --profile release-fast -p strobe-app --features vr
```

`release-fast` is optimised like a release but rebuilds in seconds
(D487). The program is `target\release-fast\strobe.exe`.

## 4. Put the OpenXR loader beside it

Strobe talks to SteamVR through Khronos's OpenXR loader,
`openxr_loader.dll`. It is not shipped with Strobe (the feature is not in a
release), so download it once from Khronos's OpenXR SDK releases on
GitHub and copy the 64-bit DLL beside `strobe.exe`:

```powershell
$release = Invoke-RestMethod https://api.github.com/repos/KhronosGroup/OpenXR-SDK-Source/releases/latest
$asset = $release.assets | Where-Object name -like 'openxr_loader_windows*.zip' | Select-Object -First 1
Invoke-WebRequest $asset.browser_download_url -OutFile "$env:TEMP\openxr_loader.zip"
Expand-Archive "$env:TEMP\openxr_loader.zip" "$env:TEMP\openxr_loader" -Force
Get-ChildItem "$env:TEMP\openxr_loader" -Recurse -Filter openxr_loader.dll | Where-Object FullName -match 'x64' | Select-Object -First 1 | Copy-Item -Destination target\release-fast\
```

Or do the same by hand: on
[the releases page](https://github.com/KhronosGroup/OpenXR-SDK-Source/releases)
take the latest `openxr_loader_windows-<version>.zip`, and copy its
`x64\bin\openxr_loader.dll` into `target\release-fast\`.

`cargo clean` empties that folder, so copy it again after one.

## 5. Run it

With SteamVR running and the headset green:

```powershell
.\target\release-fast\strobe.exe --gl native --vr immersive --scene 18-vr-neon-horizon
```

- **`--gl native`:** VR needs native OpenGL. ANGLE has no OpenXR binding,
  and Strobe refuses it with a message.
- Put the headset on. Strobe's log says `VR: opened <headset> through
  <runtime>, <width>x<height> per eye`, then that the scene is immersive
  and the size its eyes render at.
- Choose another scene in the control window as usual. An immersive scene's
  two eyes compile beside the scene's own load (D860): the headset keeps
  showing the last picture on its screen and the scene goes immersive when
  the driver is done, with no stall. Where the driver cannot compile in the
  background, the eyes compile on the frame the scene goes live, as a short
  stall.
- The surface modes take any scene:

  ```powershell
  .\target\release-fast\strobe.exe --gl native --vr screen --scene 09-sdf-cathedral
  ```

  ```powershell
  .\target\release-fast\strobe.exe --gl native --vr dome --vr-tilt 20
  ```

Strobe can start before SteamVR: it tries the headset again after
10 seconds, then waits twice as long each time up to 5 minutes. After five
failures in a row it stops trying until Strobe is restarted (D857).

### Settings > VR

The same choices are in **Settings > VR** (a build without `--features vr` has
no such page, D1172): the mode, the eye resolution, the
distance, the screen's width and height and the dome's tilt. They apply at
once, with the headset on, and are saved. The page also says whether
`openxr_loader.dll` loads, whether a headset was found (and what the runtime
said when it was not), whether it is in use, and what it is being sent;
**Try again** opens it again after a failure, a give-up or a closed SteamVR
without restarting Strobe. A flag below wins for the run it is given in and
is never saved; the page names the choices a flag holds, and changing one
there lets go of its flag.

### Options

| Flag | Default | What it changes |
|---|---|---|
| `--vr-scale <x>` | 0.8 | Immersive mode's per-eye resolution against SteamVR's recommendation. Lower it for a heavy scene. |
| `--vr-distance <m>` | 4 (screen), 10 (dome, sphere) | How far away the surface is |
| `--vr-arc <deg>` | 90 | The screen's width, as degrees of the circle around you |
| `--vr-tilt <deg>` | 30 | How far the dome leans forward |
| `--vr-lift <m>` | 0 | The screen's centre above (or, negative, below) eye level |

## 6. In the headset

- **Where things are.** Strobe uses OpenXR's local space: the origin is
  where your head was when the headset started drawing, `-z` straight
  ahead, `+y` up, in metres. If the scene is facing the wrong way or sits
  off to one side, squeeze the **left grip** to recentre: wherever you
  stand and face becomes the middle.
- **Sitting or standing.** The scenes' floors are 1.6 m below your eyes,
  which suits standing. Sitting, recentre while seated, or lower the
  scene's `floor_depth` (or `water_depth`) setting to about 1.1 with the
  controllers.
- **Blackout** blacks the headset too, and the output's look (master,
  colour, invert, mirrors) reaches it in every mode.
- **The output window** can stay hidden. While the headset is drawing, it
  sets the frame rate, and the output window's vsync is turned off so the
  two do not fight. The log says so.

## Controllers

The controllers change the playing scene's settings while you watch, so
you never need the control window (D762). Every change buzzes the hand
that made it, and a label floats in front of you for a couple of seconds
with the setting's name, its place in the list (`3/16`) and its value.

**Right controller: the settings**

| Do this | And |
|---|---|
| Click the trackpad's **left or right** edge | Step to the previous or next setting (a click in your hand) |
| **Swipe** up or down on the trackpad | Change the setting: a slider moves (a tick every 5% of its range, a knock at its ends and at its default), an XY pad follows your thumb, a colour turns through its hues, a list steps through its choices |
| Click the trackpad's **top or bottom** edge | One step: a tenth of a slider, the next or previous choice in a list, a colour's hue a twelfth round |
| Click the trackpad's **middle** | Flip a toggle, fire a button, or put anything else back to its default |
| Pull the **trigger** | Push a slider towards its top, as far as you pull; let go and it springs back. On a toggle or button, it presses it |
| Press **menu** | Switch between the scene's settings and the output's (master, brightness, hue, invert, mirrors), marked `OUT` on the label |

**Left controller: the show**

| Do this | And |
|---|---|
| Click the trackpad's **left or right** edge | The previous or next scene |
| Squeeze the **grip** | Recentre: where you stand and face becomes the middle |
| Hold the **trigger** | Show the selected setting without changing it |

The Index and Touch controllers work the same way, with the thumbstick in
place of the trackpad and **B** as menu. On the Vive wand the trackpad
click is a press on the pad; where you press decides left, right, top,
bottom or middle.

The controllers work in every mode, not only immersive, and on every
scene. Scenes made for VR keep all their settings within reach. While
SteamVR's dashboard is open the controllers go to it, not to Strobe.

## 7. Frame rate

The Vive Pro wants 90 Hz. Each eye runs the scene in immersive mode, so the
cost is roughly two full renders at SteamVR's resolution every frame.

- SteamVR's resolution follows its own slider (Settings > Video > Render
  Resolution). On a fast GPU **Auto** can pick well over 100%. Set
  **Custom: 100%** first, so `--vr-scale` is measured from the panel's own
  resolution.
- Watch SteamVR's frame timing (SteamVR menu > Developer > Frame Timing, or
  the in-headset performance graph). If frames are reprojected, lower
  `--vr-scale` (0.6 is still sharp for the light scenes).
- Gyroid Temple is the heavy one: start it at `--vr-scale 0.6`.
- Hiding the output window saves its render.

## Troubleshooting

Strobe's log is in `%LOCALAPPDATA%\strobe\logs\`, newest last. Every VR line
starts with `VR:`, and the first failure also shows in the control
window's console.

| What it says | What to do |
|---|---|
| `could not load the OpenXR loader` | `openxr_loader.dll` is not beside `strobe.exe`: step 4. |
| `no headset found through SteamVR ...` | SteamVR is not running, or the headset is not green, or asleep. Strobe tries again after 10 s, then at longer intervals, and gives up after five failures in a row: restart Strobe once the headset is green. |
| `the OpenXR runtime has no OpenGL support` | Another runtime is the OpenXR runtime (Oculus, WMR): step 2, part 3. |
| `VR needs native OpenGL` | Start with `--gl native`. |
| `... does not ask for the eye's rays; it shows on the screen` | That scene is not written for immersive mode: it shows on the curved screen instead. |
| `VR: the runtime ended the session` | SteamVR closed or lost the headset. VR stays off so Strobe does not start SteamVR again behind your back: restart Strobe to reconnect. |
| The headset shows SteamVR's grey room | Strobe is not drawing: check the log for one of the above. |
| `VR: controller bindings for ... not taken` | That controller family is not known to the runtime; the others still work. |
| The controllers do nothing | SteamVR's dashboard is open (close it), or the log says `VR: no controller input`. SteamVR > Settings > Controllers > Manage Controller Bindings shows Strobe's bindings. |
| A stall when a scene changes | Only where the driver cannot compile in the background (the log's `VR: ... ready N ms after it was handed to the driver`): the scene's two eyes compile when it goes live. Otherwise the scene shows flat on the screen for a moment, then goes immersive. |

## Writing a scene for immersive mode

A scene asks for VR by reading the eye's ray. Every scene's shader has
these, from Strobe's preamble:

```glsl
vec3 strobe_VrOrigin();  // the eye's position, metres (0 on a screen)
vec3 strobe_VrDir();     // this pixel's unit ray: -z ahead, +y up
bool strobe_VrActive();  // true while a headset draws the eye
```

On a screen they are a forward camera at the origin, 60° high, so the
same scene plays in a normal show. Use them where a ray-marcher would
build its camera ray:

```glsl
vec4 renderMain() {
    vec3 ro = strobe_VrOrigin();
    vec3 rd = strobe_VrDir();
    // ... march or intersect your scene from ro along rd, in metres ...
}
```

- **Work in metres around the origin.** The viewer's head starts there, so
  keep geometry at least 30 cm away, and keep a floor about 1.6 m below.
- **Mind the cost.** The scene runs twice a frame at about 2000x2200 per
  eye. Analytic shapes (planes, spheres, cylinders) are nearly free;
  ray-march with a step cap.
- **Keep detail above a pixel.** Pixels in a headset move with your head,
  so sub-pixel sparkle shimmers. Give small things a minimum size that
  grows with distance, as Orbital Nebula's motes do.
- **Buffer passes work.** Each eye has its own targets and feedback. Media
  chosen in the Inspector or by a cue (`syn_Media`) shows in both eyes as on
  the output (D860); each eye decodes its own copy.

**Shadertoy:** a shader with `mainVR(out vec4 fragColor, in vec2 fragCoord,
in vec3 fragRayOri, in vec3 fragRayDir)` imports with both entry points.
It runs `mainVR` in a headset in immersive mode and `mainImage`
everywhere else, as on Shadertoy.

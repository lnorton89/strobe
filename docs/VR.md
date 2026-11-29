# VR on a Vive Pro (experimental)

Strobe can show its output in a VR headset through OpenXR. It is
experimental and **not in any release**: you build Strobe yourself with
the `vr` feature to get it. This page takes a Vive Pro from nothing to a
scene playing around you. The design is in [D577](decisions/D577.md)
(screen, dome and sphere) and [D578](decisions/D578.md) (immersive mode),
and what is left is backlog M-08 in
[`IMPLEMENTATION_BACKLOG.md`](IMPLEMENTATION_BACKLOG.md).

> **Status:** built and tested without a headset (the geometry, the
> shaders, the per-eye uniforms, and a run that finds no runtime). The
> first run on a real Vive Pro is the next step. If something on this page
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

The library has three scenes made for immersive mode:

- **18 Neon Horizon (VR):** a neon grid floor, a striped sun over
  mountains, and a ring of 64 spectrum bars around you. Light: it holds
  90 Hz easily.
- **19 Orbital Nebula (VR):** drifting motes of light within reach, a
  ringed gas giant, a nebula and stars. Light.
- **20 Gyroid Temple (VR):** a hollow chamber in an endless lattice with
  rings of light on the beat. Ray-marched: the heavy one.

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
- Choose another scene in the control window as usual. An immersive scene
  compiles its two eyes on the frame it goes live, which shows in the
  headset as a short stall.
- The surface modes take any scene:

  ```powershell
  .\target\release-fast\strobe.exe --gl native --vr screen --scene 09-sdf-cathedral
  ```

  ```powershell
  .\target\release-fast\strobe.exe --gl native --vr dome --vr-tilt 20
  ```

Strobe can start before SteamVR: it tries the headset again every
10 seconds.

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
  off to one side, recentre with SteamVR's **Reset View** (in the SteamVR
  dashboard, from the headset's system button).
- **Sitting or standing.** Neon Horizon's floor is 1.6 m below your eyes,
  which suits standing. Sitting, set its `floor_depth` control to about
  1.1 in the control window.
- **Blackout** blacks the headset too, and the output's look (master,
  colour, invert, mirrors) reaches it in every mode.
- **The output window** can stay hidden. While the headset is drawing, it
  sets the frame rate, and the output window's vsync is turned off so the
  two do not fight. The log says so.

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
| `no headset found through SteamVR ...` | SteamVR is not running, or the headset is not green, or asleep. Strobe tries again every 10 s. |
| `the OpenXR runtime has no OpenGL support` | Another runtime is the OpenXR runtime (Oculus, WMR): step 2, part 3. |
| `VR needs native OpenGL` | Start with `--gl native`. |
| `... does not ask for the eye's rays; it shows on the screen` | That scene is not written for immersive mode: it shows on the curved screen instead. |
| `VR: the runtime ended the session` | SteamVR closed or lost the headset. VR stays off so Strobe does not start SteamVR again behind your back: restart Strobe to reconnect. |
| The headset shows SteamVR's grey room | Strobe is not drawing: check the log for one of the above. |
| A stall when a scene changes | Expected in immersive mode: the scene's two eyes compile then. |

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
  chosen in the Inspector (`syn_Media`) is not mirrored to the eyes yet.

**Shadertoy:** a shader with `mainVR(out vec4 fragColor, in vec2 fragCoord,
in vec3 fragRayOri, in vec3 fragRayDir)` imports with both entry points.
It runs `mainVR` in a headset in immersive mode and `mainImage`
everywhere else, as on Shadertoy.

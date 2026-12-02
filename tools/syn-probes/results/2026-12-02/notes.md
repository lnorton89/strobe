# Synesthesia probe run on the T480, 2026-12-02: blocked by trial mode

Synesthesia 1.25.4.189, trial mode (not signed in), driven through computer
use with the owner's yes. **No probe ran, so there are no captures or
CSVs.** Synesthesia's trial mode does not play user scenes.

## What happened

1. **Scene folder.** With `PRIMARY_SCENE_FOLDER` empty, scenes copied to
   `%LOCALAPPDATA%\Synesthesia\Scenes\` did not appear (the library showed
   0 of 88 for "probe", before and after "refresh library"). That button's
   tooltip says it loads "your custom scene folder". The code editor (`</>`)
   is not available in trial, and there is no import for scenes: Settings
   has import only for presets. The only way in is Settings > Scene
   Folders > add folder. With the owner's yes it was added, pointing at a
   copy of the six probes in `Documents\SynesthesiaProbes` (the folder
   picker refuses typed paths, so a visible folder was used instead of
   AppData).
2. **The probes listed, locked.** All six showed in the library (6 of 94)
   with their titles ("Probe: dropdown ...", "Probe: envelopes", "Probe:
   inputs", "Probe: transitions", "Probe: unknown ke...", "Probe: untyped
   ve...") and "by Strobe", each with a **padlock** over its thumbnail.
   Clicking "Probe: envelopes" opened the **Account** page ("Trial
   license", "Please login to upgrade your license") instead of loading
   it. So in 1.25.4's trial, user scenes load into the library but do
   not play. Since they all listed, every probe's `scene.json` parsed,
   `probe_unknown_keys` and `probe_untyped_vec3` included. That is a weak
   S6/S10 signal: they listed, but none was compiled or shown.
3. **OSC input.** Settings in trial have no OSC section. "Looking for
   advanced settings? Unlock Pro" sits at the top, and `OSC_INPUT` stays
   false. So step 3 can't run in trial even with the owner's yes.
4. **Transition.** Settings > Legacy Features > "Enable Transition Meta
   Control" was turned on with the owner's yes, then off again. It was
   never used.
5. **Reactivity and Audio Speed.** Not found on the control panel's meta
   section, which shows master; color (Invert, Brightness, Gamma,
   Contrast, Hue, Saturation); mirror (Vert, Hor); limit colors (Limit
   Colors, Low Color, High Color); and general (Alpha Channel). The
   media panel shows Media Overlay Mode (a dropdown reading "add"), Media
   Overlay (a knob, 0.00), Media Scale (1.00), Fit or Fill (on), Vert Flip,
   Hor Flip, Playback Speed (1.00), and a color group: Invert Media, Media
   Contrast (1.00), Media Gamma (1.00), Media Hue (0.00), Media Saturation
   (0.00).

## Left as found

- Scene Folders: removed again; `PRIMARY_SCENE_FOLDER` is `""`.
- `ENABLE_TRANSITION_BUTTON`: false. `OSC_INPUT`: false.
- No meta control was touched. No scene or preset was saved. No sign-in.
- The probe copies in `Documents\SynesthesiaProbes` and the empty
  `%LOCALAPPDATA%\Synesthesia\Scenes` were deleted.
- Two launches: the first, while a copy was already running, opened a
  second window showing "initializing..."; it was closed. The second, with
  none running, showed the sign-in dialog, and "continue in trial mode"
  was chosen.

## What would unblock it

A licensed (signed-in) Synesthesia: on TORNADO, or on this machine with
the owner signed in. Then the README's steps 1-7 run as written, OSC
included.

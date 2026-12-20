# Getting started

[↑ Docs index](README.md)

New to VJing, shaders or Synesthesia? This page explains what Strobe is and
the words you will meet. When you are ready to run it, the
[user guide](USER_GUIDE.md) covers installing, the first show and every
control; [BUILDING.md](BUILDING.md) is for building from source.

**VJing** is to video what DJing is to music: someone (the VJ) plays
visuals live, in time with the music, on the screens at a club, a gig or a
festival. Strobe is a tool for that, and for anyone who simply wants a
screen that dances to their music.

Each visual is a **scene**: a small program, a *shader*, that runs on the
graphics card and draws every pixel of every frame, about sixty times a
second. A scene can read the music (the bass, the beat, the tempo) and has
**controls**, sliders and buttons that change how it looks. Shaders are
written in a language called **GLSL**; you never need to read it to use
Strobe, but you can edit any scene if you want to.

**Where the scenes come from.** Strobe borrows two well-known formats, so
there are thousands of visuals it can play:

- **Synesthesia** ([synesthesia.live](https://synesthesia.live)) is a
  commercial music visualizer for Mac and Windows. Its scenes are folders
  ending in `.synScene` (the *Synesthesia Shader Format*, SSF), holding the
  shader (`main.glsl`), its controls and settings (`scene.json`) and
  sometimes a JavaScript file (`script.js`). Strobe plays those folders
  unchanged: Synesthesia's own scenes if you have it installed, community
  scenes, and Strobe's own. Strobe is an independent project; it is not
  made by, endorsed by or affiliated with Synesthesia's makers, and it
  ships none of their scenes.
- **[Shadertoy](https://www.shadertoy.com)** is a website where people
  share shaders. Strobe imports one from its page and makes it react to
  your music.

**Who it is for:**
- a DJ, band or venue that wants visuals on a projector or LED wall from a
  laptop or mini-PC;
- a VJ running long nights who wants a show to play itself, with a hand on
  the controls when it matters;
- Synesthesia users who want their scenes on more machines;
- shader artists who want an audience-ready player for their work.

**Try it.** On Windows: download the zip from the
[Releases](https://github.com/lnorton89/strobe/releases) page, unzip it,
and run `strobe.exe` (nothing to install). Click a scene in the library to
make it play, press **F11** to put it on the second screen, and choose your
microphone or line-in under **Settings > Audio**. The
[user guide](USER_GUIDE.md) walks through everything else.

### Words you will see

| Word | What it means here |
|---|---|
| Scene | One visual: a folder with a shader, its controls and settings. |
| Shader, GLSL | The small program that draws a scene on the graphics card, and the language it is written in. |
| SSF, `.synScene` | Synesthesia's scene format, which Strobe reads as it is. |
| Control | A slider, button, colour or switch that changes a scene while it plays. |
| Meta controls | Controls for the whole output, whatever the scene: brightness, colour, mirrors. |
| Preset, fav slot | A saved look of a scene, and one of eight buttons that recalls a scene with a look. |
| Macro | One knob or key that moves several controls at once. |
| Playlist, cue | A show written ahead: a list of scenes (cues), how long each plays and how it hands over. |
| Transition | How one scene gives way to the next: a cut, a crossfade or a custom blend. |
| MIDI, OSC | The two ways hardware controllers and other apps talk to Strobe. |
| ANGLE | A translation layer (the one Chrome uses) that lets Strobe draw through Direct3D when a laptop's OpenGL driver is broken. |
| BLACKOUT | The button that sends black to the screen at once, always in the same place. |

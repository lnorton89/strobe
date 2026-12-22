<!-- @tagline -->

Live visuals that move with your music.

<!-- @hero-why -->

Strobe is a fast VJ engine for Windows. It listens to the sound, plays scenes that
react to it, and puts them on your projector or LED wall, one at a time or from a
playlist. It plays Synesthesia scenes unchanged and imports Shadertoy shaders.

<!-- @hero-proof -->

The control window stays on your laptop: the scenes, the live picture with its
controls, and BLACKOUT always in reach. Your audience sees only the output.

<!-- @hero-newer -->

The picture shows the next release; the current download has fewer scenes and looks a little different.

<!-- @try -->

Pick one. It plays here, in your browser.

<!-- @features -->

### Scenes

A scene is a small program that draws every frame from the music, with sliders and
buttons to play it. Strobe reads Synesthesia's `.synScene` folders as they are:
several passes, every control type, pictures, media and the JavaScript API. Of 65
real Synesthesia scenes tried on NVIDIA, 63 play with their scripts; the other two
have bugs of their own.

### Shadertoy import

A "Send to Strobe" userscript sends a shader from its page to the app, which turns it
into an ordinary scene that hears your live sound and keeps its author and
licence. If a scene has no controls, Strobe finds the numbers that change the
picture and offers them as sliders. A live import from the site has not been
verified yet; the converter is tested on exported shaders.

### Playlists

Give scenes a length in minutes or bars and a way to change, or let Strobe build a
section from scene tags. A playlist is a text file you can also write by hand.
Every scene is compiled before the show starts, and a show that was closed or
crashed picks up where it was.

### Show control

MIDI and OSC, with learn, soft takeover and feedback. Macros, presets, eight fav
slots and keys you can change. BLACKOUT stays in one place in every view. MIDI has
been tested in software and not yet with a controller.

### Outputs

Fullscreen on the projector while the controls stay on your laptop. Spout and NDI
send the picture to Resolume, OBS and others, and bring theirs in. NDI needs its
own runtime installed.

### Remote

Drive the show from a phone's browser or from another Strobe on the same network,
once you approve it on the laptop. Off until you switch it on, for networks you
trust. It has not been tried on real phones yet.

<!-- @performance -->

Strobe is built for speed: shaders compile before they play, and the frame loop
never allocates or queries the driver. It needs only OpenGL 3.3 core, and has been
measured from an RX 580 down to an Intel UHD 620 and an AMD Vega 3.

<!-- @performance-items -->

### The frame loop

One thread owns the GL context. Audio, MIDI, OSC and the remote run on workers
that hand values over through bounded queues the loop never waits on. Per-frame
paths do not allocate or query the driver, and a render test fails if a state
query runs while a scene plays.

### Adaptive resolution

The loop reads a GPU timer from an earlier frame and lowers the render scale when
the average goes over budget, or when about 4% of frames miss their refresh for
four seconds. The second rule exists because a mean under budget is not a smooth
show: on a Vega 3, scenes at 12.4 to 13.8 ms still missed about one refresh in
eleven.

### ANGLE fallback

If native GL 3.3 will not start, Strobe opens OpenGL ES 3.0 through ANGLE on
Direct3D 11, the path Chrome uses. Everything above the context is the same code,
and on the ThinkPad T480 ANGLE's frame times were within 5 to 10% of native. On the
RX 580 three scenes were 14 to 40% slower.

### When something fails

A lost GL context is rebuilt and the show carries on. A script gets 4 ms a frame,
so a `while(true){}` is interrupted and the scene keeps rendering. A crash leaves
a report and a minidump that `cargo xtask symbolicate` turns into a stack with
file and line.

<!-- @performance-source -->

Mean time per frame, the newest measurement of each scene on each machine. The tick
is the 16.7 ms a 60 Hz screen allows. These are measured on the newest code, so the
download can differ. Volume Clouds is the stress scene: it does not reach 60 fps on
the laptop, and adaptive resolution is there for scenes like it.

<!-- @compare-note -->

Synesthesia's column is from its own pages and our tests of 1.25.4, checked 2026-12-19.

<!-- @compare-ahead -->

Where Synesthesia is ahead: it is a finished product with support, it runs on macOS,
and it comes with more scenes and a marketplace. Strobe does not draw every one of
its scenes exactly the same yet.

<!-- @compare-disclaimer -->

Strobe is an independent project. It is not made by, endorsed by or affiliated
with Synesthesia's makers, and it ships none of their scenes.

<!-- @status-title -->

It is for testing, not yet for production.

<!-- @status -->

Windows is the target. It has run on a ThinkPad T480 (Intel UHD 620), desktops
with a GTX 1080 Ti and an RX 580, and a venue mini PC (Ryzen 3 3200U, Vega 3)
driving a projector. Linux builds and runs on X11 and Wayland, so far without a
real Linux GPU driver. macOS does not run yet.

<!-- @status-unverified -->

Not verified yet: MIDI hardware, a live Shadertoy import, phones, and a GPU slower than a UHD 620.

<!-- @licence -->

Source-available: MIT with the Commons Clause and an added permission. You may
use, change and share Strobe and run it for pay. You may not sell Strobe itself.

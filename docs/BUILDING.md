# Building and running

[↑ Docs index](README.md)

Build Strobe from source on Windows or Linux, run it, and set up the
developer loop. On Windows you do not need any of this to *run* Strobe:
download the release (see [Getting started](GETTING_STARTED.md)).
The [user guide](USER_GUIDE.md) covers running it, and
[CONTRIBUTING.md](../CONTRIBUTING.md) the way to contribute.

## Build and run

1. **Install Rust** with rustup, from
   [rust-lang.org/tools/install](https://www.rust-lang.org/tools/install)
   (on Windows, run `rustup-init.exe` and accept its offer to install the
   Visual Studio C++ build tools: Strobe builds with the MSVC toolchain, and
   QuickJS, its JavaScript engine, is C). You do not choose a Rust version:
   the first `cargo` command in the checkout fetches the one pinned in
   `rust-toolchain.toml`.
2. **Get the code:** `git clone https://github.com/lnorton89/strobe` and
   `cd strobe`.
3. **Build and run** with the commands below. You need a GPU with OpenGL
   3.3, or Direct3D 11 for ANGLE. Linux needs a few system packages first;
   see [Linux](#linux).
4. **On Windows, the ANGLE DLLs arrive by themselves.** The first build
   downloads the pinned ANGLE (the fallback for machines whose OpenGL driver
   is broken), checks its hashes and puts it beside the built executables
   (D498). Offline, the build still succeeds, and a warning says to run
   `powershell -ExecutionPolicy Bypass -File scripts\fetch-angle.ps1` later.

```bash
cargo run --profile release-fast -p strobe-app                 # the app, optimised, quick to rebuild
cargo run --release -p strobe-app                              # the app as it ships (slow to rebuild: fat LTO)
cargo run --release -p strobe-app -- --scene 05-domain-warp --show-output
cargo run --release -p strobe-app -- --playlist playlists/example.toml
cargo run --release -p strobe-app -- --gl angle                # force ANGLE
cargo run --release -p strobe-app -- --gl angle-vulkan         # ANGLE on Vulkan
cargo run --release -p strobe-app -- --diagnose                # GPU and driver report
cargo run --release -p strobe-bench -- --size 1280x720          # render and time every scene
```

Running the Windows release, without building anything, is covered in
[`USER_GUIDE.md`](USER_GUIDE.md). `strobe --help` lists every
flag. The output window starts hidden; *Show
output* or F11 puts it on the projector. Keys: Left and Right step the
scene, Space holds, B blacks out, T taps tempo, Ctrl+K opens the palette.
Settings > Shortcuts rebinds any of them.

Settings, show-control mappings, logs, crash reports and editor backups live
in the user data directory (`%LOCALAPPDATA%\strobe` on Windows,
`~/.local/share/strobe` on Linux). See
[`DEBUGGING.md`](DEBUGGING.md) for logs, `STROBE_LOG` and crash
symbolication.

[`COMPATIBILITY.md`](COMPATIBILITY.md): what works, what is
degraded and what is not, with evidence.

## Linux

Strobe builds and runs on Linux with OpenGL 3.3 core from Mesa (or a
vendor driver), on Wayland or X11. There is no Linux release download yet;
you build it. A clean Ubuntu 24.04 needed only the three build packages
below, and the rest is already on a normal desktop.

### Debian and Ubuntu

```bash
# To build: a C compiler (QuickJS and ring are C), pkg-config and audio libraries.
sudo apt-get install -y build-essential pkg-config libasound2-dev libpulse-dev
cargo build --release -p strobe-app     # about 10 minutes on four cores
target/release/strobe --diagnose        # GPU, driver and audio report
```

`rustup` installs the toolchain `rust-toolchain.toml` pins. Distro `rustc`
packages are too old: the workspace needs 1.98.

To run, these are loaded at run time, so the build does not need them and
a missing one shows up as a window that will not open. A desktop install
has them all; a minimal server or container does not:

```bash
sudo apt-get install -y libegl1 libgl1 libegl-mesa0 libgl1-mesa-dri \
  libx11-6 libxcursor1 libxi6 libxrandr2 libxkbcommon0 libxkbcommon-x11-0 \
  libwayland-client0 libwayland-cursor0 libwayland-egl1
```

| Library | Needed for | When it is needed |
|---|---|---|
| `libasound2` (ALSA) | audio capture (cpal) and MIDI input (midir) | linked at build time; `libasound2-dev` supplies headers and the `.pc` file |
| `libpulse` | Linux sound-server output and application capture | linked at build time; `libpulse-dev` supplies the development files |
| `libegl1`, `libgl1`, Mesa's `libegl-mesa0` and `libgl1-mesa-dri` | the GL context (glutin: GLX, then EGL) and headless rendering | run time (`dlopen`); the driver is the GPU's own (Mesa, or NVIDIA's proprietary one) |
| `libx11-6`, `libxcursor1`, `libxi6`, `libxrandr2`, `libxkbcommon-x11-0` | the window on X11 (winit) | run time |
| `libwayland-client0`, `libwayland-cursor0`, `libwayland-egl1`, `libxkbcommon0` | the window on Wayland (winit, glutin) and the keyboard on both | run time |
| a C compiler | QuickJS (`rquickjs-sys`) and `ring` (rustls, for Shadertoy import) | build time |

Nothing uses OpenSSL, fontconfig, udev or Vulkan: TLS is rustls, fonts are
compiled in, and MIDI goes through ALSA's sequencer.

Fedora and Arch, names checked against the Fedora 43 and Arch package
databases but not built on either:

```bash
# Fedora
sudo dnf install gcc pkgconf-pkg-config alsa-lib-devel pulseaudio-libs-devel \
  mesa-libEGL mesa-libGL mesa-dri-drivers libX11 libXcursor libXi libXrandr \
  libxkbcommon libxkbcommon-x11 libwayland-client libwayland-cursor libwayland-egl
# Arch
sudo pacman -S --needed base-devel pkgconf alsa-lib libpulse mesa libglvnd \
  libx11 libxcursor libxi libxrandr libxkbcommon libxkbcommon-x11 wayland
```

### Nix

`flake.nix` gives a dev shell and a package, for x86_64-linux and
aarch64-linux ([D295](decisions/D295.md)). On x86_64 with Nix 2.34 the dev
shell built the app, and the package built and ran: `--help`, `--diagnose`,
the headless bench, and a window on both X11 (Xvfb) and Wayland (Weston),
with nixpkgs' Mesa as the software driver. aarch64 evaluates but has not been
built. It has not been run on NixOS or on a real GPU.

```bash
nix develop                  # cargo, rustc, clippy, rustfmt, pkg-config, ALSA, and
                             # LD_LIBRARY_PATH for the libraries Strobe opens at run time
cargo run --release -p strobe-app
nix develop .#software       # the same, plus Mesa's software GL: no GPU, a VM, CI
nix build                    # ./result/bin/strobe, wrapped so it finds its libraries
nix run                      # build and start it
result/bin/strobe-bench --library result/share/strobe/scenes
```

The dev shell and the package use the toolchain `rust-toolchain.toml` pins,
through rust-overlay, the same `rustc`, clippy and rustfmt as rustup and
CI. The weekly Scheduled workflow checks that, and builds the flake (D536).
The package carries the scene library beside `strobe`, and
also installs `strobe-bench` and `strobe-corpus`. The GPU driver comes from
the system, not from the flake: on NixOS set `hardware.graphics.enable =
true`. On another distro Nix's libGL cannot use the host's driver, so use the
apt route above, or `nix develop .#software` for Mesa's software renderer.
For audio on NixOS, `services.pipewire.alsa.enable = true`.

### Wayland and X11

winit 0.30 picks Wayland when `WAYLAND_DISPLAY` (or `WAYLAND_SOCKET`) is
set, and X11 otherwise when `DISPLAY` is set. The old `WINIT_UNIX_BACKEND`
variable is gone and Strobe has no flag for it. To force a backend, hide the
other one from the process:

```bash
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET target/release/strobe   # X11 (or XWayland)
env -u DISPLAY target/release/strobe                             # Wayland only
```

On X11 the GL context is GLX, then EGL; on Wayland it is EGL.

### Graphics

Strobe needs OpenGL 3.3 core, which Mesa provides for Intel and AMD GPUs and
in software on any machine (`LIBGL_ALWAYS_SOFTWARE=1` forces llvmpipe).
ANGLE is Windows-only. On Linux `--gl angle` asks the system's EGL for an
OpenGL ES 3.0 context instead (the GLSL ES dialect), and `--gl auto` falls
back to it when desktop GL fails. `strobe --diagnose` prints the driver it
got.

### Audio and MIDI

Capture uses ALSA through cpal for inputs, from the default input unless
Settings picks another, and falls back to synthetic audio when none opens.
With PulseAudio, or PipeWire with `pipewire-pulse`, the input picker also
lists outputs and the applications that are playing. Choose **What this
computer plays** for the default output, which is followed when it changes, an
output by name to stay with that one, or an application to hear nothing else.
Start its music and refresh the list if an application is missing. A chosen
application or output that goes away is waited for in silence: Strobe finds it
again when it plays, on any output, and never turns to a microphone instead. An
application that plays several streams at once is heard through one of them.
The build links libpulse, so the PulseAudio client library must be installed
where Strobe runs. Input through the ALSA sound-server bridge
still needs `pipewire-alsa` or `libasound2-plugins`. If the default input
will not open, Strobe tries an input named `pulse`, then `pipewire`, before
falling back to synthetic audio. MIDI input uses ALSA's sequencer and needs
`/dev/snd/seq`; with none, Strobe says MIDI is unavailable and carries on
([`DEBUGGING.md`](DEBUGGING.md)). Game controllers are not read on Linux yet (D1320).
No MIDI hardware has been tried on Linux yet. Output and application capture
are tested against PipeWire 1.4.2 and PulseAudio 17.0 with pretend outputs
(`crates/strobe-audio/tests/pulse_routing.rs`), not yet with real sound
hardware.

### WSL2

WSLg gives a Linux GUI both Wayland and X11. Install the Debian list above
and build inside WSL's own filesystem (`~`, not `/mnt/c`). This is good for
development and for checking the Linux build; for a show, use the Windows
release. `scripts/check-linux.sh` installs the packages, builds, and runs the
bench and a window on each backend, printing PASS, FAIL or SKIP for each step
and saving the transcript to `target/linux-check.txt`. It has run on Ubuntu
24.04 under Xvfb and on Debian 13 under WSL2 on an AMD RX 580
([`hardware/AMD.md`](hardware/AMD.md), A14).

- **The apt step needs sudo.** It asks for your password unless you run it as
  root: `wsl -d Debian -u root`, then the script from your clone. With the
  packages already installed, `STROBE_CHECK_NO_APT=1` skips it.
- **GL is software unless you ask for D3D12.** Mesa picks llvmpipe by
  default, even though `/dev/dxg` and `d3d12_dri.so` are there. Set
  `GALLIUM_DRIVER=d3d12` and `glxinfo -B` names the Windows GPU
  ("D3D12 (Radeon RX 580 Series) | 4.2 Core"); the bench ran about 3x faster
  at twice the pixels. `scripts/check-linux.sh` sets it for you when
  `/dev/dxg` exists and `GALLIUM_DRIVER` is unset, and says so; run it with
  `STROBE_CHECK_NO_D3D12=1` to stay on llvmpipe. For `strobe` itself, export
  it in your shell: `export GALLIUM_DRIVER=d3d12`.
- **Audio needs ALSA pointed at PulseAudio.** WSLg provides a PulseAudio
  server (the `RDPSource` input), but ALSA has no `default` PCM there
  (`arecord -D default` says "Unknown PCM default"; `arecord -D pulse`
  works), so Strobe starts on synthetic audio. Install `libasound2-plugins`
  and make `pulse` the default by putting this in `~/.asoundrc`:

  ```
  pcm.!default pulse
  ctl.!default pulse
  ```

  (On PipeWire, the `pipewire-alsa` package installs the same kind of
  config.) Without it, Strobe now finds the `pulse` input by itself when the
  default will not open, and logs `using the pulse device`.

## Developing

```bash
cargo xtask ci     # what CI runs on this host, as lanes: fmt, check, test, deny, generated, render, build, package, lint, site (D533)
cargo test --workspace
```

The renderer tests compile and render real shaders on a headless Mesa
context, in both desktop GL 3.3 and GLES 3.0, so a Linux machine with no GPU
covers both dialects. Install it with
`apt-get install libegl1 libegl-mesa0`.

Before changing code, read [`CLAUDE.md`](../CLAUDE.md) and
[`CONTRIBUTING.md`](../CONTRIBUTING.md). They hold the house rules: file
headers, no `unwrap` or `panic`, `unsafe` only at the GL boundary and a few
named native calls, and
commit conventions. Decisions and their reasons are in
[`DECISIONS.md`](DECISIONS.md).

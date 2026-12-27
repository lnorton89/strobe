#!/usr/bin/env bash
# Installs what CI's Linux jobs build and render with (D1361): ALSA's and
# libpulse and xkbcommon headers, Mesa's software rasteriser behind surfaceless EGL, a
# real GLSL compiler for both desktop GL 3.3 core (the native path) and GLES
# 3.0 (the dialect the ANGLE path speaks) with no display and no GPU, and
# Xvfb for the `render` lane's window tests. For a runner that is thrown
# away: it edits the machine's package sources.
set -euo pipefail

# The runner image lists Microsoft's package server too. Nothing here comes
# from it, and when it answers 403 `apt-get update` fails the job.
sudo find /etc/apt/sources.list.d -type f -exec grep -q packages.microsoft.com {} \; -delete
sudo apt-get update
sudo apt-get install -y libegl1 libegl-mesa0 libgl1-mesa-dri libglx-mesa0 \
  libxkbcommon-dev libxkbcommon-x11-0 libx11-xcb1 libxcursor1 libxi6 libxrandr2 \
  xvfb libasound2-dev libpulse-dev pkg-config

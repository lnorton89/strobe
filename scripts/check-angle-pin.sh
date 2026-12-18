#!/usr/bin/env bash
# Is the pinned ANGLE's Electron major still within reach of Electron's
# supported releases (D934)? Usage:
#
#   scripts/check-angle-pin.sh PINNED_VERSION LATEST_VERSION [MAX_BEHIND]
#
# Versions are "38.2.0" or "v45.8.2". Exits 1 when the pinned major is more
# than MAX_BEHIND (default 3) majors behind the latest, which is Electron's
# own window of supported releases. scheduled.yml calls it with the pin from
# scripts/native-deps.json and Electron's latest release.
set -euo pipefail

if [ "$#" -lt 2 ]; then
  echo "usage: $0 PINNED_VERSION LATEST_VERSION [MAX_BEHIND]" >&2
  exit 2
fi

pinned=${1#v}
latest=${2#v}
max_behind=${3:-3}
pinned_major=${pinned%%.*}
latest_major=${latest%%.*}

case "$pinned_major$latest_major$max_behind" in
  *[!0-9]* | "")
    echo "not versions: pinned '$1', latest '$2', limit '$max_behind'" >&2
    exit 2
    ;;
esac

behind=$((latest_major - pinned_major))
if [ "$behind" -gt "$max_behind" ]; then
  echo "::error::ANGLE is pinned to Electron $pinned, $behind majors behind Electron $latest (limit $max_behind): imported shaders run through an ANGLE Electron no longer supports. See D934."
  exit 1
fi
echo "The pin (Electron $pinned) is $behind majors behind Electron $latest (limit $max_behind)."

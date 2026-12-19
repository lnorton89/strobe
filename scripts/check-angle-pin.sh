#!/usr/bin/env bash
# Is the pinned ANGLE still within reach of Chrome's stable releases (D973)?
# Usage:
#
#   scripts/check-angle-pin.sh PINNED_MILESTONE LATEST_VERSION [MAX_BEHIND]
#
# PINNED_MILESTONE is the Chromium milestone the ANGLE branch belongs to
# ("159", the "milestone" in scripts/native-deps.json); LATEST_VERSION is
# Chrome's current stable ("160.0.8200.10" or just "160"). Exits 1 when the
# pinned milestone is more than MAX_BEHIND (default 6, about six months at
# Chrome's four-week cadence) behind the latest. scheduled.yml calls it with
# the pin from scripts/native-deps.json and Chrome for Testing's Stable.
set -euo pipefail

if [ "$#" -lt 2 ]; then
  echo "usage: $0 PINNED_MILESTONE LATEST_VERSION [MAX_BEHIND]" >&2
  exit 2
fi

pinned=${1#v}
latest=${2#v}
max_behind=${3:-6}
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
  echo "::error::ANGLE is pinned to Chromium M$pinned_major, $behind milestones behind Chrome $latest (limit $max_behind): imported shaders run through an ANGLE that no longer gets Chrome's fixes. Rebuild it (scripts/angle-build.json, then the ANGLE workflow). See D973."
  exit 1
fi
echo "The pin (M$pinned_major) is $behind milestones behind Chrome $latest (limit $max_behind)."

#!/usr/bin/env bash
# Puts the release's file hashes into its notes (D997, D1148). Usage:
#
#   scripts/release-checksums.sh BODY SHA256_FILE... > NEW_BODY
#
# The hashes go under the `<!-- STROBE-CHECKSUMS -->` line of BODY, closed by
# `<!-- /STROBE-CHECKSUMS -->`. Both lines stay (GitHub does not show a
# comment), so a release run resumed on the same draft replaces the hashes
# of the archives it replaces. A body without the marker is printed as it is.
set -euo pipefail

if [ "$#" -lt 2 ]; then
  echo "usage: $0 BODY SHA256_FILE..." >&2
  exit 2
fi

body=$1
shift
sums=$(cat "$@")
# `held` keeps what follows the marker until the closing line is seen: the
# old hashes, dropped then, or the rest of a body filled for the first time.
SUMS=$sums awk '
  $0 == "<!-- STROBE-CHECKSUMS -->" {
    print; print "```"; print ENVIRON["SUMS"]; print "```"
    print "<!-- /STROBE-CHECKSUMS -->"
    holding = 1; held = ""; next
  }
  holding && $0 == "<!-- /STROBE-CHECKSUMS -->" { holding = 0; next }
  holding { held = held $0 "\n"; next }
  { print }
  END { if (holding) printf "%s", held }
' "$body"

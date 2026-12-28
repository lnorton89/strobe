#!/usr/bin/env bash
# Decides whether tonight has a nightly build, and of which commit (D1370).
# Usage, in a full clone of master:
#
#   .github/scripts/nightly-pick.sh GREEN NIGHTLIES STABLE YYYYMMDD FORCE
#
# GREEN is a file of the commits CI passed on, one full hash a line, and
# NIGHTLIES one of the published nightlies' tags, newest first. STABLE is the
# last release's tag. FORCE (`true`) builds even when nothing that ships
# changed. Prints what nightly.yml's jobs read, as $GITHUB_OUTPUT takes it:
# `build=true` with the commit and its names, or `build=false` with a reason.
set -euo pipefail

if [ "$#" -ne 5 ]; then
  echo "usage: $0 GREEN NIGHTLIES STABLE YYYYMMDD FORCE" >&2
  exit 2
fi
green=$1
nightlies=$2
stable=$3
today=$4
force=$5

skip() {
  echo "build=false"
  echo "reason=$1"
  exit 0
}

# The newest commit of master that CI passed on, not master's tip: its run
# may be queued, red, or cancelled by the next merge.
sha=""
while read -r commit; do
  if grep -qxF "$commit" "$green"; then
    sha=$commit
    break
  fi
done < <(git rev-list --first-parent --max-count=200 HEAD)
if [ -z "$sha" ]; then
  skip "CI passed on none of master's last 200 commits."
fi

# GitHub refuses a workflow's own token a release on a commit whose
# workflows are not master's (404), so such a night waits for the next.
if ! git diff --quiet "$sha" HEAD -- .github/workflows; then
  skip "The newest commit CI passed on, ${sha:0:8}, has other workflows than master."
fi

tag="nightly-${today}-${sha:0:8}"
if grep -qxF "$tag" "$nightlies"; then
  skip "$tag is already published."
fi

stable_sha=$(git rev-parse --verify --quiet "refs/tags/${stable}^{commit}") || {
  echo "The last release, ${stable}, has no tag in this clone." >&2
  exit 1
}
if ! git merge-base --is-ancestor "$stable_sha" "$sha"; then
  skip "The newest commit CI passed on, ${sha:0:8}, is older than ${stable}."
fi

# The nightly before this one, by its tag.
previous=""
last=$(sed -nE '/^nightly-[0-9]{8}-[0-9a-f]{8}$/{p;q;}' "$nightlies")
if [ -n "$last" ]; then
  previous=$(git rev-parse --verify --quiet "refs/tags/${last}^{commit}") || {
    echo "The last nightly, ${last}, has no tag in this clone." >&2
    exit 1
  }
  if ! git merge-base --is-ancestor "$previous" "$sha"; then
    skip "The newest commit CI passed on, ${sha:0:8}, is older than ${last}."
  fi
fi

# What a build has not changed for: words, the website, and the workflows.
# A list of what does not count, so a new folder builds until someone says
# otherwise. `.github/actions` counts: it is how the zip is made.
if [ "$force" != "true" ]; then
  since=${previous:-$stable_sha}
  # Something may have been released after the last nightly.
  if git merge-base --is-ancestor "$since" "$stable_sha"; then
    since=$stable_sha
  fi
  changed=$(git diff --no-renames --name-only "$since" "$sha")
  if ! grep -qvE '(\.md$|^docs/|^site/|^\.github/(workflows|scripts|rulesets|ISSUE_TEMPLATE)/|^$)' <<<"$changed"; then
    skip "Nothing that ships changed since ${since:0:8}."
  fi
fi

echo "build=true"
echo "sha=${sha}"
echo "tag=${tag}"
echo "channel=nightly-${today}"
echo "previous=${previous}"
echo "stable=${stable}"

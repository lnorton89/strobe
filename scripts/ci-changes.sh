#!/usr/bin/env bash
# Which of ci.yml's jobs a pull request needs (D531, D552, D850, D1148, D1162).
# Usage:
#
#   git diff --no-renames --name-only BASE...HEAD | scripts/ci-changes.sh
#
# Reads the changed paths, one a line, and prints `code=`, `site=`, `package=`
# and `macos=`, each true or false, as $GITHUB_OUTPUT takes them. A job whose
# answer is false is skipped and `ci-ok` passes without it, so a path that
# can break a job has to be named here. `--no-renames` matters: with rename
# detection git lists a moved file under its new name only, and a module
# moved out of strobe-gfx would not look like a change to it.
set -euo pipefail

changed=$(cat)

# verdict NAME REGEX: whether any changed path matches.
verdict() {
  if grep -qE "$2" <<<"$changed"; then echo "$1=true"; else echo "$1=false"; fi
}

# The three platform builds: anything but Markdown and docs/, and the
# Markdown that is compiled in (`include_str!`).
if grep -qvE '(\.md$|^docs/|^$)' <<<"$changed"; then
  echo "code=true"
else
  verdict code '^(THIRD_PARTY\.md|\.github/release-notes-template\.md)$'
fi

# The site, the crates its engine is built from, the scenes it plays, what
# pins its tools, and the lane that runs it. A Markdown file under site/
# counts: the site renders some of its own. So do the brand files and the
# pictures it copies, and the documents it renders or reads numbers from:
# benchmarks.ts and sync-assets.mjs fail the build when what they look for is
# gone. docs/ROADMAP.md is rendered too but left out: every pull request
# edits it, and nothing in the build looks for a part of it.
verdict site \
  '^(site/|scenes/|assets/brand/|docs/images/|docs/(ARCHITECTURE|BENCHMARKS|COMPATIBILITY|USER_GUIDE)\.md$|crates/strobe-(web|gfx|scene|audio|autocontrol)/|crates/xtask/src/ci\.rs$|scripts/ci-changes\.sh$|\.github/workflows/ci\.yml$|Cargo\.(toml|lock)$|rust-toolchain\.toml$)'

# What the package is made from beyond the code clippy and the tests already
# compile: the packager, the app's resources and build script, the pinned
# native files, the toolchain and the workflows. Only then does a pull
# request build and check the release zip; master builds it on every push
# (D850).
verdict package \
  '^(crates/xtask/|crates/strobe-app/(build\.rs|Cargo\.toml)$|assets/|scripts/|scenes/|\.github/workflows/|\.config/|Cargo\.(toml|lock)$|rust-toolchain\.toml$|THIRD_PARTY\.md$|LICENSE|README\.md$)'

# The macOS job: everything but what it neither builds nor tests. Its
# blocking steps leave out the crates in crates/xtask/src/ci.rs's
# NOT_ON_MACOS; strobe-gfx and strobe-shadertoy are on that list too, but
# `clippy shadertoy` compiles both, so they count. This names what does
# *not* count, so a new crate or folder runs the job until someone says
# otherwise.
if grep -qvE '(\.md$|^docs/|^site/|^tools/|^playlists/|^\.github/|^crates/strobe-(app|bench|forge|autocontrol|web)/|^$)' <<<"$changed"; then
  echo "macos=true"
else
  verdict macos '^(\.github/workflows/ci\.yml|\.github/release-notes-template\.md)$'
fi

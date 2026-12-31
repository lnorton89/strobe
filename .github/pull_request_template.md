<!--
The squash-merged title becomes the changelog line: `feat:`, `fix:`, `perf:`,
`refactor:`, `docs:`, `test:`, `build:` or `ci:`, then what changed, in one
line, with the backlog item or decision in brackets where there is one.
Delete a section only when it truly does not apply, and say "n/a, because ..."
rather than leaving it blank. Keep it short; a reviewer reads this first.
Details: CONTRIBUTING.md.
-->

## What and why

<!-- The problem, then the change. Two to five sentences. The why matters
more than the what. -->

Closes backlog: <!-- X-NN, X-NN (docs/IMPLEMENTATION_BACKLOG.md), or "none" -->
Decisions: <!-- D<n> added or relied on (docs/decisions/, one file each), or "none" -->
Depends on: <!-- #NNN, or "none". A stacked PR names the one below it. -->

## Pictures

<!-- If the change can be seen, show it: a scene's quiet, groove and drop; a
pane before and after; the page for a site or docs change; a short loop for
motion. Commit an image that belongs in the repo and embed it pinned to the
commit, so it outlives the branch:
https://raw.githubusercontent.com/lnorton89/strobe/<commit sha>/<path>
Otherwise drag it in here. No venue details. Nothing to see: "n/a". -->

## Changes

<!-- By crate or area, a line each. Name what a reviewer should read first. -->

-

## How it was tested

<!-- Commands and results, not "tested". Say what ran where. -->

- [ ] `cargo xtask ci` lanes run: <!-- e.g. fmt, lint, check, test -->
- [ ] New or changed tests: <!-- file and test names; every acceptance line of the item -->
- [ ] Headless GL tests (skip without EGL, so they first run on CI's Linux job): <!-- ran in WSL/Mesa, or "not run locally, CI Linux runs them" -->
- [ ] UI change: screenshots at 1366x768 under Pictures, checked against `docs/UI_DESIGN.md` and `docs/UI_REVIEW.md`
- [ ] Real hardware: <!-- the hardware: RX 580 desktop, ThinkPad T480 (UHD 620), mini PC; what you ran and saw. Or "none: needs <machine>", which is a backlog item, not a footnote. -->

## Performance

<!-- A per-frame path (render, audio, controls, output, the UI draw)?
Before and after numbers, the command, the machine, recorded in
docs/BENCHMARKS.md. No allocation and no `glGet*` per frame. Otherwise "n/a". -->

## Docs updated

- [ ] `docs/ROADMAP.md` (what is done, what is next)
- [ ] `docs/STATUS_AUDIT.md` (ticked only with evidence; hardware items left unticked)
- [ ] Crate README "Status and known gaps" (each gap names `backlog X-NN`, `Qnn` or "by design")
- [ ] `docs/COMPATIBILITY.md` (Synesthesia or Shadertoy behaviour changed)
- [ ] `docs/decisions/D<n>.md`, and a note at the top of any decision it overturns
- [ ] The page that owns the topic, and `docs/USER_GUIDE.md` for a setting
- [ ] None needed, because:

## Risks and what is left

<!-- What could break, who is affected, how to roll back. Every follow-up is a
backlog item with an ID, never "found, not fixed". Anything not run or not
verified is listed here, with the machine that can. -->

## Checklist (what the build does not catch)

- [ ] I read my own diff, and every file in it is one I meant to change
- [ ] The commit subjects are conventional (they build `CHANGELOG.md`, which is never hand-edited)
- [ ] A dependency or contributor change has `cargo xtask credits` run and `THIRD_PARTY.md` committed
- [ ] Nothing third-party was added without a licence that allows it (scenes, shaders, fonts, assets)
- [ ] User-visible text, errors and logs say what happened and what to do, with `log::` and `strobe_diag::failure::report`, never `println!`
- [ ] A removed or renamed setting, file format or command line flag keeps old files and shows working
- [ ] The branch is off current `master`, with no unrelated changes

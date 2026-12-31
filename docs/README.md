# Strobe documentation

[↑ Project README](../README.md)

The map of every document in `docs/`, grouped by what you came to do, each
with one line. A conventions test (`strobe_conventions::docs`, D932) fails when
a `docs/*.md` file is not listed here, so add a new document to this page in
the same change; the restructure into these groups is [D998](decisions/D998.md).
Every top-level page starts with a link back here.

**Where to start**

| You are | Read |
|---|---|
| New to VJing, shaders or Synesthesia | [GETTING_STARTED.md](GETTING_STARTED.md), then [USER_GUIDE.md](USER_GUIDE.md) |
| Running a show | [USER_GUIDE.md](USER_GUIDE.md), [COMPATIBILITY.md](COMPATIBILITY.md), [hardware/](hardware/README.md) |
| Writing scenes | [FEATURES.md](FEATURES.md), [LLM_SHADER_CREATION.md](LLM_SHADER_CREATION.md) |
| About to change code | [CLAUDE.md](../CLAUDE.md), [CONTRIBUTING.md](../CONTRIBUTING.md), [ARCHITECTURE.md](ARCHITECTURE.md), [ROADMAP.md](ROADMAP.md) |

## Keeping the docs true

- Start here and open the one page the task needs.
- One page per topic. Add to the page that owns it; do not start a second page or
  a side list. Work that touches two pages goes in the one that owns most of it.
- Update the page in the same change as the code. A setting that is added,
  renamed, or given a new range or default changes
  [USER_GUIDE.md](USER_GUIDE.md) too.
- Take names, ranges, defaults and units from the code, not from memory.
- Say what a number is: its unit, its range and what it multiplies.
- Correct or remove what is no longer true; do not add a note under it. Git keeps
  the old text.
- Open work goes in [IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md), and a
  choice with its reason in [decisions/](decisions/).

## Use Strobe

| Document | What it is |
|---|---|
| [GETTING_STARTED.md](GETTING_STARTED.md) | What Strobe is, who it is for, where scenes come from, and the words the app uses. |
| [USER_GUIDE.md](USER_GUIDE.md) | Install, first run, scenes, audio, output, playlists, controllers, remote control, command-line flags and what to do when something goes wrong. |
| [FEATURES.md](FEATURES.md) | Everything Strobe does, in detail, and the scene library that ships with it. |
| [COMPATIBILITY.md](COMPATIBILITY.md) | The supported, degraded and unsupported matrix, each status with its evidence. |
| [VR.md](VR.md) | Showing the output in a VR headset through OpenXR (experimental, built from source). |
| [hardware/](hardware/README.md) | The test machines and what each one has verified: the ThinkPad T480, an RX 580 desktop, a GTX 1080 Ti desktop and a Ryzen 3 3200U mini PC. |
| [REMOTE_CONTROL_PWA_RESEARCH.md](REMOTE_CONTROL_PWA_RESEARCH.md) | The LAN remote and its installable web app (the guide to using it is in USER_GUIDE.md). |

## Write scenes

| Document | What it is |
|---|---|
| [FEATURES.md](FEATURES.md) | What the `.synScene` reader supports (passes, controls, media, the JS API), Shadertoy import and generated controls. |
| [USER_GUIDE.md](USER_GUIDE.md) | The sections on scenes, importing from Shadertoy and making a scene from a picture. |
| [LLM_SHADER_CREATION.md](LLM_SHADER_CREATION.md) | LLM-assisted shader creation, and the part of it that exists as `strobe-forge`. |
| [AGENT_RESEARCH.md](AGENT_RESEARCH.md) | Verified upstream behaviour (SSF, the JavaScript API, Shadertoy) and the integration contracts. |
| [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) | Things not yet verified against real Synesthesia behaviour. |

## Hack on Strobe

| Document | What it is |
|---|---|
| [BUILDING.md](BUILDING.md) | Build and run from source on Windows and Linux (Debian, Ubuntu, Fedora, Arch, Nix, WSL2), and the developer loop. |
| [ARCHITECTURE.md](ARCHITECTURE.md) | The crates, their layers, the frame loop and the GL boundary. |
| [RENDERER_SEAM.md](RENDERER_SEAM.md) | The contract between the app and its renderer (backlog G-02). |
| [DECISIONS.md](DECISIONS.md) | How decisions are kept, and the main ones by topic; each is a file in [decisions/](decisions/). `cargo xtask decisions` writes `DECISIONS_BY_AREA.md` (not committed), every decision under the crate it names. |
| [DEBUGGING.md](DEBUGGING.md) | Logs, crash reports, `STROBE_LOG`, GL debug output and symbolicating a dump. |
| [BENCHMARKS.md](BENCHMARKS.md) | Measured frame costs by scene and machine; read before and after a per-frame change. |
| [BUG_REPORTING.md](BUG_REPORTING.md) | Research and proposal for bug and crash reporting; the working notes are in DEBUGGING.md. |
| [branding.md](branding.md) | The theme colours, icon and mark, and the SVG sources in `assets/brand/`. |
| [GFX_API_RESEARCH.md](GFX_API_RESEARCH.md) | Vulkan and other modern graphics APIs; the plan for a second backend. |

The rules the build enforces (file headers, no `unwrap`, the `unsafe`
boundary, crate layers, docs links) are in
[`CONTRIBUTING.md`](../CONTRIBUTING.md#rules-the-codebase-enforces).

## Project state

| Document | What it is |
|---|---|
| [ROADMAP.md](ROADMAP.md) | What is done, what is next, and the state of each phase. Update it when you finish something. Merged work is in its [ledger](ledger/ROADMAP.md). |
| [IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md) | The one register of open work, by epic, with each item's acceptance. Finished items are in its [ledger](ledger/IMPLEMENTATION_BACKLOG.md). |
| [STATUS_AUDIT.md](STATUS_AUDIT.md) | The evidence log: what is verified, on which machine, and each item's acceptance test. |
| [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) | Things not yet verified against real Synesthesia behaviour. |
| [reviews/](reviews/README.md) | Dated reviews of the whole app and the plans that came out of them. |
| [RELEASE_PLAN.md](archive/RELEASE_PLAN.md) | Historical: the plan for the first tag. Later releases follow CONTRIBUTING.md. |

## Design and research

| Document | What it is |
|---|---|
| [UI_DESIGN.md](UI_DESIGN.md) | The Perform-first information architecture, control UX, workspaces and acceptance criteria. |
| [UI_REVIEW.md](UI_REVIEW.md) | An audit of what the app draws, checked against screenshots; the form grammar new panes use. |
| [UI_IMPLEMENTATION_PLAN.md](UI_IMPLEMENTATION_PLAN.md) | Historical: the egui plan written before the UI was built. |
| [UI_MOCKUP_WORKFLOW.md](archive/UI_MOCKUP_WORKFLOW.md) | Historical: how mockups were made before the UI was built. |
| [UI_RESEARCH_ADDENDUM.md](archive/UI_RESEARCH_ADDENDUM.md) | Historical: research notes behind the UI design. |
| [research/](research/README.md) | Spikes and write-ups for single backlog items (ANGLE backends, webcam, NDI and Spout, GLSL front ends). |
| [PLAN.md](PLAN.md) | Historical: the original design plan and its research sources. DECISIONS.md wins where they disagree. |
| [mockups/](mockups/strobe-perform-directions.html) | The HTML mockups of the Perform directions (open in a browser). |

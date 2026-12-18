# Strobe documentation

Every document in `docs/`, with one line and who it is for. A conventions
test (`strobe_conventions::docs`, D932) fails when a `docs/*.md` file is not
listed here, so add a new document to this page in the same change.
[`CLAUDE.md`](../CLAUDE.md) at the repository root holds the agent notes and
the rules the build enforces; [`CONTRIBUTING.md`](../CONTRIBUTING.md) the
way to contribute and to release.

## For people using Strobe

| Document | What it is |
|---|---|
| [USER_GUIDE.md](USER_GUIDE.md) | Install, first run, scenes, audio, output, playlists, controllers, remote control, command-line flags and what to do when something goes wrong. |
| [COMPATIBILITY.md](COMPATIBILITY.md) | The supported, degraded and unsupported matrix, each status with its evidence. |
| [BUG_REPORTING.md](BUG_REPORTING.md) | Research and proposal for bug and crash reporting; the working notes are in DEBUGGING.md. |
| [VR.md](VR.md) | Showing the output in a VR headset through OpenXR (experimental, built from source). |

## Where the work stands (read before changing anything)

| Document | What it is |
|---|---|
| [ROADMAP.md](ROADMAP.md) | What is done, what is next, and the state of each phase. Update it when you finish something. |
| [IMPLEMENTATION_BACKLOG.md](IMPLEMENTATION_BACKLOG.md) | The one register of open work, by epic, with each item's acceptance. |
| [STATUS_AUDIT.md](STATUS_AUDIT.md) | The evidence log: what is verified, on which machine, and each item's acceptance test. |
| [OPEN_QUESTIONS.md](OPEN_QUESTIONS.md) | Things not yet verified against real Synesthesia behaviour. |
| [reviews/](reviews/REVIEW_2026-12-18.md) | Dated reviews of the whole app and the plans that came out of them. |
| [RELEASE_PLAN.md](RELEASE_PLAN.md) | Historical: the plan for the first tag. Later releases follow CONTRIBUTING.md. |

## How it is built

| Document | What it is |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | The crates, their layers and the frame loop. |
| [DECISIONS.md](DECISIONS.md) | The decision log's index; each decision is a file in [decisions/](decisions/). |
| [PLAN.md](PLAN.md) | Historical: the original design plan. DECISIONS.md wins where they disagree. |
| [RENDERER_SEAM.md](RENDERER_SEAM.md) | The contract between the app and its renderer (backlog G-02). |
| [BENCHMARKS.md](BENCHMARKS.md) | Measured frame costs by scene and machine; read before and after a per-frame change. |
| [DEBUGGING.md](DEBUGGING.md) | Logs, crash reports, `STROBE_LOG`, GL debug output and symbolicating a dump. |
| [branding.md](branding.md) | The theme colours, icon and mark, and the SVG sources in `assets/brand/`. |

## UI

| Document | What it is |
|---|---|
| [UI_DESIGN.md](UI_DESIGN.md) | The Perform-first information architecture, control UX, workspaces and acceptance criteria. |
| [UI_REVIEW.md](UI_REVIEW.md) | An audit of what the app draws, checked against screenshots; the form grammar new panes use. |
| [UI_IMPLEMENTATION_PLAN.md](UI_IMPLEMENTATION_PLAN.md) | Historical: the egui plan written before the UI was built. |
| [UI_MOCKUP_WORKFLOW.md](UI_MOCKUP_WORKFLOW.md) | Historical: how mockups were made before the UI was built. |
| [UI_RESEARCH_ADDENDUM.md](UI_RESEARCH_ADDENDUM.md) | Historical: research notes behind the UI design. |

## Research

| Document | What it is |
|---|---|
| [AGENT_RESEARCH.md](AGENT_RESEARCH.md) | Verified upstream behaviour and integration contracts (app, script, audio, Shadertoy, playlists, diagnostics, performance). |
| [GFX_API_RESEARCH.md](GFX_API_RESEARCH.md) | Vulkan and other modern graphics APIs; the plan for a second backend. |
| [LLM_SHADER_CREATION.md](LLM_SHADER_CREATION.md) | LLM-assisted shader creation, and the part of it that exists as `strobe-forge`. |
| [REMOTE_CONTROL_PWA_RESEARCH.md](REMOTE_CONTROL_PWA_RESEARCH.md) | The LAN remote and its installable web app. |
| [research/](research/angle-backends.md) | Spikes and write-ups for single backlog items (ANGLE backends, webcam, NDI and Spout, GLSL front ends). |

## Test machines

| Document | What it is |
|---|---|
| [hardware/T480.md](hardware/T480.md) | The ThinkPad T480 (Intel UHD 620): the old-laptop floor and its evidence. |
| [hardware/AMD.md](hardware/AMD.md) | LIGHTNING, the AMD desktop (RX 580). |
| [hardware/TORNADO.md](hardware/TORNADO.md) | TORNADO, the home machine. |
| [hardware/MINIPC.md](hardware/MINIPC.md) | The venue's mini PC. |

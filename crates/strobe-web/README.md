# strobe-web

The engine behind the website's shader sandbox, `/play` (D524): Strobe's own
scene player drawing into a browser's WebGL2 canvas, and its audio analyser,
compiled to WebAssembly.

The page (`site/src/components/play/`) is an editor beside a canvas. It sends
a scene's files here, and this crate builds them with the same assembler and
player the app runs, in the GLSL ES 3.00 dialect the ANGLE path already
speaks, which is exactly WebGL2's. What a scene does in the sandbox is what
it does in the app, line numbers in errors included.

## Layout

- `sandbox` — the engine, plain Rust over a `strobe_gfx::gl::Gl`: load a
  scene from its files' text and pictures (a failed load keeps the last
  good scene), controls by name, presets, the script's uniforms and its
  `textureFinalPass` readback, three audio sources (the synthetic 120 BPM
  track, pushed live samples through `strobe-audio`'s `Analyzer`, silence),
  a frame, and Generate controls a step at a time (`generate_start`,
  `generate_step`, `generate_cancel`, `generate_apply`; D558).
- `web` (wasm32 only) — the wasm-bindgen class the page calls, `Engine`, which
  opens the canvas's WebGL2 context and wraps it with `Gl::from_webgl2`.
- `tests/sandbox.rs` — the sandbox on the headless GLES 3.0 context, so what
  the page depends on is tested without a browser.

## Building

`npm run engine` in `site/` (also run by `npm run dev` and `npm run build`):

```text
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <Cargo.lock's wasm-bindgen> --locked
cargo build -p strobe-web --target wasm32-unknown-unknown --profile release-web
wasm-bindgen --target web --no-typescript --out-dir site/public/generated/engine target/wasm32-unknown-unknown/release-web/strobe_web.wasm
```

## Design notes

- **Scripts run in the page, not here.** QuickJS is C and does not build for
  `wasm32-unknown-unknown`, so `script.js` runs in a Web Worker behind a shim
  of the script API (`site/src/lib/play/script-worker.ts`), one frame behind
  the picture. This crate declares the uniforms the script made at load and
  takes their values each frame, as the app does with `strobe-script`.
- **No clock.** `std::time` panics on this target, so nothing on the
  sandbox's path reads one: time, `dt` and the wall clock come from the page.
- **A scene is its files** (D554). `#include` resolves against them
  (`strobe_scene::include::expand_files`). `IMAGES` pictures are bytes the
  page passes, uploaded by `ScenePlayer::replace_image`, the image path a
  scene folder's file takes. A script that names `textureFinalPass` turns
  on the app's 64x36 asynchronous readback (D162); WebGL2 cannot map a
  buffer, so the read is `getBufferSubData` once the fence has signalled.
  Presets are `presets/<name>.json` text, captured and applied by
  `strobe_scene::preset` with the scene and meta controls, and the picture
  behind `syn_Media` (D841).
- **Generate controls runs between frames** (D558). The app measures in a
  worker process; a tab has one context and no such worker, so the page takes
  one `strobe_autocontrol::Job` step per animation frame and the scene keeps
  playing. It measures with the app's options, so the same scene gets the same
  controls. A proposal is data: the rewritten files reach the scene only when
  the page puts them in its editor, and from there they autosave, share and
  export like any edit.

## Status and known gaps

Open work for this crate is tracked in
[`IMPLEMENTATION_BACKLOG.md`](../../docs/IMPLEMENTATION_BACKLOG.md) under the
IDs given here; a gap with no ID is by design, with its decision named.

- Built and run in Chromium (the desktop app's browser pane): the library's
  scenes compile and play, an edit's error marks its line, a scripted scene
  runs in the worker, share links round-trip. Other browsers and phones are
  not yet tried (backlog W-02).
- A `MEDIA` folder (an image sequence) plays in the app only, by design
  (D564). An include of lygia or hg_sdf works only when the scene holds the
  file, by design, since the browser has no library path (D554). These are
  in the browser: `IMAGES`, `#include`, `textureFinalPass` and presets
  (D554); cube maps and a still `MEDIA` picture from pictures the visitor
  adds (D564), which Generate controls measures too (D840); the Shadertoy
  audio texture from live audio (D577); the app's meta stage, with presets'
  meta and media channels (D841); and a context restore that keeps the
  controls' state and presses no bang (D842).
- The native tests skip where there is no headless EGL, as on Windows; CI's
  Linux job runs them, and its `check` lane clippies this crate and
  strobe-gfx for `wasm32-unknown-unknown` (D544, D552). CI's `site` job
  builds the engine as a deploy does and plays it in headless Chromium
  (D552, D863). `deploy-site.yml` deploys on a published release, but its
  GitHub environment and Cloudflare secrets are not set up and no real
  deploy has run yet (backlog W-03).
- The resolution governor and the engine's size budget are unit-tested and
  built in CI (D953). A browser test watches the canvas shrink under a slowed
  clock (`play-stopped.spec.ts`) and the Worker's routes run under miniflare
  (D1030). The governor has not run on a weak GPU (backlog W-10).
- Saved scenes, accounts and a gallery are left out by design: the sandbox
  has no server, and a scene lives in the browser, a link or a zip (D524).
- A scene's script can fill its own worker's memory, as any page can, by design:
  what reaches the page is bounded (D1181).

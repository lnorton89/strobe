// ============================================================================
// Module:       strobe_web::web
// Description:  The wasm-bindgen surface the /play page calls: a canvas's
//               WebGL2 context wrapped as a Sandbox.
//
// Dependencies: wasm-bindgen, js-sys, web-sys, serde_json, log;
//               strobe-gfx, strobe-scene; crate::sandbox
// ============================================================================

//! The JavaScript API.
//!
//! One [`Engine`] per canvas. Values cross as numbers, typed arrays and JSON
//! strings, so the page needs no generated types beyond the class. Errors
//! come back as `Err(string)`, which wasm-bindgen throws as a JavaScript
//! exception the page catches and shows in the editor.

use crate::sandbox::{AudioSource, FrameRequest, Sandbox, parse_extras};
use strobe_gfx::Mouse;
use strobe_gfx::gl::Gl;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{HtmlCanvasElement, WebGl2RenderingContext};

/// Routes `log` to the browser console, once per page.
fn init_logging() {
    struct Console;
    impl log::Log for Console {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Info
        }
        fn log(&self, record: &log::Record<'_>) {
            let text = JsValue::from_str(&format!("strobe: {}", record.args()));
            match record.level() {
                log::Level::Error => web_sys::console::error_1(&text),
                log::Level::Warn => web_sys::console::warn_1(&text),
                log::Level::Info | log::Level::Debug | log::Level::Trace => {
                    web_sys::console::log_1(&text);
                }
            }
        }
        fn flush(&self) {}
    }
    static CONSOLE: Console = Console;
    if log::set_logger(&CONSOLE).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
        // A panic aborts the module (`unreachable` in the page's error);
        // the hook runs first and says where, as a crash report would.
        std::panic::set_hook(Box::new(|info| {
            web_sys::console::error_1(&JsValue::from_str(&format!("strobe panicked: {info}")));
        }));
    }
}

/// One file's text from the page's object of file name to text.
fn file_text(files: &JsValue, name: &str) -> Option<String> {
    js_sys::Reflect::get(files, &JsValue::from_str(name))
        .ok()
        .and_then(|value| value.as_string())
}

/// One picture's bytes from the page's object of file name to `Uint8Array`.
fn asset_bytes(assets: &JsValue, name: &str) -> Option<Vec<u8>> {
    js_sys::Reflect::get(assets, &JsValue::from_str(name))
        .ok()
        .and_then(|value| value.dyn_into::<js_sys::Uint8Array>().ok())
        .map(|bytes| bytes.to_vec())
}

/// A WebGL2 context on `canvas` (no antialiasing, since the player blits its
/// output to the default framebuffer, which WebGL refuses into a multisampled
/// one). Asked again after a loss, the browser hands back the same context.
fn webgl2(canvas: &HtmlCanvasElement) -> Result<Gl, String> {
    let options = js_sys::Object::new();
    for (key, value) in [
        ("antialias", false),
        ("alpha", false),
        ("depth", false),
        ("stencil", false),
        ("preserveDrawingBuffer", true),
    ] {
        js_sys::Reflect::set(&options, &key.into(), &value.into())
            .map_err(|_| "could not build the context options".to_string())?;
    }
    // A laptop with two graphics chips should draw on the stronger one (W-10).
    js_sys::Reflect::set(
        &options,
        &"powerPreference".into(),
        &"high-performance".into(),
    )
    .map_err(|_| "could not build the context options".to_string())?;
    let context = canvas
        .get_context_with_context_options("webgl2", &options)
        .map_err(|_| "this browser refused a WebGL2 context".to_string())?
        .ok_or_else(|| "this browser has no WebGL2".to_string())?
        .dyn_into::<WebGl2RenderingContext>()
        .map_err(|_| "the canvas's context is not WebGL2".to_string())?;
    Ok(Gl::from_webgl2(context))
}

/// The sandbox on one canvas.
#[wasm_bindgen]
pub struct Engine {
    sandbox: Sandbox,
}

#[wasm_bindgen]
impl Engine {
    /// Opens a WebGL2 context on `canvas` (no antialiasing, since the
    /// player blits its output to the default framebuffer, which WebGL
    /// refuses into a multisampled one) and sizes the picture to the
    /// canvas's pixels.
    #[wasm_bindgen(constructor)]
    pub fn new(canvas: HtmlCanvasElement, sample_rate: u32) -> Result<Engine, String> {
        init_logging();
        let size = [canvas.width() as i32, canvas.height() as i32];
        Ok(Self {
            sandbox: Sandbox::new(webgl2(&canvas)?, size, sample_rate),
        })
    }

    /// The canvas's context was lost: drops what lived on it and keeps the
    /// scene's controls, the meta controls and the audio for [`Self::rebind`]
    /// (D842).
    pub fn lose(&mut self) {
        self.sandbox.lose();
    }

    /// The canvas's context came back: draws on it from now on. The page
    /// loads the scene again, which takes its controls up where they were,
    /// with no bang pressed (D842).
    pub fn rebind(&mut self, canvas: HtmlCanvasElement) -> Result<(), String> {
        self.sandbox.rebind(webgl2(&canvas)?);
        Ok(())
    }

    /// The seed for each scene's song transitions (the page passes the
    /// clock, as the app does).
    #[wasm_bindgen(js_name = setSeed)]
    pub fn set_seed(&mut self, seed: f64) {
        self.sandbox.set_seed(seed as u64);
    }

    /// A different scene is opening: a preset's picture behind `syn_Media`
    /// goes.
    #[wasm_bindgen(js_name = forgetMedia)]
    pub fn forget_media(&mut self) {
        self.sandbox.forget_media();
    }

    /// A different scene is opening: its controls start at their own
    /// defaults, whatever the last scene's of the same name were at.
    #[wasm_bindgen(js_name = forgetControls)]
    pub fn forget_controls(&mut self) {
        self.sandbox.forget_controls();
    }

    /// The meta controls with their current values, as JSON (D841).
    #[wasm_bindgen(js_name = metaJson)]
    pub fn meta_json(&self) -> String {
        self.sandbox.meta_json()
    }

    /// Every meta control's output by name, as JSON, for the script worker.
    #[wasm_bindgen(js_name = metaOutputsJson)]
    pub fn meta_outputs_json(&self) -> String {
        self.sandbox.meta_outputs_json()
    }

    /// Sets a meta control in its stored units (Transition is pressed).
    #[wasm_bindgen(js_name = setMeta)]
    pub fn set_meta(&mut self, name: &str, values: &[f32]) -> bool {
        self.sandbox.set_meta(name, values)
    }

    /// Sets a meta control from `0..1` per component.
    #[wasm_bindgen(js_name = setMetaNormalized)]
    pub fn set_meta_normalized(&mut self, name: &str, values: &[f32]) -> bool {
        self.sandbox.set_meta_normalized(name, values)
    }

    /// Puts a meta control back to its default.
    #[wasm_bindgen(js_name = defaultMeta)]
    pub fn default_meta(&mut self, name: &str) -> bool {
        self.sandbox.default_meta(name)
    }

    /// The renderer and GL version, for the status line.
    pub fn renderer(&self) -> String {
        self.sandbox.renderer()
    }

    /// Loads a scene from `files` (an object of file name to text) and
    /// `assets` (an object of file name to `Uint8Array`: the pictures the
    /// visitor added) with the script uniforms `extras` (`[[name, dims],
    /// ...]` as JSON). Returns the controls as JSON; throws the error text
    /// and keeps the old scene.
    pub fn load(
        &mut self,
        title: &str,
        files: JsValue,
        assets: JsValue,
        extras: &str,
    ) -> Result<String, String> {
        let extras = parse_extras(extras)?;
        let file = |name: &str| file_text(&files, name);
        let asset = |name: &str| asset_bytes(&assets, name);
        self.sandbox.load(title, file, asset, extras)
    }

    /// How many of the loaded scene's controls a person wrote.
    #[wasm_bindgen(js_name = authoredControls)]
    pub fn authored_controls(&self) -> usize {
        self.sandbox.authored_controls()
    }

    /// Starts generating controls for `files` and `assets`, as [`Self::load`]
    /// takes them. Returns the first progress as JSON; throws why it cannot
    /// start.
    #[wasm_bindgen(js_name = generateStart)]
    pub fn generate_start(
        &mut self,
        title: &str,
        files: JsValue,
        assets: JsValue,
    ) -> Result<String, String> {
        let file = |name: &str| file_text(&files, name);
        let asset = |name: &str| asset_bytes(&assets, name);
        self.sandbox.generate_start(title, file, asset)
    }

    /// Does one piece of the work; the progress or the proposal as JSON.
    /// Throws the error that ended the run.
    #[wasm_bindgen(js_name = generateStep)]
    pub fn generate_step(&mut self) -> Result<String, String> {
        self.sandbox.generate_step()
    }

    /// Stops a generation and frees what it made.
    #[wasm_bindgen(js_name = generateCancel)]
    pub fn generate_cancel(&mut self) {
        self.sandbox.generate_cancel();
    }

    /// `files` with the controls kept in the review (`choices`, as JSON).
    /// Returns the changed files as a JSON object; throws why it cannot.
    #[wasm_bindgen(js_name = generateApply)]
    pub fn generate_apply(
        &self,
        title: &str,
        files: JsValue,
        choices: &str,
    ) -> Result<String, String> {
        self.sandbox
            .generate_apply(title, |name| file_text(&files, name), choices)
    }

    /// What the scene names that is not here (a picture, cube face or
    /// `MEDIA` still not added or not decodable, a `MEDIA` folder), as a
    /// JSON array of lines.
    #[wasm_bindgen(js_name = notesJson)]
    pub fn notes_json(&self) -> String {
        self.sandbox.notes_json()
    }

    /// Whether the script reads the picture with `textureFinalPass`.
    #[wasm_bindgen(js_name = readsFinalPass)]
    pub fn reads_final_pass(&self) -> bool {
        self.sandbox.reads_final_pass()
    }

    /// Copies the newest 64x36 RGB downsample of the picture into `out`
    /// (6912 bytes, rows from the bottom up), for the script worker. `false`,
    /// with `out` untouched, before the first read has landed.
    #[wasm_bindgen(js_name = finalPass)]
    pub fn final_pass(&self, out: &mut [u8]) -> bool {
        match self.sandbox.final_pass() {
            Some(pixels) if pixels.len() == out.len() => {
                out.copy_from_slice(pixels);
                true
            }
            Some(_) | None => false,
        }
    }

    /// The controls as the text of `presets/<name>.json`; throws for a bad
    /// name.
    #[wasm_bindgen(js_name = capturePreset)]
    pub fn capture_preset(&self, name: &str) -> Result<String, String> {
        self.sandbox.capture_preset(name)
    }

    /// Applies a preset's text, its meta channel included, and its media
    /// channel from `assets` (the page's pictures); returns what could not be
    /// applied as a JSON array of lines, and throws for text that is not a
    /// preset.
    #[wasm_bindgen(js_name = applyPreset)]
    pub fn apply_preset(&mut self, text: &str, assets: JsValue) -> Result<String, String> {
        let asset = |name: &str| asset_bytes(&assets, name);
        self.sandbox
            .apply_preset(text, asset)
            .map(|problems| serde_json::json!(problems).to_string())
    }

    /// The controls with their current values, as JSON.
    #[wasm_bindgen(js_name = controlsJson)]
    pub fn controls_json(&self) -> String {
        self.sandbox.controls_json()
    }

    /// Every control's output by name, as JSON, for the script worker.
    #[wasm_bindgen(js_name = controlOutputsJson)]
    pub fn control_outputs_json(&self) -> String {
        self.sandbox.control_outputs_json()
    }

    /// The script uniforms the scene was built with, as JSON. Declared in
    /// the page's `engine.ts` but not called there today; kept for the
    /// page's debugging and checked by the native tests through
    /// `Sandbox::extras_json`.
    #[wasm_bindgen(js_name = extrasJson)]
    pub fn extras_json(&self) -> String {
        self.sandbox.extras_json()
    }

    /// Sets a control in its own units (a bang is pressed).
    #[wasm_bindgen(js_name = setControl)]
    pub fn set_control(&mut self, name: &str, values: &[f32]) -> bool {
        self.sandbox.set_control(name, values)
    }

    /// Sets a control from `0..1` per component.
    #[wasm_bindgen(js_name = setControlNormalized)]
    pub fn set_control_normalized(&mut self, name: &str, values: &[f32]) -> bool {
        self.sandbox.set_control_normalized(name, values)
    }

    /// Puts a control back to its default.
    #[wasm_bindgen(js_name = defaultControl)]
    pub fn default_control(&mut self, name: &str) -> bool {
        self.sandbox.default_control(name)
    }

    /// The script's uniform values, four floats per uniform.
    #[wasm_bindgen(js_name = setScriptUniforms)]
    pub fn set_script_uniforms(&mut self, flat: &[f32]) {
        self.sandbox.set_script_uniforms(flat);
    }

    /// `"synthetic"`, `"live"` or `"silent"`; `false` for anything else.
    #[wasm_bindgen(js_name = setAudioSource)]
    pub fn set_audio_source(&mut self, name: &str) -> bool {
        match AudioSource::parse(name) {
            Some(source) => {
                self.sandbox.set_audio_source(source);
                true
            }
            None => false,
        }
    }

    /// Live mono samples.
    #[wasm_bindgen(js_name = pushSamples)]
    pub fn push_samples(&mut self, samples: &[f32]) {
        self.sandbox.push_samples(samples);
    }

    /// The live input's sample rate.
    #[wasm_bindgen(js_name = setSampleRate)]
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.sandbox.set_sample_rate(sample_rate);
    }

    /// Whether the live input is a microphone, and not a file (D1227).
    #[wasm_bindgen(js_name = setMicrophone)]
    pub fn set_microphone(&mut self, microphone: bool) {
        self.sandbox.set_microphone(microphone);
    }

    /// This frame's audio scalars, in `SCALARS` order.
    #[wasm_bindgen(js_name = audioScalars)]
    pub fn audio_scalars(&self) -> Vec<f32> {
        self.sandbox.audio_scalars().to_vec()
    }

    /// The audio scalar names, in order, as JSON.
    #[wasm_bindgen(js_name = scalarNames)]
    pub fn scalar_names() -> String {
        serde_json::json!(strobe_scene::audio::SCALARS).to_string()
    }

    /// Resizes the picture to `width` by `height` pixels.
    pub fn resize(&mut self, width: i32, height: i32) -> Result<(), String> {
        self.sandbox.resize([width, height])
    }

    /// Clears the scene's feedback buffers.
    pub fn restart(&mut self) -> Result<(), String> {
        self.sandbox.restart()
    }

    /// Draws one frame. `mouse` is `[x, y, click x, click y, left, right,
    /// middle]` in canvas pixels from the bottom left, the click position
    /// negated while no button is held, as `_mouse` wants it; the sandbox
    /// maps it into the picture.
    #[expect(
        clippy::too_many_arguments,
        reason = "flat numbers cross the JS boundary without building an object each frame"
    )]
    pub fn frame(
        &mut self,
        time: f32,
        dt: f32,
        frame: f64,
        mouse: &[f32],
        unix_seconds: f64,
        width: i32,
        height: i32,
    ) {
        let get = |i: usize| mouse.get(i).copied().unwrap_or(0.0);
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        let (x, y) = (get(0), get(1));
        let request = FrameRequest {
            time,
            dt,
            frame: frame.max(0.0) as u64,
            mouse: Mouse {
                mouse: [x, y, get(2), get(3)],
                click: [get(4), get(5), get(6)],
                muv: [x / w, y / h],
                muvc: [(x - 0.5 * w) / h, (y - 0.5 * h) / h],
            },
            unix_seconds,
        };
        self.sandbox.frame(&request);
    }
}

// ============================================================================
// Module:       strobe_web::sandbox
// Description:  The sandbox engine over any current context: loads a scene
//               from the editor's files, keeps its controls and audio, and
//               draws a frame.
//
// Dependencies: strobe-gfx (player, post stage), strobe-scene (scene,
//               controls, meta controls, presets, transitions, synthetic
//               audio), strobe-audio (analyser),
//               strobe-autocontrol (Generate controls), serde_json
// ============================================================================

//! The sandbox engine.
//!
//! Everything the page does to a scene goes through [`Sandbox`], which is
//! plain Rust over a [`Gl`]: the wasm glue in `web` hands it the canvas's
//! WebGL2 context, and the native tests hand it the headless one, so the
//! behaviour the page depends on is tested without a browser.
//!
//! - **Editing keeps the picture.** A load that fails (bad JSON, a shader
//!   error) returns the error and leaves the last good scene playing, as
//!   Shadertoy does while you type. Controls whose name and type survive an
//!   edit keep their values ([`ControlBank::carry_unchanged_from`]).
//! - **Audio has three sources.** The synthetic 120 BPM track the bench
//!   uses, live samples the page pushes from the microphone or a file
//!   through the same [`Analyzer`] the app runs, or silence. Live audio
//!   gives Shadertoy scenes the analyser's browser-matched bytes, as the
//!   app's capture does; the other two leave that texture to the player,
//!   which resamples it from the spectrum, as the app does without a
//!   device. Silence is the app's silent frame: a flat spectrum and the
//!   waveform at its middle.
//! - **Scripts run in the page.** QuickJS is C and does not build for
//!   `wasm32-unknown-unknown`, so `script.js` runs in a Web Worker behind a
//!   shim of the script API (D524). The engine's part is the uniforms the
//!   script creates: they are declared at load like the app's
//!   ([`ScenePlayer::with_extras`]) and set each frame from the worker's
//!   latest values.
//! - **A scene is its files, and nothing else** (D554). `#include` resolves
//!   against them, `IMAGES` pictures are files the visitor added, uploaded
//!   through the player's own image path ([`ScenePlayer::replace_image`]),
//!   and a script that calls `textureFinalPass` gets the app's asynchronous
//!   64x36 readback (D162), which the page hands to the worker. Presets are
//!   `presets/<name>.json` files, captured and applied by
//!   `strobe_scene::preset` as the app's are.
//! - **Generating controls runs between frames** (D558). The app measures a
//!   scene in a worker process; a tab has one context and no worker. So
//!   [`Sandbox::generate_start`] makes a [`Job`] and the page calls
//!   [`Sandbox::generate_step`] once per animation frame, drawing the live
//!   scene as usual around it. A proposal comes back as data and changes
//!   nothing: [`Sandbox::generate_apply`] returns the rewritten files for
//!   the page to put in its editor, where they autosave, share and export
//!   like any edit.
//! - **The meta controls are the app's** (D841). A bank of
//!   [`strobe_scene::meta`] controls lives beside the scene's and outlives
//!   it, as the operator's do in the app. Each frame runs the app's order:
//!   reactivity and audio speed scale the live analyser, Transition fires
//!   the scene's song transitions, Fit or Fill reaches `_ratioFix`, and the
//!   picture goes through the app's own post stage ([`Post`]) unless every
//!   value is neutral. A preset carries the meta channel, and its media
//!   channel shows a picture the page holds behind `syn_Media`.
//! - **A lost context costs the GPU's half only** (D842). [`Sandbox::lose`]
//!   drops what lived on the GPU and keeps the rest; [`Sandbox::rebind`]
//!   takes the context that comes back, and the next [`Sandbox::load`] of
//!   the scene picks its controls up where they were: targets, smoothed
//!   outputs, speed positions and bang counts, with no bang pressed.

use serde_json::{Value, json};
use strobe_audio::analyzer::Analyzer;
use strobe_autocontrol::{Choice, Job, Options as GenerateOptions, Phase, pictures_from};
use strobe_gfx::gl::Gl;
use strobe_gfx::{AudioTextures, Caps, FrameInputs, Mouse, Options, Post, ScenePlayer};
use strobe_scene::assemble::ExtraType;
use strobe_scene::audio::SCALARS;
use strobe_scene::control::{ControlBank, ControlKind};
use strobe_scene::load::SceneFolder;
use strobe_scene::meta::MetaValues;
use strobe_scene::preset::{self, Channels, Preset};
use strobe_scene::scene::{HardTransition, SceneDef, SmoothTransition, TransitionUniform};
use strobe_scene::transition::Transitions;

/// Where the audio uniforms come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSource {
    /// The synthetic 120 BPM track (`strobe_scene::synthetic`).
    Synthetic,
    /// Samples pushed with [`Sandbox::push_samples`], through the analyser.
    Live,
    /// Every uniform at its silent value.
    Silent,
}

impl AudioSource {
    /// Parses the page's name for a source.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "synthetic" => Some(Self::Synthetic),
            "live" => Some(Self::Live),
            "silent" => Some(Self::Silent),
            _ => None,
        }
    }
}

/// What a scene's song transitions are made of: two scenes with the same
/// can share their [`Transitions`] state.
type TransitionKey = (
    Vec<TransitionUniform>,
    Vec<HardTransition>,
    Vec<SmoothTransition>,
);

fn transition_key(def: &SceneDef) -> TransitionKey {
    (
        def.transition_uniforms.clone(),
        def.hard_transitions.clone(),
        def.smooth_transitions.clone(),
    )
}

/// What a scene keeps through a lost context: everything that is not on the
/// GPU (D842).
struct Held {
    controls: ControlBank,
    transitions: Transitions,
    key: TransitionKey,
}

/// A loaded scene and what it keeps between frames.
struct Loaded {
    player: ScenePlayer,
    controls: ControlBank,
    transitions: Transitions,
    transition_key: TransitionKey,
    extras: Vec<(String, ExtraType)>,
    extra_values: Vec<[f32; 4]>,
    /// What the scene names that the page did not supply, or that the
    /// browser cannot show yet, one line each.
    notes: Vec<String>,
    /// The script calls `textureFinalPass`, so the readback is on.
    reads_final_pass: bool,
}

/// The audio state, whichever source is chosen.
struct Audio {
    source: AudioSource,
    analyzer: Analyzer,
    scalars: Vec<f32>,
    /// [`silent_scalars`], made once: silence is copied in each frame.
    silent: Vec<f32>,
    spectrum: Vec<[f32; 4]>,
    level_trail: Vec<[f32; 4]>,
    /// The analyser's Shadertoy texture bytes while live, empty otherwise
    /// (the player then resamples `spectrum`).
    shadertoy: Vec<u8>,
}

/// A silent spectrum texel: no level in any channel and the waveform
/// channel at its middle, as `strobe_audio`'s silent frame holds it.
const SILENT_TEXEL: [f32; 4] = [0.0, 0.0, 0.0, 0.5];

/// The texture widths and trail length the bench uses for the synthetic
/// track; the analyser's default layout matches them (D269).
const SPECTRUM_TEXELS: usize = 1024;
const TRAIL_TEXELS: usize = 256;
const TRAIL_SECONDS: f32 = 4.0;

impl Audio {
    fn new(sample_rate: u32) -> Self {
        Self {
            source: AudioSource::Synthetic,
            analyzer: Analyzer::new(sample_rate),
            scalars: silent_scalars(),
            silent: silent_scalars(),
            spectrum: vec![SILENT_TEXEL; SPECTRUM_TEXELS],
            level_trail: vec![[0.0; 4]; TRAIL_TEXELS],
            shadertoy: Vec::new(),
        }
    }

    /// The meta controls' reactivity and audio speed on the live analyser,
    /// as the app sets them on its capture (D184): the audio panel's gain,
    /// which the sandbox does not have and so is 1, times the meta's,
    /// clamped to the analyser's range. The synthetic track ignores them, as
    /// in the app.
    fn set_gains(&mut self, reactivity: f32, speed: f32) {
        const MAX_GAIN: f32 = 4.0;
        let clean = |gain: f32| {
            if gain.is_finite() {
                gain.clamp(0.0, MAX_GAIN)
            } else {
                1.0
            }
        };
        self.analyzer.set_reactivity(clean(reactivity));
        self.analyzer.set_audio_speed(clean(speed));
    }

    /// Advances the chosen source by `dt` to `time`.
    fn advance(&mut self, time: f32, dt: f32) {
        match self.source {
            AudioSource::Synthetic => {
                strobe_scene::synthetic::fill(time, &mut self.scalars);
                strobe_scene::synthetic::fill_textures(
                    time,
                    &mut self.spectrum,
                    &mut self.level_trail,
                    TRAIL_SECONDS,
                );
                self.shadertoy.clear();
            }
            AudioSource::Live => {
                let frame = self.analyzer.analyze(dt);
                self.scalars.clone_from(&frame.scalars);
                self.spectrum.clone_from(&frame.spectrum);
                self.level_trail.clone_from(&frame.level_trail);
                self.shadertoy.clone_from(&frame.shadertoy);
            }
            AudioSource::Silent => {
                // In place: a frame path does not allocate.
                self.scalars.clone_from(&self.silent);
                self.spectrum.fill(SILENT_TEXEL);
                self.level_trail.fill([0.0; 4]);
                self.shadertoy.clear();
            }
        }
    }
}

/// Every audio scalar at its silent value, in [`SCALARS`] order.
fn silent_scalars() -> Vec<f32> {
    SCALARS
        .iter()
        .map(|name| strobe_scene::audio::silent_value(name))
        .collect()
}

/// What the page passes for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct FrameRequest {
    /// Seconds since the scene started.
    pub time: f32,
    /// Seconds since the last frame.
    pub dt: f32,
    /// Frames since the scene started.
    pub frame: u64,
    /// The mouse in canvas pixels with the origin bottom-left (`muv` and
    /// `muvc` are recomputed): [`Sandbox::frame`] maps it into the picture
    /// through [`canvas_mouse`], which differs from the canvas for a scene
    /// that pins its size (D280).
    pub mouse: Mouse,
    /// The wall clock, for `strobe_Date`.
    pub unix_seconds: f64,
}

/// The sandbox: one canvas, one scene at a time.
pub struct Sandbox {
    gl: Gl,
    caps: Caps,
    /// The canvas, which the picture is presented into.
    size: [i32; 2],
    /// The largest render side: the driver's texture limit, at most 8192.
    limit: i32,
    scene: Option<Loaded>,
    audio: Audio,
    /// A Generate controls in progress. Dropping it cancels it.
    generating: Option<Job>,
    /// The meta controls, which outlive a scene as the operator's do (D841).
    meta: Option<ControlBank>,
    /// The output post stage, made the first time a meta value needs it.
    post: Option<Post>,
    /// The post stage failed once; the picture is shown as drawn after.
    post_failed: bool,
    /// The last frame went through the post stage.
    posted: bool,
    /// Picks each scene's sequence of looks (`Transitions::new`).
    seed: u64,
    /// A scene's controls and transitions kept through a lost context.
    held: Option<Held>,
    /// The picture a preset's media channel put behind `syn_Media`, by its
    /// file name, shown again when the scene is compiled again.
    media_choice: Option<String>,
    /// The next scene loaded is a different one, so it takes no control
    /// values from the scene playing ([`Sandbox::forget_controls`]).
    different_scene: bool,
}

/// How the sandbox measures: exactly as the app does, so the same scene
/// gets the same controls in both (D126, D558). The renders are small, so a
/// probe is cheaper than a frame of the canvas. A scene with controls keeps
/// them and gets new ones beside them, as "Add generated controls" does in
/// the app (D202); the page offers that wording, and a person pressing the
/// button has asked for it.
fn generate_options() -> GenerateOptions {
    GenerateOptions {
        merge: true,
        ..GenerateOptions::default()
    }
}

impl Sandbox {
    /// A sandbox drawing into `gl`'s default framebuffer at `size` pixels.
    pub fn new(gl: Gl, size: [i32; 2], sample_rate: u32) -> Self {
        const MAX: i32 = 8192;
        let caps = Caps::from_info(gl.info());
        let limit = caps.info.max_texture_size.clamp(1, MAX);
        Self {
            gl,
            caps,
            size: clamp_size(size),
            limit,
            scene: None,
            audio: Audio::new(sample_rate),
            generating: None,
            meta: meta_bank(),
            post: None,
            post_failed: false,
            posted: false,
            seed: 0,
            held: None,
            media_choice: None,
            different_scene: false,
        }
    }

    /// The seed each scene's song transitions are drawn with from now on, so
    /// two visits change alike only if the page asks (the app seeds from the
    /// clock).
    pub fn set_seed(&mut self, seed: u64) {
        self.seed = seed;
    }

    /// The context is lost: drops everything that lived on it and keeps the
    /// rest (D842). A generation stops. The scene's controls and transitions
    /// wait for the next [`Self::load`]; the meta controls, audio and media
    /// choice stay where they are. Deleting objects of a lost WebGL context
    /// does nothing, so nothing here touches the driver.
    pub fn lose(&mut self) {
        self.generating = None;
        self.post = None;
        self.posted = false;
        if let Some(scene) = self.scene.take() {
            self.held = Some(Held {
                controls: scene.controls,
                transitions: scene.transitions,
                key: scene.transition_key,
            });
        }
    }

    /// Draws on `gl` from now on: the context that came back after a loss, or
    /// a new one. What was on the old one is dropped first ([`Self::lose`]);
    /// the page then loads the scene again, which takes its controls up where
    /// they were, with no bang pressed and no smoothing started over.
    pub fn rebind(&mut self, gl: Gl) {
        const MAX: i32 = 8192;
        self.lose();
        self.caps = Caps::from_info(gl.info());
        self.limit = self.caps.info.max_texture_size.clamp(1, MAX);
        self.gl = gl;
        self.post_failed = false;
    }

    /// A different scene is being opened: the picture a preset chose for
    /// `syn_Media` goes, as a new scene in the app starts on its own media.
    pub fn forget_media(&mut self) {
        self.media_choice = None;
    }

    /// A different scene is being opened: the next load that succeeds starts
    /// its controls at their defaults, as in the app. An edit of the same
    /// scene keeps where they were; without this, a control another scene
    /// declares alike (every import's `st_zoom`) opened where the last scene
    /// had left it.
    pub fn forget_controls(&mut self) {
        self.different_scene = true;
    }

    /// What the context is, for the page's status line.
    pub fn renderer(&self) -> String {
        format!("{} ({})", self.caps.info.renderer, self.caps.info.version)
    }

    /// Loads a scene from its files' text. On success the new scene
    /// replaces the old one and the controls are returned as JSON (see
    /// [`Self::controls_json`]). On failure the old scene keeps playing and
    /// the error is returned as text, with shader errors located as
    /// `main.glsl:N:` (the player's own error format).
    ///
    /// `extras` are the uniforms the scene's script creates, as the worker
    /// reported them after `setup()`. `asset` answers a picture the page
    /// holds, by its file name, for the scene's `IMAGES`; a picture it does
    /// not have reads black and is listed in [`Self::notes_json`].
    pub fn load(
        &mut self,
        title: &str,
        file: impl Fn(&str) -> Option<String>,
        asset: impl Fn(&str) -> Option<Vec<u8>>,
        extras: Vec<(String, ExtraType)>,
    ) -> Result<String, String> {
        let scene = SceneFolder::from_files(title, file).map_err(|e| e.to_string())?;
        let mut controls =
            ControlBank::new(scene.def.controls.clone()).map_err(|e| e.to_string())?;
        // The scene playing, or the one a lost context took (D842).
        if let Some(old) = self.controls().filter(|_| !self.different_scene) {
            controls.carry_unchanged_from(old);
        }
        let key = transition_key(&scene.def);
        let transitions = self
            .held
            .as_ref()
            .filter(|held| held.key == key)
            .map_or_else(
                || Transitions::new(&scene.def, self.seed),
                |held| held.transitions.clone(),
            );
        let mut player = ScenePlayer::with_extras(
            &self.gl,
            &self.caps,
            &scene,
            fit_size(self.size, self.limit),
            Options::default(),
            &extras,
        )
        .map_err(|e| e.to_string())?;
        // As the app's session does (D162): only a script that asks for the
        // picture pays for reading it back.
        let reads_final_pass = scene
            .script
            .as_deref()
            .is_some_and(|script| script.contains("textureFinalPass"));
        if reads_final_pass {
            player
                .enable_final_pass_readback()
                .map_err(|e| e.to_string())?;
        }
        let mut notes = attach_images(&mut player, &scene, &asset);
        if let Some(name) = &self.media_choice {
            notes.extend(show_media_choice(&mut player, name, &asset));
        }
        let extra_values = vec![[0.0; 4]; extras.len()];
        self.held = None;
        self.different_scene = false;
        self.posted = false;
        self.scene = Some(Loaded {
            player,
            controls,
            transitions,
            transition_key: key,
            extras,
            extra_values,
            notes,
            reads_final_pass,
        });
        Ok(self.controls_json())
    }

    /// What the loaded scene names that is not here, as a JSON array of
    /// lines: an `IMAGES` picture, cube face or still `MEDIA` picture the
    /// page has not added or that would not decode, and a `MEDIA` folder,
    /// which the browser does not play. `[]` when nothing is missing or
    /// with no scene.
    pub fn notes_json(&self) -> String {
        let notes = self.scene.as_ref().map_or(&[][..], |scene| &scene.notes);
        json!(notes).to_string()
    }

    /// Whether the scene's script reads the picture (`textureFinalPass`),
    /// so the page sends [`Self::final_pass`] to its worker.
    pub fn reads_final_pass(&self) -> bool {
        self.scene
            .as_ref()
            .is_some_and(|scene| scene.reads_final_pass)
    }

    /// The newest 64x36 RGB8 downsample of the picture, rows from the
    /// bottom up, two frames old (D162); `None` before the first lands or
    /// when the script does not read it.
    pub fn final_pass(&self) -> Option<&[u8]> {
        self.scene
            .as_ref()
            .and_then(|scene| scene.player.final_pass_pixels())
    }

    /// The scene's controls and the meta controls as a preset named `name`,
    /// as the text of `presets/<name>.json`, in the app's own format
    /// (`strobe_scene::preset`) with the app's channels: scene and meta, and
    /// media while a preset's picture shows behind `syn_Media` (D841).
    pub fn capture_preset(&self, name: &str) -> Result<String, String> {
        if !preset::valid_name(name) {
            return Err(preset::PresetError::BadName(name.to_string()).to_string());
        }
        let scene = self.scene.as_ref().ok_or("no scene is loaded")?;
        let media = self.media_choice.as_deref().map(std::path::Path::new);
        let none = ControlBank::new(Vec::new()).map_err(|e| e.to_string())?;
        let meta = self.meta.as_ref().unwrap_or(&none);
        Preset::capture(name, &scene.controls, meta, Channels::default())
            .with_media(std::path::Path::new(""), media)
            .to_text()
            .map_err(|e| e.to_string())
    }

    /// Applies a preset's text as the app does: the scene's controls and the
    /// meta controls as targets (a smoothed control eases to it), and, with
    /// its media channel on, the picture it names behind `syn_Media`, found
    /// among the page's pictures by `asset` (D841). Returns what could not be
    /// applied, one line each.
    pub fn apply_preset(
        &mut self,
        text: &str,
        asset: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Vec<String>, String> {
        let preset = Preset::from_text(text).map_err(|e| format!("preset: {e}"))?;
        let scene = self.scene.as_mut().ok_or("no scene is loaded")?;
        let mut none = ControlBank::new(Vec::new()).map_err(|e| e.to_string())?;
        let meta = self.meta.as_mut().unwrap_or(&mut none);
        let mut problems = preset.apply(&mut scene.controls, meta);
        if let Some(path) = preset.media.as_deref().filter(|_| preset.channels.media) {
            // The app shows it whatever else was chosen (D223); the page keeps
            // pictures by file name.
            let name = base_name(path).to_string();
            problems.extend(show_media_choice(&mut scene.player, &name, &asset));
            self.media_choice = Some(name);
        }
        Ok(problems)
    }

    /// The scene's controls as a JSON array: each control's `scene.json`
    /// form (`ControlDef::to_json`) with its current target as `VALUE`.
    /// `[]` with no scene.
    pub fn controls_json(&self) -> String {
        self.controls().map_or_else(|| "[]".to_string(), bank_json)
    }

    /// The meta controls in [`Self::controls_json`]'s form (D841), each with
    /// the names it answered to before D578 as `ALIASES`, so the script
    /// worker resolves a `meta/` name as the engine does. The palette's
    /// amount is left out: the player has no palettes to choose (D1270).
    pub fn meta_json(&self) -> String {
        let Some(meta) = self.meta.as_ref() else {
            return "[]".to_string();
        };
        let mut controls: Value = serde_json::from_str(&bank_json(meta)).unwrap_or_default();
        if let Some(all) = controls.as_array_mut() {
            all.retain(|control| control["NAME"] != strobe_scene::meta::PALETTE_AMOUNT);
        }
        for control in controls.as_array_mut().into_iter().flatten() {
            let name = control["NAME"].as_str().unwrap_or_default().to_string();
            let aliases: Vec<&str> = strobe_scene::meta::ALIASES
                .iter()
                .filter(|(_, target)| *target == name)
                .map(|(alias, _)| *alias)
                .collect();
            if let Value::Object(map) = control {
                map.insert("ALIASES".into(), json!(aliases));
            }
        }
        controls.to_string()
    }

    /// Every meta control's current output by name, as
    /// [`Self::control_outputs_json`] gives the scene's.
    pub fn meta_outputs_json(&self) -> String {
        self.meta
            .as_ref()
            .map_or_else(|| "{}".to_string(), outputs_json)
    }

    /// Sets a meta control's target in its stored units, or presses a bang
    /// (Transition). `false` when no meta control has that name; the names
    /// used before D578 still reach theirs.
    pub fn set_meta(&mut self, name: &str, values: &[f32]) -> bool {
        self.meta
            .as_mut()
            .is_some_and(|meta| write(meta, name, values))
    }

    /// Sets a meta control's target from `0..1` per component.
    pub fn set_meta_normalized(&mut self, name: &str, values: &[f32]) -> bool {
        let Some(meta) = self.meta.as_mut() else {
            return false;
        };
        let Some(index) = meta.find(name) else {
            return false;
        };
        meta.set_normalized(index, None, values);
        true
    }

    /// Puts a meta control back to its default.
    pub fn default_meta(&mut self, name: &str) -> bool {
        let Some(meta) = self.meta.as_mut() else {
            return false;
        };
        let Some(index) = meta.find(name) else {
            return false;
        };
        meta.set_default(index);
        true
    }

    /// Every control's current output by name, for the script worker's
    /// globals: `{"name": [v, ...]}`.
    pub fn control_outputs_json(&self) -> String {
        self.controls()
            .map_or_else(|| "{}".to_string(), outputs_json)
    }

    /// The scene's controls: the playing scene's, or, while the context is
    /// gone and until the scene is loaded again, the ones held for it
    /// ([`Self::lose`]), so a press in that window waits for the scene rather
    /// than being dropped (D842).
    fn controls(&self) -> Option<&ControlBank> {
        match (&self.scene, &self.held) {
            (Some(scene), _) => Some(&scene.controls),
            (None, Some(held)) => Some(&held.controls),
            (None, None) => None,
        }
    }

    /// [`Self::controls`], to write.
    fn controls_mut(&mut self) -> Option<&mut ControlBank> {
        match (&mut self.scene, &mut self.held) {
            (Some(scene), _) => Some(&mut scene.controls),
            (None, Some(held)) => Some(&mut held.controls),
            (None, None) => None,
        }
    }

    /// Sets a control's target, in its own units. A bang is pressed
    /// instead. `false` when no control has that name.
    pub fn set_control(&mut self, name: &str, values: &[f32]) -> bool {
        self.controls_mut()
            .is_some_and(|controls| write(controls, name, values))
    }

    /// Sets a control's target from `0..1` per component, as a script's
    /// `setControlNormalized` does.
    pub fn set_control_normalized(&mut self, name: &str, values: &[f32]) -> bool {
        let Some(controls) = self.controls_mut() else {
            return false;
        };
        let Some(index) = controls.find(name) else {
            return false;
        };
        controls.set_normalized(index, None, values);
        true
    }

    /// Puts a control back to its default.
    pub fn default_control(&mut self, name: &str) -> bool {
        let Some(controls) = self.controls_mut() else {
            return false;
        };
        let Some(index) = controls.find(name) else {
            return false;
        };
        controls.set_default(index);
        true
    }

    /// The script's uniforms for the next frames: four floats per extra, in
    /// the order the scene was loaded with. A short slice leaves the rest.
    pub fn set_script_uniforms(&mut self, flat: &[f32]) {
        let Some(scene) = &mut self.scene else {
            return;
        };
        for (slot, chunk) in scene.extra_values.iter_mut().zip(flat.chunks(4)) {
            for (value, new) in slot.iter_mut().zip(chunk) {
                *value = *new;
            }
        }
        scene.player.set_script_uniforms(&scene.extra_values);
    }

    /// The script uniforms the scene was built with, as `[[name, dims]]`.
    pub fn extras_json(&self) -> String {
        let extras = self.scene.as_ref().map_or(&[][..], |scene| &scene.extras);
        let list: Vec<Value> = extras
            .iter()
            .map(|(name, ty)| json!([name, extra_dims(*ty)]))
            .collect();
        Value::Array(list).to_string()
    }

    /// Chooses the audio source.
    pub fn set_audio_source(&mut self, source: AudioSource) {
        self.audio.source = source;
    }

    /// Live samples, mono, at the analyser's rate.
    pub fn push_samples(&mut self, samples: &[f32]) {
        self.audio.analyzer.push(samples);
    }

    /// The live input's sample rate.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.audio.analyzer.set_sample_rate(sample_rate);
    }

    /// Whether the live input is a microphone, which hears a room and not
    /// only music (D1227). A file is all music. Called as one is opened, so
    /// what was measured on the last is forgotten.
    pub fn set_microphone(&mut self, microphone: bool) {
        self.audio.analyzer.set_microphone(microphone);
        self.audio.analyzer.rebase_gain();
        self.audio.analyzer.input_opened();
    }

    /// This frame's audio scalars, in [`SCALARS`] order.
    pub fn audio_scalars(&self) -> &[f32] {
        &self.audio.scalars
    }

    /// How many controls of the loaded scene a person wrote: the five
    /// "Strobe" ones of an import do not count (D126). The page words its
    /// button by it, as the app does.
    pub fn authored_controls(&self) -> usize {
        self.scene.as_ref().map_or(0, |scene| {
            scene
                .controls
                .defs()
                .iter()
                .filter(|def| strobe_autocontrol::is_authored(def))
                .count()
        })
    }

    /// Starts generating controls for the scene in `file`, the editor's
    /// files as they are now (not the last compile). No GL work happens
    /// here. One already running is dropped. Returns the first progress as
    /// JSON (see [`Self::generate_step`]), or the reason it cannot start.
    pub fn generate_start(
        &mut self,
        title: &str,
        file: impl Fn(&str) -> Option<String>,
        asset: impl Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<String, String> {
        self.generating = None;
        let folder = SceneFolder::from_files(title, file).map_err(|e| e.to_string())?;
        let pictures = pictures_from(&folder, asset);
        let job = Job::new(&self.gl, &self.caps, &folder, &generate_options())
            .map_err(|e| e.to_string())?
            .with_pictures(pictures);
        let progress = progress_json(&job);
        self.generating = Some(job);
        Ok(progress)
    }

    /// Does one piece of the work. Returns JSON: while it runs,
    /// `{"state":"running","phase":"scoring","done":3,"total":12}`; at the
    /// end `{"state":"done",...}` with the controls proposed, strongest
    /// first, and nothing changed. An error ends the run and is returned as
    /// its text.
    pub fn generate_step(&mut self) -> Result<String, String> {
        let job = self.generating.as_mut().ok_or("no generation is running")?;
        match job.step() {
            Ok(None) => Ok(progress_json(job)),
            Ok(Some(generated)) => {
                self.generating = None;
                let report = &generated.report;
                Ok(json!({
                    "state": "done",
                    "scene": report.scene,
                    "candidates": report.candidates.len(),
                    "fidelity": report.fidelity,
                    "kept": report.kept_controls(),
                    "suggestions": report.suggestion_lines(),
                })
                .to_string())
            }
            Err(error) => {
                self.generating = None;
                Err(error.to_string())
            }
        }
    }

    /// Whether a generation is running.
    pub fn generate_running(&self) -> bool {
        self.generating.is_some()
    }

    /// Stops a generation and frees everything it made. Nothing it did
    /// reached the scene, so there is nothing else to undo.
    pub fn generate_cancel(&mut self) {
        self.generating = None;
    }

    /// The scene in `file` with the controls a person kept in the review:
    /// `choices` is a JSON array of `{candidate, name, context, min, max}`.
    /// Returns a JSON object of file name to new text, for the page's editor.
    /// No GL and no measuring (D219): the analysis finds the candidates
    /// again, and a scene that no longer reads as measured is refused. The
    /// loaded scene is not touched; it plays until the page compiles those
    /// files.
    pub fn generate_apply(
        &self,
        title: &str,
        file: impl Fn(&str) -> Option<String>,
        choices: &str,
    ) -> Result<String, String> {
        let choices: Vec<Choice> =
            serde_json::from_str(choices).map_err(|e| format!("the review: {e}"))?;
        let scene_json = file("scene.json");
        let folder = SceneFolder::from_files(title, file).map_err(|e| e.to_string())?;
        let generated =
            strobe_autocontrol::rewrite_chosen(&folder, &choices).map_err(|e| e.to_string())?;
        let files = strobe_autocontrol::rewritten_files(&generated, scene_json.as_deref())
            .map_err(|e| e.to_string())?;
        let map: serde_json::Map<String, Value> = files
            .into_iter()
            .map(|(name, text)| (name, Value::String(text)))
            .collect();
        Ok(Value::Object(map).to_string())
    }

    /// Resizes the canvas's picture. A failure keeps the old size.
    pub fn resize(&mut self, size: [i32; 2]) -> Result<(), String> {
        let size = clamp_size(size);
        if size == self.size {
            return Ok(());
        }
        if let Some(scene) = &mut self.scene {
            scene
                .player
                .resize_keeping(fit_size(size, self.limit))
                .map_err(|e| e.to_string())?;
        }
        self.size = size;
        Ok(())
    }

    /// Restarts the scene's feedback buffers, as the page's rewind does.
    pub fn restart(&mut self) -> Result<(), String> {
        match &mut self.scene {
            Some(scene) => scene.player.restart().map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }

    /// Advances audio and controls and draws one frame to the default
    /// framebuffer. Nothing is drawn but black without a scene.
    pub fn frame(&mut self, request: &FrameRequest) {
        // The app's order (D184, D841): the gains the meta controls held
        // last frame scale this frame's listening.
        let heard = meta_values(self.meta.as_ref());
        self.audio.set_gains(heard.reactivity, heard.audio_speed);
        self.audio.advance(request.time, request.dt);
        self.posted = false;
        let Some(scene) = &mut self.scene else {
            self.gl.bind_framebuffer(None);
            self.gl.viewport(self.size[0], self.size[1]);
            self.gl.clear([0.0, 0.0, 0.0, 1.0]);
            return;
        };
        scene.controls.tick(request.dt);
        if let Some(meta) = self.meta.as_mut() {
            meta.tick(request.dt);
        }
        // Two meta controls act on the scene rather than the pixels, as in
        // the app's session: Transition fires the song transitions (D489) and
        // Fit or Fill reaches `_ratioFix` (D578).
        let meta = meta_values(self.meta.as_ref());
        if meta.transition && scene.transitions.can_change() {
            scene.transitions.fire();
        }
        scene.player.set_fill(meta.fit_or_fill);
        scene.transitions.step(request.dt);
        scene
            .player
            .set_date(strobe_scene::date::from_unix_seconds(request.unix_seconds));
        scene.player.upload_audio(&AudioTextures {
            spectrum: &self.audio.spectrum,
            level_trail: &self.audio.level_trail,
            shadertoy: Some(&self.audio.shadertoy),
        });
        let mouse = canvas_mouse(request.mouse, self.size, scene.player.render_size());
        scene.player.render(&FrameInputs {
            time: request.time,
            frame: request.frame,
            mouse,
            audio: &self.audio.scalars,
            controls: &scene.controls,
            transitions: scene.transitions.values(),
        });
        // The app's post stage, skipped at neutral (D180, D578).
        if !meta.post_is_neutral() && !self.post_failed {
            if self.post.is_none() {
                match Post::new(&self.gl, &self.caps, scene.player.render_size()) {
                    Ok(post) => self.post = Some(post),
                    Err(error) => {
                        log::warn!("the meta stage failed, showing the frame as drawn: {error}");
                        self.post_failed = true;
                    }
                }
            }
            if let Some(post) = &mut self.post {
                match post.apply(scene.player.output_texture(), &meta) {
                    Ok(drew) => self.posted = drew,
                    Err(error) => {
                        log::warn!("the meta stage failed, showing the frame as drawn: {error}");
                        self.post_failed = true;
                    }
                }
            }
        }
        match (&self.post, self.posted) {
            (Some(post), true) => post.present(self.size),
            (None, _) | (Some(_), false) => scene.player.present(self.size),
        }
    }

    /// The finished frame as RGBA8, top row first: the native tests' look at
    /// the picture (the page takes its thumbnails from the canvas). Empty
    /// with no scene.
    pub fn read_output(&self) -> Vec<u8> {
        match (&self.post, &self.scene) {
            (_, None) => Vec::new(),
            (Some(post), Some(_)) if self.posted => post.read_output(),
            (Some(_) | None, Some(scene)) => scene.player.read_output(),
        }
    }

    /// The picture's size in pixels.
    pub fn render_size(&self) -> [i32; 2] {
        self.scene
            .as_ref()
            .map_or(fit_size(self.size, self.limit), |scene| {
                scene.player.render_size()
            })
    }
}

/// A meta bank as the app makes it. The definitions are a fixed list the
/// scene crate's tests hold valid, so this does not fail in practice; if it
/// did, the sandbox plays on with no meta controls, which read as neutral.
fn meta_bank() -> Option<ControlBank> {
    strobe_scene::meta::bank()
        .inspect_err(|error| log::warn!("no meta controls: {error}"))
        .ok()
}

/// The meta values `meta` holds, neutral without a bank.
fn meta_values(meta: Option<&ControlBank>) -> MetaValues {
    meta.map_or_else(MetaValues::default, MetaValues::read)
}

/// A bank's controls as a JSON array: each one's `scene.json` form with its
/// current target as `VALUE`.
fn bank_json(bank: &ControlBank) -> String {
    let controls: Vec<Value> = bank
        .defs()
        .iter()
        .enumerate()
        .map(|(index, def)| {
            let mut out = def.to_json();
            let values = bank.target(index).copied().unwrap_or_default();
            if let Value::Object(map) = &mut out {
                map.insert("VALUE".into(), json!(values.get(..def.dims())));
            }
            out
        })
        .collect();
    Value::Array(controls).to_string()
}

/// A bank's current outputs by name: `{"name": [v, ...]}`.
fn outputs_json(bank: &ControlBank) -> String {
    let map: serde_json::Map<String, Value> = bank
        .defs()
        .iter()
        .enumerate()
        .map(|(index, def)| {
            let values = bank.output(index).copied().unwrap_or_default();
            (def.name.clone(), json!(values.get(..def.dims())))
        })
        .collect();
    Value::Object(map).to_string()
}

/// Sets control `name`'s target in `bank`, or presses it if it is a bang.
fn write(bank: &mut ControlBank, name: &str, values: &[f32]) -> bool {
    let Some(index) = bank.find(name) else {
        return false;
    };
    let bang = bank
        .defs()
        .get(index)
        .is_some_and(|def| matches!(def.kind, ControlKind::Bang(_)));
    if bang {
        bank.press(index);
    } else {
        bank.set(index, None, values);
    }
    true
}

/// Shows the page's picture `name` behind `syn_Media`, as a preset's media
/// channel asks (D841). Returns what went wrong, if anything.
fn show_media_choice(
    player: &mut ScenePlayer,
    name: &str,
    asset: &impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<String> {
    match asset(name) {
        Some(bytes) => player
            .choose_media_still(name, &bytes)
            .err()
            .map(|error| format!("preset media: {error}")),
        None => Some(format!(
            "a preset shows {name} behind syn_Media, which is not in the scene: add it with Add image"
        )),
    }
}

/// A running job's progress, as JSON.
fn progress_json(job: &Job) -> String {
    let progress = job.progress();
    let phase = match progress.phase {
        Phase::Preparing => "preparing",
        Phase::Scoring => "scoring",
        Phase::Checking => "checking",
    };
    json!({
        "state": "running",
        "phase": phase,
        "done": progress.done,
        "total": progress.total,
    })
    .to_string()
}

/// A path's file name: the page keeps no folders, so a picture a scene
/// names by `images/sky.png` (or `images\sky.png`, as a scene written on
/// Windows may) is found as `sky.png` too.
fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Uploads each picture the scene names that the page holds, found by the
/// path as written or, failing that, its file name: `IMAGES` entries (D554),
/// every `CUBEMAPS` entry's faces, and a still `MEDIA` picture (W-01).
/// Says what is missing or did not load. The player tried the scene folder
/// first, which in the browser does not exist, so its problems for these
/// entries are dropped in favour of these notes.
fn attach_images(
    player: &mut ScenePlayer,
    scene: &SceneFolder,
    asset: &impl Fn(&str) -> Option<Vec<u8>>,
) -> Vec<String> {
    let find = |path: &str| asset(path).or_else(|| asset(base_name(path)));
    let mut notes = Vec::new();
    for (index, image) in scene.def.images.iter().enumerate() {
        match find(&image.path) {
            Some(bytes) => {
                if let Err(error) = player.replace_image(index, &bytes) {
                    notes.push(format!("image `{}`: {error}", image.name));
                }
            }
            None => notes.push(format!(
                "image `{}` reads {}, which is not in the scene: add it with Add image",
                image.name,
                base_name(&image.path)
            )),
        }
    }
    for (index, cube) in scene.def.cubemaps.iter().enumerate() {
        let missing: Vec<&str> = cube
            .paths
            .iter()
            .filter(|path| find(path).is_none())
            .map(|path| base_name(path))
            .collect();
        if !missing.is_empty() {
            notes.push(format!(
                "cube map `{}` reads {}, not in the scene: add {} with Add image",
                cube.name,
                missing.join(", "),
                if missing.len() == 1 { "it" } else { "them" }
            ));
        } else if let Err(error) = player.replace_cubemap(index, find) {
            notes.push(error.to_string());
        }
    }
    if let Some(media) = &scene.def.media {
        match find(&media.path) {
            Some(bytes) => {
                if let Err(error) = player.replace_media_still(&bytes) {
                    notes.push(format!("MEDIA: {error}"));
                }
            }
            None => notes.push(format!(
                "MEDIA reads {}, not in the scene: add the picture with Add image (a folder of \
                 pictures plays in the app only)",
                base_name(&media.path)
            )),
        }
    }
    let ours: Vec<&str> = scene
        .def
        .images
        .iter()
        .map(|i| i.name.as_str())
        .chain(scene.def.cubemaps.iter().map(|c| c.name.as_str()))
        .chain(std::iter::once("syn_Media"))
        .collect();
    for problem in player.take_asset_problems() {
        if ours.contains(&problem.asset.as_str()) {
            continue;
        }
        notes.push(format!(
            "`{}` ({}): {}",
            problem.asset, problem.path, problem.message
        ));
    }
    notes
}

/// Components in a script uniform of type `ty`.
fn extra_dims(ty: ExtraType) -> usize {
    match ty {
        ExtraType::Float => 1,
        ExtraType::Vec2 => 2,
        ExtraType::Vec3 => 3,
        ExtraType::Vec4 => 4,
    }
}

/// The script uniform type with `dims` components, if there is one.
pub fn extra_type(dims: usize) -> Option<ExtraType> {
    match dims {
        1 => Some(ExtraType::Float),
        2 => Some(ExtraType::Vec2),
        3 => Some(ExtraType::Vec3),
        4 => Some(ExtraType::Vec4),
        _ => None,
    }
}

/// A canvas size: at least one pixel each way.
fn clamp_size(size: [i32; 2]) -> [i32; 2] {
    size.map(|n| n.max(1))
}

/// `size` as a render size the driver can allocate: each side `1..=limit`,
/// scaled down whole so the picture keeps its shape (`present` letterboxes
/// it into the canvas). WebGL 2 promises only 2048 and many GPUs 4096; a
/// fullscreen canvas on a wide screen is more.
pub fn fit_size(size: [i32; 2], limit: i32) -> [i32; 2] {
    let [w, h] = clamp_size(size);
    let limit = limit.max(1);
    let longest = w.max(h);
    if longest <= limit {
        return [w, h];
    }
    let scale = f64::from(limit) / f64::from(longest);
    [w, h].map(|n| ((f64::from(n) * scale).round() as i32).clamp(1, limit))
}

/// The script uniforms the worker reported, `[[name, dims], ...]`, as the
/// player declares them.
pub fn parse_extras(json: &str) -> Result<Vec<(String, ExtraType)>, String> {
    // Refused, not skipped: `set_script_uniforms` takes four floats per
    // uniform in this order, so a dropped one would shift every later one.
    serde_json::from_str::<Vec<(String, usize)>>(json)
        .map_err(|e| format!("script uniforms: {e}"))?
        .into_iter()
        .map(|(name, dims)| match extra_type(dims) {
            Some(ty) => Ok((name, ty)),
            None => Err(format!(
                "script uniform `{name}` has {dims} components; 1 to 4 are allowed"
            )),
        })
        .collect()
}

/// The page's pointer, in canvas pixels with the origin bottom-left, in
/// the render pixels of a picture `present` letterboxes into the canvas.
pub fn canvas_mouse(mouse: Mouse, canvas: [i32; 2], render: [i32; 2]) -> Mouse {
    // As the app's `mouse::to_render` does for the window, and as
    // `ScenePlayer::present` draws: scaled to fit, centred.
    let (cw, ch) = (canvas[0].max(1) as f32, canvas[1].max(1) as f32);
    let (w, h) = (render[0].max(1) as f32, render[1].max(1) as f32);
    let scale = (cw / w).min(ch / h);
    let (left, bottom) = ((cw - w * scale) / 2.0, (ch - h * scale) / 2.0);
    let to_render = |x: f32, y: f32| {
        [
            ((x - left) / scale).clamp(0.0, w),
            ((y - bottom) / scale).clamp(0.0, h),
        ]
    };
    let [x, y] = to_render(mouse.mouse[0], mouse.mouse[1]);
    // The click's sign says whether a button is held; zero is no click yet.
    let [cx, cy] = if mouse.mouse[2] == 0.0 && mouse.mouse[3] == 0.0 {
        [0.0, 0.0]
    } else {
        let sign = if mouse.mouse[2] < 0.0 || mouse.mouse[3] < 0.0 {
            -1.0
        } else {
            1.0
        };
        to_render(mouse.mouse[2].abs(), mouse.mouse[3].abs()).map(|v| v * sign)
    };
    Mouse {
        mouse: [x, y, cx, cy],
        click: mouse.click,
        muv: [x / w, y / h],
        muvc: [(x - 0.5 * w) / h, (y - 0.5 * h) / h],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_found_by_its_file_name_whichever_separator() -> anyhow::Result<()> {
        assert_eq!(base_name("sky.png"), "sky.png", "a bare name");
        assert_eq!(base_name("images/sky.png"), "sky.png", "a folder, slash");
        assert_eq!(
            base_name(r"images\sky.png"),
            "sky.png",
            "a folder written on Windows"
        );
        Ok(())
    }
}
